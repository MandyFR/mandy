//! Tests of the heap pass looked at ahead of itself (`crate::viewahead`):
//! what the pass asks for, with looks ahead at any moment and stopped at any
//! slot, against the pass without them and against the truth.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::{Picked, Picks};

/// A slot's record: the buffer it views, the range, the view table's entry.
type Record = (u32, u64, u64, u32);
/// Copies asked for: the copy and the span.
type Asked = BTreeMap<u32, (u64, u64)>;

/// What breaks on purpose: each must turn a test red.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Broken {
    No,
    /// The pass does not look again at the slots looked at ahead.
    Since,
    /// Nor, at the pass after, at those of the pass before.
    Again,
    /// The asks made ahead are taken with what moved since left as it was.
    Moved,
    /// The slots written since the last look ahead are not looked at.
    Late,
    /// A stopped look ahead forgets the slots it did not get to.
    Stopped,
}

/// The title's memory and the layer's logs, as the pass reads them.
struct World {
    records: Vec<Option<Record>>,
    /// What each slot was last made from.
    made: Vec<Option<Record>>,
    /// `HostHeap::buffer_changes`.
    written: HashSet<u32>,
    /// Per buffer, how often another copy took its place.
    age: Vec<u32>,
    copies: HashMap<u32, Arc<u32>>,
    changes: Vec<(u64, u64)>,
    ended: Vec<u32>,
    picks: Picks<u32>,
    /// The asks made ahead.
    asks: Option<(Asked, Vec<Arc<u32>>)>,
    broken: Broken,
    /// A slot the pass makes is named for the next one by that
    /// (`LEONIDA_VIEW_PASS_ONCE=0`).
    twice: bool,
}

const SLOTS: u32 = 48;
const BUFFERS: u32 = 8;
const SIZE: u64 = 0x1000;

impl World {
    fn new(broken: Broken, twice: bool) -> Self {
        let mut picks = Picks::default();
        picks.early.watched = Some(Default::default());
        Self {
            records: vec![None; SLOTS as usize],
            made: vec![None; SLOTS as usize],
            written: HashSet::new(),
            age: vec![0; BUFFERS as usize],
            copies: HashMap::new(),
            changes: Vec::new(),
            ended: Vec::new(),
            picks,
            asks: None,
            broken,
            twice,
        }
    }

    fn do_it(&mut self, what: &Op) {
        match *what {
            Op::Write(slot, record) => {
                self.records[slot as usize] = Some(record);
                self.written.insert(slot);
            }
            Op::End(entry) => {
                for record in &mut self.records {
                    if record.is_some_and(|r| r.3 == entry) {
                        *record = None;
                    }
                }
                self.ended.push(entry);
            }
            Op::Replace(buffer, told) => {
                self.age[buffer as usize] += 1;
                if told {
                    let start = u64::from(buffer) * SIZE;
                    self.changes.push((start, start + SIZE));
                }
            }
            Op::Ahead(stop) => self.ahead(stop as usize),
        }
    }

    /// As `draw::look_at`: a slot whose record changed is made, which names
    /// it once more, but where the pass makes it (`By::Pass`).
    fn look(&mut self, slot: u32, in_pass: bool) -> Option<Picked<u32>> {
        let record = self.records[slot as usize];
        if self.made[slot as usize] != record {
            self.made[slot as usize] = record;
            if !in_pass || self.twice {
                self.written.insert(slot);
            }
        }
        let (buffer, from, to, entry) = record?;
        let id = buffer * 1000 + self.age[buffer as usize];
        let copy = self.copies.entry(id).or_insert_with(|| Arc::new(id)).clone();
        let start = u64::from(buffer) * SIZE;
        Some(Picked { copy: Some((copy, from, to)), watch: (start, start + SIZE), entry: Some(entry) })
    }

    fn logs(&self) -> ((u64, Vec<(u64, u64)>), (u64, Vec<u32>)) {
        let (seq, ended) = (self.changes.len(), self.ended.len());
        let changes = self.changes[self.picks.seq as usize..].to_vec();
        ((seq as u64, changes), (ended as u64, self.ended[self.picks.ended as usize..].to_vec()))
    }

    /// As `draw::look_ahead`, stopped after `stop` slots.
    fn ahead(&mut self, stop: usize) {
        if self.picks.passes == 0 {
            return;
        }
        let (changes, entries) = self.logs();
        let written = self.written.drain().collect();
        let slots = self.picks.begin_ahead(written, changes, entries);
        for (n, &slot) in slots.iter().enumerate() {
            if n == stop {
                if self.broken == Broken::Stopped {
                    self.picks.early.since.retain(|s| !slots[n..].contains(s));
                }
                return;
            }
            let now = self.look(slot, false);
            self.picks.update_with(slot, now, true);
        }
        if self.asks.is_none() {
            self.asks = Some((self.spans(), self.picks.spans.values().map(|s| s.shadow.clone()).collect()));
            self.picks.asks_stand();
        }
    }

    fn spans(&self) -> Asked {
        self.picks.spans.values().map(|s| (*s.shadow, (s.min_from, s.max_to))).collect()
    }

    /// As the pass in `State::heap_buffers`: the slots it looked at, and
    /// what it asked its list.
    fn pass(&mut self) -> (BTreeSet<u32>, Asked) {
        let ((seq, changes), (ended, entries)) = self.logs();
        let mut slots: Vec<u32> = self.written.drain().collect();
        self.picks.name(&mut slots, entries, changes);
        if self.broken == Broken::Late {
            slots.clear();
        }
        if self.broken == Broken::Since {
            self.picks.early.since.clear();
        }
        self.picks.take_over(&mut slots);
        if self.broken == Broken::Again {
            self.picks.early.again.clear();
        }
        slots.sort_unstable();
        slots.dedup();
        (self.picks.seq, self.picks.ended) = (seq, ended);
        self.picks.passes += 1;
        for &slot in &slots {
            let now = self.look(slot, true);
            self.picks.update_with(slot, now, true);
        }
        let asked = match self.asks.take() {
            Some((mut asks, held)) => {
                let (left, now) = self.picks.asks_taken();
                if self.broken != Broken::Moved {
                    for copy in held.iter().filter(|c| left.contains(&(Arc::as_ptr(c) as usize))) {
                        asks.remove(&**copy);
                    }
                    asks.extend(now.iter().map(|(copy, from, to)| (**copy, (*from, *to))));
                }
                asks
            }
            None => self.spans(),
        };
        (slots.into_iter().collect(), asked)
    }

