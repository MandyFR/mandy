//! A host list's command list with the barriers it still owes.
//!
//! A barrier recorded after the work it closes makes the card wait there,
//! also where nothing that follows needs the wait. [`Recorder`] lets a few
//! of them be put off until the next command: the wait is then left out
//! where the command that follows does not need it, or recorded once for
//! several commands. From another port (docs/credits.md), whose code calls
//! a flush ahead of each place that records a command. Here the command list
//! itself does it: `Recorder` is what [`HostList::list`] holds, and every
//! use of the D3D12 list goes through [`Recorder::deref`], which records what
//! is owed first ([`Recorder::settle`]). Only calls that set state
//! (`SetPipelineState` and the like: they read and write no memory) and
//! markers are passed on as they are, and [`Recorder::raw`] gives the list
//! to code that has settled it itself. A new command somewhere in the crate
//! is therefore safe without knowing of this file.
//!
//! Nothing is ever owed while the switches that put barriers off are off
//! ([`Recorder::armed`] stays false): every call then records as it did.
//!
//! What may be put off now:
//! - the wait behind ray-tracing builds and structure copies, between calls
//!   of one level that touch different memory
//!   (`LEONIDA_RT_PARALLEL_BLAS`: [`Recorder::rt_batch`]);
//! - the title's barrier calls, until the next command, as one `Barrier`
//!   call (`LEONIDA_DEEP_BARRIERS`: [`Recorder::owe`]);
//! - the wait behind a buffer copy of the layer's, which the next command
//!   records, or the next such copy makes one with its own
//!   (`LEONIDA_COPY_BATCH_BARRIERS`: [`Recorder::owe_copy`]);
//! - ahead of a dispatch, the draws' part of a wait for a dispatch's writes
//!   (`LEONIDA_DISPATCH_SCOPES`: [`Pending::settle_for_dispatch`]).
//!
//! With `LEONIDA_DEFERRED_RECORD` the calls on a list of the title's, these
//! barriers among them, are noted and made by a thread of ours
//! (`crate::deferrec`). Every method here that records asks for that first
//! ([`Recorder::note`]); [`Recorder::deref`] and [`Recorder::raw`] give the
//! list itself, so they have what is noted made and end the noting for the
//! list. A call made often on a title list wants a method of its own here.
//!
//! On a list with a pipeline for it ([`Recorder::rest`], `crate::meshrest`:
//! Intel cards), a mesh pipeline is taken off the list before anything but
//! state is recorded behind its dispatches, and put back before the next.

#![allow(non_snake_case)] // the D3D12 methods passed on keep their names

use std::ffi::c_void;
use std::ops::Deref;
use std::panic::Location;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface;

use super::{
    ACCESS_COMMON, ACCESS_CONSTANT_BUFFER, ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, ACCESS_INDEX_BUFFER, ACCESS_INDIRECT_ARGUMENT,
    ACCESS_NO_ACCESS, ACCESS_RTAS_READ, ACCESS_RTAS_WRITE, ACCESS_SHADER_RESOURCE, ACCESS_UNORDERED_ACCESS,
    Global, LAYOUT_UNDEFINED, SYNC_ALL, SYNC_ALL_SHADING, SYNC_CLEAR_UNORDERED_ACCESS_VIEW,
    SYNC_COMPUTE_SHADING, SYNC_COPY, SYNC_NON_PIXEL_SHADING, SYNC_NONE, SYNC_PIXEL_SHADING, SYNC_RTAS,
    SYNC_VERTEX_SHADING, Texture, record, stages,
};
use super::duetwins::{Due, Step};
use super::twins::TwinSyncTracker;
use crate::deferrec::{self, Arg, Chunk, Command, Pipe, Stream};
#[allow(unused_imports)] // named in the documentation
use crate::host::HostList;

/// Ahead of a batch of builds or structure copies: what may have written
/// what they read (shaders of every stage, clears of unordered access views,
/// copies, earlier builds and structure copies), and the reads they
/// overwrite (traversals), before; the builds, the structure copies and the
/// compute passes that copy positions after. The stages after are the same
/// whatever the batch holds, so that a batch of copies followed with no wait
/// by one of builds has the builds' inputs ordered too.
///
/// Every access is one the DirectX specification allows with a stage named
/// beside it (`D3D12EnhancedBarriers.md`, "Access Bits Barrier Sync
/// Compatibility"): the scratch memory's unordered access with
/// COMPUTE_SHADING, the inputs' SHADER_RESOURCE with both. The third stage
/// of work on structures ([`SYNC_RTAS`]) is the one that writes compacted
/// sizes, which these builds are asked for as they are recorded.
pub(super) const RT_BEFORE: Global = Global {
    sync: [
        SYNC_ALL_SHADING | SYNC_CLEAR_UNORDERED_ACCESS_VIEW | SYNC_COPY | SYNC_RTAS,
        SYNC_COMPUTE_SHADING | SYNC_RTAS,
    ],
    access: [
        ACCESS_UNORDERED_ACCESS | ACCESS_COPY_DEST | ACCESS_RTAS_WRITE,
        ACCESS_SHADER_RESOURCE | ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_READ | ACCESS_RTAS_WRITE,
    ],
};

/// Between two builds of one call that share scratch memory or a
/// destination, or of which the second reads the first (a top level behind
/// the bottom levels of its call).
pub(super) const RT_BETWEEN: Global = Global {
    sync: [SYNC_COMPUTE_SHADING | SYNC_RTAS, SYNC_COMPUTE_SHADING | SYNC_RTAS],
    access: [
        ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_WRITE,
        ACCESS_SHADER_RESOURCE | ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_READ | ACCESS_RTAS_WRITE,
    ],
};

/// Behind a batch: its structures, scratch memory, positions and compacted
/// sizes, before; every shader stage (the title traverses with inline ray
/// queries only, there is no `DispatchRays`), builds, structure copies,
/// copies and clears after.
pub(super) const RT_AFTER: Global = Global {
    sync: [
        SYNC_COMPUTE_SHADING | SYNC_RTAS,
        SYNC_ALL_SHADING | SYNC_CLEAR_UNORDERED_ACCESS_VIEW | SYNC_COPY | SYNC_RTAS,
    ],
    access: [
        ACCESS_UNORDERED_ACCESS | ACCESS_RTAS_WRITE,
        ACCESS_SHADER_RESOURCE
            | ACCESS_UNORDERED_ACCESS
            | ACCESS_COPY_SOURCE
            | ACCESS_COPY_DEST
            | ACCESS_RTAS_READ
            | ACCESS_RTAS_WRITE,
    ],
};

#[cfg(test)]
pub(super) const RT_WAITS: [Global; 3] = [RT_BEFORE, RT_BETWEEN, RT_AFTER];

/// Between two buffer copies in a row: what the first wrote or read, before;
/// the second after. What ran ahead of the first waits behind its own wait
/// ahead of it, which every copy after it stands behind too.
pub(super) const COPY_NEXT: Global = Global {
    sync: [SYNC_COPY, SYNC_COPY],
    access: [ACCESS_COPY_SOURCE | ACCESS_COPY_DEST, ACCESS_COPY_SOURCE | ACCESS_COPY_DEST],
};

/// Whether `a` in a `Barrier` call makes `b` in the same call needless:
/// every stage and access `b` orders, `a` orders.
///
/// Any access (COMMON) holds a named one only where its side's stages are
/// ALL: with fewer, NVIDIA's driver takes COMMON as no access (measured,
/// `Wait::global`). And never INDIRECT_ARGUMENT or INDEX_BUFFER, as
/// [`Global::subsumes`].
fn covers(a: Global, b: Global) -> bool {
    [0, 1].into_iter().all(|i| {
        stages(b.sync[i]) & !stages(a.sync[i]) == 0
            && match (a.access[i], b.access[i]) {
                (ACCESS_COMMON, ACCESS_COMMON) => true,
                (ACCESS_COMMON, named) => {
                    a.sync[i] & SYNC_ALL != 0 && named & (ACCESS_INDIRECT_ARGUMENT | ACCESS_INDEX_BUFFER) == 0
                }
                (_, ACCESS_COMMON) => false,
                (had, named) => named & !had == 0,
            }
    })
}

/// Whether `then`, recorded behind `first` in a `Barrier` call of its own,
/// orders more than the two do in one call: the barriers of one call are not
/// ordered among themselves, so where a stage that waits in `first` is
/// waited for in `then`, what is before `first` is before what follows
/// `then` only in two calls. None where no stage is in both. (ALL has none of
/// the builds' own, [`stages`]: a wait that builds alone wait for would make no
/// chain with it. Each of ours names shading as well.)
fn chained(first: Global, then: Global) -> Option<Global> {
    (stages(first.sync[1]) & stages(then.sync[0]) != 0)
        .then_some(Global { sync: [first.sync[0], then.sync[1]], access: [first.access[0], then.access[1]] })
}

/// Whether a title's texture barrier may wait for the next command, beside
/// others: it keeps the texture's bytes and the texture in use. One out of
/// or into the undefined layout, with no access on a side or with the
/// discard flag takes a texture into or out of memory it may share with
/// another (the title's alias pool): its order with the barrier of the other
/// texture, which it does not name, is that of the calls.
pub(super) fn plain(t: &Texture) -> bool {
    /// D3D12_BARRIER_SYNC_SPLIT.
    const SPLIT: u32 = 0x8000_0000;
    t.flags == 0
        && !t.layout.contains(&LAYOUT_UNDEFINED)
        && !t.access.contains(&ACCESS_NO_ACCESS)
        && t.sync.iter().all(|&s| s != SYNC_NONE && s & SPLIT == 0)
}

/// The graphics stages of ALL_SHADING, and the aggregates that hold them.
const DRAW_SHADERS: u32 = SYNC_VERTEX_SHADING | SYNC_PIXEL_SHADING;

/// The wait `sync` / `access` after a dispatch's writes (`before`: the stages
/// and accesses before), ahead of a dispatch: its compute part, with the
/// copies' kept, and the accesses put off for the draws' shaders. None where
/// it is another wait (other work before, a stage that is neither shader nor
/// copy after, any access after, or no shader but the dispatches').
fn dispatch_part(before: (u32, u32), sync: u32, access: u32) -> Option<(u32, u32)> {
    const SHADERS: u32 = SYNC_ALL_SHADING | SYNC_NON_PIXEL_SHADING | DRAW_SHADERS | SYNC_COMPUTE_SHADING;
    const READS: u32 = ACCESS_SHADER_RESOURCE | ACCESS_UNORDERED_ACCESS | ACCESS_CONSTANT_BUFFER;
    let put_off = access & !ACCESS_COPY_SOURCE;
    (before == (SYNC_COMPUTE_SHADING, ACCESS_UNORDERED_ACCESS)
        && sync & !(SHADERS | SYNC_COPY) == 0
        && stages(sync) & SYNC_COMPUTE_SHADING != 0
        && stages(sync) & DRAW_SHADERS != 0
        && put_off != ACCESS_COMMON
        && put_off & !READS == 0
        && (access & ACCESS_COPY_SOURCE == 0 || sync & SYNC_COPY != 0))
        .then_some((SYNC_COMPUTE_SHADING | (sync & SYNC_COPY), put_off))
}

/// Whether a barrier with `sync` before stands behind the draws' shaders and
/// not behind the dispatches: it is then in turn behind a wait put off for
/// the draws, which must be recorded ahead of it. One that waits for the
/// dispatches too is behind the compute part of that wait, recorded already.
fn behind_draws(sync: u32) -> bool {
    stages(sync) & DRAW_SHADERS != 0 && stages(sync) & SYNC_COMPUTE_SHADING == 0
}

/// Adds `g` to `globals` unless one of them covers it; those it covers go.
fn add(globals: &mut Vec<Global>, g: Global) {
    if !globals.iter().any(|&had| covers(had, g)) {
        globals.retain(|&had| !covers(g, had));
        globals.push(g);
    }
}

/// With `LEONIDA_DEEP_BARRIERS`, since the start: the title's barrier calls,
/// those made one with the call before, the texture barriers left out, and
/// those given one stage before ([`super::refine`]).
static TITLE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
const CALLS: usize = 0;
const JOINED: usize = 1;
const LEFT_OUT: usize = 2;
const NARROWED: usize = 3;

/// Counts a title call of which `refine` left out and narrowed that many
/// texture barriers, and says the counts now and then.
pub(super) fn title_call([left_out, narrowed]: [u32; 2]) {
    let calls = TITLE[CALLS].fetch_add(1, Ordering::Relaxed) + 1;
    for (what, n) in [(LEFT_OUT, left_out), (NARROWED, narrowed)] {
        if n > 0 {
            TITLE[what].fetch_add(u64::from(n), Ordering::Relaxed);
        }
    }
    if calls.is_power_of_two() && calls >= 1 << 12 {
        let [joined, left_out, narrowed] = [JOINED, LEFT_OUT, NARROWED].map(|w| TITLE[w].load(Ordering::Relaxed));
        tracing::info!(
            calls,
            joined,
            left_out,
            narrowed,
            "barriers: title calls, those made one with the call before, and texture barriers left out or narrowed \
             (LEONIDA_DEEP_BARRIERS)"
        );
    }
}

/// The barriers a list owes.
#[derive(Default)]
pub(super) struct Pending {
    /// The title's barriers since the last command, as one call.
    globals: Vec<Global>,
    textures: Vec<Texture>,
    /// The wait behind a buffer copy, the last command.
    copied: Option<Global>,
    /// What the draws' shaders may read of dispatches' writes whose wait was
    /// recorded for dispatches alone ([`Pending::settle_for_dispatch`]):
    /// accesses, 0 for none. Older than everything else owed.
    draws: u32,
    /// [`RT_AFTER`], behind batches of one level (true: top levels) since
    /// the last barrier.
    rt: Option<bool>,
    /// The memory those batches write, and the structures their copies
    /// read: `[from, to)`, sorted, none touching another.
    rt_ranges: Vec<(u64, u64)>,
}

