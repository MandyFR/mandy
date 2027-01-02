//! What a pipeline of ours wants set before a draw or dispatch.
//!
//! The finished programs name their inputs by registers; the root signature gives each a root parameter; the plan says for every
//! root parameter where its value comes from in the engine's terms: a **slot** is a root parameter of the title's root signature (a table,
//! the root constants or a root view), an **entry** the number of a 32-byte record in that table.
use std::hash::Hasher;

use super::desc::Stage;
use super::fast::Sum;

/// The registers t252 to t255 in space 1, in one descriptor table of four that every stage shares: the tables of view numbers, the byte
/// shifts of raw views, one unused and the strides. The four descriptors are written once, so the parameter is set once per root signature.
pub const SYSTEM_VIEWS: u32 = 4;

/// Where one word of a program's `b0, space0` comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// Word `dword` of the title's root constants (root parameter `slot`).
    Constant { slot: u8, dword: u32 },
    /// The word that names the table at the title's root parameter `slot`: its place in t252 in bytes, times eight. `packed`: the program
    /// takes a raw view's byte shift from bits 28 and 29 of the table's word (its binding data's flag bit 0) and not from t253; a program
    /// without the flag needs the word without them, so the two read copies of the table of their own when a view has a shift.
    Table { slot: u8, packed: bool },
    Zero,
    /// The quad mask of the draw as the program wants it.
    QuadMask,
    /// Two bits for each promoted raw view: its byte shift behind a multiple of 16, divided by four.
    RawShifts,
    /// The first group in x of the dispatch.
    FirstGroupX,
    Frames,
    /// How wide strands of hair are to be ([`super::hair::strands`]).
    Strands,
    /// Half of the address of the structure for rays at entry `entry` of the table at the title's root parameter `slot`, bits 32 and up
    /// where `high`. The programs tell by it which structure a hit is in; they read nothing there.
    Address { slot: u8, entry: u32, high: bool },
    /// A word none of the finished programs asked for when this was written (its number, for the log).
    Other(u32),
}

/// Where a stage's words are set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordsAt {
    /// Root constants of parameter `param`.
    Constants { param: u32 },
    /// A root constant view of parameter `param` (the pipelines whose constants do not fit the 64 words of a root signature): the
    /// recorder puts the words into upload memory.
    View { param: u32 },
}

/// `count` words of `b0, space0`; `from[i]` makes word `from[i].0` (words nobody makes are zero).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Words {
    pub at: WordsAt,
    pub count: u32,
    pub from: Vec<(u32, Source)>,
}

/// A root view of the title's own (root parameter `slot`), as a root descriptor of ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootView {
    pub slot: u8,
    pub param: u32,
}

/// The constant view at an entry of a table, as a root constant view, or (`bounded`) as a table of its own with that one view: a card reads past
/// the end of the former wherever it is told to, and gives nought past the end of the latter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableCbv {
    pub slot: u8,
    pub entry: u32,
    pub param: u32,
    pub bounded: bool,
}

/// The raw buffer at an entry of a table, as a root shader view: the address on 16 bytes, the rest as two bits of the word
/// [`Source::RawShifts`] at `2 * shift_index`. A view of more than `max_bytes` (0: any) must not be read past them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableRawSrv {
    pub shift_index: u8,
    pub slot: u8,
    pub entry: u32,
    pub max_bytes: u32,
    pub param: u32,
}

/// The structure for rays at an entry of a table, as a root shader view; and, for a program that looks up the triangles it hits, where in the
/// pool each instance's are, as a root unordered view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableStructure {
    pub slot: u8,
    pub entry: u32,
    pub param: u32,
    pub places: Option<u32>,
}

/// The view at an entry of a table, as a descriptor of a root descriptor table. `shape` as the binding data has it (low six bits: 10 a
/// typed buffer, 11 a raw one, else a texture: 1 of one dimension, 2 of two, 4 of three, 5 a cube, 7 an array of two; the finished
/// programs have no structured views); for a raw one `shift_index` as in [`TableRawSrv`], else 0xff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableView {
    pub shift_index: u8,
    pub slot: u8,
    pub entry: u32,
    pub shape: u8,
}

/// `count` descriptors in one run of the view heap from parameter `param`; `views` are the ones a program reads, by their place in the run
/// (a place nobody names wants a null view). `is_half[i]` is whether `views[i]` is in the stage's [`StagePlan::halves`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub param: u32,
    pub count: u32,
    pub views: Vec<(u32, TableView)>,
    pub is_half: Vec<bool>,
}