    /// The copy and range each slot's view reads now.
    fn truth(&self, slot: u32) -> Option<(u32, u64, u64)> {
        let (buffer, from, to, _) = self.records[slot as usize]?;
        Some((buffer * 1000 + self.age[buffer as usize], from, to))
    }

    fn has(&self, slot: u32) -> Option<(u32, u64, u64)> {
        let copy = self.picks.slots.get(&slot)?.copy.as_ref()?;
        Some((*copy.0, copy.1, copy.2))
    }

    fn all_asked(&self) -> Asked {
        let mut out = Asked::new();
        for (copy, from, to) in (0..SLOTS).filter_map(|slot| self.truth(slot)) {
            let span = out.entry(copy).or_insert((from, to));
            *span = (span.0.min(from), span.1.max(to));
        }
        out
    }
}

#[derive(Clone, Copy, Debug)]
enum Op {
    /// The title writes a slot's view.
    Write(u32, Record),
    /// A release ends the views of an entry.
    End(u32),
    /// Another copy takes a buffer's place: told, or with no event.
    Replace(u32, bool),
    /// A look ahead, stopped after so many slots. The pass without looks
    /// ahead leaves it out.
    Ahead(u32),
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) % n
    }

    fn op(&mut self, silent: bool) -> Op {
        match self.below(10) {
            0..=4 => {
                let buffer = self.below(BUFFERS.into());
                let from = buffer * SIZE + self.below(8) * 64;
                let record = (buffer as u32, from, from + 64 * (1 + self.below(8)), self.below(20) as u32);
                Op::Write(self.below(SLOTS.into()) as u32, record)
            }
            5 => Op::End(self.below(20) as u32),
            6 => Op::Replace(self.below(BUFFERS.into()) as u32, !silent || self.below(3) != 0),
            _ => Op::Ahead(if self.below(3) == 0 { self.below(6) as u32 } else { u32::MAX }),
        }
    }
}

/// Frames of a title's writes, releases and replaced copies, the same for
/// the pass without looks ahead and for the one with: the first fault found.
/// `twice`: the pass names the slots it makes for the next one.
fn run(seed: u64, silent: bool, broken: Broken, twice: bool) -> Result<(), String> {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (mut old, mut new) = (World::new(Broken::No, twice), World::new(broken, twice));
    for frame in 0..40 {
        for _ in 0..random.below(14) {
            let op = random.op(silent);
            if !matches!(op, Op::Ahead(_)) {
                old.do_it(&op);
            }
            new.do_it(&op);
        }
        let ((old_slots, old_asked), (new_slots, new_asked)) = (old.pass(), new.pass());
        if let Some(slot) = old_slots.difference(&new_slots).next() {
            return Err(format!("frame {frame}: slot {slot} is not looked at"));
        }
        if !silent && (new_asked != old_asked || new_asked != new.all_asked()) {
            return Err(format!("frame {frame}: asks {new_asked:?}, without looks ahead {old_asked:?}"));
        }
        for slot in 0..SLOTS {
            let truth = new.truth(slot);
            if old.has(slot) == truth && new.has(slot) != truth {
                return Err(format!("frame {frame}: slot {slot} is stale only with looks ahead"));
            }
            // What the list was asked is what the pass has.
            if let Some((copy, from, to)) = new.has(slot)
                && !new_asked.get(&copy).is_some_and(|&(a, b)| a <= from && to <= b)
            {
                return Err(format!("frame {frame}: the copy of slot {slot} is not asked for over {from:#x}..{to:#x}"));
            }
        }
        if new_asked != new.spans() {
            return Err(format!("frame {frame}: the asks are not the pass's spans"));
        }
    }
    Ok(())
}

#[test]
fn with_looks_ahead_at_any_moment_the_pass_asks_for_the_same() {
    for seed in 1..=600 {
        for twice in [false, true] {
            run(seed, false, Broken::No, twice).unwrap_or_else(|e| panic!("seed {seed}, {twice}: {e}"));
        }
    }
}

/// A pass that does not name the slots it makes finds the same as one that
/// does, and looks at fewer slots for it.
#[test]
fn a_slot_the_pass_makes_need_not_be_looked_at_again() {
    let (mut looked, mut twice_looked) = (0, 0);
    for seed in 1..=600u64 {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (mut once, mut twice) = (World::new(Broken::No, false), World::new(Broken::No, true));
        for frame in 0..40 {
            for _ in 0..random.below(14) {
                let op = random.op(false);
                if !matches!(op, Op::Ahead(_)) {
                    once.do_it(&op);
                    twice.do_it(&op);
                }
            }
            let ((slots, asked), (all, as_before)) = (once.pass(), twice.pass());
            assert_eq!(asked, as_before, "seed {seed}, frame {frame}");
            assert_eq!(asked, once.all_asked(), "seed {seed}, frame {frame}");
            for slot in 0..SLOTS {
                assert_eq!(once.has(slot), once.truth(slot), "seed {seed}, frame {frame}: slot {slot}");
            }
            (looked, twice_looked) = (looked + slots.len(), twice_looked + all.len());
        }
    }
    assert!(looked * 10 < twice_looked * 9, "{looked} slots looked at, {twice_looked} as before");
}

