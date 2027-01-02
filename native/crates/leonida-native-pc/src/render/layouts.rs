//! The layouts of our textures in the list being recorded, and the barriers between its commands (`docs/PC_RENDER.md`, "Barriers").
//!
//! The rule that keeps lists independent of each other: every texture is at **home** when a list begins and when it ends. Home is good for reading
//! and copying, so only three things leave it: what shaders write, targets, and depth. It is `COMMON`, which is good for that on any queue. But
//! AMD's cards unpack the whole of a target or of depth on its way there. So with those, where nothing runs but on the graphics queue, targets
//! and depth rest in that queue's own `DIRECT_QUEUE_COMMON` ([`Tex::near`]), and are in `COMMON` only for work that says its own barriers
//! ([`Tracker::open`], [`lay_open`]). (origin: NOTICE.md)
//!
//! * What shaders write is what the engine says: its barriers, and its note of the first state it wants a texture in in a segment
//!   ([`Tracker::state`]). That is remembered over the ends of our lists ([`Tracker::enter`]).
//! * A target is one as long as it is bound ([`Tracker::bind`]): the next draw into something else, a dispatch or a copy takes it back to
//!   what the engine said of it. So the engine's own barriers for its targets are not needed, and neither is its book-keeping of them.
//!
//! What a barrier waits for is everything in front of it: the engine's own lists do that too where it counts (its caches are flushed whole),
//! and it is right for every case. It costs this card 1 us, and no less with fewer stages. What does count is that a texture's barrier says
//! exactly what is done in the layout it is written in ([`Layout::uses`]): "anything by anybody" on both sides took 2.6 us instead of a half
//! (measured in `barriers_cost.rs`), and there are some hundred in a frame.
use std::sync::Arc;

use windows::Win32::Graphics::Direct3D12::*;

use super::decode::Part;
use super::fast::Map;
use super::textures::{Tex, Twins};

/// A layout a texture of ours can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum Layout {
    /// Read by anybody, and copied from and into.
    Home,
    /// The same, for whoever takes a texture in `COMMON` and in no other layout ([`Tracker::open`]).
    Open,
    /// Shaders write it.
    Written,
    Target,
    Depth,
    /// Depth that is tested against and may be read by shaders at the same time.
    DepthRead,
}

impl Layout {
    /// `near`: [`Tex::near`].
    fn api(self, near: bool) -> D3D12_BARRIER_LAYOUT {
        match self {
            Layout::Home if near => D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON,
            Layout::Home | Layout::Open => D3D12_BARRIER_LAYOUT_COMMON,
            Layout::Written => D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
            Layout::Target => D3D12_BARRIER_LAYOUT_RENDER_TARGET,
            Layout::Depth => D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE,
            Layout::DepthRead => D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ,
        }
    }

    /// Who does something with a texture in this layout, and what.
    fn uses(self) -> (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS) {
        match self {
            Layout::Home | Layout::Open => (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON),
            Layout::Written => (
                D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_ALL_SHADING.0 | D3D12_BARRIER_SYNC_CLEAR_UNORDERED_ACCESS_VIEW.0),
                D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
            ),
            Layout::Target => (D3D12_BARRIER_SYNC_RENDER_TARGET, D3D12_BARRIER_ACCESS_RENDER_TARGET),
            Layout::Depth => (D3D12_BARRIER_SYNC_DEPTH_STENCIL, D3D12_BARRIER_ACCESS_DEPTH_STENCIL_WRITE),
            Layout::DepthRead => (
                D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_DEPTH_STENCIL.0 | D3D12_BARRIER_SYNC_ALL_SHADING.0),
                D3D12_BARRIER_ACCESS(D3D12_BARRIER_ACCESS_DEPTH_STENCIL_READ.0 | D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0),
            ),
        }
    }
}

/// A part of a texture: levels, slices and planes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    pub(crate) mips: [u32; 2],
    pub(crate) slices: [u32; 2],
    pub(crate) planes: [u32; 2],
}

/// `[mips, slices, planes]` of a texture.
fn shape(tex: &Tex) -> [u32; 3] {
    [tex.title.mips.max(1), tex.title.slices(), tex.planes.max(1)]
}

impl Range {
    pub(crate) fn whole(tex: &Tex) -> Range {
        let [m, s, p] = shape(tex);
        Range { mips: [0, m], slices: [0, s], planes: [0, p] }
    }

    /// The engine's short form of a part (`+0x4dbe170`): first level, plane and slice; their numbers; the texture's levels, or everything.
    pub(crate) fn of_engine(words: [u16; 3], tex: &Tex) -> Range {
        if words[2] >= 0xf000 {
            return Range::whole(tex);
        }
        let [first, count, _] = words.map(u32::from);
        Range { mips: [first & 0xf, count & 0xf], slices: [first >> 5, count >> 5], planes: [first >> 4 & 1, 1 + (count >> 4 & 1)] }.within(tex)
    }

    /// A barrier's `D3D12_BARRIER_SUBRESOURCE_RANGE`.
    pub(crate) fn of_barrier(sub: [u32; 6], tex: &Tex) -> Range {
        let [mips, slices, _] = shape(tex);
        if sub[1] != 0 {
            return Range { mips: [sub[0], sub[1]], slices: [sub[2], sub[3]], planes: [sub[4], sub[5]] }.within(tex);
        }
        if sub[0] == u32::MAX {
            return Range::whole(tex);
        }
        Range::one(sub[0], mips, slices).within(tex)
    }

    /// The subresource of number `n`.
    pub(crate) fn one(n: u32, mips: u32, slices: u32) -> Range {
        Range { mips: [n % mips, 1], slices: [n / mips % slices, 1], planes: [n / (mips * slices), 1] }
    }

    /// What a target view names, of plane `plane`.
    pub(crate) fn of_part(part: &Part, plane: u32) -> Range {
        Range { mips: [part.first_mip, part.mips], slices: [part.first_slice, part.slices], planes: [plane, 1] }
    }

    fn within(self, tex: &Tex) -> Range {
        let cut = |[first, count]: [u32; 2], of: u32| {
            let first = first.min(of);
            [first, count.min(of - first)]
        };
        let [m, s, p] = shape(tex);
        Range { mips: cut(self.mips, m), slices: cut(self.slices, s), planes: cut(self.planes, p) }
    }

    /// The numbers of its subresources in a texture of `mips` levels and `slices` slices.
    fn each(self, mips: u32, slices: u32) -> impl Iterator<Item = usize> {
        let run = |[first, count]: [u32; 2]| first..first + count;
        run(self.planes).flat_map(move |p| run(self.slices).flat_map(move |s| run(self.mips).map(move |m| (m + mips * (s + slices * p)) as usize)))
    }

    fn api(self) -> D3D12_BARRIER_SUBRESOURCE_RANGE {
        D3D12_BARRIER_SUBRESOURCE_RANGE {
            IndexOrFirstMipLevel: self.mips[0],
            NumMipLevels: self.mips[1],
            FirstArraySlice: self.slices[0],
            NumArraySlices: self.slices[1],
            FirstPlane: self.planes[0],
            NumPlanes: self.planes[1],
        }
    }
}

/// The layout of each subresource of a texture. The few most have stay in here: every list begins them anew, and the heap is everybody's.
#[derive(Clone, Debug)]
enum Each {
    Few([Layout; Each::FEW], u8),
    Many(Box<[Layout]>),
}

impl Each {
    /// (Twelve levels, or both planes of six.)
    const FEW: usize = 12;

    fn home(n: usize) -> Each {
        if n <= Each::FEW { Each::Few([Layout::Home; Each::FEW], n as u8) } else { Each::Many(vec![Layout::Home; n].into()) }
    }
}

impl std::ops::Deref for Each {
    type Target = [Layout];
    fn deref(&self) -> &[Layout] {
        match self {
            Each::Few(all, n) => &all[..usize::from(*n)],
            Each::Many(all) => all,
        }
    }
}

impl std::ops::DerefMut for Each {
    fn deref_mut(&mut self) -> &mut [Layout] {
        match self {
            Each::Few(all, n) => &mut all[..usize::from(*n)],
            Each::Many(all) => all,
        }
    }
}

struct State {
    tex: Arc<Tex>,
    /// Of each subresource: the layout it has, and the one the engine said.
    now: Each,
    want: Each,
    /// The list being recorded may write it.
    wrote: bool,
    /// Nothing was done with it but [`Tracker::open`]: it did not leave home.
    only_open: bool,
    /// What shaders write in its place, from the first time they do in this segment: the same until its end.
    twins: Option<Arc<Twins>>,
}

/// A bound target: the texture, its part and the layout it must have.
#[derive(Clone)]
pub(crate) struct Bound {
    pub(crate) tex: Arc<Tex>,
    pub(crate) range: Range,
    pub(crate) layout: Layout,
}

impl Bound {
    /// For people.
    pub(crate) fn says(&self) -> String {
        format!("tex{}:{:?}", self.tex.id, self.layout)
    }
}

/// One texture barrier to come. Of a depth texture whose twins shaders write ([`Twins`]), [`Layout::Written`] is the twins': the texture
/// itself is at home meanwhile, and the texels go to the other side when that one is next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Change {
    resource: usize,
    /// [`Tex::near`]. (Its twins are not.)
    near: bool,
    /// What shaders write in place of each of its planes (0: the texture has none such).
    twins: [usize; 2],
    /// The levels and slices there are.
    of: [u32; 2],
    from: Layout,
    to: Layout,
    /// `None`: all of it.
    range: Option<Range>,
    /// Of these planes the texels stay behind: what writes the twins next writes all of them, whatever was there ([`Tracker::writes_all`]).
    anew: [bool; 2],
}

/// `LEONIDA_NATIVE_RENDER_HAND_ALL=1`: every copy is made that the title's barriers alone would ask for.
pub(crate) fn hands_all() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_RENDER_HAND_ALL").is_ok_and(|v| v.trim() == "1"))
}

/// A program of the title's that writes every texel of a depth texture, as its code says.
pub(crate) struct Whole {
    /// The entries of its table 1 that show one.
    pub(crate) entries: &'static [u32],
    /// How many texels each way a group writes.
    pub(crate) texels: u32,
    /// The entry of table 1 whose first two words say how large the picture is, where it leaves out what lies outside of that.
    pub(crate) within: Option<u32>,
}

/// Those there are. The masks of materials (f0c91b4d) write depth and stencil of each pixel of their groups, whichever way they go. What makes the depth as
/// large as the screen (53bf43a0) writes the depth of those inside the size it is told. (One that sorts water, bad01f53, writes some pixels alone.)
pub(crate) fn whole(program: u64) -> Option<Whole> {
    match program {
        0xf0c9_1b4d_2578_f5bf => Some(Whole { entries: &[2, 6], texels: 8, within: None }),
        0x53bf_43a0_abcc_da0e => Some(Whole { entries: &[1], texels: 8, within: Some(2) }),
        _ => None,
    }
}

/// The texture barriers to come. Those of one batch go into one call, in no order; what changes a part a second time waits for the next.
#[derive(Default)]
struct Pending {
    changes: Vec<Change>,
    /// Where the last batch begins, and those before it.
    batch: usize,
    before: Vec<usize>,
}

/// Changes in this group affect disjoint subresources. Only older pending changes can overlap.
struct Disjoint<'a> {
    pending: &'a mut Pending,
    earlier: usize,
}