/// `count` samplers from entry `first` of a table, in one run of the sampler heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Samplers {
    pub slot: u8,
    pub first: u32,
    pub count: u32,
    pub param: u32,
}

/// One program's part of the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagePlan {
    pub stage: Stage,
    pub words: Option<Words>,
    pub root_srvs: Vec<RootView>,
    pub root_uavs: Vec<RootView>,
    pub root_cbvs: Vec<RootView>,
    pub cbvs: Vec<TableCbv>,
    pub raw_srvs: Vec<TableRawSrv>,
    pub structures: Vec<TableStructure>,
    /// The pool of the structures' triangles, when one of them wants places in it.
    pub pool: Option<u32>,
    /// Single views (a run of one) and the bundle.
    pub srvs: Vec<Run>,
    pub uavs: Vec<Run>,
    pub samplers: Vec<Samplers>,
    /// Entries (slot, entry) whose 16-bit float or signed buffer views are shown as the unsigned format of the same layout.
    pub halves: Vec<(u8, u32)>,
    /// For each slot in `halves`, its range `(slot, first, end)` there.
    pub half_ranges: Vec<(u8, u32, u32)>,
    /// All of this but for `structures`, `pool`, `root_cbvs` and `halves` as the recorder goes through it for a draw ([`Self::arrange`]).
    pub asks: Asks,
}

/// One thing a program wants, in eight bytes; what its numbers mean the stretch of [`Asks::all`] says in which it lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Ask {
    /// The entry of a table (of a run's head: how many descriptors it has; of a word: its dword, or whatever else it is made from).
    pub entry: u32,
    /// The root parameter (of a view in a run: its place there; of a word: its number).
    pub at: u16,
    /// The title's root parameter.
    pub slot: u8,
    pub how: u8,
}

impl Ask {
    /// In `how` of a view: the shift index of a raw one, below 16.
    pub const SHIFT: u8 = 0x1f;
    /// It is one of the stage's `halves`.
    pub const HALF: u8 = 0x20;
    /// In `how` of constants: [`TableCbv::bounded`].
    pub const BOUNDED: u8 = 1;
    /// In `how` of a word: what it is made from. (Those that are nought are not named.)
    pub const QUAD_MASK: u8 = 0;
    pub const RAW_SHIFTS: u8 = 1;
    pub const FRAMES: u8 = 2;
    pub const ADDRESS: u8 = 3;
    pub const ADDRESS_HIGH: u8 = 4;
    pub const OTHER: u8 = 5;
    pub const STRANDS: u8 = 6;

    /// Where the raw view's bits of [`Source::RawShifts`] are. `None`: it has none.
    #[inline]
    pub fn shift(self) -> Option<u32> {
        let index = u32::from(self.how & Self::SHIFT);
        (index < 16).then_some(2 * index)
    }
}

/// What a stage wants, in one piece of memory, in the order the recorder takes it: with a list for each kind, and one for the views of each run, a draw
/// waited for a dozen places of the heap to learn what a few numbers say. There are thousands of pipelines, and a plan is seldom in the processor's caches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asks {
    all: Box<[Ask]>,
    /// Where each stretch of it ends: raw buffers, constants, root shader views, root unordered views, runs of one view, samplers, longer runs (a head
    /// whose `how` says how many views follow it), words out of root constants, words that name tables (`how`: packed), other words.
    ends: [u16; 10],
    /// The parameter of the words, how many there are (0: none), and whether they go behind a view.
    pub words_at: u16,
    pub words: u8,
    pub behind_view: bool,
    /// It wants structures, their pool or constants of the title's own root views, which stand in the plan alone.
    pub more: bool,
    /// What each of the longer runs reads, in their order.
    pub reads: Box<[Reads]>,
}

/// What came of a run is known by this and by the tables it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reads {
    /// A number for all the run says: runs with the same one are the same. (By what they say, for a plan's address is another's when it is gone.) 0: what
    /// comes of it is not to be kept.
    pub sum: u64,
    /// The title's root parameters whose tables it reads, each once ([`Reads::NO_SLOT`]: no more).
    pub slots: [u8; 4],
}

impl Reads {
    pub const NO_SLOT: u8 = 0xff;