/// Where a copy changes with no event, the pass finds it at a slot it looks
/// at for another reason: also because it made the slot the time before.
/// Looks ahead must lose none of those.
#[test]
fn what_no_event_tells_of_is_found_no_later_with_looks_ahead() {
    for seed in 1..=600 {
        for twice in [false, true] {
            run(seed, true, Broken::No, twice).unwrap_or_else(|e| panic!("seed {seed}, {twice}: {e}"));
        }
    }
}

#[test]
fn every_way_to_break_the_order_is_caught() {
    for broken in [Broken::Since, Broken::Again, Broken::Moved, Broken::Late, Broken::Stopped] {
        // (The slots of the pass before are looked at again only as a pass
        // that names the slots it makes would have.)
        for twice in if broken == Broken::Again { vec![true] } else { vec![false, true] } {
            let caught = (1..=600).any(|seed| run(seed, true, broken, twice).is_err());
            assert!(caught, "{broken:?} went unseen ({twice})");
        }
    }
}

/// The slots a change names by the index of watched ranges are those a look
/// at every range names, as slots come, move and go.
#[test]
fn the_index_of_watched_memory_names_the_same_slots() {
    let mut random = Random(0x9E37_79B9);
    let (mut plain, mut indexed) = (Picks::<u32>::default(), Picks::<u32>::default());
    indexed.early.watched = Some(Default::default());
    let mut by_index = 0;
    for round in 0..6000 {
        let slot = random.below(800) as u32;
        let from = random.below(0x4000);
        // Now and then a range several slots watch.
        let watch = if random.below(4) == 0 { (0x1000, 0x1100) } else { (from, from + [16, 256, 0x1000][random.below(3) as usize]) };
        let there = random.below(4) != 0;
        for picks in [&mut plain, &mut indexed] {
            picks.update_with(slot, there.then_some(Picked { copy: None, watch, entry: None }), true);
        }
        let at = random.below(0x5000);
        let changes = vec![(at, at + 1 + random.below(64))];
        by_index += u32::from(indexed.early.watched.as_ref().unwrap().pays(1));
        let [a, b] = [&plain, &indexed].map(|picks| {
            let mut slots = Vec::new();
            picks.name(&mut slots, Vec::new(), changes.clone());
            slots.sort_unstable();
            slots
        });
        assert_eq!(a, b, "round {round}: {changes:?}");
    }
    assert!(by_index > 5000, "the index was asked {by_index} times");
}

/// The real pass, its list and the thread that looks ahead, on a heap and
/// memory of the test's own.
#[test]
#[ignore = "requires D3D12; run alone: it sets LEONIDA_VIEW_PASS_AHEAD"]
fn the_real_pass_asks_for_every_view_written_before_it() {
    use crate::object::This;
    // SAFETY: before any other thread of the test reads the environment.
    unsafe { std::env::set_var("LEONIDA_VIEW_PASS_AHEAD", "check") };
    const VIEWS: u32 = 4096;
    const COPIES: u64 = 512;
    const BYTES: u64 = 0x1_0000;
    // The description, and zeros where a placement would be.
    let desc = [0u32, VIEWS, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut heap: This = std::ptr::null();
    assert_eq!(crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &crate::descriptor::HEAP_IIDS[0], &mut heap), 0);
    let base = crate::benchtool::title_memory((COPIES * BYTES) as usize);
    for i in 0..COPIES {
        crate::shadow::register(0x7000_0000 + i as usize, base + i * BYTES, BYTES);
    }
    let start = crate::descriptor::heap(heap).start;
    let mut views: BTreeMap<u32, (u64, u64)> = BTreeMap::new();
    let mut random = Random(0x1234_5679);
    let write = |views: &mut BTreeMap<u32, (u64, u64)>, random: &mut Random| {
        let slot = random.below(VIEWS.into()) as u32;
        let (copy, first, count) = (random.below(COPIES), random.below(64), 1 + random.below(64));
        let at = base + copy * BYTES;
        let mut resource = [0u32; 14];
        (resource[0], resource[4], resource[6], resource[7]) = (1, BYTES as u32, 1, 1);
        let mut view = [0u32; 16];
        // A structured view of elements of 16 bytes.
        (view[1], view[2], view[4], view[6], view[7]) = (1, 0x1688, first as u32, count as u32, 16);
        (view[10], view[11]) = (at as u32, (at >> 32) as u32);
        crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &view, start + u64::from(slot) * 32);
        views.insert(slot, (at + first * 16, at + (first + count) * 16));
    };
    let stats = || super::HEAP_BUFFER_PASSES.load(std::sync::atomic::Ordering::Relaxed);
    crate::phaseorder::run_started();
    for frame in 0..200u32 {
        for _ in 0..random.below(300) {
            write(&mut views, &mut random);
        }
        // The thread's look, beside writes that go on.
        crate::viewahead::kick();
        for _ in 0..random.below(200) {
            write(&mut views, &mut random);
        }
        if random.below(2) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(random.below(8)));
            for _ in 0..random.below(20) {
                write(&mut views, &mut random);
            }
        }
        // Each a task before the last: the pass is taken every time.
        let recording = crate::phaseorder::recording(1000 - frame, true);
        let list = crate::host::host().unwrap().new_list().unwrap();
        let mut state = Box::<super::State>::default();
        state.set_heaps(&[heap]);
        let before = stats();
        assert!(state.heap_buffers(&list).is_some());
        assert_eq!(stats(), before + 1, "frame {frame}: the pass is taken");
        let mut must: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
        for &(from, to) in views.values() {
            let span = must.entry((from - base) / BYTES).or_insert((from, to));
            *span = (span.0.min(from), span.1.max(to));
        }
        let must: BTreeSet<(usize, usize)> = must.values().map(|&(from, to)| (from as usize, (to - from) as usize)).collect();
        let has: BTreeSet<(usize, usize)> = list.asked().0.iter().map(|&(_, at, len)| (at, len)).collect();
        assert_eq!(has, must, "frame {frame}");
        drop(recording);
        list.close();
        list.release();
    }
    assert_eq!(crate::viewahead::faults(), [0, 0, 0], "not looked at, another answer, copies missing");
    assert!(crate::viewahead::rounds() > 0, "no look was made ahead");
}