impl Pending {
    fn disjoint(&mut self) -> Disjoint<'_> {
        Disjoint { earlier: self.changes.len(), pending: self }
    }
}

impl Disjoint<'_> {
    /// `true`: two changes of a part took each other back, but what was written between must still be seen.
    fn push(&mut self, c: Change) -> bool {
        let p = &mut *self.pending;
        if p.batch < self.earlier
            && let Some(i) = p.changes[p.batch..self.earlier].iter().position(|o| o.resource == c.resource && o.meets(&c))
        {
            let i = p.batch + i;
            if p.changes[i].range == c.range {
                debug_assert_eq!(p.changes[i].to, c.from);
                p.changes[i].to = c.to;
                if p.changes[i].from == c.to {
                    p.changes.swap_remove(i);
                    // The last entry can move into the prefix. Keep searching it if it was older.
                    self.earlier = self.earlier.min(p.changes.len());
                    return true;
                }
                return false;
            }
            p.before.push(p.batch);
            p.batch = p.changes.len();
            self.earlier = p.batch;
        }
        p.changes.push(c);
        false
    }
}

/// Puts what takes a texture of `mips` levels and `slices` slices from one set of layouts to another into as few parts as neighbours allow. `steps`: of
/// each subresource, from what to what; each that changes is in one of the parts, no other is in any.
fn parts([mips, slices]: [u32; 2], steps: &[(Layout, Layout)], mut put: impl FnMut(Layout, Layout, Option<Range>)) {
    let Some(&first) = steps.first() else { return };
    if steps.iter().all(|step| *step == first) {
        if first.0 != first.1 {
            put(first.0, first.1, None);
        }
        return;
    }
    // (Levels beside each other, and slices beside each other whose levels do the same; never over a hole or another plane.)
    for (plane, steps) in steps.chunks_exact((mips * slices) as usize).enumerate() {
        let row = |s: u32| &steps[(s * mips) as usize..((s + 1) * mips) as usize];
        let mut s = 0;
        while s < slices {
            let end = (s + 1..slices).find(|&end| row(end) != row(s)).unwrap_or(slices);
            let mut m = 0;
            while m < mips {
                let (start, step) = (m, row(s)[m as usize]);
                m = (m + 1..mips).find(|&m| row(s)[m as usize] != step).unwrap_or(mips);
                if step.0 != step.1 {
                    put(step.0, step.1, Some(Range { mips: [start, m - start], slices: [s, end - s], planes: [plane as u32, 1] }));
                }
            }
            s = end;
        }
    }
}

/// `LEONIDA_NATIVE_BARRIERS_SETTLE=0`: what changes a texture several times before a command is given to the card step by step ([`Tracker::settle`]).
fn settles() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_BARRIERS_SETTLE"))
}

/// One texture barrier.
fn barrier(resource: usize, near: bool, from: Layout, to: Layout, range: Option<Range>) -> D3D12_TEXTURE_BARRIER {
    let ((before, wrote), (after, does)) = (from.uses(), to.uses());
    D3D12_TEXTURE_BARRIER {
        SyncBefore: before,
        SyncAfter: after,
        AccessBefore: wrote,
        AccessAfter: does,
        LayoutBefore: from.api(near),
        LayoutAfter: to.api(near),
        // SAFETY: the texture's own pointer, which its state keeps alive; it is only lent (nothing counts it).
        pResource: unsafe { std::mem::transmute::<usize, std::mem::ManuallyDrop<Option<ID3D12Resource>>>(resource) },
        Subresources: range.map_or(D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() }, Range::api),
        Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
    }
}

/// One call's barriers: everything written so far is seen (`memory`), and these layouts change.
fn put(list: &ID3D12GraphicsCommandList7, memory: bool, textures: &[D3D12_TEXTURE_BARRIER]) -> bool {
    if !memory && textures.is_empty() {
        return false;
    }
    let all = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_ALL,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
    };
    let group = |kind, n, anonymous| D3D12_BARRIER_GROUP { Type: kind, NumBarriers: n, Anonymous: anonymous };
    let global = group(D3D12_BARRIER_TYPE_GLOBAL, 1, D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &all });
    let texture = group(D3D12_BARRIER_TYPE_TEXTURE, textures.len() as u32, D3D12_BARRIER_GROUP_0 { pTextureBarriers: textures.as_ptr() });
    let groups = [global, texture];
    // SAFETY: the arrays live for the call, the textures in the tracker's states.
    unsafe {
        match (memory, !textures.is_empty()) {
            (true, true) => list.Barrier(&groups),
            (true, false) => list.Barrier(&groups[..1]),
            (false, true) => list.Barrier(&groups[1..]),
            (false, false) => unreachable!(),
        }
    }
    true
}

/// For a list that has no [`Tracker`]: `tex`, which is at home, goes to `COMMON` for work that takes it in no other layout, or (`open`: `false`) home
/// again. Nothing is recorded where that is its home.
pub(crate) fn lay_open(list: &ID3D12GraphicsCommandList7, tex: &Tex, open: bool) {
    lay_open_part(list, tex, None, open);
}

/// As [`lay_open`], of the one part that is at home (none: of all).
pub(crate) fn lay_open_part(list: &ID3D12GraphicsCommandList7, tex: &Tex, part: Option<Range>, open: bool) {
    if !tex.near {
        return;
    }
    let (from, to) = if open { (Layout::Home, Layout::Open) } else { (Layout::Open, Layout::Home) };
    put(list, false, &[barrier(windows::core::Interface::as_raw(&tex.resource) as usize, true, from, to, part)]);
}

/// Copies the parts of a texture whose twins take over, or give back.
fn hand_over(list: &ID3D12GraphicsCommandList7, c: &Change) {
    let [mips, slices] = c.of;
    for i in c.parts().each(mips, slices) {
        let (plane, of_plane) = (i as u32 / (mips * slices), i as u32 % (mips * slices));
        if c.is_anew(plane) {
            continue;
        }
        let place = |resource: usize, part: u32| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as in [`barrier`].
            pResource: unsafe { std::mem::transmute::<usize, std::mem::ManuallyDrop<Option<ID3D12Resource>>>(resource) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: part },
        };
        // (A twin has the one plane it stands for.)
        let (own, twin) = (place(c.resource, i as u32), place(c.twins[plane as usize], of_plane));
        let (to, from) = if c.to == Layout::Written { (twin, own) } else { (own, twin) };
        // SAFETY: a plane and a texture of the same shape and family, both at home.
        unsafe { list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
    }
}

impl Change {
    /// The texture's own barrier for its part.
    fn barrier(&self, from: Layout, to: Layout) -> D3D12_TEXTURE_BARRIER {
        barrier(self.resource, self.near, from, to, self.range)
    }

    /// It hands the texels to the twins or back.
    fn hands_over(&self) -> bool {
        self.twins[0] != 0 && (self.from == Layout::Written) != (self.to == Layout::Written)
    }

    /// Of this plane nothing is copied.
    fn is_anew(&self, plane: u32) -> bool {
        self.to == Layout::Written && self.anew[plane as usize]
    }

    /// It copies something.
    fn copies(&self) -> bool {
        let [first, count] = self.parts().planes;
        self.hands_over() && !(first..first + count).all(|plane| self.is_anew(plane))
    }

    /// The part it is of, of a texture with twins.
    fn parts(&self) -> Range {
        let planes = 1 + u32::from(self.twins[1] != 0);
        self.range.unwrap_or(Range { mips: [0, self.of[0]], slices: [0, self.of[1]], planes: [0, planes] })
    }

    /// The barriers of the twins for its part.
    fn of_twins(&self, from: Layout, to: Layout) -> impl Iterator<Item = D3D12_TEXTURE_BARRIER> {
        let (twins, of, parts) = (self.twins, self.range, self.parts());
        (parts.planes[0]..parts.planes[0] + parts.planes[1])
            .map(move |plane| barrier(twins[plane as usize], false, from, to, of.map(|r| Range { planes: [0, 1], ..r })))
    }

    /// Whether the two have a subresource in common (of the same texture).
    fn meets(&self, other: &Change) -> bool {
        let (Some(a), Some(b)) = (self.range, other.range) else { return true };
        let runs = [(a.mips, b.mips), (a.slices, b.slices), (a.planes, b.planes)];
        runs.iter().all(|(x, y)| x[0] < y[0] + y[1] && y[0] < x[0] + x[1])
    }
}

/// Since the start (one recorder's).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Counts {
    pub(crate) emitted: u64,
    pub(crate) textures: u64,
    pub(crate) entered: u64,
    /// Parts of depth textures copied to what shaders write, or back.
    pub(crate) handed: u64,
}

/// See the module. One for each context.
#[derive(Default)]
pub(crate) struct Tracker {
    states: Map<u32, State>,
    bound: Vec<Bound>,
    /// The bound targets are in their layouts.
    settled: bool,
    pending: Pending,
    /// What was written before must be seen by what comes.
    memory: bool,
    /// Only we asked for that ([`Self::memory_for_us`]), and whether such a wait went into the list ([`Self::was_alone`]).
    ours: bool,
    alone: bool,
    /// Scratch lists of barriers, kept between emits.
    before: Vec<D3D12_TEXTURE_BARRIER>,
    after: Vec<D3D12_TEXTURE_BARRIER>,
    /// The same for [`Self::settle`].
    several: Vec<usize>,
    steps: Vec<(Layout, Layout)>,
    pub(crate) counts: Counts,
}

impl Tracker {
    /// Changes the layout of a part: one barrier where all of it was in one layout, else one for each subresource.
    /// A single turn visits each subresource at most once.
    /// Read the engine requests separately from the current layouts being changed.
    fn turn(pending: &mut Disjoint<'_>, memory: &mut bool, state: &mut State, range: Range, to: impl Fn(&[Layout], usize) -> Layout) {
        let [mips, slices, _] = shape(&state.tex);
        let resource = windows::core::Interface::as_raw(&state.tex.resource) as usize;
        let twins = state.twins.as_ref().map_or([0; 2], |t| t.of.each_ref().map(|t| t.as_ref().map_or(0, |t| windows::core::Interface::as_raw(t) as usize)));
        let (of, near) = ([mips, slices], state.tex.near);
        let mut each = range.each(mips, slices);
        let Some(first) = each.next() else { return };
        let writes = range.each(mips, slices).any(|i| !matches!(to(&state.want, i), Layout::Home | Layout::Open));
        state.wrote |= writes;
        if writes && state.tex.title.volume() {
            state.tex.again.opens();
        }
        let (from, target) = (state.now[first], to(&state.want, first));
        let alike = each.all(|i| state.now[i] == from && to(&state.want, i) == target);
        if alike {
            if from != target {
                let whole = range == Range::whole(&state.tex);
                *memory |= pending.push(Change { resource, near, twins, of, from, to: target, range: (!whole).then_some(range), anew: [false; 2] });
                range.each(mips, slices).for_each(|i| state.now[i] = target);
            }
            return;
        }
        for i in range.each(mips, slices) {
            let (from, to) = (state.now[i], to(&state.want, i));
            if from != to {
                *memory |= pending.push(Change { resource, near, twins, of, from, to, range: Some(Range::one(i as u32, mips, slices)), anew: [false; 2] });
                state.now[i] = to;
            }
        }
    }

    fn entry(&mut self, tex: &Arc<Tex>) -> &mut State {
        self.states.entry(tex.id).and_modify(|s| s.only_open = false).or_insert_with(|| {
            tex.touch();
            let n = shape(tex).iter().product::<u32>() as usize;
            State { tex: tex.clone(), now: Each::home(n), want: Each::home(n), wrote: false, only_open: false, twins: None }
        })
    }