    /// `count`: how many descriptors the run has.
    pub(super) fn of(count: u32, views: &[Ask]) -> Reads {
        let not_kept = Reads { sum: 0, slots: [Reads::NO_SLOT; 4] };
        let (mut slots, mut n) = (not_kept.slots, 0);
        let mut sum = Sum::default();
        sum.write_u64(u64::from(count) | (views.len() as u64) << 32);
        for v in views {
            // (A view that is shown another way is made from what its record says at that moment.)
            if v.how & Ask::HALF != 0 {
                return not_kept;
            }
            if !slots[..n].contains(&v.slot) {
                let Some(to) = slots.get_mut(n) else { return not_kept };
                (*to, n) = (v.slot, n + 1);
            }
            sum.write_u64(u64::from(v.entry) | u64::from(v.at) << 32 | u64::from(v.slot) << 48 | u64::from(v.how) << 56);
        }
        Reads { sum: sum.finish().max(1), slots }
    }
}

/// A stretch of [`Asks::all`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Raw,
    Constants,
    Shader,
    Unordered,
    Single,
    Samplers,
    Runs,
    FromConstants,
    Tables,
    Words,
}

impl Asks {
    #[inline]
    pub fn of(&self, part: Part) -> &[Ask] {
        let n = part as usize;
        let from = if n == 0 { 0 } else { self.ends[n - 1] };
        self.all.get(usize::from(from)..usize::from(self.ends[n])).unwrap_or(&[])
    }

    fn new(s: &StagePlan) -> Asks {
        let small = |param: u32| u16::try_from(param).expect("a root signature has 64 words");
        let ask = |entry, at, slot, how| Ask { entry, at: small(at), slot, how };
        let view = |v: &TableView, at, half| ask(v.entry, at, v.slot, v.shift_index.min(Ask::SHIFT) | if half { Ask::HALF } else { 0 });
        let mut parts: [Vec<Ask>; 10] = Default::default();
        let mut put = |part: Part, w: Ask| parts[part as usize].push(w);
        s.raw_srvs.iter().for_each(|v| put(Part::Raw, ask(v.entry, v.param, v.slot, v.shift_index)));
        s.cbvs.iter().for_each(|v| put(Part::Constants, ask(v.entry, v.param, v.slot, u8::from(v.bounded))));
        s.root_srvs.iter().for_each(|v| put(Part::Shader, ask(0, v.param, v.slot, 0)));
        s.root_uavs.iter().for_each(|v| put(Part::Unordered, ask(0, v.param, v.slot, 0)));
        for run in s.srvs.iter().chain(&s.uavs) {
            if let (1, [(0, v)], [false]) = (run.count, &run.views[..], &run.is_half[..]) {
                put(Part::Single, view(v, run.param, false));
                continue;
            }
            put(Part::Runs, ask(run.count, run.param, 0, u8::try_from(run.views.len()).expect("fewer registers than that")));
            run.views.iter().zip(&run.is_half).for_each(|((place, v), &half)| put(Part::Runs, view(v, *place, half)));
        }
        s.samplers.iter().for_each(|v| put(Part::Samplers, ask(v.first, v.param, v.slot, 0)));
        for &(index, from) in s.words.iter().flat_map(|w| &w.from) {
            match from {
                Source::Constant { slot, dword } => put(Part::FromConstants, ask(dword, index, slot, 0)),
                Source::Table { slot, packed } => put(Part::Tables, ask(0, index, slot, packed.into())),
                Source::Zero | Source::FirstGroupX => {}
                Source::QuadMask => put(Part::Words, ask(0, index, 0, Ask::QUAD_MASK)),
                Source::RawShifts => put(Part::Words, ask(0, index, 0, Ask::RAW_SHIFTS)),
                Source::Frames => put(Part::Words, ask(0, index, 0, Ask::FRAMES)),
                Source::Strands => put(Part::Words, ask(0, index, 0, Ask::STRANDS)),
                Source::Address { slot, entry, high } => put(Part::Words, ask(entry, index, slot, if high { Ask::ADDRESS_HIGH } else { Ask::ADDRESS })),
                Source::Other(what) => put(Part::Words, ask(what, index, 0, Ask::OTHER)),
            }
        }
        let mut end = 0;
        let ends = parts.each_ref().map(|p| {
            end += p.len() as u16;
            end
        });
        let (words_at, words, behind_view) = match &s.words {
            None => (0, 0, false),
            Some(Words { at: WordsAt::Constants { param }, count, .. }) => (small(*param), (*count).min(64) as u8, false),
            Some(Words { at: WordsAt::View { param }, count, .. }) => (small(*param), (*count).min(64) as u8, true),
        };
        let more = !s.structures.is_empty() || s.pool.is_some() || !s.root_cbvs.is_empty();
        let mut reads = Vec::new();
        let mut runs = &parts[Part::Runs as usize][..];
        while let Some((run, rest)) = runs.split_first() {
            let (views, rest) = rest.split_at(run.how.into());
            reads.push(Reads::of(run.entry, views));
            runs = rest;
        }
        Asks { all: parts.concat().into(), ends, words_at, words, behind_view, more, reads: reads.into() }
    }
}