/// The real pass over slots written since the last, on one thread, on four
/// with the slots made on the pass's own, and on four with the slots made where
/// they are looked at: what it asks its list is what the views read, each way,
/// and how long it takes.
/// `cargo test --release -p leonida-gpu --lib ahead_tests::the_real_pass_on -- --ignored --nocapture`
#[test]
#[ignore = "requires D3D12; run alone"]
fn the_real_pass_on_one_thread_and_on_four_asks_the_same() {
    use crate::object::This;
    const VIEWS: u32 = 16_384;
    const COPIES: u64 = 1024;
    const BYTES: u64 = 0x1_0000;
    let desc = [0u32, VIEWS, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut heap: This = std::ptr::null();
    assert_eq!(crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &crate::descriptor::HEAP_IIDS[0], &mut heap), 0);
    let base = crate::benchtool::title_memory((COPIES * BYTES) as usize);
    for i in 0..COPIES {
        crate::shadow::register(0x7100_0000 + i as usize, base + i * BYTES, BYTES);
    }
    let start = crate::descriptor::heap(heap).start;
    let mut views: BTreeMap<u32, (u64, u64)> = BTreeMap::new();
    let mut random = Random(0x1234_5679);
    crate::phaseorder::run_started();
    let mut frame = 0u32;
    for written in [0u32, 250, 600, 1500, 6000] {
        for ways in [(1, false), (4, false), (4, true)] {
            crate::viewpass::tests::ask(Some(ways));
            let mut times = Vec::new();
            for _ in 0..if written == 0 { 1 } else { 24 } {
                for _ in 0..if written == 0 { VIEWS } else { written } {
                    let slot = random.below(VIEWS.into()) as u32;
                    let (copy, first, count) = (random.below(COPIES), random.below(64), 1 + random.below(64));
                    let at = base + copy * BYTES;
                    let mut resource = [0u32; 14];
                    (resource[0], resource[4], resource[6], resource[7]) = (1, BYTES as u32, 1, 1);
                    let mut view = [0u32; 16];
                    // A structured view of elements of 16 bytes.
                    (view[1], view[2], view[4], view[6], view[7]) = (1, 0x1688, first as u32, count as u32, 16);
                    (view[10], view[11]) = (at as u32, (at >> 32) as u32);
                    crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &view, start + u64::from(slot) * 32);
                    views.insert(slot, (at + first * 16, at + (first + count) * 16));
                }
                frame += 1;
                // Each a task before the last: the pass is taken every time.
                let recording = crate::phaseorder::recording(1000 - frame, true);
                let list = crate::host::host().unwrap().new_list().unwrap();
                let mut state = Box::<super::State>::default();
                state.set_heaps(&[heap]);
                let before = std::time::Instant::now();
                assert!(state.heap_buffers(&list).is_some());
                times.push(before.elapsed().as_secs_f64() * 1e3);
                let mut must: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
                for &(from, to) in views.values() {
                    let span = must.entry((from - base) / BYTES).or_insert((from, to));
                    *span = (span.0.min(from), span.1.max(to));
                }
                let must: BTreeSet<(usize, usize)> = must.values().map(|&(from, to)| (from as usize, (to - from) as usize)).collect();
                let has: BTreeSet<(usize, usize)> = list.asked().0.iter().map(|&(_, at, len)| (at, len)).collect();
                assert_eq!(has, must, "{written} slots written, {ways:?}");
                // What the pass made it knows: the next is not given it again.
                let named = crate::descriptor::heap(heap).host().unwrap().buffer_changes();
                assert_eq!(named.is_empty(), crate::perf_flags::view_pass_once() || views.is_empty(), "{written} slots written, {ways:?}");
                drop(recording);
                list.close();
                list.release();
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{} slots written, {} threads{}: {:.2} ms (median of {})",
                if written == 0 { VIEWS } else { written },
                ways.0,
                if ways.1 { " that make them" } else { "" },
                times[times.len() / 2],
                times.len()
            );
        }
    }
    crate::viewpass::tests::ask(None);
}