    /// The engine says how a part of a texture is used from here on: shaders write it, or not. `now`: the change is due (a list of ours is
    /// being recorded, and it is no target the part becomes, which binding it sees to).
    pub(crate) fn state(&mut self, tex: &Arc<Tex>, range: Range, written: bool, now: bool) {
        // (Of a depth texture shaders write its twins, which whoever asks has seen to: [`super::textures::Textures::to_be_written`]. Without, it stays as it is.)
        let twins = if written && tex.twinned { self.states.get(&tex.id).and_then(|s| s.twins.clone()).or_else(|| tex.twins()) } else { None };
        let to = if written && tex.written() && (!tex.twinned || twins.is_some()) { Layout::Written } else { Layout::Home };
        if to == Layout::Home && self.states.get(&tex.id).is_none_or(|s| s.only_open) {
            return;
        }
        let [mips, slices, _] = shape(tex);
        let state = self.entry(tex);
        if twins.is_some() {
            state.twins = twins;
        }
        range.each(mips, slices).for_each(|i| state.want[i] = to);
        if now {
            Self::turn(&mut self.pending.disjoint(), &mut self.memory, self.states.get_mut(&tex.id).expect("just there"), range, |_, _| to);
        }
        if self.bound.iter().any(|b| b.tex.id == tex.id) {
            self.settled = false;
        }
    }

    /// The dispatch that comes next, in front of whose barriers this is said, writes every texel of these planes of a texture with twins: what was there is
    /// not brought to them first.
    pub(crate) fn writes_all(&mut self, tex: &Tex, planes: [bool; 2]) {
        if shape(tex)[..2] != [1, 1] {
            return;
        }
        let resource = windows::core::Interface::as_raw(&tex.resource) as usize;
        let changes = &mut self.pending.changes;
        // (Two of one part: it went to and fro since the last command. Then it is as the title says.)
        let plain = |(n, c): (usize, &Change)| c.to == Layout::Written && c.hands_over() && !changes[..n].iter().any(|o| o.resource == resource && o.meets(c));
        if changes.iter().enumerate().filter(|(_, c)| c.resource == resource).all(plain) {
            changes.iter_mut().filter(|c| c.resource == resource).for_each(|c| c.anew = planes);
        }
    }

    /// What was written before is seen by what comes.
    pub(crate) fn memory(&mut self) {
        self.memory = true;
        self.ours = false;
    }

    /// The same for work of our own. Where the engine asks as well, before or behind this, it is one wait and the engine's.
    pub(crate) fn memory_for_us(&mut self) {
        self.ours |= !self.memory;
        self.memory = true;
    }

    /// Whether a wait went into the list that only we had asked for. It is said once.
    pub(crate) fn was_alone(&mut self) -> bool {
        std::mem::take(&mut self.alone)
    }

    /// The next draw's targets. (Told again for every draw: nothing to do as long as they are the same and nothing moved them.)
    pub(crate) fn bind(&mut self, targets: &[Bound]) {
        let same = self.bound.len() == targets.len()
            && self.bound.iter().zip(targets).all(|(a, b)| a.tex.id == b.tex.id && a.range == b.range && a.layout == b.layout);
        if same && self.settled {
            return;
        }
        if !same {
            // What is no target any more goes back; what stays one keeps its layout.
            let before = std::mem::take(&mut self.bound);
            for b in before.iter().filter(|b| !targets.iter().any(|t| t.tex.id == b.tex.id && t.range == b.range)) {
                self.back(b);
            }
            self.bound = targets.to_vec();
        }
        for b in targets {
            self.entry(&b.tex);
            let state = self.states.get_mut(&b.tex.id).expect("just there");
            Self::turn(&mut self.pending.disjoint(), &mut self.memory, state, b.range, |_, _| b.layout);
        }
        self.settled = true;
    }

    /// Nothing is drawn into for now: targets go back to what the engine said of them.
    #[cfg(test)]
    pub(crate) fn unbind(&mut self) {
        for b in std::mem::take(&mut self.bound) {
            self.back(&b);
        }
        self.settled = false;
    }

    fn back(&mut self, b: &Bound) {
        if let Some(state) = self.states.get_mut(&b.tex.id) {
            Self::turn(&mut self.pending.disjoint(), &mut self.memory, state, b.range, |want, i| want[i]);
        }
    }

    /// A command of ours (a copy) takes the part at home; [`Self::after_visit`] says that it is over.
    pub(crate) fn visit(&mut self, tex: &Arc<Tex>, range: Range) {
        tex.touch();
        tex.again.opens();
        if let Some(state) = self.states.get_mut(&tex.id) {
            Self::turn(&mut self.pending.disjoint(), &mut self.memory, state, range, |_, _| Layout::Home);
        }
    }

    /// Work that says itself what it does with a texture finds all of it in `COMMON`; [`Self::after_visit`] says that it is over.
    pub(crate) fn open(&mut self, tex: &Arc<Tex>) {
        let whole = Range::whole(tex);
        if !tex.near {
            return self.visit(tex, whole);
        }
        tex.touch();
        tex.again.opens();
        let new = self.states.get(&tex.id).is_none_or(|s| s.only_open);
        self.entry(tex).only_open = new;
        let state = self.states.get_mut(&tex.id).expect("just there");
        Self::turn(&mut self.pending.disjoint(), &mut self.memory, state, whole, |_, _| Layout::Open);
    }

    /// `f` records work of our own into `list`, which says its own barriers for `textures`: they are laid open for it, and go back behind it.
    pub(crate) fn aside(&mut self, list: &ID3D12GraphicsCommandList7, textures: &[Arc<Tex>], f: impl FnOnce()) {
        textures.iter().for_each(|t| self.open(t));
        self.emit(list);
        f();
        textures.iter().for_each(|t| self.after_visit(t, Range::whole(t)));
        self.memory();
    }

    /// What was at home for a command goes back to what the engine said.
    pub(crate) fn after_visit(&mut self, tex: &Arc<Tex>, range: Range) {
        if let Some(state) = self.states.get_mut(&tex.id) {
            Self::turn(&mut self.pending.disjoint(), &mut self.memory, state, range, |want, i| want[i]);
        }
        if self.bound.iter().any(|b| b.tex.id == tex.id) {
            self.settled = false;
        }
    }

    /// The list being recorded copies something into the texture.
    pub(crate) fn wrote(&mut self, tex: &Arc<Tex>) {
        if tex.in_place.is_some() {
            self.entry(tex).wrote = true;
        }
    }

    /// The textures the list may have written so far (since this was last asked) that the title's processor reads in place ([`Tex::in_place`]).
    pub(crate) fn written(&mut self) -> Vec<Arc<Tex>> {
        let read = |s: &mut State| (std::mem::take(&mut s.wrote) && s.tex.in_place.is_some()).then(|| s.tex.clone());
        self.states.values_mut().filter_map(read).collect()
    }

    /// A list begins: what the engine said of textures in this segment holds for it too.
    pub(crate) fn enter(&mut self) {
        self.memory = true;
        self.ours = false;
        self.settled = false;
        debug_assert!(self.pending.changes.is_empty());
        // Each state owns a distinct live resource (Textures::make), visited once per list boundary.
        let mut pending = self.pending.disjoint();
        for state in self.states.values_mut() {
            if state.want.iter().any(|w| *w != Layout::Home) {
                self.counts.entered += 1;
                let whole = Range::whole(&state.tex);
                Self::turn(&mut pending, &mut self.memory, state, whole, |want, i| want[i]);
            }
        }
    }

    /// A list ends: everything goes home. Its [`Self::written`].
    pub(crate) fn leave(&mut self) -> Vec<Arc<Tex>> {
        let written = self.written();
        self.bound.clear();
        self.settled = false;
        self.memory = true;
        self.ours = false;
        let mut pending = self.pending.disjoint();
        for state in self.states.values_mut() {
            let whole = Range::whole(&state.tex);
            Self::turn(&mut pending, &mut self.memory, state, whole, |_, _| Layout::Home);
        }
        written
    }

    /// Nothing recorded in the list is worth running: it is as if it had not begun (nothing was sent, everything is at home).
    pub(crate) fn forget(&mut self) {
        self.pending.changes.clear();
        self.pending.before.clear();
        self.pending.batch = 0;
        self.memory = false;
    }

    /// The textures that left home in this segment.
    pub(crate) fn seen(&self) -> Vec<Arc<Tex>> {
        self.states.values().filter(|s| !s.only_open).map(|s| s.tex.clone()).collect()
    }

    /// A segment of the engine's ended (no list is open): it says anew what it wants of a texture from here on.
    pub(crate) fn segment(&mut self) {
        debug_assert!(self.states.values().all(|s| s.now.iter().all(|l| *l == Layout::Home)));
        self.states.clear();
    }

    /// Whether a texture is written by shaders as far as the engine said (for the log).
    #[cfg(test)]
    fn layout(&self, tex: &Tex, subresource: usize) -> Layout {
        self.states.get(&tex.id).map_or(Layout::Home, |s| s.now[subresource])
    }

    /// No command has seen a layout between two changes that wait. So of a texture that was changed several times only the way from the first to the
    /// last counts, in as few parts as there can be, and no part has to wait for another: one call does for all. Where a depth texture's twins take
    /// over or give back, texels are copied on the way, and everything stays as it was said.
    fn settle(&mut self) {
        let changes = &mut self.pending.changes;
        if changes.len() < 2 {
            // (One that went to and fro may have left the start of a further call behind it.)
            self.pending.before.clear();
            self.pending.batch = 0;
            return;
        }
        if changes.iter().any(Change::hands_over) {
            return;
        }
        // The textures with more than one change.
        let several = &mut self.several;
        several.clear();
        several.extend(changes.iter().map(|c| c.resource));
        several.sort_unstable();
        let mut before = 0;
        several.retain(|&r| std::mem::replace(&mut before, r) == r);
        several.dedup();
        for &resource in several.iter() {
            // (What has changed is alive, and has a state as long as it waits.)
            let Some(state) = self.states.values().find(|s| windows::core::Interface::as_raw(&s.tex.resource) as usize == resource) else { continue };
            let [mips, slices, _] = shape(&state.tex);
            self.steps.clear();
            self.steps.extend(state.now.iter().map(|&now| (now, now)));
            // Backwards from the layouts it is to have, to those it has on the card.
            let mut like = None;
            for c in changes.iter().rev().filter(|c| c.resource == resource) {
                like = Some(*c);
                let all = c.range.unwrap_or_else(|| Range::whole(&state.tex));
                all.each(mips, slices).for_each(|i| self.steps[i].0 = c.from);
            }
            let Some(like) = like else { continue };
            // As in [`Pending::push`]: what went to and fro has no barrier left, but what was written before must still be seen.
            self.memory |= changes.iter().filter(|c| c.resource == resource).any(|c| {
                let all = c.range.unwrap_or_else(|| Range::whole(&state.tex));
                all.each(mips, slices).any(|i| self.steps[i].0 == self.steps[i].1)
            });
            changes.retain(|c| c.resource != resource);
            parts([mips, slices], &self.steps, |from, to, range| changes.push(Change { from, to, range, ..like }));
        }
        // (Those with one change each never met anything.)
        self.pending.before.clear();
        self.pending.batch = 0;
    }