impl Pending {
    /// Forgets everything owed (the list starts anew).
    fn clear(&mut self) {
        self.globals.clear();
        self.textures.clear();
        self.copied = None;
        self.draws = 0;
        self.rt = None;
        self.rt_ranges.clear();
    }

    /// Takes the wait behind a copy where it is all that is owed: the next
    /// copy waits for the last one alone ([`COPY_NEXT`]).
    fn next_copy(&mut self) -> bool {
        self.rt.is_none() && self.draws == 0 && self.globals.is_empty() && self.textures.is_empty() && self.copied.take().is_some()
    }

    /// Whether the barriers of a title call may join what is owed, in one
    /// `Barrier` call, and order all the two calls would: each order that
    /// only the two in turn give ([`chained`]) is one of the joined call's
    /// too, and no texture is named twice.
    fn joins(&self, globals: &[Global], textures: &[Texture]) -> bool {
        let owed = || self.rt.map(|_| RT_AFTER).into_iter().chain(self.copied).chain(self.globals.iter().copied());
        let full = |g: Global| g.sync[0] & g.sync[1] & SYNC_ALL != 0;
        if self.draws != 0
            && (globals.iter().any(|g| behind_draws(g.sync[0])) || textures.iter().any(|t| behind_draws(t.sync[0])))
        {
            return false;
        }
        owed().all(|first| {
            globals.iter().filter_map(|&then| chained(first, then)).all(|both| {
                owed().chain(globals.iter().copied()).any(|one| covers(one, both))
            }) && (textures.is_empty() || !full(first))
        }) && !textures.iter().any(|t| self.textures.iter().any(|had| had.resource == t.resource))
    }

    /// Adds a title call to what is owed (behind [`Pending::joins`], or with
    /// nothing owed).
    fn join(&mut self, globals: &[Global], textures: &[Texture]) {
        for &g in globals {
            add(&mut self.globals, g);
        }
        self.textures.extend_from_slice(textures);
    }

    /// Whether a batch of level `top` over `ranges` may run beside those
    /// before it, with no wait; its ranges are then added to theirs.
    fn rt_joins(&mut self, ranges: &[(u64, u64)], top: bool) -> bool {
        if self.rt != Some(top)
            || self.copied.is_some()
            || self.draws != 0
            || !(self.globals.is_empty() && self.textures.is_empty())
            || ranges_meet(&self.rt_ranges, ranges)
        {
            return false;
        }
        merge_ranges(&mut self.rt_ranges, ranges);
        true
    }

    /// A batch of level `top` over `ranges` was recorded: the wait behind it
    /// is owed.
    fn rt_owes(&mut self, ranges: &[(u64, u64)], top: bool) {
        if self.rt.is_none() {
            self.rt_ranges.clear();
            merge_ranges(&mut self.rt_ranges, ranges);
            self.rt = Some(top);
        }
    }

    /// Gives everything owed to `emit`, a call of it for each `Barrier`
    /// call, in order.
    fn settle(&mut self, emit: &mut dyn FnMut(&[Global], &[Texture])) {
        self.gather();
        let draws = std::mem::take(&mut self.draws);
        if draws != 0 {
            add(
                &mut self.globals,
                Global { sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING], access: [ACCESS_UNORDERED_ACCESS, draws] },
            );
        }
        if !(self.globals.is_empty() && self.textures.is_empty()) {
            emit(&self.globals, &self.textures);
        }
        self.globals.clear();
        self.textures.clear();
    }

    /// [`Pending::settle`] ahead of a dispatch: a wait for a dispatch's
    /// writes is recorded for dispatches (and copies) alone, and the part for
    /// the draws' shaders stays owed ([`Pending::draws`]), to be recorded
    /// once, behind the dispatches in a row, ahead of the first command that
    /// is none.
    ///
    /// Nothing is lost on the way: the part put off has the dispatches'
    /// writes before, as the whole had, so a draw waits for all of them;
    /// a texture's change of layout ends before the dispatches' stage, which
    /// the part put off waits for in turn; and a barrier that stands behind
    /// the draws' shaders alone has the part recorded ahead of it
    /// ([`behind_draws`]). Whether anything is still owed.
    fn settle_for_dispatch(&mut self, emit: &mut dyn FnMut(&[Global], &[Texture])) -> bool {
        self.gather();
        for g in &mut self.globals {
            if let Some((sync, put_off)) = dispatch_part((g.sync[0], g.access[0]), g.sync[1], g.access[1]) {
                g.sync[1] = sync;
                self.draws |= put_off;
            }
        }
        for t in &mut self.textures {
            if let Some((sync, put_off)) = dispatch_part((t.sync[0], t.access[0]), t.sync[1], t.access[1]) {
                t.sync[1] = sync;
                self.draws |= put_off;
            }
        }
        if !(self.globals.is_empty() && self.textures.is_empty()) {
            emit(&self.globals, &self.textures);
        }
        self.globals.clear();
        self.textures.clear();
        self.draws != 0
    }

    /// Makes the waits behind builds and behind a copy part of the call owed.
    fn gather(&mut self) {
        if self.rt.take().is_some() {
            self.rt_ranges.clear();
            add(&mut self.globals, RT_AFTER);
        }
        if let Some(copied) = self.copied.take() {
            add(&mut self.globals, copied);
        }
    }
}

/// Whether one of `ranges` meets one of `held` (sorted, none touching
/// another).
fn ranges_meet(held: &[(u64, u64)], ranges: &[(u64, u64)]) -> bool {
    ranges.iter().any(|&(from, to)| {
        // The last of `held` that starts below `to` is the one that reaches
        // highest of those.
        let at = held.partition_point(|&(start, _)| start < to);
        from < to && at > 0 && held[at - 1].1 > from
    })
}

/// Adds `ranges` to `held`, kept sorted with touching ones made one.
fn merge_ranges(held: &mut Vec<(u64, u64)>, ranges: &[(u64, u64)]) {
    held.extend(ranges.iter().copied().filter(|&(from, to)| from < to));
    if held.len() < 2 {
        return;
    }
    held.sort_unstable();
    let mut kept = 0;
    for i in 1..held.len() {
        let (from, to) = held[i];
        if from <= held[kept].1 {
            held[kept].1 = held[kept].1.max(to);
        } else {
            kept += 1;
            held[kept] = (from, to);
        }
    }
    held.truncate(kept + 1);
}

/// The D3D12 command list of a [`HostList`], with the barriers it owes (the
/// module's notes). Used by the thread that records the list, or with the
/// list closed, when it owes nothing ([`Recorder::deref`] has recorded all of
/// it ahead of `Close`).
pub(crate) struct Recorder {
    raw: ID3D12GraphicsCommandList,
    /// The same list, for its `Barrier`: cast once when the list is made.
    list7: ID3D12GraphicsCommandList7,
    /// Whether `pending` holds anything: the only thing looked at on the way
    /// to a command while nothing is.
    armed: AtomicBool,
    pending: Mutex<Pending>,
    /// Where the card writes the program it goes on with, for the report on a lost device (`crate::standing`); 0 on a
    /// list with no mark.
    program_at: AtomicU64,
    /// What a list with a mark asked of the card, for that report (`crate::stoodin`).
    asked: crate::stoodin::Asked,
    /// What notes the calls on a list of the title's for a thread of ours
    /// (`LEONIDA_DEFERRED_RECORD`); none on any other, or with the switch off.
    stream: Option<Arc<Stream>>,
    /// What takes a mesh pipeline's place on the list (`crate::meshrest`);
    /// none on every card but Intel's, and then `mesh` stays [`NO_MESH`].
    rest: Option<ID3D12PipelineState>,
    /// Whether a mesh pipeline is the list's, and on it or taken off.
    mesh: AtomicU8,
    /// That mesh pipeline.
    mesh_pipeline: Mutex<Option<ID3D12PipelineState>>,
    /// Whether the pairs of `twins` still are equal ([`EQUAL`]), and whether
    /// those of them that are held are ([`HELD`]): any command that may write a
    /// texture ends both ([`Recorder::textures_written`]), a draw or dispatch of
    /// the title's the first alone ([`Recorder::twins_held_on`]).
    equal: AtomicU8,
    /// The depth textures and twins the list's copies made equal (`super::twins`).
    twins: Mutex<TwinSyncTracker>,
    /// Whether `due` holds anything that the next command that may touch a texture
    /// has recorded ([`Recorder::textures_written`]).
    twin_due: AtomicBool,
    /// The copies into depth textures' twins the list owes (`super::duetwins`).
    due: Mutex<Vec<Due>>,
    /// What was recorded since the list was opened takes so much of its memory ([`weight`]): on every card, for the report on a
    /// lost one ([`Recorder::said`]).
    weight: AtomicU32,
}

/// [`Recorder::equal`]: every pair of [`Recorder::twins`] is equal.
const EQUAL: u8 = 1;
/// [`Recorder::equal`]: the held pairs of [`Recorder::twins`] are equal
/// (`super::twins`, `LEONIDA_TWIN_READ_HOLD`), whatever the others are.
const HELD: u8 = 2;

/// [`Recorder::mesh`]: the pipeline last set is no mesh pipeline, or the list
/// has no [`Recorder::rest`].
const NO_MESH: u8 = 0;
/// It is one, and on the list.
const MESH_ON: u8 = 1;
/// It is one, and [`Recorder::rest`] is on the list in its place.
const MESH_OFF: u8 = 2;

/// The D3D12 list with nothing owed: what is owed is recorded first, and
/// calls are made directly from here.
impl Deref for Recorder {
    type Target = ID3D12GraphicsCommandList;

    #[inline]
    #[track_caller]
    fn deref(&self) -> &ID3D12GraphicsCommandList {
        self.settle();
        self.raw()
    }
}

/// With nothing owed: the thread at work on the list, if any, is waited for
/// before the list goes.
impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(stream) = &self.stream {
            stream.let_go();
        }
    }
}

/// Calls passed on with nothing recorded ahead of them (they only set
/// state), or noted as the command given (`|chunk|` copies arrays in).
macro_rules! state {
    ($($name:ident($($arg:ident: $kind:ty),*) => |$chunk:ident| $command:expr;)*) => {
        $(
            #[inline]
            pub(crate) unsafe fn $name(&self, $($arg: $kind),*) {
                if self.note(|$chunk| $command) {
                    return;
                }
                // SAFETY: the caller's.
                unsafe { self.raw.$name($($arg),*) }
            }
        )*
    };
}

/// Calls that record work: what is owed goes first, and no mesh pipeline stays
/// on the list ([`Recorder::leave_mesh`]).
macro_rules! work {
    ($($name:ident($($arg:ident: $kind:ty),*) => |$chunk:ident| $command:expr;)*) => {
        $(
            #[inline]
            pub(crate) unsafe fn $name(&self, $($arg: $kind),*) {
                self.settle();
                self.leave_mesh();
                self.textures_written();
                self.weighs(weight::of(stringify!($name)));
                if self.note(|$chunk| $command) {
                    return;
                }
                // SAFETY: the caller's.
                unsafe { self.raw.$name($($arg),*) }
            }
        )*
    };
}

/// What a command takes of its list's memory, in units of 256 bytes (`crate::list`, where long lists are cut for an Intel
/// card). Intel's driver was asked, on the graphics of a Core Ultra 100, how much of each kind goes into the first 64 KiB of a
/// list: 264 dispatches and more, 40 to 44 copies or clears, 148 ray-tracing builds, 76 mesh dispatches with the plain pipeline
/// behind each; and only 17 clears with such a dispatch behind each, for what follows a copy or a clear says everything anew.
/// Each has some room here, as the title's pipelines set more than those of the measurement.
pub(crate) mod weight {
    /// A draw or a dispatch.
    pub(crate) const WORK: u32 = 4;
    /// A copy, a clear or a resolve, and what the work behind it says anew.
    pub(crate) const COPY: u32 = 10;
    /// A mesh dispatch. More than was measured of one behind another with the same pipeline: counted as [`WORK`] (in 2.2.5) a B570 was lost
    /// in lists of such alone, in two routes of five where 40 went into one, and in none of fifteen where 20 did.
    pub(crate) const MESH: u32 = 12;
    /// A mesh pipeline put on the list.
    pub(crate) const MESH_PIPELINE: u32 = 4;

    /// That of a mesh dispatch, [`MESH`] or what `LEONIDA_LIST_CUT_MESH_AGAIN` says: 4 is what it was in 2.2.5, for a run beside one with the new weight.
    pub(crate) fn mesh() -> u32 {
        static UNITS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *UNITS.get_or_init(|| mesh_for(std::env::var("LEONIDA_LIST_CUT_MESH_AGAIN").ok().as_deref()))
    }

    pub(crate) fn mesh_for(asked: Option<&str>) -> u32 {
        asked.and_then(|v| v.trim().parse().ok()).filter(|n| (WORK..=MESH + MESH_PIPELINE).contains(n)).unwrap_or(MESH)
    }
    /// A ray-tracing build.
    pub(crate) const BUILD: u32 = 4;