/// What the title's own writes of buffer views cost its threads, over slots
/// a pass has made: 1,536 of them shared out to 1, 4 and 8 threads, and the
/// pass after them. (Run once with a switch and once without it:
/// `LEONIDA_SLOT_FILTER=1`, `=0`.)
/// `cargo test --release -p leonida-gpu --lib ahead_tests::bench_the_titles_writes -- --ignored --nocapture`
#[test]
#[ignore = "micro-bench; requires D3D12; run alone"]
fn bench_the_titles_writes_of_buffer_views() {
    use crate::object::This;
    const VIEWS: u32 = 16_384;
    const WRITTEN: usize = 1536;
    const COPIES: u64 = 1024;
    const BYTES: u64 = 0x1_0000;
    let desc = [0u32, VIEWS, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut heap: This = std::ptr::null();
    assert_eq!(crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &crate::descriptor::HEAP_IIDS[0], &mut heap), 0);
    let base = crate::benchtool::title_memory((COPIES * BYTES) as usize);
    for i in 0..COPIES {
        crate::shadow::register(0x7200_0000 + i as usize, base + i * BYTES, BYTES);
    }
    let start = crate::descriptor::heap(heap).start;
    let write = |slot: u32, copy: u64, first: u64| {
        let at = base + copy * BYTES;
        let mut resource = [0u32; 14];
        (resource[0], resource[4], resource[6], resource[7]) = (1, BYTES as u32, 1, 1);
        let mut view = [0u32; 16];
        (view[1], view[2], view[4], view[6], view[7]) = (1, 0x1688, first as u32, 16, 16);
        (view[10], view[11]) = (at as u32, (at >> 32) as u32);
        crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &view, start + u64::from(slot) * 32);
    };
    let mut random = Random(0x0bad_cafe);
    (0..VIEWS).for_each(|slot| write(slot, random.below(COPIES), random.below(64)));
    crate::phaseorder::run_started();
    let mut frame = 0u32;
    // (A pause: what the pass leaves to others is done by then.)
    for (threads, pause) in [(1usize, 0), (4, 0), (8, 0), (1, 15), (4, 15), (8, 15)] {
        println!("-- {threads} threads, {pause} ms after the pass");
        let (mut writes, mut overs, mut passes, mut single) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for _ in 0..60 {
            frame += 1;
            let recording = crate::phaseorder::recording(1000 - frame, true);
            let list = crate::host::host().unwrap().new_list().unwrap();
            let mut state = Box::<super::State>::default();
            state.set_heaps(&[heap]);
            let began = std::time::Instant::now();
            assert!(state.heap_buffers(&list).is_some());
            passes.push(began.elapsed().as_secs_f64() * 1e3);
            drop(recording);
            list.close();
            list.release();
            if pause != 0 {
                std::thread::sleep(std::time::Duration::from_millis(pause));
            }
            // Slots of its own for each thread, a run of four neighbours at a time.
            let first = random.below(u64::from(VIEWS)) as u32;
            let what: Vec<(u32, u64, u64)> = (0..WRITTEN as u32)
                .map(|n| ((first + (n / 4) * 37 + n % 4) % VIEWS, random.below(COPIES), random.below(64)))
                .collect();
            let ready = std::sync::Barrier::new(threads);
            let mut noted = 0.0;
            let took: f64 = std::thread::scope(|s| {
                let parts: Vec<_> = what
                    .chunks(WRITTEN / threads)
                    .map(|part| {
                        let (ready, write) = (&ready, &write);
                        s.spawn(move || {
                            // (A thread's first write makes what it keeps for all the others.)
                            write(part[0].0, part[0].1, part[0].2);
                            ready.wait();
                            let began = std::time::Instant::now();
                            let each: Vec<u64> = part
                                .iter()
                                .map(|&(slot, copy, first)| {
                                    // SAFETY: every x86-64 processor has it.
                                    let at = unsafe { core::arch::x86_64::_rdtsc() };
                                    write(slot, copy, first);
                                    // SAFETY: as above.
                                    unsafe { core::arch::x86_64::_rdtsc() }.wrapping_sub(at)
                                })
                                .collect();
                            let took = began.elapsed().as_nanos() as f64 / part.len() as f64;
                            // Over slots left null for later: what is noted of the slot, and no call of the host's.
                            ready.wait();
                            let began = std::time::Instant::now();
                            part.iter().for_each(|&(slot, copy, first)| write(slot, copy ^ 1, first));
                            (took, began.elapsed().as_nanos() as f64 / part.len() as f64, each)
                        })
                    })
                    .collect();
                parts
                    .into_iter()
                    .map(|t| {
                        let (took, over, each) = t.join().unwrap();
                        single.extend(each);
                        noted += over / threads as f64;
                        took
                    })
                    .sum::<f64>()
                    / threads as f64
            });
            writes.push(took);
            overs.push(noted);
        }
        single.sort_unstable();
        let all: u64 = single.iter().sum();
        let at = |part: f64| single[((single.len() - 1) as f64 * part) as usize];
        println!(
            "{threads} threads, one write in ticks: middle {}, 90 % under {}, 99 % under {}, the longest {}; the longest \
             hundredth of them takes {:.0} % of the time",
            at(0.5),
            at(0.9),
            at(0.99),
            at(1.0),
            100.0 * single[single.len() * 99 / 100..].iter().sum::<u64>() as f64 / all as f64
        );
        writes.sort_by(f64::total_cmp);
        overs.sort_by(f64::total_cmp);
        passes.sort_by(f64::total_cmp);
        println!(
            "{threads} threads: a buffer view written over one shown, {:.0} ns at best, {:.0} in the middle; over one left for \
             later, {:.0} and {:.0}; the pass over {WRITTEN}: {:.2} ms at best, {:.2} in the middle",
            writes[0],
            writes[writes.len() / 2],
            overs[0],
            overs[overs.len() / 2],
            passes[0],
            passes[passes.len() / 2]
        );
    }
}