    /// Whether [`Self::emit`] would put anything into the list.
    pub(crate) fn waits(&self) -> bool {
        self.memory || !self.pending.changes.is_empty()
    }

    /// Whether what [`Self::emit`] puts into the list waits for everything before it, and not for the work on some textures alone.
    pub(crate) fn waits_for_all(&self) -> bool {
        self.memory
    }

    /// Puts the barriers that wait into the list.
    pub(crate) fn emit(&mut self, list: &ID3D12GraphicsCommandList7) {
        self.alone |= std::mem::take(&mut self.ours);
        if settles() {
            self.settle();
        }
        if self.pending.changes.is_empty() {
            if self.memory {
                self.counts.emitted += u64::from(put(list, true, &[]));
                self.memory = false;
                self.pending.before.clear();
                self.pending.batch = 0;
            }
            return;
        }
        let changes = std::mem::take(&mut self.pending.changes);
        let mut starts = std::mem::take(&mut self.pending.before);
        starts.push(self.pending.batch);
        let mut before = std::mem::take(&mut self.before);
        let mut after = std::mem::take(&mut self.after);
        for (n, &from) in starts.iter().enumerate() {
            let of = &changes[from..starts.get(n + 1).copied().unwrap_or(changes.len())];
            // What hands texels to twins or back has the copy between two barriers: both sides at home, then where they go.
            before.clear();
            after.clear();
            for c in of {
                if !c.hands_over() {
                    before.push(c.barrier(c.from, c.to));
                    continue;
                }
                match (c.from, c.to) {
                    (Layout::Written, to) => {
                        before.extend(c.of_twins(Layout::Written, Layout::Home));
                        if to != Layout::Home {
                            after.push(c.barrier(Layout::Home, to));
                        }
                    }
                    (from, _) => {
                        if from != Layout::Home {
                            before.push(c.barrier(from, Layout::Home));
                        }
                        after.extend(c.of_twins(Layout::Home, Layout::Written));
                    }
                }
            }
            let hands = of.iter().filter(|c| c.copies()).count() as u64;
            if hands == 0 {
                before.append(&mut after);
            }
            self.counts.emitted += u64::from(put(list, self.memory && n == 0 || hands != 0, &before));
            if hands != 0 {
                of.iter().filter(|c| c.copies()).for_each(|c| hand_over(list, c));
                self.counts.handed += hands;
                self.counts.emitted += u64::from(put(list, true, &after));
            }
        }
        self.before = before;
        self.after = after;
        self.counts.textures += changes.len() as u64;
        self.memory = false;
        self.pending.batch = 0;
    }
}

#[cfg(test)]
pub(in crate::render) mod tests {
    use super::*;
    use crate::render::queues::Queue;
    use crate::render::testgpu::Gpu;
    use crate::render::textures::{DEPTH, Shape, TARGET, Textures, UNORDERED};

    fn texture(textures: &Textures, mips: u32, slices: u32, format: u32, flags: u32) -> Arc<Tex> {
        Arc::new(textures.make(Shape { dimension: 3, width: 64, height: 64, depth: slices, mips, format, samples: 1, flags }, false).expect("a texture"))
    }

    #[test]
    fn few_layouts_are_kept_as_many_are() {
        for n in [1, 2, Each::FEW - 1, Each::FEW, Each::FEW + 1, 90] {
            let (mut each, mut plain) = (Each::home(n), vec![Layout::Home; n]);
            assert_eq!((matches!(each, Each::Few(..)), &each[..]), (n <= Each::FEW, &plain[..]));
            for (i, to) in [(0, Layout::Written), (n - 1, Layout::Target), (n / 2, Layout::Depth)] {
                (each[i], plain[i]) = (to, to);
            }
            assert_eq!((&each[..], &each.clone()[..], each.iter().count()), (&plain[..], &plain[..], n));
            assert_eq!(each.get(n), None, "there is none behind the last");
        }
    }