    /// What an indirect call of up to `most` takes beside what one of a single dispatch, or mesh dispatch, does. The driver keeps room for
    /// all it might be asked for, however few the card then finds: 15 KiB were measured for up to 64 dispatches, 2 and 21 KiB for up to 64
    /// and 1024 mesh dispatches (and more of each where a list begins). Draws were not measured, and count as dispatches.
    pub(crate) const fn further(mesh: bool, most: u32) -> u32 {
        let further = most.saturating_sub(1);
        if mesh { further.div_ceil(8) } else { further }
    }

    /// That of the method `name`.
    #[inline(always)]
    pub(super) const fn of(name: &str) -> u32 {
        match name.as_bytes() {
            [b'D', b'r', b'a', b'w', ..] => WORK,
            [b'C', b'o', b'p', b'y', ..] => COPY,
            b"ResolveSubresource" => COPY,
            _ => 0,
        }
    }
}

/// The calls of a compute pass of ours, for code that records one into a
/// list of the title's or one of ours.
pub(crate) trait ComputePass {
    /// # Safety
    /// As `ID3D12GraphicsCommandList`'s methods of these names.
    unsafe fn bind_pass(&self, root: &ID3D12RootSignature, pipeline: &ID3D12PipelineState);
    /// # Safety
    /// As above.
    unsafe fn pass_srv(&self, param: u32, address: u64);
    /// # Safety
    /// As above.
    unsafe fn pass_uav(&self, param: u32, address: u64);
    /// # Safety
    /// As above.
    unsafe fn pass_constants(&self, param: u32, values: &[u32]);
    /// # Safety
    /// As above.
    unsafe fn pass_dispatch(&self, x: u32, y: u32, z: u32);
}

macro_rules! compute_pass {
    ($($list:ty),*) => {
        $(
            impl ComputePass for $list {
                unsafe fn bind_pass(&self, root: &ID3D12RootSignature, pipeline: &ID3D12PipelineState) {
                    // SAFETY: the caller's.
                    unsafe {
                        self.SetComputeRootSignature(root);
                        self.SetPipelineState(pipeline);
                    }
                }
                unsafe fn pass_srv(&self, param: u32, address: u64) {
                    // SAFETY: the caller's.
                    unsafe { self.SetComputeRootShaderResourceView(param, address) }
                }
                unsafe fn pass_uav(&self, param: u32, address: u64) {
                    // SAFETY: the caller's.
                    unsafe { self.SetComputeRootUnorderedAccessView(param, address) }
                }
                unsafe fn pass_constants(&self, param: u32, values: &[u32]) {
                    // SAFETY: the caller's.
                    unsafe { self.SetComputeRoot32BitConstants(param, values.len() as u32, values.as_ptr().cast(), 0) }
                }
                unsafe fn pass_dispatch(&self, x: u32, y: u32, z: u32) {
                    // SAFETY: the caller's.
                    unsafe { self.Dispatch(x, y, z) }
                }
            }
        )*
    };
}
compute_pass!(ID3D12GraphicsCommandList, Recorder);

/// The calls that take a list's timestamps (`crate::cardzones`). They order
/// nothing: what a recorder owes stays owed.
pub(crate) trait Stamped {
    /// # Safety
    /// An open list; `index` is in `heap`.
    unsafe fn stamp(&self, heap: &ID3D12QueryHeap, index: u32);
    /// # Safety
    /// An open list; the first `count` stamps were taken, and fit in `to` at `at`.
    unsafe fn stamps_out(&self, heap: &ID3D12QueryHeap, count: u32, to: &ID3D12Resource, at: u64);
}

impl Stamped for ID3D12GraphicsCommandList {
    unsafe fn stamp(&self, heap: &ID3D12QueryHeap, index: u32) {
        // SAFETY: the caller's.
        unsafe { self.EndQuery(heap, D3D12_QUERY_TYPE_TIMESTAMP, index) }
    }
    unsafe fn stamps_out(&self, heap: &ID3D12QueryHeap, count: u32, to: &ID3D12Resource, at: u64) {
        // SAFETY: the caller's.
        unsafe { self.ResolveQueryData(heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, count, to, at) }
    }
}

impl Stamped for Recorder {
    unsafe fn stamp(&self, heap: &ID3D12QueryHeap, index: u32) {
        if !self.note(|_| Command::QueryEnd(heap.clone(), D3D12_QUERY_TYPE_TIMESTAMP, index)) {
            // SAFETY: the caller's.
            unsafe { self.raw.stamp(heap, index) }
        }
    }
    unsafe fn stamps_out(&self, heap: &ID3D12QueryHeap, count: u32, to: &ID3D12Resource, at: u64) {
        if !self.note(|_| Command::QueryResolve {
            heap: heap.clone(),
            kind: D3D12_QUERY_TYPE_TIMESTAMP,
            first: 0,
            count,
            to: to.clone(),
            at,
        }) {
            // SAFETY: the caller's.
            unsafe { self.raw.stamps_out(heap, count, to, at) }
        }
    }
}

// SAFETY: the textures `pending` borrows are held by the list that owes the
// barriers until it is reset (`HostList::stated`), and it owes none by then;
// nothing else in it is tied to a thread.
unsafe impl Send for Pending {}

impl Recorder {
    pub(crate) fn new(raw: ID3D12GraphicsCommandList, list7: ID3D12GraphicsCommandList7) -> Recorder {
        crate::standing::made(&list7);
        Recorder {
            raw,
            list7,
            armed: AtomicBool::new(false),
            pending: Mutex::default(),
            program_at: AtomicU64::new(0),
            asked: crate::stoodin::Asked::default(),
            stream: None,
            rest: crate::meshrest::pipeline(),
            mesh: AtomicU8::new(NO_MESH),
            mesh_pipeline: Mutex::default(),
            equal: AtomicU8::new(0),
            twins: Mutex::default(),
            twin_due: AtomicBool::new(false),
            due: Mutex::default(),
            weight: AtomicU32::new(0),
        }
    }

    /// Whether [`Recorder::weight`] has a say in where the list is cut (`crate::list`): on Intel cards.
    pub(crate) fn is_weighed(&self) -> bool {
        self.rest.is_some()
    }

    /// For a test: the list as on an Intel card, or as on another. (The list itself stands in for the plain pipeline: only
    /// held, never bound.)
    #[cfg(test)]
    pub(crate) fn as_on_intel(&mut self, intel: bool) {
        let itself = self.list7.as_raw();
        // SAFETY: a live object, and only the methods of `IUnknown` are called on it.
        let plain = unsafe { ID3D12PipelineState::from_raw_borrowed(&itself) }.cloned();
        self.rest = plain.filter(|_| intel);
    }

    /// Commands of so much weight are recorded, by whoever does not go through a method here that says so.
    #[inline]
    pub(crate) fn weighs(&self, units: u32) {
        if units != 0 {
            // (One thread records a list.)
            self.weight.store(self.weight.load(Ordering::Relaxed).saturating_add(units), Ordering::Relaxed);
        }
    }

    /// The weight since the list was opened.
    pub(crate) fn weight(&self) -> u32 {
        self.weight.load(Ordering::Relaxed)
    }

    /// The list is one of the title's: with `LEONIDA_DEFERRED_RECORD`, its
    /// calls are noted each time it is opened ([`Recorder::opened`]), from now
    /// if it `is_open`.
    pub(crate) fn defer(&mut self, is_open: bool) {
        if deferrec::on() && self.stream.is_none() {
            self.defer_always();
            if is_open {
                self.opened();
            }
        }
    }

    fn defer_always(&mut self) {
        self.stream = Some(Stream::new(self.list7.clone()));
    }

    /// The list was opened.
    pub(crate) fn opened(&self) {
        self.weight.store(0, Ordering::Relaxed);
        let marked = crate::standing::begins(&self.list7);
        self.program_at.store(marked, Ordering::Relaxed);
        if marked != 0 {
            self.asked.opens(crate::frame::current());
        }
        if let Some(stream) = &self.stream {
            stream.begin();
        }
    }

    /// The list goes on with the program `name`: noted by the card on a list with marks, and nothing but a look at one
    /// number on any other.
    #[inline]
    pub(crate) fn goes_on_with(&self, name: &str) {
        let Some(mark) = crate::standing::program(self.program_at.load(Ordering::Relaxed), name) else { return };
        // (Not behind a mesh pipeline, as any command but state: an Arc stopped there, `crate::meshrest`.)
        self.leave_mesh();
        if !self.note(|_| Command::GoesOn(mark)) {
            crate::standing::goes_on(&self.list7, mark);
        }
    }

    /// An upscaler's library records its work into the list next, used directly by then ([`Recorder::section`]): `name` is
    /// noted by the card on a list with marks. What comes back goes to [`Recorder::upscaled`] right behind the library's call.
    pub(crate) fn upscales(&self, name: &'static str) -> Option<crate::standing::Upscale> {
        if self.program_at.load(Ordering::Relaxed) == 0 || self.noting() {
            return None;
        }
        self.leave_mesh();
        crate::standing::upscales(&self.list7, name)
    }

    /// The library has recorded all its work.
    pub(crate) fn upscaled(&self, work: Option<crate::standing::Upscale>) {
        if let Some(work) = work {
            crate::standing::upscaled(&self.list7, work);
        }
    }

    /// Notes a call for a thread of ours; false where the caller makes it.
    #[inline]
    fn note(&self, make: impl FnOnce(&mut Chunk) -> Command) -> bool {
        match &self.stream {
            Some(stream) => stream.note(make),
            None => false,
        }
    }

    /// Whether calls are noted now.
    pub(crate) fn noting(&self) -> bool {
        self.stream.as_ref().is_some_and(|s| s.noting())
    }

    /// The list itself is needed for a while, through here or by what
    /// [`Recorder::raw`] gives, which is not kept behind what this returns
    /// ([`Stream::pause`]).
    #[track_caller]
    pub(crate) fn section(&self) -> Option<deferrec::Section> {
        let site = Location::caller();
        self.stream.as_ref().and_then(|s| s.pause(site))
    }

    /// Closes the list: what is owed, what is noted, then `Close`. Noted too
    /// where calls are (`closer` then gives what is dropped behind the real
    /// close, and true comes back); a failure is told by
    /// [`Recorder::finished`].
    pub(crate) fn close(&self, closer: impl FnOnce() -> Option<crate::allocators::Closer>) -> windows::core::Result<bool> {
        // (Behind the close the title's next list knows of none.)
        if self.owes_twins() {
            self.give_twins();
        }
        self.settle();
        self.leave_mesh();
        if let Some(stream) = &self.stream {
            if stream.closes_later() {
                stream.close(closer());
                return Ok(true);
            }
            self.joined(stream.join());
        }
        crate::standing::ends(&self.list7);
        // SAFETY: our open list, with nothing left to make.
        unsafe { self.raw.Close() }.map(|()| false)
    }

    /// Returns once every command and the close are made; ends the run where
    /// that failed.
    pub(crate) fn finished(&self) {
        if let Some(stream) = &self.stream {
            self.joined(stream.join());
        }
    }

    fn joined(&self, result: Result<(), deferrec::Broken>) {
        match result {
            Ok(()) => {}
            Err(deferrec::Broken::Close(e)) => crate::host::fail(format_args!(
                "a host command list did not close ({e}): a command recorded into it was invalid"
            )),
            Err(deferrec::Broken::Panicked) => {
                crate::host::fail(format_args!("a thread recording a host command list for the title panicked"))
            }
        }
    }

    /// The closed list, to be sent.
    pub(crate) fn to_send(&self) -> Option<ID3D12CommandList> {
        self.finished();
        self.raw.cast().ok()
    }

    /// The list for its reset, its last recording cleared
    /// ([`Recorder::forget`]).
    pub(crate) fn to_reset(&self) -> &ID3D12GraphicsCommandList {
        &self.raw
    }

    /// The list's address, to tell it from others: asked with no wait, also
    /// by a report on a lost device.
    pub(crate) fn address(&self) -> usize {
        self.raw.as_raw() as usize
    }

    /// How the card stood to the list, for a report on a lost device ([`crate::standing`]).
    pub(crate) fn stood(&self) -> String {
        crate::standing::said(&self.list7)
    }

    /// [`Recorder::stood`] and how long the list is at least ([`weight`]), as words ahead of what it binds. An Intel card's driver
    /// goes wrong in long lists (`crate::list`): only the lengths tell whether the lists that cards are lost in are the long ones.
    /// Not counted: what an upscaler's library records, what goes past the methods here ([`Recorder::raw`]: the layer's dispatches
    /// for ray structures, one for each geometry of a build, and the copies of structures), a resolve of a part, and barriers.
    pub(crate) fn said(&self) -> String {
        format!("{}at least {} units long, ", self.stood(), self.weight())
    }

    /// The mark of the list as it is recorded now, for who tells of it when the list is not at hand ([`crate::standing::told`]).
    pub(crate) fn mark(&self) -> Option<crate::standing::Mark> {
        crate::standing::mark(&self.list7)
    }

    /// The same as it is, with whether all before the list was done where that was asked for.
    pub(crate) fn stood_as(&self) -> Option<(crate::standing::Stood, Option<bool>)> {
        crate::standing::stood(&self.list7)
    }

    /// A direct mesh draw of `groups` groups was asked for, with the host pipeline at `pipeline` called `name`: kept for that
    /// report on a list with marks ([`crate::stoodin`]), and nothing but a look at one number on any other.
    #[inline]
    pub(crate) fn asks_groups(&self, pipeline: usize, groups: u32, name: impl FnOnce() -> String) {
        if self.program_at.load(Ordering::Relaxed) != 0 {
            self.asked.draws(pipeline, groups, name);
        }
    }

    /// What the list, that binds `names`, asked of the card, where the card had begun it and not finished it.
    pub(crate) fn asked_in(&self, names: &std::collections::BTreeSet<String>) -> Option<String> {
        crate::standing::stands_in(&self.list7).then(|| self.asked.said(names))
    }