/// A root slot whose tables go back and forth between layouts: the list of
/// each new table, built from the last one of its layout, is word for word the
/// one built whole, with as much owed, whatever records changed since, whatever
/// view the title's memory changed under, and in every host list anew.
/// `cargo test --release -p leonida-gpu --lib ahead_tests::a_table_built_from -- --ignored --nocapture`
#[test]
#[ignore = "requires D3D12; run alone"]
fn a_table_built_from_the_last_of_its_layout_is_the_one_built_whole() {
    use super::{At, Counts, Reads, ResourceType, State};
    use crate::object::This;
    const VIEWS: u32 = 16_384;
    const SOURCES: u64 = 400;
    const SLOTS: u32 = 48;
    const COPIES: u64 = 64;
    const BYTES: u64 = 0x1_0000;
    let desc = [0u32, VIEWS, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut heap: This = std::ptr::null();
    assert_eq!(crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &crate::descriptor::HEAP_IIDS[0], &mut heap), 0);
    let start = crate::descriptor::heap(heap).start;
    let base = crate::benchtool::title_memory((COPIES * BYTES) as usize);
    for i in 0..COPIES {
        crate::shadow::register(0x7400_0000 + i as usize, base + i * BYTES, BYTES);
    }
    let mut random = Random(0x51ab_3377);
    // The records tables are filled from: structured views and typed ones, and slots with none.
    for slot in 0..SOURCES {
        if slot % 9 == 0 {
            continue;
        }
        let at = base + random.below(COPIES) * BYTES;
        let mut resource = [0u32; 14];
        (resource[0], resource[4], resource[6], resource[7]) = (1, BYTES as u32, 1, 1);
        let mut view = [0u32; 16];
        (view[1], view[2], view[4], view[6]) = (1, 0x1688, random.below(64) as u32, 1 + random.below(64) as u32);
        if slot % 5 == 0 {
            view[0] = 41; // R32_FLOAT
        } else {
            view[7] = 16;
        }
        (view[10], view[11]) = (at as u32, (at >> 32) as u32);
        crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &view, start + slot * 32);
    }
    // Five layouts, one more than a slot keeps: a count of slots, the entries named.
    let layouts: Vec<&'static [u32]> = (0..5u32)
        .map(|l| {
            let named: Vec<u32> = (0..SLOTS).filter(|k| (k * 7 + l * 3) % 5 < 2 + l % 2).collect();
            let mut words = vec![0u32; 6];
            (words[2], words[3]) = (SLOTS | (named.len() as u32) << 24, 0);
            words.extend(named.iter().map(|k| k << 16));
            &*words.leak()
        })
        .collect();
    let named: Vec<Option<ResourceType>> = vec![Some(ResourceType::Srv); SLOTS as usize];
    let bits = [(1u64 << SLOTS) - 1];
    let stand = |state: &mut State, list: &crate::host::HostList, table: u64| {
        let heap = crate::descriptor::heap(heap);
        let host = heap.host().unwrap();
        let live = state.live.begin();
        state.seen.begin(list, live);
        let moved = crate::descriptor::stage::moved();
        state.seen.refreshes_now(list);
        state.seen.textures_now(list);
        state.seen.objects_now();
        let now = Counts {
            moved,
            buffers: state.seen.buffers_emptied,
            textures: state.seen.textures_emptied,
            objects: state.seen.objects_emptied,
        };
        // (As `State::stage_lists` before a stage's tables.)
        state.staged_memo.sync(super::StagedScope {
            heap_key: std::ptr::from_ref(heap) as usize,
            list_id: list.id(),
            live_serial: live,
            moved,
            seq: super::stagedmemo::told(),
        });
        let reads = Reads { named: &named, bits: &bits, picks: &[], rooted: false, plain: false };
        let what = (table, heap.index(table).unwrap(), state.table_slots[0][0].described);
        let lent = state.lent.take().unwrap_or_default();
        let mut built = std::mem::replace(state.built_mut(false, At::Slot(0)), lent);
        let staged_here = crate::descriptor::stage::region_in(&host.heap);
        assert!(staged_here);
        let stood = state.stand(list, host, heap, std::ptr::from_ref(heap) as usize, staged_here, what, now, reads, &mut built);
        state.lent = Some(std::mem::replace(state.built_mut(false, At::Slot(0)), built));
        assert!(stood.is_some());
    };
    let (mut kept, mut whole) = (Box::<State>::default(), Box::<State>::default());
    let mut last: Vec<Vec<u64>> = vec![vec![0; SLOTS as usize]; layouts.len()];
    let (mut taken_over, mut tables, mut changes) = (0u32, 0u64, 0u32);
    for _ in 0..12 {
        let list = crate::host::host().unwrap().new_list().unwrap();
        for state in [&mut kept, &mut whole] {
            state.set_heaps(&[heap]);
        }
        for n in 0..400u64 {
            // Mostly two layouts in turn, as the title's draws go.
            let l = if random.below(4) != 0 { (n % 2) as usize } else { random.below(5) as usize };
            for source in &mut last[l] {
                if random.below(4) == 0 {
                    *source = random.below(SOURCES);
                }
            }
            tables += 1;
            let first = 1024 + tables % 200 * u64::from(SLOTS);
            let table = start + first * 32;
            for (k, &source) in last[l].iter().enumerate() {
                // SAFETY: two records of the heap's memory, as the title's own fill copies them.
                unsafe { std::ptr::copy_nonoverlapping((start + source * 32) as *const u8, (table + k as u64 * 32) as *mut u8, 32) };
            }
            // A change of the memory some views show: their staged slots go.
            if random.below(40) == 0 {
                let at = base + random.below(COPIES) * BYTES;
                crate::descriptor::stage::changed(at, at + BYTES);
                changes += 1;
            }
            let layout = layouts[l].as_ptr() as u64;
            for (state, keeps) in [(&mut kept, true), (&mut whole, false)] {
                crate::tablefill::filled(table, layout);
                state.set_table(false, 0, table);
                state.transient_tables.invalidate();
                let slot = &mut state.table_slots[0][0];
                if keeps {
                    taken_over += u32::from(slot.built.prior && slot.built.layout == layout);
                } else {
                    slot.built.prior = false;
                }
            }
            // (Bound and never read, now and then.)
            if random.below(20) == 0 {
                continue;
            }
            for state in [&mut kept, &mut whole] {
                stand(state, &list, table);
            }
            let [a, b] = [&kept, &whole].map(|s| s.built_ref(false, At::Slot(0)));
            assert!(a.made && b.made && a.layout == layout && b.layout == layout);
            assert_eq!(a.words, b.words, "table {tables}, layout {l}");
            assert_eq!((&a.at, &a.sizes, &a.bytes, a.owed), (&b.at, &b.sizes, &b.bytes, b.owed), "table {tables}, layout {l}");
            assert!(a.records == b.records, "table {tables}, layout {l}");
            assert!(a.words.iter().any(|&w| w != a.words[0]), "views were found");
        }
        for state in [&mut kept, &mut whole] {
            state.tables_done();
        }
        list.close();
        list.release();
    }
    println!("{taken_over} of {tables} tables had a list of their layout, {changes} changes of memory");
    assert!(u64::from(taken_over) * 10 > tables * 6 && changes > 50);
}