    #[test]
    fn the_engines_short_ranges_and_barriers_name_the_same_parts() {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).expect("textures");
        let t = texture(&textures, 5, 3, 28, TARGET);
        let r = |mips, slices, planes| Range { mips, slices, planes };
        assert_eq!(Range::of_engine([0xffff, 0xffff, 0xffff], &t), r([0, 5], [0, 3], [0, 1]));
        // Level 2 to 3 of slice 1.
        assert_eq!(Range::of_engine([2 | 1 << 5, 2 | 1 << 5, 0x5003], &t), r([2, 2], [1, 1], [0, 1]));
        assert_eq!(Range::of_barrier([2, 2, 1, 1, 0, 1], &t), r([2, 2], [1, 1], [0, 1]));
        assert_eq!(Range::of_barrier([u32::MAX, 0, 0, 0, 0, 0], &t), Range::whole(&t));
        assert_eq!(Range::of_barrier([7, 0, 0, 0, 0, 0], &t), r([2, 1], [1, 1], [0, 1]));
        // Past the end: what there is of it.
        assert_eq!(Range::of_barrier([4, 9, 2, 9, 0, 9], &t), r([4, 1], [2, 1], [0, 1]));
        assert_eq!(r([1, 2], [1, 2], [0, 1]).each(5, 3).collect::<Vec<_>>(), [6, 7, 11, 12]);
    }

    #[test]
    fn disjoint_changes_find_older_entries_after_cancellations() {
        let change = |resource| Change { resource, near: false, twins: [0; 2], of: [1, 1], from: Layout::Home, to: Layout::Target, range: None, anew: [false; 2] };
        let home = |resource| Change { from: Layout::Target, to: Layout::Home, ..change(resource) };
        let mut p = Pending::default();
        {
            let mut group = p.disjoint();
            for resource in 1..=3 {
                assert!(!group.push(change(resource)));
            }
            assert_eq!(group.earlier, 0);
        }
        {
            let mut next = p.disjoint();
            // The last entry moves into the first slot and can still cancel.
            assert!(next.push(home(1)));
            assert!(next.push(home(3)));
            assert!(next.push(home(2)));
        }
        assert!(p.changes.is_empty());
        for resource in 1..=3 {
            p.disjoint().push(change(resource));
        }
        let mut next = p.disjoint();
        assert!(!next.push(change(4)));
        // A newer entry moves into the prefix. Its last older neighbour still matters.
        assert!(next.push(home(1)));
        assert!(next.push(home(3)));
        assert_eq!(p.changes, [change(4), change(2)]);
        assert!(p.before.is_empty());
    }

    #[test]
    fn disjoint_mips_split_from_a_whole_texture_only_once() {
        let whole = Change { resource: 7, near: false, twins: [8, 0], of: [4, 1], from: Layout::Home, to: Layout::Written, range: None, anew: [false; 2] };
        let mip = |i| Change { range: Some(Range::one(i, 4, 1)), from: Layout::Written, to: Layout::Home, ..whole };
        let mut p = Pending::default();
        p.disjoint().push(whole);
        let mut group = p.disjoint();
        assert!(!group.push(mip(0)));
        assert!(!group.push(mip(2)));
        assert_eq!(p.before, [0]);
        assert_eq!(p.batch, 1);
        assert_eq!(p.changes, [whole, mip(0), mip(2)]);
        // A separate request can touch a mip from the previous group.
        assert!(!p.disjoint().push(Change { from: Layout::Home, to: Layout::Depth, ..mip(0) }));
        assert_eq!(p.changes, [whole, Change { to: Layout::Depth, ..mip(0) }, mip(2)]);
    }

    #[test]
    fn restoring_a_target_and_copy_keeps_each_requested_mip_across_lists() {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).expect("textures");
        let tex = texture(&textures, 3, 2, 28, TARGET | UNORDERED);
        let mut t = Tracker::default();
        let slice = Range { mips: [0, 3], slices: [1, 1], planes: [0, 1] };
        let middle = Range::one(4, 3, 2);
        let layouts = |t: &Tracker| [3, 4, 5].map(|i| t.layout(&tex, i));
        let requested = [Layout::Home, Layout::Written, Layout::Home];
        t.state(&tex, middle, true, false);
        t.enter();
        assert_eq!(layouts(&t), requested);
        t.bind(&[Bound { tex: tex.clone(), range: slice, layout: Layout::Target }]);
        assert_eq!(layouts(&t), [Layout::Target; 3]);
        t.unbind();
        assert_eq!(layouts(&t), requested);
        t.visit(&tex, middle);
        assert_eq!(layouts(&t), [Layout::Home; 3]);
        t.after_visit(&tex, middle);
        assert_eq!(layouts(&t), requested);
        t.leave();
        assert_eq!(layouts(&t), [Layout::Home; 3]);
        t.forget();
        t.enter();
        assert_eq!(layouts(&t), requested);
        assert_eq!(t.counts.entered, 2);
        assert_eq!(t.pending.changes.len(), 1);
        assert_eq!(t.pending.changes[0].range, Some(middle));
    }

    /// A list that writes down what it is told, and a card that follows the barriers in it: the debug layer is not everywhere.
    pub(in crate::render) struct Follower {
        pub(in crate::render) list: ID3D12GraphicsCommandList7,
        told: &'static std::sync::Mutex<Vec<String>>,
        /// The textures there are: name, address, levels and slices, and in which layout (the older kind's states behind [`OLDER`]) each part is.
        all: Vec<(&'static str, u64, [u32; 2], Vec<u64>)>,
        /// Every call of the newer kind: `memory`, and of each texture its name, its part and the words before and after (who/what/in which layout).
        pub(in crate::render) calls: Vec<String>,
        /// Barriers that name another layout than the one a part is in.
        pub(in crate::render) wrong: Vec<String>,
    }

    const OLDER: u64 = 1 << 32;

    impl Follower {
        pub(in crate::render) fn new() -> Follower {
            let (told, list) = crate::render::noted::tests::told(false, std::time::Duration::ZERO);
            Follower { list, told, all: Vec::new(), calls: Vec::new(), wrong: Vec::new() }
        }

        /// A texture as it is made; `near`: in the graphics queue's own layout.
        fn has(&mut self, name: &'static str, r: &ID3D12Resource, [mips, slices, planes]: [u32; 3], near: bool) {
            self.has_in(name, r, [mips, slices, planes], if near { D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON } else { D3D12_BARRIER_LAYOUT_COMMON });
        }

        fn has_in(&mut self, name: &'static str, r: &ID3D12Resource, [mips, slices, planes]: [u32; 3], made_in: D3D12_BARRIER_LAYOUT) {
            let first = made_in.0 as u64;
            self.all.push((name, windows::core::Interface::as_raw(r) as u64, [mips, slices], vec![first; (mips * slices * planes) as usize]));
        }

        fn has_tex(&mut self, name: &'static str, t: &Tex) {
            self.has(name, &t.resource, shape(t), t.near);
        }

        /// The texture made last on this thread, in the layout Direct3D was told, whatever it says of itself.
        pub(in crate::render) fn has_new(&mut self, name: &'static str, t: &Tex) {
            let made_in = crate::render::textures::tests::MADE_IN.with_borrow(|all| *all.last().expect("one was made"));
            self.has_in(name, &t.resource, shape(t), made_in);
        }

        /// One change of parts of a texture (none: of all) from one layout to another; its name.
        fn change(&mut self, at: u64, part: Option<Range>, from: u64, to: u64) -> &'static str {
            let (name, _, [mips, slices], parts) = self.all.iter_mut().find(|t| t.1 == at).expect("one of the test's");
            let which: Vec<usize> = part.map_or_else(|| (0..parts.len()).collect(), |r| r.each(*mips, *slices).collect());
            for i in which {
                if std::mem::replace(&mut parts[i], to) != from {
                    self.wrong.push(format!("{name} {i}: said to be in {from:x}, to go to {to:x}"));
                }
            }
            name
        }

        /// Follows what the list was told since.
        pub(in crate::render) fn follow(&mut self) {
            for call in std::mem::take(&mut *self.told.lock().unwrap()) {
                let mut words = call.split_whitespace();
                let number = |w: &str| u64::from_str_radix(w, 16).unwrap();
                match words.next() {
                    Some("barriers") => {
                        let mut said = Vec::new();
                        while let Some(kind) = words.next() {
                            let count: usize = words.next().unwrap().trim_end_matches(':').parse().unwrap();
                            for _ in 0..count {
                                if kind.contains(&format!("({})", D3D12_BARRIER_TYPE_GLOBAL.0)) {
                                    words.by_ref().take(4).for_each(drop);
                                    said.push("memory".to_owned());
                                    continue;
                                }
                                // (Who, who; what, what; layout, layout; the address's two; six of the part; flags.)
                                let b: Vec<u64> = words.by_ref().take(15).map(number).collect();
                                let n = |i: usize| b[i] as u32;
                                let part = (b[8] != u64::from(u32::MAX)).then(|| Range { mips: [n(8), n(9)], slices: [n(10), n(11)], planes: [n(12), n(13)] });
                                let name = self.change(b[6] | b[7] << 32, part, b[4], b[5]);
                                let part = part.map_or("all".to_owned(), |r| format!("{:?}", [r.mips, r.slices, r.planes]));
                                said.push(format!("{name} {part}: {:x}/{:x}/{:x} -> {:x}/{:x}/{:x}", b[0], b[2], b[4], b[1], b[3], b[5]));
                            }
                        }
                        self.calls.push(said.join("; "));
                    }
                    Some("older") => {
                        let count: usize = words.nth(1).unwrap().trim_end_matches(':').parse().unwrap();
                        for _ in 0..count {
                            // (Kind, flags; the address's two; the part; state, state. The state COMMON is the layout COMMON.)
                            let b: Vec<u64> = words.by_ref().take(7).map(number).collect();
                            let [from, to] = [b[5], b[6]].map(|state| if state == 0 { D3D12_BARRIER_LAYOUT_COMMON.0 as u64 } else { OLDER | state });
                            self.change(b[2] | b[3] << 32, None, from, to);
                        }
                    }
                    _ => {}
                }
            }
        }

        /// In which layouts the parts of a texture are now.
        pub(in crate::render) fn lies(&self, name: &str) -> &[u64] {
            &self.all.iter().find(|t| t.0 == name).expect("one of the test's").3
        }
    }

    /// Where a texture rests, by its number.
    fn rest(near: bool) -> u64 {
        if near { D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON } else { D3D12_BARRIER_LAYOUT_COMMON }.0 as u64
    }

    #[test]
    fn who_follows_the_barriers_sees_a_wrong_one() {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).expect("textures");
        let colour = texture(&textures, 2, 1, 28, TARGET);
        let mut card = Follower::new();
        card.has_tex("colour", &colour);
        crate::render::passes::turn(&card.list, &colour.resource, crate::render::passes::Is::Home, crate::render::passes::Is::Written);
        card.follow();
        assert!(card.wrong.is_empty() && card.lies("colour") == [D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS.0 as u64; 2], "{:?}", card.wrong);
        // SAFETY: a list that only writes down what it is told.
        unsafe { crate::render::fsr::generated::old(&card.list, &[&colour.resource], D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE) };
        card.follow();
        assert_eq!(card.wrong.len(), 2, "both levels are written, not in COMMON: {:?}", card.wrong);
    }

    /// A list with targets, depth, what shaders write, a copy, and work that says its own barriers.
    fn recorded(textures: &Textures) -> Vec<String> {
        let mut card = Follower::new();
        let list = card.list.clone();
        let colour = texture(textures, 2, 1, 28, TARGET | UNORDERED);
        let depth = texture(textures, 1, 1, 45, DEPTH);
        let written = texture(textures, 1, 1, 28, UNORDERED);
        let mut t = Tracker::default();
        let level = |m| Range { mips: [m, 1], slices: [0, 1], planes: [0, 1] };
        let targets = [
            Bound { tex: colour.clone(), range: level(0), layout: Layout::Target },
            Bound { tex: depth.clone(), range: Range::whole(&depth), layout: Layout::Depth },
        ];
        t.enter();
        t.bind(&targets);
        t.state(&written, Range::whole(&written), true, true);
        t.emit(&list);
        // A list of our own: textures the engine draws into, and one it does not.
        t.aside(&list, &[colour.clone(), depth.clone(), written.clone()], || ());
        t.emit(&list);
        // Drawn into again, and a level of it copied.
        t.bind(&targets);
        t.emit(&list);
        t.visit(&colour, level(0));
        t.emit(&list);
        t.after_visit(&colour, level(0));
        t.leave();
        t.emit(&list);
        // The window's list.
        lay_open(&list, &colour, true);
        lay_open(&list, &colour, false);
        [("colour", &colour), ("depth", &depth), ("written", &written)].into_iter().for_each(|(name, t)| card.has_tex(name, t));
        card.follow();
        assert_eq!(card.wrong, Vec::<String>::new());
        assert!([(&colour, "colour"), (&depth, "depth"), (&written, "written")].iter().all(|(t, name)| card.lies(name).iter().all(|&l| l == rest(t.near))));
        card.calls
    }

    /// With nothing asked for, on a card that is none of AMD's: word for word what was recorded before there was another layout to rest in.
    #[test]
    fn without_the_other_layout_the_barriers_are_the_ones_they_were() {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).expect("textures");
        // (Who, what and in which layout, by Direct3D's numbers: 40/8/2 draws into a target, 20/20/4 into depth, 9000/10/3 is a shader's write, 1/0/0 anybody at
        // home.)
        let home = [
            "memory; colour [[0, 1], [0, 1], [0, 1]]: 1/0/0 -> 40/8/2; depth all: 1/0/0 -> 20/20/4; written all: 1/0/0 -> 9000/10/3",
            "colour [[0, 1], [0, 1], [0, 1]]: 40/8/2 -> 1/0/0; depth all: 20/20/4 -> 1/0/0; written all: 9000/10/3 -> 1/0/0",
            "memory; written all: 1/0/0 -> 9000/10/3",
            "colour [[0, 1], [0, 1], [0, 1]]: 1/0/0 -> 40/8/2; depth all: 1/0/0 -> 20/20/4",
            "colour [[0, 1], [0, 1], [0, 1]]: 40/8/2 -> 1/0/0",
            "memory; written all: 9000/10/3 -> 1/0/0; depth all: 20/20/4 -> 1/0/0",
        ];
        assert_eq!(recorded(&textures), home);
        assert_eq!(recorded(&textures), recorded(&Textures::new(&gpu.device).expect("textures").on_one_queue(false)));
    }

    /// The layouts the barriers that wait go to, as the card is told them.
    fn goes_to(t: &Tracker) -> Vec<D3D12_BARRIER_LAYOUT> {
        t.pending.changes.iter().map(|c| c.barrier(c.from, c.to).LayoutAfter).collect()
    }

    /// The layout a texture is made in is the one its first barrier names, and the one it comes back to.
    #[test]
    fn a_texture_is_made_where_it_is_said_to_rest() {
        let Some(gpu) = Gpu::get() else { return };
        for one in [true, false] {
            let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(one);
            for (format, flags, layout, near) in [
                (28, TARGET, Layout::Target, one),
                (28, TARGET | UNORDERED, Layout::Target, one),
                (45, DEPTH, Layout::Depth, one),
                (28, UNORDERED, Layout::Written, false),
            ] {
                let tex = texture(&textures, 1, 1, format, flags);
                let mut card = Follower::new();
                card.has_new("it", &tex);
                let mut t = Tracker::default();
                t.enter();
                match layout {
                    Layout::Written => t.state(&tex, Range::whole(&tex), true, true),
                    layout => t.bind(&[Bound { tex: tex.clone(), range: Range::whole(&tex), layout }]),
                }
                t.emit(&card.list);
                t.leave();
                t.emit(&card.list);
                card.follow();
                assert_eq!(card.wrong, Vec::<String>::new(), "one queue: {one}, format {format}, flags {flags}");
                assert!(card.calls.len() == 2 && card.lies("it").iter().all(|&l| l == rest(near)), "one queue: {one}, format {format}, flags {flags}");
            }
        }
    }

    /// AMD's cards unpack a whole target or depth on its way to `COMMON`, which only other queues than the graphics queue need.
    #[test]
    fn targets_and_depth_rest_in_the_graphics_queues_own_layout_where_there_is_no_other_queue() {
        let Some(gpu) = Gpu::get() else { return };
        for (one, rest) in [(true, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON), (false, D3D12_BARRIER_LAYOUT_COMMON)] {
            let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(one);
            let colour = texture(&textures, 1, 1, 28, TARGET | UNORDERED);
            let depth = texture(&textures, 1, 1, 45, DEPTH);
            let mut t = Tracker::default();
            let whole = |tex: &Arc<Tex>, layout| Bound { tex: tex.clone(), range: Range::whole(tex), layout };
            t.bind(&[whole(&colour, Layout::Target), whole(&depth, Layout::Depth)]);
            t.forget();
            t.unbind();
            assert_eq!(goes_to(&t), [rest; 2], "one queue: {one}");
        }
    }

    /// What only shaders write is not packed that way; and a texture that stands in for one without memory is made in the layout for all queues.
    #[test]
    fn what_is_no_target_rests_in_the_layout_for_all_queues() {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(true);
        let written = texture(&textures, 1, 1, 28, UNORDERED);
        let mut t = Tracker::default();
        t.state(&written, Range::whole(&written), true, true);
        t.forget();
        t.state(&written, Range::whole(&written), false, true);
        assert_eq!(goes_to(&t), [D3D12_BARRIER_LAYOUT_COMMON]);
        let depth = texture(&textures, 1, 1, 40, DEPTH);
        // (Nor is what stands in for one, without memory or beside the card, though it says it is depth: it is made in the layout for all queues.)
        let others = [textures.stand_in(&depth).expect("one without memory"), textures.stand_beside(&depth).expect("one beside the card")].map(Arc::new);
        t.forget();
        for other in &others {
            t.open(other);
            assert!(other.depth() && !other.near && goes_to(&t).is_empty(), "it is there already");
        }
    }

    /// AMD's, Intel's and NVIDIA's libraries, and passes of ours, begin with a texture in `COMMON` and leave it there.
    #[test]
    fn work_that_says_its_own_barriers_finds_textures_in_the_layout_for_all_queues() {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(true);
        let colour = texture(&textures, 1, 1, 28, TARGET | UNORDERED);
        let depth = texture(&textures, 1, 1, 45, DEPTH);
        let script = |l: &ID3D12GraphicsCommandList7| {
            let mut t = Tracker::default();
            let target = [Bound { tex: colour.clone(), range: Range::whole(&colour), layout: Layout::Target }];
            t.enter();
            t.bind(&target);
            t.emit(l);
            // Its own, of the newer and the older kind.
            t.aside(l, &[colour.clone(), depth.clone()], || {
                use crate::render::passes::{Is, turn};
                turn(l, &colour.resource, Is::Home, Is::Written);
                turn(l, &colour.resource, Is::Written, Is::Home);
                let (home, read) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
                // SAFETY: an open list; the texture lies as it says.
                unsafe {
                    crate::render::fsr::generated::old(l, &[&depth.resource], home, read);
                    crate::render::fsr::generated::old(l, &[&depth.resource], read, home);
                }
            });
            t.leave();
            t.emit(l);
            assert_eq!((t.layout(&colour, 0), t.layout(&depth, 0)), (Layout::Home, Layout::Home));
            // They rest as before: the next draw's barriers fit.
            t.enter();
            t.bind(&target);
            t.emit(l);
            t.leave();
            t.emit(l);
        };
        let mut card = Follower::new();
        card.has_tex("colour", &colour);
        card.has_tex("depth", &depth);
        script(&card.list);
        card.follow();
        assert_eq!(card.wrong, Vec::<String>::new());
        assert!(["colour", "depth"].iter().all(|name| card.lies(name).iter().all(|&l| l == rest(true))));
        gpu.run(script);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    /// What a segment did to textures is what the engine did, not that work of ours looked at them.
    #[test]
    fn what_was_only_laid_open_did_not_leave_home() {
        let Some(gpu) = Gpu::get() else { return };
        for one in [true, false] {
            let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(one);
            let (colour, depth) = (texture(&textures, 1, 1, 28, TARGET), texture(&textures, 1, 1, 45, DEPTH));
            let seen = |t: &Tracker| t.seen().iter().map(|t| t.id).collect::<Vec<_>>();
            let mut t = Tracker::default();
            for x in [&colour, &depth] {
                t.open(x);
                t.after_visit(x, Range::whole(x));
            }
            assert_eq!(seen(&t), Vec::<u32>::new(), "one queue: {one}");
            // (Nor does what the engine says anyway.)
            t.state(&depth, Range::whole(&depth), false, true);
            t.bind(&[Bound { tex: colour.clone(), range: Range::whole(&colour), layout: Layout::Target }]);
            t.open(&colour);
            assert_eq!(seen(&t), [colour.id], "one queue: {one}");
        }
    }

    /// Frame Warp is given the title's own finished picture in the window's list, which no tracker follows.
    #[test]
    fn a_present_lays_the_titles_picture_open_for_who_takes_no_other_layout() {
        let Some(gpu) = Gpu::get() else { return };
        for one in [true, false] {
            let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(one);
            let picture = texture(&textures, 1, 1, 28, TARGET);
            let mut t = Tracker::default();
            let drawn = |t: &mut Tracker, l: &ID3D12GraphicsCommandList7| {
                t.enter();
                t.bind(&[Bound { tex: picture.clone(), range: Range::whole(&picture), layout: Layout::Target }]);
                t.emit(l);
                t.leave();
                t.emit(l);
            };
            // (The layer has a remark on lists with nothing in them but barriers.)
            let [from, to] = [(); 2].map(|()| crate::render::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE));
            // SAFETY: an open list; the buffers live until it has run.
            let work = |l: &ID3D12GraphicsCommandList7| unsafe { l.CopyBufferRegion(&to, 0, &from, 0, 256) };
            gpu.run(|l| {
                drawn(&mut t, l);
                work(l);
            });
            let theirs = |l: &ID3D12GraphicsCommandList7| {
                use crate::render::generate::{Lie, turn};
                lay_open(l, &picture, true);
                // SAFETY: an open list; the picture lives until it has run.
                unsafe {
                    turn(l, &[&picture.resource], Lie::Home, Lie::Read);
                    turn(l, &[&picture.resource], Lie::Read, Lie::Home);
                }
                lay_open(l, &picture, false);
            };
            let mut card = Follower::new();
            card.has_tex("picture", &picture);
            theirs(&card.list);
            card.follow();
            assert_eq!((&card.wrong, card.lies("picture")), (&Vec::new(), &[rest(one)][..]), "one queue: {one}");
            assert_eq!(card.calls.len(), if one { 4 } else { 2 }, "nothing more is recorded where it rests in COMMON");
            gpu.run(|l| {
                work(l);
                theirs(l);
            });
            gpu.run(|l| {
                drawn(&mut t, l);
                work(l);
            });
            let said = gpu.complaints();
            assert!(said.is_empty(), "one queue: {one}: {}", said.join(" | "));
        }
    }

    /// Its twins have the texels until then.
    #[test]
    fn depth_that_shaders_wrote_is_handed_back_before_work_that_says_its_own_barriers() {
        let Some(gpu) = Gpu::get() else { return };
        for one in [true, false] {
            let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(one);
            let depth = texture(&textures, 1, 1, 118, DEPTH | UNORDERED);
            textures.to_be_written(0, &depth);
            let script = |l: &ID3D12GraphicsCommandList7| {
                let mut t = Tracker::default();
                t.enter();
                t.state(&depth, Range::whole(&depth), true, true);
                t.emit(l);
                let handed = t.counts.handed;
                t.open(&depth);
                t.emit(l);
                assert!(handed > 0 && t.counts.handed > handed, "one queue: {one}");
                let (home, read) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
                // SAFETY: an open list; the texture lies as it says.
                unsafe {
                    crate::render::fsr::generated::old(l, &[&depth.resource], home, read);
                    crate::render::fsr::generated::old(l, &[&depth.resource], read, home);
                }
                t.after_visit(&depth, Range::whole(&depth));
                t.emit(l);
                t.leave();
                t.emit(l);
            };
            let mut card = Follower::new();
            card.has_tex("depth", &depth);
            for (name, plane) in [("its depth", 0), ("its stencil", 1)] {
                card.has(name, &depth.viewed(true, plane).expect("what shaders write"), [1; 3], false);
            }
            script(&card.list);
            card.follow();
            assert_eq!((&card.wrong, card.lies("depth"), card.lies("its depth")), (&Vec::new(), &[rest(one); 2][..], &[rest(false)][..]), "one queue: {one}");
            gpu.run(script);
            let said = gpu.complaints();
            assert!(said.is_empty(), "one queue: {one}: {}", said.join(" | "));
        }
    }

    /// Goes through what a frame does to textures; the debug layer checks every barrier against the ones before it.
    #[test]
    fn textures_leave_home_and_come_back_with_barriers_the_card_takes() {
        [false, true].into_iter().for_each(leave_home_and_come_back);
    }

    fn leave_home_and_come_back(one_queue: bool) {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).expect("textures").on_one_queue(one_queue);
        let colour = texture(&textures, 4, 2, 28, TARGET | UNORDERED);
        let other = texture(&textures, 1, 1, 10, TARGET);
        let depth = texture(&textures, 1, 1, 45, DEPTH);
        let mut t = Tracker::default();
        let target = |tex: &Arc<Tex>, range, layout| Bound { tex: tex.clone(), range, layout };
        let level = |m| Range { mips: [m, 1], slices: [0, 1], planes: [0, 1] };
        let work = crate::render::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        for calls in [2, 2] {
            t.enter();
            gpu.run(|l| {
                // (A list of barriers alone is something the debug layer remarks on.)
                // SAFETY: a buffer of ours that outlives the run.
                unsafe { l.WriteBufferImmediate(1, &D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: work.GetGPUVirtualAddress(), Value: 1 }, None) };
                // Shaders write two levels, one is then drawn into and back.
                t.state(&colour, Range { mips: [1, 2], slices: [0, 2], planes: [0, 1] }, true, true);
                t.emit(l);
                assert_eq!((t.layout(&colour, 0), t.layout(&colour, 1), t.layout(&colour, 6)), (Layout::Home, Layout::Written, Layout::Written));
                let planes = |p| Range { mips: [0, 1], slices: [0, 1], planes: [p, 1] };
                let first = [target(&colour, level(1), Layout::Target), target(&depth, planes(0), Layout::DepthRead), target(&depth, planes(1), Layout::Depth)];
                t.bind(&first);
                t.emit(l);
                let before = t.counts.textures;
                t.bind(&first);
                t.emit(l);
                assert_eq!((t.counts.textures, t.layout(&colour, 1)), (before, Layout::Target), "the same targets again cost nothing");
                // The engine reads the level while it is still bound; the next draw takes it back.
                t.state(&colour, level(1), false, true);
                t.emit(l);
                assert_eq!(t.layout(&colour, 1), Layout::Home);
                t.bind(&first);
                t.emit(l);
                assert_eq!(t.layout(&colour, 1), Layout::Target);
                // Another target: the first goes to what was said last, depth stays.
                t.bind(&[target(&other, Range::whole(&other), Layout::Target), first[1].clone(), first[2].clone()]);
                t.emit(l);
                assert_eq!((t.layout(&colour, 1), t.layout(&colour, 2), t.layout(&depth, 0)), (Layout::Home, Layout::Written, Layout::DepthRead));
                t.unbind();
                t.emit(l);
                assert_eq!((t.layout(&other, 0), t.layout(&depth, 1)), (Layout::Home, Layout::Home));
                // Changed twice before a command: one barrier where it is the same part, one call too where it is not.
                let before = (t.counts.emitted, t.counts.textures);
                t.state(&colour, level(2), false, true);
                t.bind(&[target(&colour, level(2), Layout::Target)]);
                t.emit(l);
                assert_eq!((t.counts.emitted - before.0, t.counts.textures - before.1), (1, 1));
                t.unbind();
                t.state(&colour, Range { mips: [1, 3], slices: [0, 1], planes: [0, 1] }, true, true);
                t.visit(&colour, level(2));
                t.emit(l);
                assert_eq!((t.counts.emitted - before.0, t.layout(&colour, 2), t.layout(&colour, 3)), (calls, Layout::Home, Layout::Written));
                t.after_visit(&colour, level(2));
                t.emit(l);
                assert_eq!(t.layout(&colour, 2), Layout::Written);
                t.leave();
                t.emit(l);
            });
            assert!((0..8).all(|i| t.layout(&colour, i) == Layout::Home), "everything is home at the end of a list");
        }
        // The second list began with what shaders write; a new segment does not.
        assert_eq!(t.counts.entered, 1);
        t.segment();
        t.enter();
        assert!(t.pending.changes.is_empty() && t.memory);
        // Without a list only the wish is noted.
        t.state(&colour, level(3), true, false);
        assert!(t.pending.changes.is_empty());
        t.enter();
        assert_eq!(t.pending.changes.len(), 1);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    /// What a card would make of the barriers that wait: each batch's are of different parts, and find the layouts they name. How many there are.
    fn follow(p: &Pending, card: &mut std::collections::HashMap<usize, Vec<Layout>>) -> usize {
        let starts: Vec<_> = p.before.iter().copied().chain([p.batch, p.changes.len()]).collect();
        for batch in starts.windows(2) {
            let mut seen = std::collections::HashSet::new();
            for c in &p.changes[batch[0]..batch[1]] {
                let layouts = card.get_mut(&c.resource).expect("one of the test's");
                let which: Vec<_> = c.range.map_or_else(|| (0..layouts.len()).collect(), |r| r.each(c.of[0], c.of[1]).collect());
                for i in which {
                    assert!(seen.insert((c.resource, i)), "a part twice in one call");
                    assert_eq!(layouts[i], c.from);
                    layouts[i] = c.to;
                }
            }
        }
        p.changes.len()
    }

    /// Whatever is said between two commands: settled, the barriers lead to the same layouts, in one call, and a part that went to and fro still waits.
    #[test]
    fn settled_barriers_lead_to_the_same_layouts_in_one_call() {
        let Some(gpu) = Gpu::get() else { return };
        let textures = Textures::new(&gpu.device).unwrap();
        let colours = [(); 2].map(|()| texture(&textures, 4, 3, 28, TARGET | UNORDERED));
        let depth = texture(&textures, 1, 2, 45, DEPTH);
        let raw = |x: &Arc<Tex>| windows::core::Interface::as_raw(&x.resource) as usize;
        let all = [&colours[0], &colours[1], &depth];
        let mut card: std::collections::HashMap<usize, Vec<Layout>> = all.iter().map(|x| (raw(x), vec![Layout::Home; shape(x).iter().product::<u32>() as usize])).collect();
        let mut seed = 0x1234_5678_u32;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        let mut t = Tracker::default();
        let work = crate::render::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
        let (mut told, mut settled, mut several) = (0, 0, 0);
        for _ in 0..24 {
            t.enter();
            gpu.run(|l| {
                for command in 0..13 {
                    for _ in 0..1 + next(6) {
                        let tex = all[next(2) as usize];
                        let (m, s) = (next(4), next(3));
                        let part = if next(4) == 0 { Range::whole(tex) } else { Range { mips: [m, 1 + next(4 - m)], slices: [s, 1 + next(3 - s)], planes: [0, 1] } };
                        match next(6) {
                            0 => t.state(tex, part, false, true),
                            1 | 2 => t.state(tex, part, true, true),
                            3 => {
                                let colour = Bound { tex: tex.clone(), range: Range { mips: [m, 1], slices: [s, 1], planes: [0, 1] }, layout: Layout::Target };
                                let plane = |p| Range { planes: [p, 1], ..Range::whole(&depth) };
                                let stencil = if next(2) == 0 { Layout::Depth } else { Layout::DepthRead };
                                t.bind(&[
                                    colour,
                                    Bound { tex: depth.clone(), range: plane(0), layout: Layout::DepthRead },
                                    Bound { tex: depth.clone(), range: plane(1), layout: stencil },
                                ]);
                            }
                            4 => t.unbind(),
                            _ => {
                                t.visit(tex, part);
                                t.after_visit(tex, part);
                            }
                        }
                    }
                    if command == 12 {
                        t.leave();
                    }
                    let (mut stepwise, before) = (card.clone(), t.memory);
                    several += t.pending.before.len();
                    told += follow(&t.pending, &mut stepwise);
                    let same = |i: usize, x: &Arc<Tex>| stepwise[&raw(x)][i] == card[&raw(x)][i];
                    let moved: Vec<(usize, Option<Range>)> = t.pending.changes.iter().map(|c| (c.resource, c.range)).collect();
                    t.settle();
                    // (Whoever went to and fro is waited for.)
                    let returns = moved.iter().any(|(r, range)| {
                        let x = all.iter().find(|x| raw(x) == *r).unwrap();
                        let [m, s, _] = shape(x);
                        range.unwrap_or_else(|| Range::whole(x)).each(m, s).any(|i| same(i, x))
                    });
                    assert_eq!(t.memory, before || returns);
                    assert!(t.pending.before.is_empty() && t.pending.batch == 0);
                    settled += follow(&t.pending, &mut card);
                    assert_eq!(card, stepwise);
                    for x in all {
                        assert!((0..card[&raw(x)].len()).all(|i| t.layout(x, i) == card[&raw(x)][i]));
                    }
                    t.emit(l);
                    // SAFETY: a buffer of ours that outlives the run. (A list of barriers alone is something the debug layer remarks on.)
                    unsafe { l.WriteBufferImmediate(1, &D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: work.GetGPUVirtualAddress(), Value: 1 }, None) };
                }
            });
        }
        assert!(settled < told && several > 50, "{settled} of {told} barriers, {several} calls less");
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    /// The card has no depth texture that shaders write: the texels go to another one, and come back when something else is next.
    #[test]
    fn what_shaders_write_of_a_depth_texture_goes_there_and_comes_back() {
        const ROW: u64 = 256;
        const SLICE: u64 = 64 * ROW;
        let Some(gpu) = Gpu::get() else { return };
        let device = &gpu.device;
        let textures = Textures::new(device).expect("textures");
        let tex = texture(&textures, 1, 3, 53, DEPTH | UNORDERED);
        // Nobody has said that shaders write it: it has nothing for them, and stays at home whatever is said of it.
        assert!(tex.twinned && tex.twins().is_none() && tex.viewed(true, 0).is_none());
        let mut early = Tracker::default();
        early.state(&tex, Range::whole(&tex), true, true);
        assert!(early.pending.changes.is_empty() && early.states.is_empty());
        textures.to_be_written(0, &tex);
        let twin = tex.viewed(true, 0).expect("one for shaders to write");
        let bytes = crate::render::testgpu::committed(device, D3D12_HEAP_TYPE_DEFAULT, 6 * SLICE, D3D12_RESOURCE_FLAG_NONE);
        let texels: Vec<u8> = (0..3 * SLICE / 2).flat_map(|i| ((i * 37 + 11) as u16).to_le_bytes()).collect();
        gpu.write_buffer(&bytes, 0, &texels);
        let slice = |s| Range { mips: [0, 1], slices: [s, 1], planes: [0, 1] };
        let lent = |r: &ID3D12Resource| std::mem::ManuallyDrop::new(Some(r.clone()));
        let texel_side = |s: u32| D3D12_TEXTURE_COPY_LOCATION {
            pResource: lent(&tex.resource),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: s },
        };
        let byte_side = |at: u64| D3D12_TEXTURE_COPY_LOCATION {
            pResource: lent(&bytes),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: at,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(53), Width: 64, Height: 64, Depth: 1, RowPitch: ROW as u32 },
                },
            },
        };
        // Views of what shaders write, one for each slice: where the processor finds them, and where the card does.
        // SAFETY: heaps of our own, views of a live texture.
        let (seen, plain, step) = unsafe {
            let heap = |flags| -> ID3D12DescriptorHeap {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 3, Flags: flags, NodeMask: 0 };
                device.CreateDescriptorHeap(&desc).expect("a heap")
            };
            let (seen, plain) = (heap(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE), heap(D3D12_DESCRIPTOR_HEAP_FLAG_NONE));
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            for s in 0..3 {
                let asked = [57, 5, 0, s, 1, 0, 0, 0, 0, 0];
                let (w, _) = tex.view(Some(&asked), true).expect("a view for shaders to write");
                let w = crate::render::textures::as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&w);
                for h in [&seen, &plain] {
                    let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: h.GetCPUDescriptorHandleForHeapStart().ptr + (s * step) as usize };
                    device.CreateUnorderedAccessView(&twin, None, Some(&w), at);
                }
            }
            (seen, plain, step)
        };
        let write = |l: &ID3D12GraphicsCommandList7, s: u32, value: u32| {
            // SAFETY: the views just made; the heap stays until the work is done.
            unsafe {
                l.SetDescriptorHeaps(&[Some(seen.clone())]);
                let card = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: seen.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(s * step) };
                let here = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: plain.GetCPUDescriptorHandleForHeapStart().ptr + (s * step) as usize };
                l.ClearUnorderedAccessViewUint(card, here, &twin, &[value; 4], &[]);
            }
        };
        let mut t = Tracker::default();
        t.enter();
        gpu.run(|l| {
            t.emit(l);
            // SAFETY: whole slices, both sides at home.
            (0..3).for_each(|s| unsafe { l.CopyTextureRegion(&texel_side(s), 0, 0, 0, &byte_side(u64::from(s) * SLICE), None) });
            t.memory();
            // Slice 1: from home and home again.
            t.state(&tex, slice(1), true, true);
            t.emit(l);
            assert_eq!((t.counts.handed, t.layout(&tex, 1), t.layout(&tex, 0)), (1, Layout::Written, Layout::Home));
            write(l, 1, 0x1234);
            // Said twice before a command, there and back: nothing to do.
            t.state(&tex, slice(1), false, true);
            t.state(&tex, slice(1), true, true);
            t.memory();
            t.emit(l);
            assert_eq!(t.counts.handed, 1);
            t.state(&tex, slice(1), false, true);
            // Slice 2: a target, then written, then a target again, and home with the list's end.
            let target = [Bound { tex: tex.clone(), range: slice(2), layout: Layout::Depth }];
            t.bind(&target);
            t.emit(l);
            t.unbind();
            t.state(&tex, slice(2), true, true);
            t.emit(l);
            write(l, 2, 0x4321);
            t.state(&tex, slice(2), false, false);
            t.bind(&target);
            t.emit(l);
            assert_eq!((t.counts.handed, t.layout(&tex, 2)), (4, Layout::Depth));
            t.leave();
            t.emit(l);
        });
        let read_back = || {
            gpu.run(|l| {
                // SAFETY: as above.
                (0..3).for_each(|s| unsafe { l.CopyTextureRegion(&byte_side((3 + u64::from(s)) * SLICE), 0, 0, 0, &texel_side(s), None) });
            });
            let all = gpu.read_buffer(&bytes, 3 * SLICE, 3 * SLICE);
            // (Of each row what the texture has: 128 bytes.)
            move |s: u64, y: u64| all[(s * SLICE + y * ROW) as usize..][..128].to_vec()
        };
        let of = |value: u16| value.to_le_bytes().repeat(64);
        let row = read_back();
        for y in [0, 63] {
            assert_eq!(row(0, y), texels[(y * ROW) as usize..][..128], "nobody wrote the first slice");
            assert_eq!((row(1, y), row(2, y)), (of(0x1234), of(0x4321)));
        }
        // On a compute queue too.
        // SAFETY: objects of our own; the wait returns when the queue is done.
        unsafe {
            let queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COMPUTE).expect("a queue");
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE).expect("an allocator");
            let l: ID3D12GraphicsCommandList7 = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COMPUTE, &allocator, None).expect("a list");
            t.segment();
            t.enter();
            t.state(&tex, slice(0), true, true);
            t.emit(&l);
            write(&l, 0, 0x777);
            t.leave();
            t.emit(&l);
            l.Close().expect("closed");
            queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&l).expect("a list"))]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            queue.Signal(&fence, 1).expect("a signal");
            fence.SetEventOnCompletion(1, Default::default()).expect("done");
        }
        let row = read_back();
        assert_eq!((row(0, 0), row(0, 63), row(1, 5), row(2, 5)), (of(0x777), of(0x777), of(0x1234), of(0x4321)));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
    /// Depth with a stencil: compute programs write each half on its own, and the other one keeps what it has.
    #[test]
    fn both_halves_of_depth_with_a_stencil_go_there_and_come_back() {
        [false, true].into_iter().for_each(both_halves_go_there_and_come_back);
    }

    fn both_halves_go_there_and_come_back(one_queue: bool) {
        const ROW: u64 = 256;
        const PART: u64 = 64 * ROW;
        let Some(gpu) = Gpu::get() else { return };
        let device = &gpu.device;
        let textures = Textures::new(device).expect("textures").on_one_queue(one_queue);
        // Two slices; the parts in the buffer as the texture numbers them: depth, depth, stencil, stencil.
        let tex = texture(&textures, 1, 2, 118, DEPTH | UNORDERED);
        textures.to_be_written(0, &tex);
        let twin = |plane: u32| tex.viewed(true, plane).expect("one for shaders to write");
        let bytes = crate::render::testgpu::committed(device, D3D12_HEAP_TYPE_DEFAULT, 8 * PART, D3D12_RESOURCE_FLAG_NONE);
        let mut first = vec![0u8; 4 * PART as usize];
        for i in 0..2 * PART as usize / 4 {
            first[4 * i..][..4].copy_from_slice(&((i % 9973) as f32 / 9973.0).to_le_bytes());
        }
        for (i, b) in first[2 * PART as usize..].iter_mut().enumerate() {
            *b = if i % 256 < 64 { (i * 7 / 3) as u8 } else { 0 };
        }
        gpu.write_buffer(&bytes, 0, &first);
        let lent = |r: &ID3D12Resource| std::mem::ManuallyDrop::new(Some(r.clone()));
        let texels = |part: u32| D3D12_TEXTURE_COPY_LOCATION {
            pResource: lent(&tex.resource),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: part },
        };
        let place = |at: u64, part: u32| D3D12_TEXTURE_COPY_LOCATION {
            pResource: lent(&bytes),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: at + u64::from(part) * PART,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(if part < 2 { 39 } else { 60 }),
                        Width: 64,
                        Height: 64,
                        Depth: 1,
                        RowPitch: ROW as u32,
                    },
                },
            },
        };
        // The views compute programs write through: 16-bit numbers and bytes, as the engine asks for them.
        // SAFETY: heaps of our own, views of a live texture.
        let (seen, plain, step) = unsafe {
            let heap = |flags| -> ID3D12DescriptorHeap {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 4, Flags: flags, NodeMask: 0 };
                device.CreateDescriptorHeap(&desc).expect("a heap")
            };
            let (seen, plain) = (heap(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE), heap(D3D12_DESCRIPTOR_HEAP_FLAG_NONE));
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            for part in 0..4 {
                let (slice, plane) = (part % 2, part / 2);
                let (w, of) = tex.view(Some(&[[56, 62][plane as usize], 5, 0, slice, 1, plane, 0, 0, 0, 0]), true).expect("a view");
                assert_eq!(of.plane, plane);
                let w = crate::render::textures::as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&w);
                for h in [&seen, &plain] {
                    let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: h.GetCPUDescriptorHandleForHeapStart().ptr + (part * step) as usize };
                    device.CreateUnorderedAccessView(&twin(plane), None, Some(&w), at);
                }
            }
            (seen, plain, step)
        };
        // A kind of light, as the engine writes it down and compares it, and bits beside it.
        let kind = |k: u32| k as f32 * 1.525_902_2e-5;
        let write = |l: &ID3D12GraphicsCommandList7, part: u32, value: u32| {
            // SAFETY: the views just made; the heap stays until the work is done.
            unsafe {
                l.SetDescriptorHeaps(&[Some(seen.clone())]);
                let card = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: seen.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(part * step) };
                let here = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: plain.GetCPUDescriptorHandleForHeapStart().ptr + (part * step) as usize };
                if part < 2 {
                    l.ClearUnorderedAccessViewFloat(card, here, &twin(0), &[kind(value); 4], &[]);
                } else {
                    l.ClearUnorderedAccessViewUint(card, here, &twin(1), &[value; 4], &[]);
                }
            }
        };
        let read_back = || {
            gpu.run(|l| {
                // SAFETY: whole parts, both sides at home.
                (0..4).for_each(|p| unsafe { l.CopyTextureRegion(&place(4 * PART, p), 0, 0, 0, &texels(p), None) });
            });
            let all = gpu.read_buffer(&bytes, 4 * PART, 4 * PART);
            // (Of each row what the part has.)
            move |part: usize, y: usize| all[part * PART as usize + y * ROW as usize..][..if part < 2 { 256 } else { 64 }].to_vec()
        };
        let before = |part: usize, y: usize| first[part * PART as usize + y * ROW as usize..][..if part < 2 { 256 } else { 64 }].to_vec();
        let depth = |k: u32| kind(k).to_le_bytes().repeat(64);
        let mut t = Tracker::default();
        t.enter();
        gpu.run(|l| {
            t.emit(l);
            // SAFETY: whole parts, both sides at home.
            (0..4).for_each(|p| unsafe { l.CopyTextureRegion(&texels(p), 0, 0, 0, &place(0, p), None) });
            t.memory();
            // The stencil of the second slice alone, then both halves of the first.
            t.state(&tex, Range { mips: [0, 1], slices: [1, 1], planes: [1, 1] }, true, true);
            t.emit(l);
            assert_eq!((t.counts.handed, t.layout(&tex, 3), t.layout(&tex, 1)), (1, Layout::Written, Layout::Home));
            write(l, 3, 0x85);
            t.state(&tex, Range { mips: [0, 1], slices: [0, 1], planes: [0, 2] }, true, true);
            t.emit(l);
            write(l, 0, 3);
            write(l, 2, 7);
            t.leave();
            t.emit(l);
        });
        let row = read_back();
        for y in [0, 31, 63] {
            assert_eq!((row(0, y), row(2, y)), (depth(3), vec![7; 64]), "row {y}: both halves written");
            assert_eq!((row(1, y), row(3, y)), (before(1, y), vec![0x85; 64]), "row {y}: the stencil alone");
        }
        // All of it at once, of which one part is written, on its way to be a target that is only compared.
        t.segment();
        t.enter();
        gpu.run(|l| {
            t.state(&tex, Range::whole(&tex), true, true);
            t.emit(l);
            write(l, 1, 254);
            t.state(&tex, Range::whole(&tex), false, false);
            t.bind(&[Bound { tex: tex.clone(), range: Range::whole(&tex), layout: Layout::DepthRead }]);
            t.emit(l);
            assert_eq!(t.layout(&tex, 1), Layout::DepthRead);
            t.leave();
            t.emit(l);
        });
        let row = read_back();
        for y in [0, 63] {
            assert_eq!((row(0, y), row(1, y), row(2, y), row(3, y)), (depth(3), depth(254), vec![7; 64], vec![0x85; 64]), "row {y}");
        }
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    /// Of a program that is known to write all of a plane nothing is brought to where it writes, and the rest comes as it did.
    #[test]
    fn what_is_written_all_over_is_not_brought_there_first() {
        const PART: u64 = 64 * 256;
        let Some(gpu) = Gpu::get() else { return };
        let device = &gpu.device;
        let textures = Textures::new(device).expect("textures");
        let tex = texture(&textures, 1, 1, 118, DEPTH | UNORDERED);
        textures.to_be_written(0, &tex);
        let twin = |plane: u32| tex.viewed(true, plane).expect("one for shaders to write");
        let bytes = crate::render::testgpu::committed(device, D3D12_HEAP_TYPE_DEFAULT, 2 * PART, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: heaps of our own, views of live textures.
        let (seen, plain, step) = unsafe {
            let heap = |flags| -> ID3D12DescriptorHeap {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 2, Flags: flags, NodeMask: 0 };
                device.CreateDescriptorHeap(&desc).expect("a heap")
            };
            let (seen, plain) = (heap(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE), heap(D3D12_DESCRIPTOR_HEAP_FLAG_NONE));
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            for plane in 0..2 {
                let (w, of) = tex.view(Some(&[[0, 62][plane as usize], 4, 0, plane, 0, 0, 0, 0, 0, 0]), true).expect("a view");
                assert_eq!(of.plane, plane);
                let w = crate::render::textures::as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&w);
                for h in [&seen, &plain] {
                    let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: h.GetCPUDescriptorHandleForHeapStart().ptr + (plane * step) as usize };
                    device.CreateUnorderedAccessView(&twin(plane), None, Some(&w), at);
                }
            }
            (seen, plain, step)
        };
        let write = |l: &ID3D12GraphicsCommandList7, plane: u32, value: u32| {
            // SAFETY: the views just made; the heap stays until the work is done.
            unsafe {
                l.SetDescriptorHeaps(&[Some(seen.clone())]);
                let card = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: seen.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(plane * step) };
                let here = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: plain.GetCPUDescriptorHandleForHeapStart().ptr + (plane * step) as usize };
                let bits = if plane == 0 { (value as f32 / 256.0).to_bits() } else { value };
                l.ClearUnorderedAccessViewUint(card, here, &twin(plane), &[bits; 4], &[]);
            }
        };
        let has = || {
            gpu.run(|l| {
                for plane in 0..2 {
                    let side = |r: &ID3D12Resource, to: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>| D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::ManuallyDrop::new(Some(r.clone())),
                        Type: if to.is_some() { D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT } else { D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX },
                        Anonymous: to.map_or(D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: plane }, |place| D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: place }),
                    };
                    let format = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(if plane == 0 { 39 } else { 60 });
                    let place = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: u64::from(plane) * PART, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: 64, Height: 64, Depth: 1, RowPitch: 256 } };
                    // SAFETY: whole parts, both sides at home.
                    unsafe { l.CopyTextureRegion(&side(&bytes, Some(place)), 0, 0, 0, &side(&tex.resource, None), None) };
                }
            });
            let (d, s) = (gpu.read_buffer(&bytes, 0, PART), gpu.read_buffer(&bytes, PART, PART));
            assert!((0..64).all(|y| d[y * 256..][..256] == d[..4].repeat(64)[..] && s[y * 256..][..64] == [s[0]; 64]), "all alike");
            ((f32::from_le_bytes([d[0], d[1], d[2], d[3]]) * 256.0) as u32, u32::from(s[0]))
        };
        let (mut t, whole) = (Tracker::default(), Range::whole(&tex));
        // What is written all over, how many copies there are for it, what is written, and what is there in the end.
        let all = [
            ([false, false], 1, [Some(3), Some(7)], (3, 7)),
            ([true, true], 0, [Some(11), Some(5)], (11, 5)),
            ([true, false], 1, [Some(12), None], (12, 5)),
            ([false, true], 1, [None, Some(6)], (12, 6)),
            ([false, false], 1, [None, None], (12, 6)),
        ];
        // (The title says it of both planes at once, or of each.)
        for apart in [false, true] {
            for (anew, copied, writes, then) in all {
                t.segment();
                t.enter();
                let before = t.counts.handed;
                gpu.run(|l| {
                    if apart {
                        (0..2).for_each(|plane| t.state(&tex, Range { planes: [plane, 1], ..whole }, true, true));
                    } else {
                        t.state(&tex, whole, true, true);
                    }
                    t.writes_all(&tex, anew);
                    t.emit(l);
                    let copied = if apart { anew.iter().filter(|a| !**a).count() as u64 } else { copied };
                    assert_eq!(t.counts.handed - before, copied, "{anew:?}, {apart}");
                    assert_eq!([0, 1].map(|i| t.layout(&tex, i)), [Layout::Written; 2]);
                    (0..2).filter_map(|p| Some((p, writes[p as usize]?))).for_each(|(p, value)| write(l, p, value));
                    t.state(&tex, whole, false, true);
                    t.emit(l);
                    t.leave();
                    t.emit(l);
                });
                assert_eq!(has(), then, "{anew:?}, {apart}");
            }
        }
        // One that went to and fro since the last command is as the title says.
        t.segment();
        t.enter();
        let before = t.counts.handed;
        gpu.run(|l| {
            t.state(&tex, Range { planes: [0, 1], ..whole }, true, true);
            t.state(&tex, whole, false, true);
            t.state(&tex, whole, true, true);
            t.writes_all(&tex, [true; 2]);
            t.emit(l);
            t.leave();
            t.emit(l);
        });
        assert!(t.counts.handed > before);
        assert_eq!(has(), (12, 6));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}