impl StagePlan {
    /// Puts [`Self::asks`] together, when all else is there.
    pub fn arrange(&mut self) {
        self.asks = Asks::new(self);
    }

    /// The entries of `halves` for the table at the title's `slot`.
    #[inline]
    pub fn halves_of(&self, slot: u8) -> &[(u8, u32)] {
        let (from, to) = range(&self.half_ranges, slot);
        &self.halves[from..to]
    }
}

/// The plan of a pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Entries (slot, entry) of tables whose word some stage takes as a place in the view heap and nothing else (`slot_views` of the
    /// binding data, all stages together, sorted, each once): the recorder gives these a descriptor and never the short form that names
    /// bytes of the constants' ring.
    pub slot_entries: Vec<(u8, u32)>,
    /// For each slot in `slot_entries`, its range `(slot, first, end)` there.
    pub slot_ranges: Vec<(u8, u32, u32)>,
    /// The parameter of the table of [`SYSTEM_VIEWS`], when a program reads one of them.
    pub system: Option<u32>,
    pub stages: Vec<StagePlan>,
    /// The words of the root signature all this takes (at most 64).
    pub dwords: u32,
    /// Its vertex program reads vertex buffers.
    pub inputs: bool,
}

impl Plan {
    /// The entries of `slot_entries` for the table at the title's `slot`.
    #[inline]
    pub fn entries_of(&self, slot: u8) -> &[(u8, u32)] {
        let (from, to) = range(&self.slot_ranges, slot);
        &self.slot_entries[from..to]
    }
}

/// For each slot of sorted `entries`, its range `(slot, first, end)`.
pub fn ranges(entries: &[(u8, u32)]) -> Vec<(u8, u32, u32)> {
    let mut out = Vec::new();
    let mut from = 0;
    while from < entries.len() {
        let slot = entries[from].0;
        let mut to = from + 1;
        while to < entries.len() && entries[to].0 == slot {
            to += 1;
        }
        out.push((slot, from as u32, to as u32));
        from = to;
    }
    out
}