    /// Commands of the closed list no thread has begun on.
    pub(crate) fn waiting(&self) -> usize {
        self.stream.as_ref().map_or(0, |s| s.waiting())
    }

    /// Makes them here.
    pub(crate) fn help(&self) {
        if let Some(stream) = &self.stream {
            stream.help();
        }
    }

    /// The D3D12 list as it is, whatever is owed: for code between
    /// [`Recorder::rt_batch`] and [`Recorder::rt_batch_done`]. Calls are made
    /// directly from here, or until the [`Recorder::section`] around ends.
    #[inline]
    #[track_caller]
    pub(crate) fn raw(&self) -> &ID3D12GraphicsCommandList {
        self.leave_mesh();
        self.textures_written();
        if let Some(stream) = &self.stream {
            stream.native(Location::caller());
        }
        &self.raw
    }

    /// One `Barrier` call, made or noted.
    fn emit(&self, globals: &[Global], textures: &[Texture]) {
        self.leave_mesh();
        self.discarded(textures);
        let noted = self.note(|_| match (globals, textures) {
            ([one], []) => Command::Global(*one),
            _ => Command::Barriers(Box::new(deferrec::Enhanced::new(globals, textures))),
        });
        if !noted {
            record(&self.list7, globals, textures);
        }
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets what is owed: the list is opened anew, and nothing recorded
    /// before counts.
    pub(crate) fn forget(&self) {
        if self.armed.swap(false, Ordering::Relaxed) {
            self.pending().clear();
        }
        if self.twin_due.swap(false, Ordering::Relaxed) {
            self.dues().clear();
        }
        self.no_mesh();
        self.textures_written();
        if let Some(stream) = &self.stream {
            self.joined(stream.clear());
        }
    }

    /// Binds a pipeline, whatever it is of.
    #[inline]
    unsafe fn set_pipeline(&self, pipeline: &ID3D12PipelineState) {
        if !self.note(|_| Command::Pipeline(pipeline.clone())) {
            // SAFETY: the caller's.
            unsafe { self.raw.SetPipelineState(pipeline) }
        }
    }

    /// `SetPipelineState` for any pipeline but a mesh one.
    #[inline]
    pub(crate) unsafe fn SetPipelineState(&self, pipeline: &ID3D12PipelineState) {
        self.no_mesh();
        // SAFETY: the caller's.
        unsafe { self.set_pipeline(pipeline) }
    }

    /// `SetPipelineState` for a mesh pipeline: on a list with a
    /// [`Recorder::rest`] it is on the list for its own dispatches alone.
    #[inline]
    pub(crate) unsafe fn set_mesh_pipeline(&self, pipeline: &ID3D12PipelineState) {
        // SAFETY: the caller's.
        unsafe { self.set_pipeline(pipeline) }
        self.weighs(weight::MESH_PIPELINE);
        if self.rest.is_some() {
            *self.mesh_pipeline.lock().unwrap_or_else(|e| e.into_inner()) = Some(pipeline.clone());
            self.mesh.store(MESH_ON, Ordering::Relaxed);
            crate::meshrest::bound();
        }
    }

    /// The pipeline the list has is no mesh pipeline from here on.
    #[inline]
    fn no_mesh(&self) {
        if self.mesh.load(Ordering::Relaxed) != NO_MESH {
            self.mesh.store(NO_MESH, Ordering::Relaxed);
            *self.mesh_pipeline.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// Ahead of anything but state and a mesh pipeline's own dispatches: a mesh
    /// pipeline on the list is taken off it. Nothing on a list with no
    /// [`Recorder::rest`].
    #[inline]
    fn leave_mesh(&self) {
        if self.mesh.load(Ordering::Relaxed) == MESH_ON {
            self.take_mesh_off();
        }
    }

    #[cold]
    fn take_mesh_off(&self) {
        if let Some(rest) = &self.rest {
            self.mesh.store(MESH_OFF, Ordering::Relaxed);
            // SAFETY: an open list, as for the call that follows; the pipeline lives with the list.
            unsafe { self.set_pipeline(rest) };
            crate::meshrest::rested();
        }
    }

    /// Ahead of a mesh pipeline's dispatch, with nothing left to record before
    /// it: the pipeline is put back on the list where it was taken off.
    #[inline]
    fn back_to_mesh(&self) {
        if self.mesh.load(Ordering::Relaxed) == MESH_OFF {
            let pipeline = self.mesh_pipeline.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(pipeline) = pipeline {
                self.mesh.store(MESH_ON, Ordering::Relaxed);
                self.weighs(weight::MESH_PIPELINE);
                // SAFETY: as `take_mesh_off`.
                unsafe { self.set_pipeline(&pipeline) };
            }
        }
    }

    /// Ahead of a mesh pipeline's own work: all that is still to be recorded for it, then the pipeline. The copies into
    /// depth textures' twins (`super::duetwins`) are commands, which take the pipeline off the list: behind it, they left
    /// the dispatch with the plain one.
    #[inline]
    fn before_mesh(&self) {
        self.textures_written();
        self.settle();
        self.back_to_mesh();
    }

    /// Ahead of an indirect execution of mesh dispatches, which looks to
    /// [`Recorder::ExecuteIndirect`] as any other: what is owed is recorded, and
    /// the mesh pipeline is on the list. That one counts it as a plain dispatch: what a mesh dispatch takes
    /// more ([`weight::mesh`]) is counted here.
    #[inline]
    pub(crate) fn before_mesh_indirect(&self) {
        self.before_mesh();
        self.weighs(weight::mesh() - weight::WORK);
    }

    /// With a mesh pipeline on the list ([`Recorder::before_mesh_indirect`]) it
    /// is that pipeline's own, and the pipeline stays.
    #[inline]
    pub(crate) unsafe fn ExecuteIndirect(
        &self,
        signature: &ID3D12CommandSignature,
        most: u32,
        args: &ID3D12Resource,
        at: u64,
        count: Option<&ID3D12Resource>,
        count_at: u64,
    ) {
        self.settle();
        self.textures_written();
        self.weighs(weight::WORK);
        let noted = self.note(|_| Command::Indirect {
            signature: signature.clone(),
            most,
            args: args.clone(),
            at,
            count: count.cloned(),
            count_at,
        });
        if !noted {
            // SAFETY: the caller's.
            unsafe { self.raw.ExecuteIndirect(signature, most, args, at, count, count_at) }
        }
    }

    /// A command that may write a texture is recorded: no depth texture is known
    /// to equal its twin from here (`super::twins`).
    #[inline]
    pub(super) fn textures_written(&self) {
        if self.twin_due.load(Ordering::Relaxed) {
            self.give_twins();
        }
        if self.equal.load(Ordering::Relaxed) != 0 {
            self.equal.store(0, Ordering::Relaxed);
        }
    }

    /// Owes a copy into a depth texture's twin (`super::duetwins`).
    pub(super) fn owe_twin(&self, due: Due) {
        self.dues().push(due);
        self.twin_due.store(true, Ordering::Relaxed);
    }

    fn dues(&self) -> MutexGuard<'_, Vec<Due>> {
        self.due.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether a copy into a twin is owed.
    #[inline]
    pub(crate) fn owes_twins(&self) -> bool {
        self.twin_due.load(Ordering::Relaxed)
    }

    /// Whether the copy into `twin` is.
    pub(super) fn owes_twin(&self, twin: &Arc<crate::resource::Twin>) -> bool {
        self.owes_twins() && self.dues().iter().any(|due| due.is_of(twin))
    }

    /// Records every copy into a twin that is owed.
    #[cold]
    pub(crate) fn give_twins(&self) {
        self.settle_twins(|_| Step::Give);
    }

    /// Records, forgets or keeps each copy into a twin that is owed, as `step` says.
    #[cold]
    pub(super) fn settle_twins(&self, mut step: impl FnMut(&Due) -> Step) {
        // (The copies are commands themselves: none is owed while they are recorded.)
        self.twin_due.store(false, Ordering::Relaxed);
        let mut dues = std::mem::take(&mut *self.dues());
        let mut give = Vec::new();
        let mut at = 0;
        while let Some(due) = dues.get(at) {
            match step(due) {
                Step::Keep => at += 1,
                Step::Give => give.push(dues.remove(at)),
                Step::Drop => drop(dues.remove(at)),
            }
        }
        for due in give {
            due.give(self);
        }
        if !dues.is_empty() {
            *self.dues() = dues;
            self.twin_due.store(true, Ordering::Relaxed);
        }
    }

    /// Ahead of a command known to touch no twin a copy is owed to (an answer of
    /// `super::duetwins::ahead_of_dispatch`): none is recorded for it. Whether one is
    /// owed, for [`Recorder::twins_back`] behind the command.
    #[inline]
    pub(crate) fn twins_aside(&self) -> bool {
        self.twin_due.swap(false, Ordering::Relaxed)
    }

    /// Behind that command.
    #[inline]
    pub(crate) fn twins_back(&self, owed: bool) {
        if owed {
            self.twin_due.store(true, Ordering::Relaxed);
        }
    }

    /// The barriers `textures` are recorded, or put off: as for a write, where one of them
    /// leaves a texture with nothing known in it.
    #[inline]
    pub(super) fn discarded(&self, textures: &[Texture]) {
        if self.equal.load(Ordering::Relaxed) != 0 && textures.iter().any(super::discards) {
            self.textures_written();
        }
    }

    /// A call of the title's has the barriers `textures`: a held pair whose depth
    /// texture one of them names is held no longer, wherever that leaves it (it
    /// stays equal as the pairs that are not held do). Not for barriers of the
    /// layer's own, which say nothing of what the title may write, and not from
    /// [`Recorder::emit`]: it locks the pairs, which a copy between two has while
    /// it records.
    #[inline]
    pub(super) fn named(&self, textures: &[Texture]) {
        if self.twins_held() {
            self.let_go(textures);
        }
    }

    #[cold]
    fn let_go(&self, textures: &[Texture]) {
        let mut twins = self.twins();
        let mut any = false;
        for texture in textures {
            any |= twins.let_go(texture.resource as usize);
        }
        if any {
            self.twins_are(&twins);
        }
    }

    /// Runs `f`, whose commands write no texture: what was equal stays so.
    #[inline]
    pub(crate) fn keeping<R>(&self, f: impl FnOnce() -> R) -> R {
        let equal = self.equal.load(Ordering::Relaxed);
        let owed = self.twins_aside();
        let result = f();
        self.twins_back(owed);
        self.equal.store(equal, Ordering::Relaxed);
        result
    }

    /// Whether every pair of the list's is known to be equal here. Where not,
    /// the held ones may still be ([`Recorder::twins_held`]).
    #[inline]
    pub(crate) fn twins_equal(&self) -> bool {
        self.equal.load(Ordering::Relaxed) & EQUAL != 0
    }

    /// The commands since [`Recorder::twins_equal`] said so wrote no texture.
    #[inline]
    pub(crate) fn twins_kept(&self) {
        self.equal.fetch_or(EQUAL, Ordering::Relaxed);
    }

    /// Whether a held pair is known to be equal here (`super::twins`): asked
    /// ahead of a draw or dispatch of the title's.
    #[inline]
    pub(crate) fn twins_held(&self) -> bool {
        self.equal.load(Ordering::Relaxed) & HELD != 0
    }

    /// Since [`Recorder::twins_held`] said so, nothing was recorded but draws and
    /// dispatches of the title's, with its own shaders: the held pairs are still
    /// equal, and they alone.
    #[inline]
    pub(crate) fn twins_held_on(&self) {
        self.equal.fetch_or(HELD, Ordering::Relaxed);
    }

    /// Nothing is held from here: what follows may write what the title's
    /// barriers hold for reads (a shader of ours in place of the title's).
    #[inline]
    pub(crate) fn twins_let_go(&self) {
        if self.twins_held() {
            self.equal.fetch_and(!HELD, Ordering::Relaxed);
        }
    }

    /// The pairs that are equal at this point, to be looked at or changed;
    /// [`Recorder::twins_are`] follows a change.
    pub(crate) fn twins(&self) -> MutexGuard<'_, TwinSyncTracker> {
        let mut twins = self.twins.lock().unwrap_or_else(|e| e.into_inner());
        match self.equal.load(Ordering::Relaxed) {
            0 => twins.clear(),
            HELD => twins.keep_held(),
            EQUAL => twins.let_go_all(),
            _ => {}
        }
        twins
    }

    /// The pairs that are equal now, behind the commands that made them so.
    pub(crate) fn twins_are(&self, twins: &TwinSyncTracker) {
        let held = if twins.holds() { HELD } else { 0 };
        self.equal.store(if twins.is_empty() { 0 } else { EQUAL | held }, Ordering::Relaxed);
    }

    /// The title's command that follows writes the texture `raw`.
    #[inline]
    pub(crate) fn texture_written(&self, raw: usize) {
        if self.equal.load(Ordering::Relaxed) != 0 {
            let mut twins = self.twins();
            twins.invalidate_resource(raw);
            self.twins_are(&twins);
        }
    }

    /// The title's barriers left the subresources of `within` in a layout that
    /// holds reads alone: the pair that is equal there is held
    /// ([`TwinSyncTracker::hold`]).
    pub(crate) fn twins_hold(&self, within: super::twins::TwinSync) {
        if self.equal.load(Ordering::Relaxed) != 0 {
            let mut twins = self.twins();
            if twins.hold(within) {
                self.twins_are(&twins);
            }
        }
    }

    /// Records what is owed.
    #[inline]
    pub(crate) fn settle(&self) {
        if self.armed.load(Ordering::Relaxed) {
            self.settle_now();
        }
    }

    #[cold]
    fn settle_now(&self) {
        self.armed.store(false, Ordering::Relaxed);
        self.pending().settle(&mut |globals, textures| self.emit(globals, textures));
    }

    #[cold]
    fn settle_for_dispatch(&self) {
        let owes = self
            .pending()
            .settle_for_dispatch(&mut |globals, textures| self.emit(globals, textures));
        self.armed.store(owes, Ordering::Relaxed);
    }

    /// A dispatch, with what is owed recorded first; with
    /// `LEONIDA_DISPATCH_SCOPES`, for dispatches alone
    /// ([`Pending::settle_for_dispatch`]).
    #[inline]
    pub(crate) unsafe fn Dispatch(&self, x: u32, y: u32, z: u32) {
        self.leave_mesh();
        self.textures_written();
        if self.armed.load(Ordering::Relaxed) {
            if crate::perf_flags::dispatch_scopes() {
                self.settle_for_dispatch();
            } else {
                self.settle_now();
            }
        }
        self.weighs(weight::WORK);
        if self.note(|_| Command::Dispatch(x, y, z)) {
            return;
        }
        // SAFETY: the caller's.
        unsafe { self.raw.Dispatch(x, y, z) }
    }

    /// Records one `Barrier` call of `globals` and `textures` (not both
    /// empty), behind what is owed.
    pub(super) fn barrier(&self, globals: &[Global], textures: &[Texture]) {
        self.settle();
        self.emit(globals, textures);
    }

    /// [`Recorder::barrier`] of texture barriers of the layer's own alone
    /// (nothing for none).
    pub(crate) fn textures(&self, barriers: &[Texture]) {
        if !barriers.is_empty() {
            self.barrier(&[], barriers);
        }
    }

    /// A title's barrier call of `globals` and `textures` (not both empty):
    /// put off until the next command, to be one `Barrier` call with the
    /// others put off by then. Recorded behind what is owed where the two
    /// may not be one call ([`Pending::joins`]), and at once where a texture
    /// barrier is not [`plain`].
    pub(super) fn owe(&self, globals: &[Global], textures: &[Texture]) {
        self.discarded(textures);
        if !textures.iter().all(plain) {
            self.barrier(globals, textures);
            return;
        }
        if self.armed.load(Ordering::Relaxed) {
            if self.pending().joins(globals, textures) {
                TITLE[JOINED].fetch_add(1, Ordering::Relaxed);
            } else {
                self.settle();
            }
        }
        self.pending().join(globals, textures);
        self.armed.store(true, Ordering::Relaxed);
    }

    /// Behind a buffer copy, the wait `after` it: put off to the next
    /// command.
    pub(super) fn owe_copy(&self, after: Global) {
        self.settle();
        self.pending().copied = Some(after);
        self.armed.store(true, Ordering::Relaxed);
    }

    /// Ahead of a buffer copy that [`Recorder::owe_copy`] follows: whether
    /// the last command was such a copy, whose wait and this one's are then
    /// recorded as one ([`COPY_NEXT`]).
    ///
    /// The wait behind this copy stands for the first one's too: its stage
    /// before is every copy recorded by then.
    pub(super) fn next_copy(&self) -> bool {
        if !self.armed.load(Ordering::Relaxed) || !self.pending().next_copy() {
            return false;
        }
        self.armed.store(false, Ordering::Relaxed);
        self.emit(&[COPY_NEXT], &[]);
        true
    }

    /// Ahead of a batch of builds or structure copies of one level (`top`:
    /// top levels) that writes `ranges` (destinations, scratch memory,
    /// copies of positions; a structure copy's source too, which it reads):
    /// true where it may run beside the batches before it, with no wait;
    /// else what is owed is recorded, and the caller waits
    /// ([`Recorder::rt_before`]). [`Recorder::rt_batch_done`] follows the
    /// batch; between the two the list is used through [`Recorder::raw`].
    ///
    /// Beside means: since the wait ahead of the first of those batches
    /// ([`RT_BEFORE`]) nothing but batches of this level was recorded (any
    /// other command records what is owed on its way, [`Recorder::deref`]),
    /// and this one touches none of the memory they write. A top level reads
    /// the bottom levels, so the two levels never run beside each other.
    pub(crate) fn rt_batch(&self, ranges: &[(u64, u64)], top: bool) -> bool {
        if self.armed.load(Ordering::Relaxed) && self.pending().rt_joins(ranges, top) {
            return true;
        }
        self.settle();
        false
    }

    /// The batch announced by [`Recorder::rt_batch`] is recorded: the wait
    /// behind it is put off ([`RT_AFTER`]).
    pub(crate) fn rt_batch_done(&self, ranges: &[(u64, u64)], top: bool) {
        self.pending().rt_owes(ranges, top);
        self.armed.store(true, Ordering::Relaxed);
    }

    /// The wait ahead of builds or structure copies ([`RT_BEFORE`]).
    pub(crate) fn rt_before(&self) {
        self.barrier(&[RT_BEFORE], &[]);
    }

    /// The wait between builds of one call ([`RT_BETWEEN`]), recorded at
    /// once, beside what is owed: that is behind batches this one does not
    /// meet.
    pub(crate) fn rt_between(&self) {
        self.emit(&[RT_BETWEEN], &[]);
    }

    /// The wait behind builds, recorded at once ([`RT_AFTER`]).
    pub(crate) fn rt_after(&self) {
        self.barrier(&[RT_AFTER], &[]);
    }

    state! {
        IASetPrimitiveTopology(topology: D3D_PRIMITIVE_TOPOLOGY) => |_c| Command::Topology(topology.0);
        // SAFETY (the three below): the caller's, readable for the call.
        IASetIndexBuffer(view: Option<*const D3D12_INDEX_BUFFER_VIEW>) => |_c| Command::IndexBuffer(view.map(|v| unsafe { *v }));
        IASetVertexBuffers(first: u32, views: Option<&[D3D12_VERTEX_BUFFER_VIEW]>) => |c| {
            Command::VertexBuffers(first, views.map(|v| c.stash(v)))
        };
        RSSetViewports(viewports: &[D3D12_VIEWPORT]) => |c| Command::Viewports(c.stash(viewports));
        RSSetScissorRects(rects: &[RECT]) => |c| Command::Scissors(c.stash(rects));
        OMSetBlendFactor(factor: Option<&[f32; 4]>) => |_c| Command::BlendFactor(factor.copied());
        OMSetStencilRef(reference: u32) => |_c| Command::StencilRef(reference);
        SetComputeRootDescriptorTable(param: u32, table: D3D12_GPU_DESCRIPTOR_HANDLE) => |_c| {
            Command::View(Pipe::Compute, Arg::Table, param, table.ptr)
        };
        SetGraphicsRootDescriptorTable(param: u32, table: D3D12_GPU_DESCRIPTOR_HANDLE) => |_c| {
            Command::View(Pipe::Graphics, Arg::Table, param, table.ptr)
        };
        SetComputeRoot32BitConstant(param: u32, value: u32, at: u32) => |_c| Command::Word(Pipe::Compute, param, value, at);
        SetComputeRoot32BitConstants(param: u32, count: u32, values: *const c_void, at: u32) => |c| {
            Command::Constants(Pipe::Compute, param, unsafe { c.stash_raw(values.cast(), count as usize * 4, count) }, at)
        };
        SetGraphicsRoot32BitConstants(param: u32, count: u32, values: *const c_void, at: u32) => |c| {
            Command::Constants(Pipe::Graphics, param, unsafe { c.stash_raw(values.cast(), count as usize * 4, count) }, at)
        };
        SetComputeRootConstantBufferView(param: u32, address: u64) => |_c| Command::View(Pipe::Compute, Arg::Cbv, param, address);
        SetGraphicsRootConstantBufferView(param: u32, address: u64) => |_c| Command::View(Pipe::Graphics, Arg::Cbv, param, address);
        SetComputeRootShaderResourceView(param: u32, address: u64) => |_c| Command::View(Pipe::Compute, Arg::Srv, param, address);
        SetGraphicsRootShaderResourceView(param: u32, address: u64) => |_c| Command::View(Pipe::Graphics, Arg::Srv, param, address);
        SetComputeRootUnorderedAccessView(param: u32, address: u64) => |_c| Command::View(Pipe::Compute, Arg::Uav, param, address);
        SetGraphicsRootUnorderedAccessView(param: u32, address: u64) => |_c| Command::View(Pipe::Graphics, Arg::Uav, param, address);
        SetMarker(metadata: u32, data: Option<*const c_void>, size: u32) => |c| {
            let bytes = data.map_or((std::ptr::NonNull::dangling().as_ptr(), 0), |d| (d.cast_mut().cast::<u8>(), size));
            Command::Marker(metadata, unsafe { c.stash_raw(bytes.0, bytes.1 as usize, bytes.1) }, bytes.1)
        };
        BeginEvent(metadata: u32, data: Option<*const c_void>, size: u32) => |c| {
            let bytes = data.map_or((std::ptr::NonNull::dangling().as_ptr(), 0), |d| (d.cast_mut().cast::<u8>(), size));
            Command::EventBegin(metadata, unsafe { c.stash_raw(bytes.0, bytes.1 as usize, bytes.1) }, bytes.1)
        };
        EndEvent() => |_c| Command::EventEnd;
    }

    work! {
        DrawInstanced(count: u32, instances: u32, first: u32, first_instance: u32) => |_c| {
            Command::Draw(count, instances, first, first_instance)
        };
        DrawIndexedInstanced(count: u32, instances: u32, first: u32, base: i32, first_instance: u32) => |_c| {
            Command::DrawIndexed(count, instances, first, base, first_instance)
        };
        ResourceBarrier(barriers: &[D3D12_RESOURCE_BARRIER]) => |_c| {
            Command::Legacy(Box::new(deferrec::OwnedBarriers::new(barriers)))
        };
        CopyBufferRegion(to: &ID3D12Resource, at: u64, from: &ID3D12Resource, offset: u64, len: u64) => |_c| {
            Command::Copy(to.clone(), at, from.clone(), offset, len)
        };
        CopyResource(to: &ID3D12Resource, from: &ID3D12Resource) => |_c| Command::CopyResource(to.clone(), from.clone());
        // SAFETY (below): the caller's, readable for the call and of live resources.
        CopyTextureRegion(
            to: *const D3D12_TEXTURE_COPY_LOCATION,
            x: u32,
            y: u32,
            z: u32,
            from: *const D3D12_TEXTURE_COPY_LOCATION,
            area: Option<*const D3D12_BOX>
        ) => |_c| Command::CopyTexture(Box::new(unsafe { deferrec::OwnedCopy::new(to, [x, y, z], from, area) }));
        ResolveSubresource(to: &ID3D12Resource, to_sub: u32, from: &ID3D12Resource, from_sub: u32, format: DXGI_FORMAT) => |_c| {
            Command::Resolve(to.clone(), to_sub, from.clone(), from_sub, format)
        };
        BeginQuery(heap: &ID3D12QueryHeap, kind: D3D12_QUERY_TYPE, index: u32) => |_c| Command::QueryBegin(heap.clone(), kind, index);
        EndQuery(heap: &ID3D12QueryHeap, kind: D3D12_QUERY_TYPE, index: u32) => |_c| Command::QueryEnd(heap.clone(), kind, index);
        ResolveQueryData(heap: &ID3D12QueryHeap, kind: D3D12_QUERY_TYPE, first: u32, count: u32, to: &ID3D12Resource, at: u64) => |_c| {
            Command::QueryResolve { heap: heap.clone(), kind, first, count, to: to.clone(), at }
        };
    }

    /// (The three below: state, but of what follows a mesh pipeline's run.)
    #[inline]
    pub(crate) unsafe fn SetComputeRootSignature(&self, root: &ID3D12RootSignature) {
        self.leave_mesh();
        if !self.note(|_| Command::Root(Pipe::Compute, root.clone())) {
            // SAFETY: the caller's.
            unsafe { self.raw.SetComputeRootSignature(root) }
        }
    }

    #[inline]
    pub(crate) unsafe fn SetGraphicsRootSignature(&self, root: &ID3D12RootSignature) {
        self.leave_mesh();
        if !self.note(|_| Command::Root(Pipe::Graphics, root.clone())) {
            // SAFETY: the caller's.
            unsafe { self.raw.SetGraphicsRootSignature(root) }
        }
    }

    /// The descriptor heaps: one of views, one of samplers, or one of them.
    #[inline]
    pub(crate) unsafe fn SetDescriptorHeaps(&self, heaps: &[Option<ID3D12DescriptorHeap>]) {
        self.leave_mesh();
        debug_assert!(heaps.len() <= 2, "a list has one heap of each shader-visible kind");
        let noted = self.note(|_| {
            let mut two = [None, None];
            let n = heaps.len().min(2);
            two[..n].clone_from_slice(&heaps[..n]);
            Command::Heaps(two, n as u8)
        });
        if !noted {
            // SAFETY: the caller's.
            unsafe { self.raw.SetDescriptorHeaps(heaps) }
        }
    }

    #[inline]
    pub(crate) unsafe fn DispatchMesh(&self, x: u32, y: u32, z: u32) {
        self.before_mesh();
        self.weighs(weight::mesh());
        if !self.note(|_| Command::Mesh(x, y, z)) {
            // SAFETY: the caller's.
            unsafe { self.list7.DispatchMesh(x, y, z) }
        }
    }

    /// `WriteBufferImmediate` in its default mode.
    pub(crate) unsafe fn write_immediate(&self, writes: &[D3D12_WRITEBUFFERIMMEDIATE_PARAMETER]) {
        self.settle();
        self.leave_mesh();
        self.textures_written();
        if !self.note(|c| Command::Immediate(c.stash(writes))) {
            // SAFETY: the caller's.
            unsafe { self.list7.WriteBufferImmediate(writes.len() as u32, writes.as_ptr(), None) }
        }
    }

    /// Only on a device that supports depth bounds.
    #[inline]
    pub(crate) unsafe fn OMSetDepthBounds(&self, min: f32, max: f32) {
        if !self.note(|_| Command::DepthBounds(min, max)) {
            // SAFETY: the caller's.
            unsafe { self.list7.OMSetDepthBounds(min, max) }
        }
    }

    /// The render targets of `set`, or none: the one way to set targets that
    /// notes them. Their views are made by who makes the call.
    pub(crate) fn targets(&self, set: deferrec::TargetSet) {
        let mut set = Some(set);
        if !self.note(|_| Command::Targets(Box::new(set.take().unwrap_or_default())))
            && let Some(set) = set
        {
            set.record(&self.raw);
        }
    }

    /// Render targets by descriptors made for the call: never noted, since
    /// the descriptors are made anew by the next.
    #[track_caller]
    pub(crate) unsafe fn OMSetRenderTargets(
        &self,
        count: u32,
        targets: Option<*const D3D12_CPU_DESCRIPTOR_HANDLE>,
        range: bool,
        depth: Option<*const D3D12_CPU_DESCRIPTOR_HANDLE>,
    ) {
        // SAFETY: the caller's.
        unsafe { self.raw().OMSetRenderTargets(count, targets, range, depth) }
    }

    /// Notes the clear `clear` gives of a colour target; false where calls
    /// are made directly, and the caller makes it.
    pub(crate) fn note_clear_colour(&self, clear: impl FnOnce() -> deferrec::ClearColour) -> bool {
        self.settle();
        self.leave_mesh();
        self.textures_written();
        self.weighs(weight::COPY);
        self.note(|_| Command::ClearColour(Box::new(clear())))
    }

    /// [`Recorder::note_clear_colour`] for a depth target.
    pub(crate) fn note_clear_depth(&self, clear: impl FnOnce() -> deferrec::ClearDepth) -> bool {
        self.settle();
        self.leave_mesh();
        self.textures_written();
        self.weighs(weight::COPY);
        self.note(|_| Command::ClearDepth(Box::new(clear())))
    }
}

#[cfg(test)]
pub(crate) mod deferred_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// The `Barrier` calls `pending` gives when it is settled.
    fn settled(pending: &mut Pending) -> Vec<(Vec<Global>, usize)> {
        let mut calls = Vec::new();
        pending.settle(&mut |globals, textures| calls.push((globals.to_vec(), textures.len())));
        calls
    }

    #[test]
    fn ranges_meet_only_where_they_share_a_byte() {
        let held = [(0x100, 0x200), (0x400, 0x500), (0x900, 0xa00)];
        for (range, meets) in [
            ((0x0, 0x100), false),
            ((0x200, 0x400), false),
            ((0x500, 0x900), false),
            ((0xa00, 0xb00), false),
            ((0x300, 0x300), false),
            ((0x450, 0x450), false),
            ((0x0, 0x101), true),
            ((0x1ff, 0x300), true),
            ((0x420, 0x430), true),
            ((0x4ff, 0x901), true),
            ((0x0, 0x1000), true),
        ] {
            assert_eq!(ranges_meet(&held, &[range]), meets, "{range:#x?}");
            assert_eq!(ranges_meet(&held, &[(0x300, 0x310), range]), meets, "{range:#x?} second");
        }
        assert!(!ranges_meet(&[], &[(0, u64::MAX)]));
        assert!(!ranges_meet(&held, &[]));
    }

    /// The sorted search answers as a look at every pair does, over ranges
    /// added batch by batch.
    #[test]
    fn merged_ranges_answer_as_every_range_kept() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        for _ in 0..200 {
            let mut held = Vec::new();
            let mut all: Vec<(u64, u64)> = Vec::new();
            for _ in 0..12 {
                let batch: Vec<(u64, u64)> = (0..next(4))
                    .map(|_| {
                        let from = next(400);
                        (from, from + next(20))
                    })
                    .collect();
                let meets = batch
                    .iter()
                    .any(|&(a, b)| all.iter().any(|&(c, d)| a < b && c < d && a < d && c < b));
                assert_eq!(ranges_meet(&held, &batch), meets, "{held:?} {batch:?}");
                merge_ranges(&mut held, &batch);
                all.extend(&batch);
                assert!(held.windows(2).all(|w| w[0].1 < w[1].0), "{held:?}");
            }
        }
    }