/// Where a table's constant view in the fed heap reads its constants, asked
/// by 1, 4 and 8 recording threads at once, each for a list of its own: as the
/// draws ask it, against the same with the copy counted and what is noted of
/// it added to the totals at once, as before.
/// `cargo test --release -p leonida-gpu --lib bench_a_tables_constants -- --ignored --nocapture`
#[test]
#[ignore = "micro-bench; requires D3D12; run alone"]
fn bench_a_tables_constants() {
    use crate::object::This;
    const LEN: u64 = 64 << 20;
    const EACH: u64 = 20_000;
    let base = crate::benchtool::title_memory(LEN as usize);
    crate::shadow::Shadow::feed_for_bench(base, LEN);
    let desc = [0u32, 1024, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut heap: This = std::ptr::null();
    assert_eq!(crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &crate::descriptor::HEAP_IIDS[0], &mut heap), 0);
    let heap = crate::descriptor::heap(heap).host().map(std::ptr::from_ref).unwrap() as usize;
    for threads in [1usize, 4, 8] {
        let mut best = [f64::MAX; 2];
        for _ in 0..12 {
            for (best, before) in best.iter_mut().zip([true, false]) {
                let ready = std::sync::Barrier::new(threads);
                let took: f64 = std::thread::scope(|s| {
                    let all: Vec<_> = (0..threads as u64)
                        .map(|t| {
                            let ready = &ready;
                            s.spawn(move || {
                                // SAFETY: the host heap lives as long as the test's heap, which is never let go.
                                let host = unsafe { &*(heap as *const crate::descriptor::host::HostHeap) };
                                let list = crate::host::host().unwrap().new_list().unwrap();
                                let (mut memo, mut once) = (super::Memo::default(), super::constonce::ConstantsOnce::default());
                                let mut random = Random(0x77 + t);
                                let mut ask = |n: u64| {
                                    // (Not in the last windows of the heap view, which do not show all their 64 KiB.)
                                    let address = base + random.below((LEN >> 8) - 1024) * 256;
                                    let counted = before.then(|| {
                                        crate::host::CONSTANTS_IN_PLACE.fetch_add(n & 1, std::sync::atomic::Ordering::Relaxed);
                                        crate::heapfeed::copy_holding(address, 256).unwrap().clone()
                                    });
                                    let at = super::table_constants(&list, host, &mut memo, &mut once, address, 256);
                                    assert!(matches!(at, Some(super::Constants::InHeap(units)) if u64::from(units) == (address - base) / 16));
                                    drop(counted);
                                };
                                ask(0);
                                ready.wait();
                                let began = std::time::Instant::now();
                                (0..EACH).for_each(&mut ask);
                                let took = began.elapsed().as_nanos() as f64 / EACH as f64;
                                list.close();
                                list.release();
                                took
                            })
                        })
                        .collect();
                    all.into_iter().map(|t| t.join().unwrap()).sum::<f64>() / threads as f64
                });
                *best = best.min(took);
            }
        }
        println!("a table's constants in the fed heap, {threads} threads: {:.1} -> {:.1} ns", best[0], best[1]);
    }
}

/// What the title's writes of views cost beside a pass that makes others on
/// four threads, by how many locks the heap's slots share
/// (`LEONIDA_DESCRIPTOR_STRIPES` 0, 1, 2: 64, 1,024, 16,384): three threads,
/// each a view every 25 us, in slots no other writes. (The next pass looks at
/// those too: written faster than it looks, there would be more at each.)
/// `cargo test --release -p leonida-gpu --lib bench_writes_beside_a_pass -- --ignored --nocapture`
#[test]
#[ignore = "micro-bench; requires D3D12; run alone"]
fn bench_writes_beside_a_pass() {
    use crate::object::This;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    const VIEWS: u32 = 1 << 19;
    const WRITTEN: usize = 1536;
    const WRITERS: u32 = 3;
    const COPIES: u64 = 1024;
    const BYTES: u64 = 0x1_0000;
    // SAFETY: every x86-64 processor has it.
    let ticks = || unsafe { core::arch::x86_64::_rdtsc() };
    let began = (std::time::Instant::now(), ticks());
    std::thread::sleep(std::time::Duration::from_millis(50));
    let per_us = (ticks() - began.1) as f64 / (began.0.elapsed().as_secs_f64() * 1e6);
    let base = crate::benchtool::title_memory((COPIES * BYTES) as usize);
    for i in 0..COPIES {
        crate::shadow::register(0x7300_0000 + i as usize, base + i * BYTES, BYTES);
    }
    let write = |start: u64, slot: u32, copy: u64, first: u64| {
        let at = base + copy * BYTES;
        let mut resource = [0u32; 14];
        (resource[0], resource[4], resource[6], resource[7]) = (1, BYTES as u32, 1, 1);
        let mut view = [0u32; 16];
        (view[1], view[2], view[4], view[6], view[7]) = (1, 0x1688, first as u32, 16, 16);
        (view[10], view[11]) = (at as u32, (at >> 32) as u32);
        crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &view, start + u64::from(slot) * 32);
    };
    let heaps = [0, 1, 2].map(|mode| {
        // SAFETY: the test runs alone.
        unsafe { std::env::set_var("LEONIDA_DESCRIPTOR_STRIPES", mode.to_string()) };
        let desc = [0u32, VIEWS, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut heap: This = std::ptr::null();
        let made = crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &crate::descriptor::HEAP_IIDS[0], &mut heap);
        assert_eq!(made, 0);
        assert!(crate::descriptor::heap(heap).host().is_some());
        heap
    });
    crate::phaseorder::run_started();
    let mut frame = 0u32;
    let mut single = [Vec::new(), Vec::new(), Vec::new()];
    let mut passes = [Vec::new(), Vec::new(), Vec::new()];
    for round in 0..150u64 {
        for (mode, &heap) in heaps.iter().enumerate() {
            let start = crate::descriptor::heap(heap).start;
            let mut random = Random(0x0bad_cafe ^ (round + 1) * 7919);
            // Runs of four slots of the first half; the writers' lie in the second.
            for n in 0..WRITTEN as u32 {
                let run = (round as u32 * 4096 + n / 4 * 37) % (VIEWS / 2 - 4);
                write(start, run + n % 4, random.below(COPIES), random.below(64));
            }
            frame += 1;
            let recording = crate::phaseorder::recording(60_000 - frame, true);
            let list = crate::host::host().unwrap().new_list().unwrap();
            let mut state = Box::<super::State>::default();
            state.set_heaps(&[heap]);
            let (over, ready) = (AtomicBool::new(false), std::sync::Barrier::new(WRITERS as usize + 1));
            std::thread::scope(|s| {
                let all: Vec<_> = (0..WRITERS)
                    .map(|t| {
                        let (over, ready, write) = (&over, &ready, &write);
                        s.spawn(move || {
                            let mut random = Random(0x7ee7 + u64::from(t) + round * 31);
                            let part = VIEWS / 2 / WRITERS;
                            let mut took = Vec::with_capacity(4096);
                            ready.wait();
                            let mut next = ticks();
                            while !over.load(Relaxed) {
                                let slot = VIEWS / 2 + t * part + random.below(u64::from(part)) as u32;
                                let (copy, first) = (random.below(COPIES), random.below(64));
                                while ticks() < next {
                                    std::hint::spin_loop();
                                }
                                let at = ticks();
                                write(start, slot, copy, first);
                                let end = ticks();
                                took.push(end - at);
                                next = at + (25.0 * per_us) as u64;
                            }
                            took
                        })
                    })
                    .collect();
                ready.wait();
                let began = std::time::Instant::now();
                assert!(state.heap_buffers(&list).is_some());
                passes[mode].push(began.elapsed().as_secs_f64() * 1e3);
                over.store(true, Relaxed);
                all.into_iter().for_each(|t| single[mode].extend(t.join().unwrap()));
            });
            drop(recording);
            list.close();
            list.release();
        }
    }
    for (mode, (single, passes)) in single.iter_mut().zip(&mut passes).enumerate() {
        single.sort_unstable();
        passes.sort_by(f64::total_cmp);
        let ns = |ticks: f64| ticks / per_us * 1e3;
        let at = |part: f64| ns(single[((single.len() - 1) as f64 * part) as usize] as f64);
        let waited = single.iter().filter(|&&t| t as f64 > 5.0 * per_us).count();
        println!(
            "mode {mode}: {} views written beside {} passes: {:.0} ns on average, {:.0} in the middle, 99 % under {:.0}, 99.9 % under \
             {:.0}, the longest {:.0}; {:.2} % over 5 us; the pass {:.2} ms in the middle",
            single.len(),
            passes.len(),
            ns(single.iter().sum::<u64>() as f64 / single.len() as f64),
            at(0.5),
            at(0.99),
            at(0.999),
            at(1.0),
            100.0 * waited as f64 / single.len() as f64,
            passes[passes.len() / 2]
        );
    }
}