/// The range of `slot` in sorted `ranges`, empty where it has none.
#[inline]
fn range(ranges: &[(u8, u32, u32)], slot: u8) -> (usize, usize) {
    match ranges.binary_search_by_key(&slot, |&(s, _, _)| s) {
        Ok(i) => {
            let (_, from, to) = ranges[i];
            (from as usize, to as usize)
        }
        Err(_) => (0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slots_entries_are_found_by_its_range() {
        let entries = [(1, 9), (2, 1), (2, 4)];
        let plan = Plan { slot_entries: entries.to_vec(), slot_ranges: ranges(&entries), system: None, stages: Vec::new(), dwords: 0, inputs: false };
        assert!(plan.entries_of(0).is_empty());
        assert_eq!(plan.entries_of(1), &[(1, 9)][..]);
        assert_eq!(plan.entries_of(2), &[(2, 1), (2, 4)][..]);
        assert!(plan.entries_of(3).is_empty());
    }
    /// The one piece of memory says what the lists say, each in its stretch.
    #[test]
    fn what_a_stage_asks_for_is_what_its_plan_says() {
        let view = |shift_index, slot, entry| TableView { shift_index, slot, entry, shape: 2 };
        let mut s = StagePlan {
            stage: Stage::Pixel,
            words: Some(Words {
                at: WordsAt::View { param: 9 },
                count: 12,
                from: vec![
                    (0, Source::Table { slot: 2, packed: true }),
                    (1, Source::Constant { slot: 1, dword: 300 }),
                    (2, Source::Zero),
                    (3, Source::Address { slot: 3, entry: 70_000, high: true }),
                    (4, Source::RawShifts),
                    (5, Source::Table { slot: 0, packed: false }),
                    (6, Source::Other(0x177)),
                    (7, Source::FirstGroupX),
                    (8, Source::Strands),
                ],
            }),
            root_srvs: vec![RootView { slot: 4, param: 5 }],
            root_uavs: vec![RootView { slot: 5, param: 6 }, RootView { slot: 6, param: 7 }],
            root_cbvs: vec![],
            cbvs: vec![TableCbv { slot: 2, entry: 1, param: 0, bounded: true }, TableCbv { slot: 2, entry: 2, param: 1, bounded: false }],
            raw_srvs: vec![TableRawSrv { shift_index: 3, slot: 2, entry: 9, max_bytes: 0, param: 2 }],
            structures: vec![],
            pool: None,
            srvs: vec![
                Run { param: 10, count: 1, views: vec![(0, view(15, 2, 3))], is_half: vec![false] },
                Run { param: 11, count: 5, views: vec![(0, view(0xff, 2, 4)), (4, view(0, 3, 5))], is_half: vec![false, true] },
            ],
            uavs: vec![Run { param: 12, count: 1, views: vec![(0, view(0xff, 2, 6))], is_half: vec![true] }],
            samplers: vec![Samplers { slot: 0xff, first: 7, count: 2, param: 13 }],
            halves: vec![],
            half_ranges: vec![],
            asks: Asks::default(),
        };
        s.arrange();
        let ask = |entry, at, slot, how| Ask { entry, at, slot, how };
        let of = |part| s.asks.of(part);
        assert_eq!(of(Part::Raw), [ask(9, 2, 2, 3)]);
        assert_eq!(of(Part::Constants), [ask(1, 0, 2, Ask::BOUNDED), ask(2, 1, 2, 0)]);
        assert_eq!((of(Part::Shader), of(Part::Unordered)), (&[ask(0, 5, 4, 0)][..], &[ask(0, 6, 5, 0), ask(0, 7, 6, 0)][..]));
        assert_eq!((of(Part::Single), of(Part::Single)[0].shift()), (&[ask(3, 10, 2, 15)][..], Some(30)));
        // A view that is shown another way is a run, even alone.
        let runs = [ask(5, 11, 0, 2), ask(4, 0, 2, Ask::SHIFT), ask(5, 4, 3, Ask::HALF), ask(1, 12, 0, 1), ask(6, 0, 2, Ask::SHIFT | Ask::HALF)];
        assert_eq!(of(Part::Runs), runs);
        assert_eq!([1, 2, 4].map(|i| runs[i].shift()), [None, Some(0), None]);
        assert_eq!(of(Part::Samplers), [ask(7, 13, 0xff, 0)]);
        assert_eq!((of(Part::FromConstants), of(Part::Tables)), (&[ask(300, 1, 1, 0)][..], &[ask(0, 0, 2, 1), ask(0, 5, 0, 0)][..]));
        assert_eq!(of(Part::Words), [ask(70_000, 3, 3, Ask::ADDRESS_HIGH), ask(0, 4, 0, Ask::RAW_SHIFTS), ask(0x177, 6, 0, Ask::OTHER), ask(0, 8, 0, Ask::STRANDS)]);
        assert_eq!((s.asks.words_at, s.asks.words, s.asks.behind_view, s.asks.more), (9, 12, true, false));
        s.pool = Some(3);
        s.words = None;
        s.arrange();
        assert_eq!((s.asks.words, s.asks.more, s.asks.of(Part::Tables).len(), s.asks.of(Part::Runs)), (0, true, 0, &runs[..]));
        assert!(Asks::default().of(Part::Raw).is_empty());
        // (Both have a view that is shown another way.)
        assert_eq!(s.asks.reads.iter().map(|r| r.sum).collect::<Vec<_>>(), [0, 0]);
    }

    /// Runs that say the same are the same whatever plan they are of, and whatever differs makes another.
    #[test]
    fn a_run_is_known_by_what_it_says() {
        let ask = |entry, at, slot, how| Ask { entry, at, slot, how };
        let views = [ask(4, 0, 2, Ask::SHIFT), ask(5, 1, 3, 0), ask(6, 2, 2, Ask::SHIFT)];
        let first = Reads::of(3, &views);
        assert_eq!((first.slots, first.sum != 0), ([2, 3, Reads::NO_SLOT, Reads::NO_SLOT], true));
        let mut others = vec![Reads::of(4, &views), Reads::of(3, &views[..2])];
        let changes: [fn(&mut Ask); 4] = [|v| v.entry += 1, |v| v.at += 4, |v| v.slot = 1, |v| v.how = 7];
        for change in changes {
            let mut views = views;
            change(&mut views[1]);
            others.push(Reads::of(3, &views));
        }
        assert!(others.iter().all(|o| o.sum != 0 && o.sum != first.sum), "{others:?} {first:?}");
        // One that is shown another way, and more tables than there are.
        assert_eq!(Reads::of(1, &[ask(4, 0, 2, Ask::HALF)]).sum, 0);
        let five: Vec<Ask> = (0..5).map(|n| ask(1, n, n as u8, 0)).collect();
        assert_eq!((Reads::of(5, &five).sum, Reads::of(4, &five[..4]).slots), (0, [0, 1, 2, 3]));
    }
}