    #[test]
    fn batches_of_one_level_on_other_memory_share_one_wait() {
        let mut p = Pending::default();
        assert!(!p.rt_joins(&[(0, 10)], false), "the first batch waits");
        p.rt_owes(&[(0, 10), (100, 110)], false);
        assert!(p.rt_joins(&[(10, 20), (110, 120)], false));
        p.rt_owes(&[(10, 20), (110, 120)], false);
        // (the second's ranges count for the third)
        assert!(!p.rt_joins(&[(15, 16)], false));
        assert!(p.rt_joins(&[(20, 30)], false));
        p.rt_owes(&[(20, 30)], false);
        assert_eq!(settled(&mut p), [(vec![RT_AFTER], 0)], "one wait behind the three");
        assert!(settled(&mut p).is_empty(), "owed once");
        assert!(!p.rt_joins(&[(1000, 1010)], false), "after the wait a batch is a first one");
    }

    #[test]
    fn a_top_level_never_runs_beside_bottom_levels() {
        for first in [false, true] {
            let mut p = Pending::default();
            p.rt_owes(&[(0, 10)], first);
            assert!(!p.rt_joins(&[(20, 30)], !first));
            assert!(p.rt_joins(&[(20, 30)], first));
        }
    }

    const SRV_BEHIND_COMPUTE: Global = Global {
        sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING],
        access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
    };
    const UAV_BEHIND_COMPUTE: Global = Global {
        sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING],
        access: [ACCESS_UNORDERED_ACCESS, ACCESS_UNORDERED_ACCESS],
    };
    const COPY_BEHIND_COMPUTE: Global = Global {
        sync: [SYNC_COMPUTE_SHADING, SYNC_COPY],
        access: [ACCESS_UNORDERED_ACCESS, ACCESS_COPY_SOURCE],
    };
    const PIXELS_BEHIND_COPY: Global = Global {
        sync: [SYNC_COPY, 0x10],
        access: [ACCESS_COPY_DEST, ACCESS_SHADER_RESOURCE],
    };

    fn texture(resource: usize, layout: [u32; 2]) -> Texture {
        Texture {
            sync: [0x40, 0x10],
            access: [0x8, ACCESS_SHADER_RESOURCE],
            layout,
            resource: resource as *mut c_void,
            sub: super::super::WHOLE,
            flags: 0,
        }
    }

    /// Two calls that order nothing more in turn become one.
    #[test]
    fn title_calls_with_no_command_between_become_one() {
        let mut p = Pending::default();
        p.join(&[SRV_BEHIND_COMPUTE], &[texture(1, [2, 1])]);
        assert!(p.joins(&[SRV_BEHIND_COMPUTE], &[texture(2, [2, 1])]));
        p.join(&[SRV_BEHIND_COMPUTE], &[texture(2, [2, 1])]);
        assert_eq!(settled(&mut p), [(vec![SRV_BEHIND_COMPUTE], 2)]);
    }

    /// What a chain of two calls orders and one call of both does not (a
    /// dispatch ahead of the pixels that follow the copies) keeps them two.
    #[test]
    fn title_calls_that_chain_stay_two() {
        let mut p = Pending::default();
        p.join(&[COPY_BEHIND_COMPUTE], &[]);
        assert!(!p.joins(&[PIXELS_BEHIND_COPY], &[]), "compute, then copies, then pixels");
        // With the order compute to pixels in the call too, one call orders all of it.
        assert!(p.joins(&[PIXELS_BEHIND_COPY, SRV_BEHIND_COMPUTE], &[]));
        // Compute to compute, then compute to every stage: the second holds the chain.
        let mut p = Pending::default();
        p.join(&[UAV_BEHIND_COMPUTE], &[]);
        assert!(p.joins(&[SRV_BEHIND_COMPUTE], &[]));
        // And the other way round: every stage reading, then writing again.
        let mut p = Pending::default();
        p.join(&[SRV_BEHIND_COMPUTE], &[]);
        assert!(p.joins(&[UAV_BEHIND_COMPUTE], &[]));
    }

    #[test]
    fn a_texture_named_twice_and_a_wait_for_everything_stay_in_turn() {
        let mut p = Pending::default();
        p.join(&[], &[texture(1, [2, 1])]);
        assert!(!p.joins(&[], &[texture(1, [1, 2])]), "two layouts of one texture");
        let mut p = Pending::default();
        p.join(&[super::super::FULL], &[]);
        assert!(!p.joins(&[], &[texture(1, [2, 1])]));
        assert!(p.joins(&[super::super::FULL, SRV_BEHIND_COMPUTE], &[]));
    }

    #[test]
    fn barriers_that_share_or_drop_memory_are_not_put_off() {
        assert!(plain(&texture(1, [2, 1])));
        assert!(!plain(&texture(1, [LAYOUT_UNDEFINED, 2])));
        assert!(!plain(&texture(1, [2, LAYOUT_UNDEFINED])));
        assert!(!plain(&Texture { flags: 1, ..texture(1, [2, 2]) }));
        assert!(!plain(&Texture { access: [ACCESS_NO_ACCESS, 0x8], ..texture(1, [0, 2]) }));
        assert!(!plain(&Texture { sync: [SYNC_NONE, 0x40], ..texture(1, [0, 2]) }));
        assert!(!plain(&Texture { sync: [0x40, 0x8000_0000], ..texture(1, [2, 1]) }));
    }

    /// Any access stands for a named one only with every stage.
    #[test]
    fn any_access_covers_a_named_one_only_behind_every_stage() {
        let any = |sync: u32| Global { sync: [SYNC_ALL, sync], access: [ACCESS_COMMON, ACCESS_COMMON] };
        assert!(covers(any(SYNC_ALL), COPY_BEHIND_COMPUTE));
        assert!(!covers(any(SYNC_COPY), COPY_BEHIND_COMPUTE), "COPY / COMMON orders nothing on NVIDIA");
        assert!(!covers(COPY_BEHIND_COMPUTE, any(SYNC_COPY)));
        let indirect = Global { access: [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT], sync: [0x80, 0x800] };
        assert!(!covers(any(SYNC_ALL), indirect));
        // A stage inside a wider one.
        assert!(covers(SRV_BEHIND_COMPUTE, Global { sync: [0x80, 0x10], ..SRV_BEHIND_COMPUTE }));
        assert!(!covers(SRV_BEHIND_COMPUTE, Global { sync: [0x80, 0x100], ..SRV_BEHIND_COMPUTE }), "not RAYTRACING");
    }

    /// A title barrier behind builds joins their wait; builds behind it wait.
    #[test]
    fn a_title_barrier_behind_builds_joins_their_wait_and_ends_the_batch() {
        let mut p = Pending::default();
        p.rt_owes(&[(0, 10)], false);
        assert!(p.joins(&[SRV_BEHIND_COMPUTE], &[texture(1, [2, 1])]));
        p.join(&[SRV_BEHIND_COMPUTE], &[texture(1, [2, 1])]);
        assert!(!p.rt_joins(&[(20, 30)], false));
        // (the builds' wait holds the dispatch's)
        assert_eq!(settled(&mut p), [(vec![RT_AFTER], 1)]);
    }

    #[test]
    fn copies_in_a_row_share_a_wait_and_the_last_one_s_stays_owed() {
        let after = super::super::BUFFERS_AFTER_COPY;
        let mut p = Pending { copied: Some(after), ..Default::default() };
        assert!(p.next_copy());
        assert!(!p.next_copy(), "taken");
        assert!(settled(&mut p).is_empty());
        p.copied = Some(after);
        assert_eq!(settled(&mut p), [(vec![after], 0)]);
        // With a title's barrier behind the copy, that one stays too.
        let mut p = Pending { copied: Some(after), ..Default::default() };
        assert!(p.joins(&[SRV_BEHIND_COMPUTE], &[]));
        p.join(&[SRV_BEHIND_COMPUTE], &[]);
        assert!(!p.next_copy());
        assert_eq!(settled(&mut p), [(vec![SRV_BEHIND_COMPUTE, after], 0)]);
        // Builds wait for a copy.
        let mut p = Pending { copied: Some(after), ..Default::default() };
        assert!(!p.rt_joins(&[(0, 1)], false));
        assert!(COPY_NEXT.global_takes());
        for side in [0, 1] {
            assert!(super::super::pair_allowed(COPY_NEXT.sync[side], COPY_NEXT.access[side]));
        }
    }

    /// The `Barrier` calls ahead of a dispatch, and whether something stays
    /// owed.
    fn for_dispatch(pending: &mut Pending) -> (Vec<(Vec<Global>, Vec<[u32; 2]>)>, bool) {
        let mut calls = Vec::new();
        let owes = pending.settle_for_dispatch(&mut |globals, textures| {
            calls.push((globals.to_vec(), textures.iter().map(|t| t.sync).collect()));
        });
        (calls, owes)
    }

    #[test]
    fn a_dispatch_waits_for_dispatches_and_the_next_draw_for_all_of_them() {
        let mut p = Pending::default();
        let written = Texture {
            sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING | SYNC_COPY],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE | ACCESS_COPY_SOURCE],
            ..texture(1, [3, 1])
        };
        p.join(&[SRV_BEHIND_COMPUTE], &[written, texture(2, [2, 1])]);
        let narrow = Global { sync: [SYNC_COMPUTE_SHADING; 2], ..SRV_BEHIND_COMPUTE };
        // The copies' part stays with the dispatch's, and a target's wait is whole.
        let textures = vec![[SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING | SYNC_COPY], [0x40, 0x10]];
        assert_eq!(for_dispatch(&mut p), (vec![(vec![narrow], textures)], true));
        // The second dispatch records nothing; what is owed adds up.
        assert_eq!(for_dispatch(&mut p), (vec![], true));
        p.join(&[Global { access: [ACCESS_UNORDERED_ACCESS; 2], ..SRV_BEHIND_COMPUTE }], &[]);
        assert!(for_dispatch(&mut p).1);
        let draws = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE | ACCESS_UNORDERED_ACCESS],
        };
        assert_eq!(settled(&mut p), [(vec![draws], 0)]);
        assert!(settled(&mut p).is_empty());
    }

    #[test]
    fn only_waits_for_dispatches_writes_are_split() {
        let compute = (SYNC_COMPUTE_SHADING, ACCESS_UNORDERED_ACCESS);
        let srv = ACCESS_SHADER_RESOURCE;
        assert_eq!(dispatch_part(compute, SYNC_ALL_SHADING, srv), Some((SYNC_COMPUTE_SHADING, srv)));
        for (before, sync, access) in [
            // Draws' writes, or writes of all shaders, before.
            ((0x10, ACCESS_UNORDERED_ACCESS), SYNC_ALL_SHADING, srv),
            ((SYNC_ALL_SHADING, ACCESS_UNORDERED_ACCESS), SYNC_ALL_SHADING, srv),
            // Nothing for draws after; nothing for dispatches; indirect arguments, vertices; any access.
            (compute, SYNC_COMPUTE_SHADING, srv),
            (compute, 0x10, srv),
            (compute, SYNC_ALL_SHADING | 0x800, srv | ACCESS_INDIRECT_ARGUMENT),
            (compute, SYNC_ALL_SHADING, srv | 0x1),
            (compute, SYNC_ALL_SHADING, ACCESS_COMMON),
            (compute, SYNC_ALL, ACCESS_COMMON),
        ] {
            assert_eq!(dispatch_part(before, sync, access), None, "{before:x?} {sync:#x} {access:#x}");
        }
    }

    /// A barrier behind the draws' shaders alone is behind the wait put off.
    #[test]
    fn a_barrier_behind_the_draws_has_their_wait_recorded_first() {
        let mut p = Pending::default();
        p.join(&[SRV_BEHIND_COMPUTE], &[]);
        assert!(for_dispatch(&mut p).1);
        let behind = |sync| Texture { sync: [sync, 0x40], access: [ACCESS_SHADER_RESOURCE, 0x8], ..texture(1, [1, 2]) };
        assert!(!p.joins(&[], &[behind(0x10)]), "PIXEL_SHADING alone");
        assert!(p.joins(&[], &[behind(SYNC_ALL_SHADING)]), "behind the dispatches too");
        assert!(p.joins(&[], &[behind(0x40)]), "behind neither");
        assert!(!p.joins(&[Global { sync: [0x10, 0x10], ..SRV_BEHIND_COMPUTE }], &[]));
        assert!(!p.next_copy() && !p.rt_joins(&[(0, 1)], false));
    }

    #[test]
    fn a_list_started_anew_owes_nothing() {
        let mut p = Pending::default();
        p.rt_owes(&[(0, 10)], false);
        p.clear();
        assert!(settled(&mut p).is_empty());
        assert!(!p.rt_joins(&[(20, 30)], false));
    }

    /// The waits of the builds name accesses D3D12 takes in a global
    /// barrier, each with a stage the specification allows it with
    /// (`D3D12EnhancedBarriers.md`, "Access Bits Barrier Sync
    /// Compatibility").
    #[test]
    fn the_waits_of_the_builds_are_barriers_d3d12_takes() {
        for g in [RT_BEFORE, RT_BETWEEN, RT_AFTER] {
            assert!(g.global_takes());
            for side in [0, 1] {
                assert!(super::super::pair_allowed(g.sync[side], g.access[side]), "{g:?} side {side}");
            }
        }
        // What follows a batch waits for all a batch does, and the batch
        // waits for all that can follow one.
        assert_eq!(RT_AFTER.sync[0], RT_BEFORE.sync[1]);
        assert_eq!(RT_AFTER.sync[1], RT_BEFORE.sync[0]);
        assert_eq!(RT_BETWEEN.sync, [RT_BEFORE.sync[1]; 2]);
    }

    /// With a build the card writes how large the structure's compacted copy
    /// gets, and a copy takes that on. The specification has a stage for it
    /// beside those of building and of copying structures: the waits that
    /// name the two name it too, on the side of the builds and on the other.
    #[test]
    fn the_waits_of_the_builds_name_the_stage_that_writes_sizes() {
        /// D3D12_BARRIER_SYNC_EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO.
        const SIZES: u32 = 0x4000;
        for g in [RT_BEFORE, RT_BETWEEN, RT_AFTER] {
            assert!(g.sync.iter().all(|sync| sync & SIZES != 0), "{g:x?}");
        }
        // The copy of a size, behind the build that wrote it.
        assert!(RT_AFTER.access[0] & ACCESS_UNORDERED_ACCESS != 0);
        assert!(RT_AFTER.sync[1] & SYNC_COPY != 0 && RT_AFTER.access[1] & ACCESS_COPY_SOURCE != 0);
        // The waits for buffers name it too, so that [`covers`] would hold if
        // they were ever owed together with these. Today they are not.
        for g in [super::super::BUFFERS, super::super::BUFFERS_AFTER_COPY] {
            assert!(g.sync[1] & SIZES != 0, "{g:x?}");
        }
        assert!(super::super::BUFFERS.sync[0] & super::super::BUFFERS_BEFORE_COPY.sync[0] & SIZES != 0);
    }

    /// The table of what ALL stands for ("Aggregate Synchronization Scopes")
    /// has none of the builds' stages: where a wait for everything and one
    /// that names builds are owed at once, both are recorded. The wait for
    /// buffers names them itself and would cover theirs, if the two were ever
    /// owed together. Today they are not.
    #[test]
    fn a_wait_for_everything_does_not_stand_for_one_that_names_builds() {
        use super::super::{BUFFERS, FULL, SYNC_BUILD_RTAS, SYNC_COPY_RTAS};
        // Each by itself, the one that writes sizes (0x4000) too; and nothing else is missing.
        let of_builds = [SYNC_BUILD_RTAS, SYNC_COPY_RTAS, 0x4000];
        for stage in of_builds {
            assert_eq!(stages(SYNC_ALL) & stage, 0, "{stage:#x}");
        }
        assert_eq!(stages(SYNC_ALL) | of_builds.iter().fold(0, |all, stage| all | stage), u32::MAX);
        for g in RT_WAITS {
            assert!(!covers(FULL, g), "{g:x?}");
            assert!(covers(BUFFERS, g), "{g:x?}");
            assert!(covers(g, g));
        }
        assert!(covers(FULL, FULL));
        let mut p = Pending::default();
        p.rt_owes(&[(0, 10)], false);
        assert!(!p.joins(&[FULL], &[]), "in turn: builds, then everything, then builds");
        p.join(&[FULL], &[]);
        assert_eq!(settled(&mut p), [(vec![FULL, RT_AFTER], 0)], "neither is dropped");
        let mut p = Pending::default();
        p.rt_owes(&[(0, 10)], false);
        assert!(p.joins(&[BUFFERS], &[]));
        p.join(&[BUFFERS], &[]);
        assert_eq!(settled(&mut p), [(vec![BUFFERS], 0)]);
    }
}