/// The parts of a pass that do not go by its slots, at the size of a frame
/// in town: 60,000 watched ranges and 6,000 copies.
/// `cargo test --release -p leonida-gpu --lib ahead_tests::bench -- --ignored --nocapture`
#[test]
#[ignore = "micro-bench; requires D3D12"]
fn bench() {
    use std::time::Instant;
    let mut picks = Picks::<crate::shadow::Shadow>::default();
    let host = crate::host::host().expect("a D3D12 host");
    let base = 0x7000_0000_0000u64;
    for i in 0..6000u64 {
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Bind, 256).unwrap();
        let shadow = Arc::new(crate::shadow::Shadow::for_bench(buffer, data, base + i * SIZE, SIZE));
        for k in 0..10 {
            let from = base + i * SIZE + k * 64;
            let slot = (i * 10 + k) as u32;
            picks.put(slot, Picked { copy: Some((shadow.clone(), from, from + 64)), watch: (from, from + 64), entry: Some(slot) });
        }
    }
    let mut watched = crate::viewahead::Watched::default();
    picks.by_watch.keys().for_each(|&watch| watched.insert(watch));
    let ms = |at: Instant| at.elapsed().as_secs_f64() * 1e3;
    for round in 0..4u64 {
        let changes: Vec<_> = (0..200).map(|i| (base + (i * 29 + round) * SIZE, base + (i * 29 + round + 1) * SIZE)).collect();
        let mut slots = Vec::new();
        let at = Instant::now();
        picks.name(&mut slots, Vec::new(), changes.clone());
        let name = ms(at);
        let mut indexed = Vec::new();
        let at = Instant::now();
        watched.meeting(&super::joined(changes), |watch| indexed.extend(picks.by_watch[&watch].iter()));
        let by_index = ms(at);
        assert_eq!(indexed.len(), slots.len());
        let few = [(base + round * SIZE, base + (round + 1) * SIZE)];
        let at = Instant::now();
        watched.meeting(&few, |watch| indexed.extend(picks.by_watch[&watch].iter()));
        let one = ms(at);
        let at = Instant::now();
        let spans = picks.published_spans_with(false);
        let published = ms(at);
        let list = host.new_list().unwrap();
        let at = Instant::now();
        for (shadow, from, to) in spans.iter() {
            shadow.refresh(&list, *from, to - from, super::Ask::sized(super::Who::HeapViews, to - from));
        }
        let asked = ms(at);
        let other = host.new_list().unwrap();
        let spans = picks.spans.values().map(|span| (&span.shadow, span.min_from, span.max_to));
        let at = Instant::now();
        let asks = crate::host::HeapAsks::of(spans, || false).unwrap();
        let made = ms(at);
        let at = Instant::now();
        other.take_heap_asks(asks, &Default::default());
        let taken = ms(at);
        println!(
            "finding {name:.3} ms ({} slots), by index {by_index:.3}, of one change {one:.3}; spans {published:.3}, asked one by one {asked:.3}; asks made ahead {made:.3}, taken {taken:.3}",
            slots.len()
        );
        assert_eq!(list.asked(), other.asked());
        for list in [list, other] {
            list.close();
            list.release();
        }
    }
}