/// Builds run beside each other on a device (ignored: a device test): bottom levels whose
/// vertices a dispatch ahead of them on the list writes, structure copies of them, a top level
/// over the copies, and rays that must meet every triangle.
#[cfg(test)]
mod device_tests {
    use super::super::device_copy_source_tests::{buffer, compute_pipeline, devices, run, shader};
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_UNKNOWN};
    use windows::core::Interface;

    /// Bottom levels a run, and the triangles of each: a grid of 64 x 64.
    const LEVELS: u32 = 48;
    const TRIANGLES: u32 = 4096;
    const BYTES: u64 = TRIANGLES as u64 * 36;

    /// Writes the triangles of level `slot`, one a cell of the grid, at a depth that changes from
    /// cell to cell, after work that keeps the dispatch long enough to be overtaken.
    const VERTICES: &str = "RWByteAddressBuffer to : register(u0);\n\
        cbuffer Level : register(b0) { uint slot; };\n\
        [numthreads(64, 1, 1)] void main(uint3 id : SV_DispatchThreadID) {\n\
            float spin = id.x + slot * 7;\n\
            for (uint i = 0; i < 256; i++) { spin = frac(spin * 1.61803 + 0.1); }\n\
            float3 a = float3(id.x % 64, id.x / 64, slot + spin * 0.25);\n\
            uint at = slot * 4096 * 36 + id.x * 36;\n\
            to.Store3(at, asuint(a)); to.Store3(at + 12, asuint(a + float3(1, 0, 0)));\n\
            to.Store3(at + 24, asuint(a + float3(0, 1, 0)));\n\
        }\n";

    /// A ray through each triangle of level `slot`: which triangle of which instance it met and
    /// how far.
    const RAYS: &str = "RaytracingAccelerationStructure scene : register(t0);\n\
        RWByteAddressBuffer met : register(u0);\n\
        cbuffer Level : register(b0) { uint slot; };\n\
        [numthreads(64, 1, 1)] void main(uint3 id : SV_DispatchThreadID) {\n\
            RayDesc ray;\n\
            ray.Origin = float3(id.x % 64 + 0.25, id.x / 64 + 0.25, slot - 0.25);\n\
            ray.Direction = float3(0, 0, 1); ray.TMin = 0; ray.TMax = 0.9;\n\
            RayQuery<RAY_FLAG_FORCE_OPAQUE> q;\n\
            q.TraceRayInline(scene, 0, 0xff, ray);\n\
            q.Proceed();\n\
            uint2 hit = uint2(0xffffffff, 0);\n\
            if (q.CommittedStatus() == COMMITTED_TRIANGLE_HIT) {\n\
                hit = uint2(q.CommittedInstanceID() << 16 | q.CommittedPrimitiveIndex(), asuint(q.CommittedRayT()));\n\
            }\n\
            met.Store2((slot * 4096 + id.x) * 8, hit);\n\
        }\n";

    /// [`RAYS`] compiled by the Windows SDK's `dxc.exe` (or the one `DXC` names): ray queries
    /// need shader model 6.5, which the system's compiler does not know.
    fn rays() -> Option<Vec<u8>> {
        let dxc = std::env::var_os("DXC").map(std::path::PathBuf::from).or_else(|| {
            let kits = std::path::Path::new(&std::env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
            let mut found: Vec<_> = std::fs::read_dir(kits)
                .ok()?
                .filter_map(|e| Some(e.ok()?.path().join("x64/dxc.exe")))
                .filter(|p| p.is_file())
                .collect();
            found.sort();
            found.pop()
        })?;
        let name = |end: &str| std::env::temp_dir().join(format!("leonida-rays-{}.{end}", std::process::id()));
        let (source, code) = (name("hlsl"), name("dxil"));
        std::fs::write(&source, RAYS).expect("the shader is written");
        let out = std::process::Command::new(dxc).args(["-T", "cs_6_5", "-Fo"]).arg(&code).arg(&source).output().ok()?;
        let compiled = std::fs::read(&code).ok();
        _ = std::fs::remove_file(&source);
        _ = std::fs::remove_file(&code);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        compiled
    }

    fn structure_memory(device: &ID3D12Device, size: u64) -> ID3D12Resource {
        buffer(device, D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE)
    }

    /// The first `n` pairs of dwords of `from`.
    fn read(device: &ID3D12Device, from: &ID3D12Resource, n: u64) -> Vec<[u32; 2]> {
        let back = buffer(device, D3D12_HEAP_TYPE_READBACK, n * 8, D3D12_RESOURCE_STATE_COPY_DEST);
        run(device, 1, |_, list, list7| {
            record(list7, &[super::super::FULL], &[]);
            // SAFETY: an open list, live buffers of that many bytes at least.
            unsafe { list.CopyBufferRegion(&back, 0, from, 0, n * 8) };
        });
        // SAFETY: the run was waited for; the pairs are mapped.
        unsafe {
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data)).expect("the read back maps");
            let pairs = std::slice::from_raw_parts(data.cast::<[u32; 2]>(), n as usize).to_vec();
            back.Unmap(0, None);
            pairs
        }
    }

    /// The waits around the calls of [`traced`].
    #[derive(Clone, Copy, PartialEq)]
    enum Waits {
        /// Around each call, as [`crate::rt`] records them with the switch off.
        Each,
        /// Through [`Recorder::rt_batch`].
        Beside,
        /// None at all (the witness).
        Never,
    }

    /// What the rays met, and how many calls waited: [`LEVELS`] bottom levels, each built by a
    /// call of its own behind the dispatches that write their vertices and copied by another, and
    /// a top level over the copies.
    fn traced(device: &ID3D12Device, root: &ID3D12RootSignature, rays: &[u8], waits: Waits) -> (Vec<[u32; 2]>, u32) {
        let device5: ID3D12Device5 = device.cast().expect("a device with ray tracing");
        let write = compute_pipeline(device, root, &shader(VERTICES, windows::core::s!("cs_5_1")));
        let trace = compute_pipeline(device, root, rays);
        let levels = u64::from(LEVELS);
        let common = |size| buffer(device, D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_STATE_COMMON);
        // SAFETY: a live buffer, at each use.
        let at = |b: &ID3D12Resource| unsafe { b.GetGPUVirtualAddress() };
        let vertices = common(BYTES * levels);
        let geometry: Vec<D3D12_RAYTRACING_GEOMETRY_DESC> = (0..levels)
            .map(|level| D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                    Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                        IndexFormat: DXGI_FORMAT_UNKNOWN,
                        VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                        VertexCount: TRIANGLES * 3,
                        VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                            StartAddress: at(&vertices) + level * BYTES,
                            StrideInBytes: 12,
                        },
                        ..Default::default()
                    },
                },
            })
            .collect();
        let bottom = |level: usize| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
            Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
            NumDescs: 1,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &geometry[level] },
        };
        let instances = buffer(device, D3D12_HEAP_TYPE_UPLOAD, 64 * levels, D3D12_RESOURCE_STATE_GENERIC_READ);
        let over = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
            Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
            NumDescs: LEVELS,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: at(&instances) },
        };
        let sizes = |inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS| {
            let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
            // SAFETY: inputs whose descriptions live through the call.
            unsafe { device5.GetRaytracingAccelerationStructurePrebuildInfo(inputs, &mut info) };
            let room = |n: u64| n.max(1).next_multiple_of(1 << 16);
            (room(info.ResultDataMaxSizeInBytes), room(info.ScratchDataSizeInBytes))
        };
        let (size, work_size) = sizes(&bottom(0));
        let (top_size, top_work_size) = sizes(&over);
        let built = structure_memory(device, size * levels);
        let copies = structure_memory(device, size * levels);
        let top = structure_memory(device, top_size);
        let (work, top_work) = (common(work_size * levels), common(top_work_size));
        // SAFETY: an upload buffer of `levels` instances, mapped for this write alone.
        unsafe {
            let mut data = std::ptr::null_mut();
            instances.Map(0, None, Some(&mut data)).expect("the instances map");
            for level in 0..LEVELS {
                let mut instance = D3D12_RAYTRACING_INSTANCE_DESC {
                    _bitfield1: level | 0xff << 24,
                    _bitfield2: 0,
                    AccelerationStructure: at(&copies) + u64::from(level) * size,
                    ..Default::default()
                };
                (instance.Transform[0], instance.Transform[5], instance.Transform[10]) = (1.0, 1.0, 1.0);
                data.cast::<D3D12_RAYTRACING_INSTANCE_DESC>().add(level as usize).write(instance);
            }
            instances.Unmap(0, None);
        }
        let met = common(levels * u64::from(TRIANGLES) * 8);
        let mut waited = 0;
        run(device, 1, |_, list, list7| {
            let recorder = Recorder::new(list.clone(), list7.clone());
            let list4: ID3D12GraphicsCommandList4 = recorder.raw().cast().expect("a list with ray tracing");
            let uav = || {
                let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
                // SAFETY: an open list.
                unsafe { recorder.ResourceBarrier(&[barrier]) };
            };
            let mut call = |memory: &[(u64, u64)], top: bool, record: &dyn Fn()| match waits {
                Waits::Never => record(),
                Waits::Beside => {
                    if !recorder.rt_batch(memory, top) {
                        recorder.rt_before();
                        waited += 1;
                    }
                    record();
                    recorder.rt_batch_done(memory, top);
                }
                Waits::Each => {
                    uav();
                    record();
                    uav();
                    waited += 1;
                }
            };
            let span = |from: u64, len: u64| (from, from + len);
            // SAFETY: an open list; live objects, held through the run.
            unsafe {
                recorder.SetComputeRootSignature(root);
                recorder.SetPipelineState(&write);
                recorder.SetComputeRootUnorderedAccessView(1, at(&vertices));
                for level in 0..LEVELS {
                    recorder.SetComputeRoot32BitConstant(0, level, 0);
                    recorder.Dispatch(TRIANGLES / 64, 1, 1);
                }
                let build = |to: u64, from: u64, inputs| {
                    let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                        DestAccelerationStructureData: to,
                        Inputs: inputs,
                        SourceAccelerationStructureData: 0,
                        ScratchAccelerationStructureData: from,
                    };
                    list4.BuildRaytracingAccelerationStructure(&desc, None);
                };
                for level in 0..levels {
                    let (to, work) = (at(&built) + level * size, at(&work) + level * work_size);
                    call(&[span(to, size), span(work, work_size)], false, &|| build(to, work, bottom(level as usize)));
                }
                for level in 0..levels {
                    let (to, from) = (at(&copies) + level * size, at(&built) + level * size);
                    call(&[span(from, size), span(to, size)], false, &|| {
                        list4.CopyRaytracingAccelerationStructure(
                            to,
                            from,
                            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_CLONE,
                        );
                    });
                }
                let memory = [span(at(&top), top_size), span(at(&top_work), top_work_size)];
                call(&memory, true, &|| build(at(&top), at(&top_work), over));
                // (through the recorder: the wait behind the top level is recorded ahead of the rays)
                recorder.SetPipelineState(&trace);
                recorder.SetComputeRootUnorderedAccessView(1, at(&met));
                recorder.SetComputeRootShaderResourceView(2, at(&top));
                for level in 0..LEVELS {
                    recorder.SetComputeRoot32BitConstant(0, level, 0);
                    recorder.Dispatch(TRIANGLES / 64, 1, 1);
                }
            }
        });
        (read(device, &met, levels * u64::from(TRIANGLES)), waited)
    }

    /// On the default adapter and WARP, where they have inline ray queries: with one wait for all
    /// the builds, one for the copies that read them and one for the top level, every ray meets
    /// the triangle it meets with a wait around each call, as far away. The witness, no wait at
    /// all: what the rays miss or meet elsewhere is said, and judged on an NVIDIA card, which is
    /// known to run ahead.
    #[test]
    #[ignore = "requires D3D12 ray tracing and dxc.exe (device test)"]
    fn rays_meet_the_triangles_of_builds_run_beside_each_other() {
        let rays = rays().expect("dxc.exe of a Windows SDK, or the DXC variable");
        let _one = crate::cardwrite::tests::one_device_test();
        let mut judged = 0;
        for (name, nvidia, device, root) in devices() {
            let tier = crate::host::raytracing_tier(&device).unwrap_or(0);
            if tier < D3D12_RAYTRACING_TIER_1_1.0 {
                eprintln!("{name}: no inline ray queries");
                continue;
            }
            // (Not counted: in WARP's first run of the shaders a few rays, other ones each time,
            // miss their triangle whatever the waits, FULL around every call among them.)
            _ = traced(&device, &root, &rays, Waits::Each);
            let (each, waits) = traced(&device, &root, &rays, Waits::Each);
            let (beside, fewer) = traced(&device, &root, &rays, Waits::Beside);
            let (never, _) = traced(&device, &root, &rays, Waits::Never);
            let own = each.iter().enumerate().filter(|(i, hit)| {
                let (level, triangle) = (*i as u32 / TRIANGLES, *i as u32 % TRIANGLES);
                hit[0] == level << 16 | triangle
            });
            let (own, all) = (own.count(), each.len());
            let unlike = |other: &[[u32; 2]]| each.iter().zip(other).filter(|(a, b)| a != b).count();
            let (wrong, early) = (unlike(&beside), unlike(&never));
            eprintln!(
                "{name}: {own} of {all} rays meet their triangle; unlike beside each other {wrong}, with no wait \
                 {early}; calls that waited {waits} and {fewer}"
            );
            assert_eq!(own, all, "{name}: a wait around each call");
            assert_eq!(wrong, 0, "{name}: builds beside each other");
            assert_eq!((waits, fewer), (2 * LEVELS + 1, 3));
            assert!(early > 0 || !nvidia, "{name}: the witness shows no hole");
            judged += 1;
        }
        assert!(judged > 0, "no device with ray tracing");
    }
}

/// The draws' part of a wait put off behind a dispatch, on a device (ignored: a device test).
#[cfg(test)]
mod device_dispatch_tests {
    use super::super::device_copy_source_tests::{
        EXPECTED, GROUPS, buffer, compute_pipeline, devices, raster_pipeline_of, run, shader, wrong_dwords,
    };
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;

    const PAIRS: u32 = 1024;
    const LISTS: u32 = 8;

    const WRITER: &str = "RWByteAddressBuffer counters : register(u0);\n\
        cbuffer Pair : register(b0) { uint slot; };\n\
        [numthreads(64, 1, 1)] void main() { uint before; counters.InterlockedAdd(slot * 4, 1, before); }\n";
    /// Pixels that store the counter of their pair, as they find it.
    const READER: &str = "ByteAddressBuffer counters : register(t0);\n\
        RWByteAddressBuffer found : register(u0);\n\
        cbuffer Pair : register(b0) { uint slot; };\n\
        void main(float4 at : SV_Position) { found.InterlockedMax(slot * 4, 0xffffffff - counters.Load(slot * 4)); }\n";

    /// `LISTS` lists of `PAIRS` times: a dispatch adds to counter `n`, the title's barrier for
    /// every shader is owed ([`Recorder::owe`]), another dispatch is recorded with that wait
    /// split ([`Recorder::settle_for_dispatch`]), and a draw's pixels read counter `n`, behind
    /// what is owed, or with it forgotten (`whole` false: the witness). How many draws saw a
    /// counter not yet full. `noted`: the lists are recorded by threads of ours (`crate::deferrec`).
    fn wrong_draws(device: &ID3D12Device, root: &ID3D12RootSignature, whole: bool, noted: bool) -> u32 {
        let n = u64::from(PAIRS * LISTS);
        let common = || buffer(device, D3D12_HEAP_TYPE_DEFAULT, n * 4, D3D12_RESOURCE_STATE_COMMON);
        let (counters, found, other) = (common(), common(), common());
        let write = compute_pipeline(device, root, &shader(WRITER, windows::core::s!("cs_5_1")));
        let read = raster_pipeline_of(device, root, READER);
        // SAFETY: live buffers.
        let [counters_at, found_at, other_at] = [&counters, &found, &other].map(|b| unsafe { b.GetGPUVirtualAddress() });
        run(device, LISTS, |l, list, list7| {
            let mut recorder = Recorder::new(list.clone(), list7.clone());
            if noted {
                recorder.defer_always();
                recorder.opened();
            }
            // A dispatch whatever is owed.
            let dispatch = |x: u32| {
                if !recorder.note(|_| Command::Dispatch(x, 1, 1)) {
                    // SAFETY: an open list with everything set.
                    unsafe { recorder.raw().Dispatch(x, 1, 1) };
                }
            };
            // SAFETY: an open list; live objects, held through the run.
            unsafe {
                recorder.SetComputeRootSignature(root);
                recorder.SetGraphicsRootSignature(root);
                recorder.SetGraphicsRootUnorderedAccessView(1, found_at);
                recorder.SetGraphicsRootShaderResourceView(2, counters_at);
                recorder.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                recorder.RSSetViewports(&[D3D12_VIEWPORT { Width: 8.0, Height: 8.0, MaxDepth: 1.0, ..Default::default() }]);
                recorder.RSSetScissorRects(&[RECT { left: 0, top: 0, right: 8, bottom: 8 }]);
                for p in 0..PAIRS {
                    let slot = l * PAIRS + p;
                    recorder.SetPipelineState(&write);
                    recorder.SetComputeRoot32BitConstant(0, slot, 0);
                    recorder.SetComputeRootUnorderedAccessView(1, counters_at);
                    dispatch(GROUPS);
                    let shaders = Global {
                        sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING],
                        access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
                    };
                    recorder.owe(&[shaders], &[]);
                    recorder.settle_for_dispatch();
                    if !whole {
                        recorder.forget();
                    }
                    recorder.SetComputeRootUnorderedAccessView(1, other_at);
                    dispatch(1);
                    recorder.SetPipelineState(&read);
                    recorder.SetGraphicsRoot32BitConstants(0, 1, (&raw const slot).cast(), 0);
                    // (through the recorder: the draws' part is recorded here)
                    recorder.DrawInstanced(3, 1, 0, 0);
                }
            }
            assert_eq!(recorder.noting(), noted, "a call left the buffer");
            recorder.finished();
        });
        wrong_dwords(device, &found, n, 0xffff_ffff - EXPECTED)
    }

    /// The draws read full counters. On an RTX 4070 Laptop and on WARP they do with the draws'
    /// part forgotten too: a wait from dispatch to dispatch holds the draws there by itself, so
    /// the test shows that the lists close and run, and no hole on a card where there could be
    /// one. The part is kept for what the specification says of the stages.
    #[test]
    #[ignore = "requires D3D12 (device test)"]
    fn draws_behind_dispatches_in_a_row_read_what_the_first_one_wrote() {
        let _one = crate::cardwrite::tests::one_device_test();
        for (name, _, device, root) in devices() {
            let (early, wrong) = (wrong_draws(&device, &root, false, false), wrong_draws(&device, &root, true, false));
            eprintln!(
                "{name}: of {} draws, {wrong} read a counter early behind the wait put off, {early} with that part \
                 forgotten (the witness, said and not judged)",
                PAIRS * LISTS
            );
            assert_eq!(wrong, 0, "{name}");
            assert_eq!(wrong_draws(&device, &root, true, true), 0, "{name}: recorded by threads of ours");
        }
    }
}
