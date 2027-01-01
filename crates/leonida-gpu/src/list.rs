//! Command allocators and command lists.
//!
//! The title's inlined code writes packets into a list only while its put
//! pointer is below a limit, and calls the list's method otherwise. Our
//! lists keep the pointer and every limit at zero, so every command reaches
//! the table as a call.
//!
//! Each list records onto a host command list as its methods are called
//! (decision 0007); draw state lives in `crate::draw`. Methods not
//! written yet log once with their caller, so a run lists what to do next.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::mem::offset_of;

use windows::Win32::Graphics::Direct3D12::D3D12_BOX;

use crate::object::{
    self, ALLOCATOR, E_INVALIDARG, HRESULT, Iid, LIST, Object, S_OK, Table, This, guid,
};
use crate::queue::Written;
use crate::resource::PAGEABLE_IIDS;

pub(crate) mod notes;
pub(crate) mod rooms;

const ALLOCATOR_IIDS: [Iid; 4] = [
    guid(
        0x6102dee4,
        0xaf59,
        0x4b09,
        [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

/// The list interfaces up to `ID3D12GraphicsCommandList6` (the table has
/// all their slots): those whose ids are the same as on PC, the console's
/// own List5 and List6 (the title asks for List6), then the
/// device child's.
const LIST_IIDS: [Iid; 10] = [
    guid(
        0x7116d91c,
        0xe7e4,
        0x47ce,
        [0xb8, 0xc6, 0xec, 0x81, 0x68, 0xf4, 0x37, 0xe5],
    ),
    guid(
        0x5b160d0f,
        0xac1b,
        0x4185,
        [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55],
    ),
    guid(
        0x553103fb,
        0x1fe7,
        0x4557,
        [0xbb, 0x38, 0x94, 0x6d, 0x7d, 0x0e, 0x7c, 0xa7],
    ),
    guid(
        0x38c3e585,
        0xff17,
        0x412c,
        [0x91, 0x50, 0x4f, 0xc6, 0xf9, 0xd7, 0x2a, 0x28],
    ),
    guid(
        0x6fda83a7,
        0xb84c,
        0x4e38,
        [0x9a, 0xc8, 0xc7, 0xbd, 0x22, 0x01, 0x6b, 0x3d],
    ),
    guid(
        0x8754318e,
        0xd3a9,
        0x4541,
        [0x98, 0xcf, 0x64, 0x5b, 0x50, 0xdc, 0x48, 0x74],
    ),
    guid(
        0x55050859,
        0x4024,
        0x474c,
        [0x98, 0xcf, 0x64, 0x5b, 0x51, 0xdc, 0x48, 0x74],
    ),
    guid(
        0xc3827890,
        0x4024,
        0x474c,
        [0x98, 0xcf, 0x64, 0x5b, 0x51, 0xdc, 0x48, 0x74],
    ),
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
struct Allocator {
    object: Object,
    kind: u32,
}

/// The layout the title's inlined code reads.
#[repr(C)]
struct List {
    object: Object,
    kind: u32,
    /// The put pointer, then the plain, draw, API and unbiased API limits:
    /// all zero, so every inline check fails.
    put: [u64; 5],
    reserved: [u32; 64],
    /// State the inline code keeps for building packets; unused by us.
    graphics_root_headers: [u32; 128],
    compute_root_headers: [u32; 128],
    pipeline_shadow: [u32; 8],
    /// Newer titles' lists are larger: the title's state flush
    /// (title+0x32786) copies a pipeline's 32 bytes to +0x544..+0x564 and
    /// tests +0x548, so its layout runs past 0x560. Its size is unknown;
    /// this keeps our fields clear of whatever the title writes there.
    newer: [u32; 256],
    /// Ours, after the console layout: memory handed out by
    /// [`allocate_upload`], kept until the list is reset; the host list the
    /// calls record into (decision 0007), and the draw state the title set.
    uploads: std::sync::Mutex<Vec<Vec<u8>>>,
    host: Option<crate::host::HostList>,
    state: std::sync::Mutex<Box<crate::draw::State>>,
    /// The parts of the recording before `host`, in order, each closed: the
    /// list is cut at its waits for memory values ([`cut`]).
    earlier: Vec<Part>,
    /// The waits recorded before the first work of `host`: the queue stands
    /// at them before it runs `host`.
    gate: Vec<ValueWait>,
    /// A submission took the host side since the title last reset the
    /// list; then whether what it took did work besides the title's
    /// pipeline syncs (`crate::host::HostList::untouched`).
    taken: std::sync::atomic::AtomicBool,
    worked: std::sync::atomic::AtomicBool,
    /// The title's waits for earlier work (pipeline sync 0x420) recorded
    /// since its last reset ([`sync_wait`]).
    syncs: std::sync::atomic::AtomicU32,
    /// Open PIX `BeginEvent` names and overflow count currently active on this
    /// title list, kept when `pix::forward_enabled()` so host list splits
    /// (`cut` / `end_at_write`) preserve the event stack on the replacement host
    /// list and excess `EndEvent`s consume overflowed `BeginEvent`s first.
    open_events: std::sync::Mutex<OpenEvents>,
    /// The phase this recording was reset in, and when
    /// (`LEONIDA_PHASE_STATS`).
    phase: crate::phasestats::ListMark,
    /// What was recorded into `host` since it was opened, in the units of
    /// [`cut_long`]; 0 where no list is cut for its length.
    length: u32,
    /// Where the list can be recorded by a thread of ours: the title's calls
    /// on it that are still to be carried out.
    notes: Option<std::sync::Arc<notes::Notes>>,
}

#[derive(Default)]
struct OpenEvents {
    names: Vec<String>,
    overflow: u32,
}

impl OpenEvents {
    fn clear(&mut self) {
        self.names.clear();
        self.overflow = 0;
    }
}

impl Drop for List {
    fn drop(&mut self) {
        notes::gone(self);
        crate::dlssfg::discard_recording(std::ptr::from_ref(self).cast());
        if keep_command_memory() {
            for part in self.earlier.drain(..) {
                keep(part.host);
            }
            // (The one it records into may be open, or on the card: kept as it is, if it is not one that holds nothing.)
            match self.host.take() {
                Some(host) if host.released() => keep(host),
                Some(host) => DROPPED.lock().unwrap_or_else(|e| e.into_inner()).push(Idle(host, 0)),
                None => {}
            }
        }
    }
}

/// The host lists of title lists let go, where command memory is kept
/// ([`keep_command_memory`]): never used again.
static DROPPED: std::sync::Mutex<Vec<Idle>> = std::sync::Mutex::new(Vec::new());

/// Gives back a closed host list the card does not run, to be used again,
/// however many are kept ([`keep_command_memory`]).
fn keep(host: crate::host::HostList) {
    host.release();
    let bytes = host.scratch_kept();
    let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
    idle.0.push(Idle(host, bytes));
    idle.1 += bytes;
}

/// One part of a title list cut at its waits: the waits the queue stands
/// at, then the host list that runs once they are met.
struct Part {
    waits: Vec<ValueWait>,
    host: crate::host::HostList,
}
const _: () = assert!(offset_of!(List, put) == 0x18);
const _: () = assert!(offset_of!(List, pipeline_shadow) + 32 == 0x560);

/// Runs `f` with the host list and draw state of a title list, if there
/// is a host GPU, marking the draw state dirty unless `reset` is skipping
/// a redundant clear on a recycled spare.
#[inline]
fn with_state_raw(
    this: This,
    mark_used: bool,
    f: impl FnOnce(&crate::host::HostList, &mut crate::draw::State),
) {
    let Some(list) = host_list(this) else { return };
    #[cfg(feature = "diagnostics")]
    let started = std::time::Instant::now();
    // SAFETY: the title passes one of our lists.
    let state = unsafe { &(*this.cast::<List>()).state };
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if mark_used {
        guard.mark_used();
    }
    f(list, &mut guard);
    #[cfg(feature = "diagnostics")]
    crate::copystat::recorded(started);
}

/// The host queue a title list of ours is submitted to.
pub(crate) fn host_queue(this: This) -> usize {
    crate::queues::for_kind(list_type(this))
}

/// Runs `f` with the host list and draw state of a title list, if there
/// is a host GPU.
pub(crate) fn with_state(this: This, f: impl FnOnce(&crate::host::HostList, &mut crate::draw::State)) {
    with_state_raw(this, true, f);
}

/// The submission of `lists` has run: each gives its descriptor tables'
/// slots back ([`crate::draw::State::tables_done`]). A list cut at waits
/// keeps them: its state goes with its last part.
pub(crate) fn tables_done(lists: &[This]) {
    for &this in lists {
        if this.is_null() {
            continue;
        }
        // SAFETY: the title passes our lists.
        let list = unsafe { &*this.cast::<List>() };
        if !waits_in(list) {
            list.state.lock().unwrap_or_else(|e| e.into_inner()).tables_done();
        }
    }
}

/// The host lists a title list was recorded into, as the addresses the
/// host knows them by: its earlier parts, then the one it records in.
#[cfg(feature = "diagnostics")]
pub(crate) fn host_parts(this: This) -> Vec<usize> {
    use windows::core::Interface;
    if this.is_null() {
        return Vec::new();
    }
    // SAFETY: the title passes one of our lists, closed: nothing records
    // into it.
    let list = unsafe { &*this.cast::<List>() };
    (list.earlier.iter().map(|p| &p.host).chain(list.host.as_ref()))
        .map(|h| h.list.address())
        .collect()
}

/// The host list behind a title list, if there is a host GPU.
pub(crate) fn host_list<'a>(this: This) -> Option<&'a crate::host::HostList> {
    if this.is_null() {
        return None;
    }
    notes::settle(this);
    // SAFETY: the title passes one of our lists.
    unsafe { (*this.cast::<List>()).host.as_ref() }
}

/// All the host lists a closed title list was recorded into, in order: its
/// earlier parts (cut at its value writes and waits), then its current
/// one. For a submission that runs them at once, which takes only lists
/// without waits.
pub(crate) fn host_lists_of<'a>(this: This) -> Vec<&'a crate::host::HostList> {
    if this.is_null() {
        return Vec::new();
    }
    // SAFETY: the title passes one of our lists, closed: nothing records
    // into it.
    let list = unsafe { &*this.cast::<List>() };
    list.earlier.iter().map(|p| &p.host).chain(list.host.as_ref()).collect()
}

/// Whether the title recorded a wait for earlier work into `this` (its setup
/// lists).
pub(crate) fn has_setup_sync(this: This) -> bool {
    // SAFETY: the title passes one of our lists, closed: nothing records
    // into it.
    !this.is_null() && unsafe { (*this.cast::<List>()).syncs.load(std::sync::atomic::Ordering::Relaxed) } != 0
}

/// Runs `f` on the host list and draw state of the title's list `this`, if it is one of
/// ours (its function table is ours) and has a host list: for work of the layer's that a
/// hooked call of the title records in the middle of the list (`crate::rt`).
pub(crate) fn with_recording<R>(
    this: This,
    f: impl FnOnce(&crate::host::HostList, &mut crate::draw::State) -> R,
) -> Option<R> {
    if this.is_null() {
        return None;
    }
    // SAFETY: the title passes a command list, ours or not: an object whose first field is
    // its function table.
    let table = unsafe { this.cast::<*const ()>().read() };
    let ours = [&LIST_FUNCTIONS, &NEWER_LIST_FUNCTIONS, &notes::LIST_FUNCTIONS, &notes::NEWER_LIST_FUNCTIONS];
    if !ours.iter().any(|functions| table == functions.0.as_ptr().cast()) {
        return None;
    }
    notes::settle(this);
    // SAFETY: one of our lists, by its table.
    let list = unsafe { &*this.cast::<List>() };
    let host = list.host.as_ref()?;
    let mut state = list.state.lock().unwrap_or_else(|e| e.into_inner());
    state.mark_used();
    Some(f(host, &mut state))
}

/// Records on the title's list at `list` a barrier behind everything recorded
/// and submitted before it, as the title's own wait for earlier work
/// ([`sync_wait`]): for a piece of a render phase that the title records as one,
/// where no barrier of the title's stands at the seam. False if it is no list of
/// ours.
///
/// # Safety
/// `list` is 0 or a command list this thread records.
pub unsafe fn order_behind_earlier(list: usize) -> bool {
    with_recording(list as This, |host, _| crate::barriers::sync_wait(host)).is_some()
}

/// The host side of a submitted list, taken from it: a queue that waits
/// for a fence runs it later, and the title may reset the list meanwhile.
/// With it go the upload memory and the dynamic descriptor slots its
/// commands name, kept until it has run.
pub(crate) struct Detached {
    host: crate::host::HostList,
    _uploads: Vec<Vec<u8>>,
    /// The recording's draw state; none with an earlier part of a list cut
    /// at waits (the state goes with the list's last part).
    _state: Option<Box<crate::draw::State>>,
}

impl Detached {
    pub(crate) fn host(&self) -> &crate::host::HostList {
        &self.host
    }
}

/// A host list that has run and waits to be used again, and the bytes of
/// upload memory it keeps.
struct Idle(crate::host::HostList, u64);

// SAFETY: D3D12 objects are free-threaded, and an idle list is touched by
// nobody until it is taken out again.
unsafe impl Send for Idle {}

/// Host lists that have run, given back (`crate::host::HostList::release`:
/// closed, holding no allocator): the host side of a list a queue held, or
/// of a part of a list cut at a wait, is taken from the title's list at its
/// submission, and the title's list needs another. Each was made new and
/// thrown away after its run: a hundred a frame in gameplay, each two
/// command allocators and two lists, and for four in ten a budget and an
/// argument buffer (one run: "104 host lists made 21.2 ms" a frame, and the
/// graphics kernel's time to free them).
static IDLE: std::sync::Mutex<(Vec<Idle>, u64)> = std::sync::Mutex::new((Vec::new(), 0));

/// The most host lists kept idle, and the most upload memory they may keep
/// between them (a list keeps no scratch chunks over a reset). The count is
/// above what a frame's flights hold at once, not a budget: a list dropped
/// here is made again at the next need, with its prelude's list and its
/// budget and argument buffers, and on Microsoft's runtime each
/// of those is an allocation of the graphics kernel's own, mapped into the
/// card's address space and unmapped again (one run, native Windows, at
/// 128: 45 host lists made a frame, 250 allocations a second, the card
/// running packets 8% of the time; under vkd3d-proton they are pieces of
/// larger allocations and 7 lists a frame were made).
const IDLE_MOST: (usize, u64) = (1024, 256 << 20);

/// `LEONIDA_KEEP_COMMAND_MEMORY`: no host list, and so no command memory the
/// title's draws were recorded into, is let go while the title runs. By
/// default on an Intel card on Windows: an Arc B580 stopped, reading the
/// driver's own memory, once a command list or allocator other lists had
/// followed was released. (The allocators themselves are kept on every card,
/// `crate::allocators`.)
// Adapted: see docs/credits.md.
fn keep_command_memory() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::arc::switch("LEONIDA_KEEP_COMMAND_MEMORY", crate::arc::any);
        if on {
            tracing::info!("command lists: none is let go while the title runs (LEONIDA_KEEP_COMMAND_MEMORY=0: as other cards)");
        }
        on
    })
}

/// How long a host list gets before the title's calls go on in another
/// ([`cut_long`]): [`DRAW`] a draw or a compute dispatch, [`mesh_length`] a
/// mesh dispatch with its pipeline, [`COPY`] a copy or a clear, 1 any other
/// call, and what the layer's own work in it came to counts as well
/// (`crate::barriers::weight`, where the numbers come from: with 8 for a mesh
/// dispatch and 1 for a copy or a clear a list went past its first 64 KiB, and
/// B580s went on being lost, each time in a list of mesh dispatches).
/// `LEONIDA_LIST_CUT`, 0 for no end. By
/// default 256 on an Intel card on Windows that is not of the A series: with
/// an allocator of its own (`crate::allocators`) a list then never grows past
/// the first piece of its command memory, where the driver of an Arc B580 went
/// wrong. An A750 ran without, and its lists cost it a third of the frame cut
/// this way.
fn list_cut() -> u32 {
    static UNITS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *UNITS.get_or_init(|| {
        let units = list_cut_for(std::env::var("LEONIDA_LIST_CUT").ok().as_deref(), crate::arc::on_windows());
        if units > 0 {
            tracing::info!(units, mesh = mesh_length(), "command lists: a long one is cut (LEONIDA_LIST_CUT=0: not)");
        }
        units
    })
}

fn list_cut_for(asked: Option<&str>, card: Option<crate::arc::Card>) -> u32 {
    match asked.and_then(|v| v.trim().parse().ok()) {
        Some(units) => units,
        None if card.is_some_and(crate::arc::Card::careful) => 256,
        None => 0,
    }
}

/// The length of a draw or a compute dispatch ([`list_cut`]).
const DRAW: u32 = crate::barriers::weight::WORK;

/// That of a copy, a clear or a resolve.
const COPY: u32 = crate::barriers::weight::COPY;

/// That of a mesh dispatch: `LEONIDA_LIST_CUT_MESH`, 8.
fn mesh_length() -> u32 {
    static UNITS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *UNITS.get_or_init(|| {
        std::env::var("LEONIDA_LIST_CUT_MESH").ok().and_then(|v| v.trim().parse().ok()).filter(|&n| n >= DRAW).unwrap_or(16)
    })
}

/// Before a call of the title's of length `units` is recorded into list
/// `this`: where that would take its host list past [`list_cut`], the calls go
/// on in a new one, which runs right behind it and takes what the title set so
/// far, as at a write that ends one ([`end_at_write`]). Nothing where lists are
/// not cut.
fn cut_long(this: This, units: impl FnOnce() -> u32) {
    let most = list_cut();
    if most != 0 && !this.is_null() {
        cut_long_with(this, units(), 0, most, fresh_list);
    }
}

/// [`cut_long`] before a mesh dispatch. An Intel card's list knows by itself whether that puts a mesh pipeline on it
/// ([`crate::barriers::Recorder::weight`]): there is to be room for one, and only one that is put there counts. Any other list
/// counts one for each.
fn cut_long_mesh(this: This) {
    cut_long_meshes(this, 0);
}

/// [`cut_long_mesh`] before a call that may ask for more than one, which take `further` units beside the first
/// ([`crate::barriers::weight::further`]).
fn cut_long_meshes(this: This, further: u32) {
    let most = list_cut();
    if most != 0 && !this.is_null() {
        // SAFETY: as in `cut_long_with`.
        let knows = unsafe { &*this.cast::<List>() }.host.as_ref().is_some_and(|host| host.list.is_weighed());
        let units = mesh_length().min(crate::barriers::weight::mesh());
        let (units, room) = if knows { (units, mesh_length() - units) } else { (mesh_length(), 0) };
        cut_long_with(this, units.saturating_add(further), room, most, fresh_list);
    }
}

/// `room`: units the call may take beside its own.
fn cut_long_with(this: This, units: u32, room: u32, most: u32, make_fresh: impl FnOnce() -> Option<crate::host::HostList>) {
    // SAFETY: the title passes one of our lists; a list is recorded by one
    // thread at a time and is not submitted while it records.
    let list = unsafe { &mut *this.cast_mut().cast::<List>() };
    let length = list.length.saturating_add(units);
    let Some(current) = list.host.as_ref() else { return };
    // (The title's calls, or what they and the layer's own work came to in the list, whichever is more: that on Intel cards.)
    let came_to = if current.list.is_weighed() { current.list.weight() } else { 0 };
    if length.max(came_to.saturating_add(units)).saturating_add(room) < most {
        list.length = length;
        return;
    }
    // (Nothing but state so far: another list would be no shorter.)
    if current.untouched() {
        list.length = units;
        return;
    }
    let Some(fresh) = make_fresh() else {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!("command lists: no host list to go on in, a long one stays whole (said once)"));
        return;
    };
    go_on_in(list, fresh);
    list.length = units;
}

/// The calls of the title's go on in the host list `fresh`, which runs right behind the one so far and takes what the title
/// set so far.
fn go_on_in(list: &mut List, fresh: crate::host::HostList) {
    let Some(current) = list.host.as_ref() else { return };
    // The title's queries open here go on in the next part.
    let open = crate::query::hand_over(current);
    current.close();
    if let Some(done) = list.host.replace(fresh) {
        let waits = std::mem::take(&mut list.gate);
        list.earlier.push(Part { waits, host: done });
    }
    if let Some(host) = list.host.as_ref() {
        list.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replay(host);
        crate::query::take_over(host, open);
        replay_open_pix_if(list, host, crate::pix::forward_enabled());
    }
}

/// Records a mesh draw of the title's into list `this` by `draw`. Where the first one with a program runs alone on the card
/// (`crate::firstalone`), that one goes into a host list of its own: it is not recorded the first time, and made again there.
fn mesh_draw(this: This, kind: crate::firstalone::Kind, draw: impl Fn(&crate::host::HostList, &mut crate::draw::State)) {
    if crate::firstalone::on() {
        mesh_draw_with(this, kind, draw, fresh_list);
    } else {
        with_state(this, draw);
    }
}

fn mesh_draw_with(
    this: This,
    kind: crate::firstalone::Kind,
    draw: impl Fn(&crate::host::HostList, &mut crate::draw::State),
    make_fresh: impl Fn() -> Option<crate::host::HostList>,
) {
    let mut asked = false;
    with_state(this, |list, s| {
        s.alone.may_ask(kind);
        draw(list, s);
        asked = s.alone.asked();
    });
    if !asked {
        return;
    }
    let own = has_nothing_yet(this, &make_fresh);
    let mut alone = false;
    with_state(this, |list, s| {
        if own {
            crate::barriers::everything(list);
            s.alone.has_its_own();
        }
        draw(list, s);
        if let Some(drawn) = s.alone.drawn() {
            crate::barriers::everything(list);
            list.runs_alone(drawn);
            alone = true;
        }
    });
    if alone {
        has_nothing_yet(this, &make_fresh);
    }
}

/// Whether the host list of `this` has nothing but state, another one put in its place for that where it has: false where
/// there is none.
fn has_nothing_yet(this: This, make_fresh: impl Fn() -> Option<crate::host::HostList>) -> bool {
    // SAFETY: the title passes one of our lists; a list is recorded by one
    // thread at a time and is not submitted while it records.
    let list = unsafe { &mut *this.cast_mut().cast::<List>() };
    let Some(current) = list.host.as_ref() else { return false };
    if current.untouched() {
        return true;
    }
    let Some(fresh) = make_fresh() else {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!("command lists: no host list for a draw that runs alone, or for what comes behind it (said once)"));
        return false;
    };
    go_on_in(list, fresh);
    list.length = 0;
    true
}

/// Draw states of lists that have run, cleared (`State::clear`), for the
/// title's lists whose state goes with their submission ([`detach`]): a
/// state taken new there grew its vectors and maps again in every
/// recording. At most [`IDLE_MOST`]'s count of them.
static SPARE_STATES: std::sync::Mutex<Vec<Box<crate::draw::State>>> = std::sync::Mutex::new(Vec::new());

/// A cleared draw state ([`SPARE_STATES`]), or a new one.
fn spare_state() -> Box<crate::draw::State> {
    let spare = SPARE_STATES.lock().unwrap_or_else(|e| e.into_inner()).pop();
    spare.unwrap_or_else(rooms::spare)
}

/// A host list that has run and was given back ([`IDLE`]), if one is kept.
fn idle_list() -> Option<crate::host::HostList> {
    let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
    let Idle(list, bytes) = idle.0.pop()?;
    idle.1 -= bytes;
    Some(list)
}

/// A host list open for recording on one of this thread's allocators (for
/// the part after a cut): one that has run, or a new one.
fn fresh_list() -> Option<crate::host::HostList> {
    match idle_list() {
        Some(list) => {
            list.open();
            Some(list)
        }
        None => crate::host::host().and_then(|h| {
            let mut list = h.new_list().ok()?;
            list.mark_title();
            Some(list)
        }),
    }
}

/// A closed host list on no allocator, for a title list whose host side a
/// submission takes: the title's next call on its list is a reset, which
/// opens it on the thread that records ([`reset`]). One that has run, or a
/// new one.
fn spare_list() -> Option<crate::host::HostList> {
    idle_list().or_else(|| {
        crate::host::host().and_then(|h| {
            let mut list = h.new_closed_list().ok()?;
            list.mark_title();
            Some(list)
        })
    })
}

/// With `LEONIDA_LIST_TAKE_GUARD`, held while a submission looks at the host
/// sides of title lists and while it takes them. The title submits some lists
/// again and again with no reset between (its pipeline syncs); two of its
/// threads may name one on two queues at once, and nothing else keeps the
/// taking on one queue ([`detach`], [`detach_parts`]: the list's host side is
/// replaced) apart from the look or the taking on the other. Lock order: the
/// submission lock first, then this one; nothing is waited for under it.
static TAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn take_guard() -> Option<std::sync::MutexGuard<'static, ()>> {
    crate::perf_flags::list_take_guard().then(|| TAKING.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The host side of title list `list` for a submission that takes it. With
/// `LEONIDA_LIST_SPARE_LAZY` (`lazy`) the list is left without one until its
/// next reset, which takes a spare; a list submitted again with no reset
/// since takes a closed spare for its pipeline syncs ([`taking`]). Else a
/// spare takes its place at once. Ported from a GPL-3.0 port (see
/// docs/credits.md).
fn take_host<H>(host: &mut Option<H>, again: bool, lazy: bool, spare: impl FnOnce() -> Option<H>) -> Option<H> {
    if !lazy {
        return host.replace(spare()?);
    }
    if again && host.is_none() { spare() } else { host.take() }
}

/// The host sides of lists whose submission has run (submissions are
/// waited for; `ran` names the ones it ran, by their place in `lists`):
/// what they held is let go, as before, and the host lists are given back
/// (their allocators with them) and kept for [`fresh_list`] and
/// [`spare_list`].
pub(crate) fn recycle(lists: Vec<Detached>, ran: &[usize]) {
    let keep_all = keep_command_memory();
    if crate::perf_flags::opt_list_reuse() {
        let mut states = Vec::with_capacity(lists.len());
        let mut to_idle = Vec::with_capacity(lists.len());
        let idle_len = IDLE.lock().unwrap_or_else(|e| e.into_inner()).0.len();
        let mut projected = idle_len;
        for (i, Detached { host, _uploads, _state }) in lists.into_iter().enumerate() {
            if let Some(mut state) = _state {
                state.has_run();
                states.push(state);
            }
            drop(_uploads);
            if !keep_all && !ran.contains(&i) {
                #[cfg(feature = "diagnostics")]
                crate::copystat::add(crate::copystat::C::HostListsNotRun, 1);
                continue;
            }
            if !keep_all && projected >= IDLE_MOST.0 {
                #[cfg(feature = "diagnostics")]
                crate::copystat::add(crate::copystat::C::HostListsOver, 1);
                continue;
            }
            host.release();
            let bytes = host.scratch_kept();
            to_idle.push((host, bytes));
            projected += 1;
        }
        if !states.is_empty() {
            let mut spare = SPARE_STATES.lock().unwrap_or_else(|e| e.into_inner());
            for state in states {
                if spare.len() < IDLE_MOST.0 {
                    spare.push(state);
                } else {
                    break;
                }
            }
        }
        if !to_idle.is_empty() {
            let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
            for (host, bytes) in to_idle {
                if keep_all || idle.0.len() < IDLE_MOST.0 && idle.1 + bytes <= IDLE_MOST.1 {
                    idle.0.push(Idle(host, bytes));
                    idle.1 += bytes;
                } else {
                    #[cfg(feature = "diagnostics")]
                    crate::copystat::add(crate::copystat::C::HostListsOver, 1);
                }
            }
        }
        return;
    }
    for (i, Detached { host, _uploads, _state }) in lists.into_iter().enumerate() {
        // The descriptor slots and the upload memory its commands named
        // (the state cleared as dropping it did, and kept for another).
        if let Some(mut state) = _state {
            state.has_run();
            let mut spare = SPARE_STATES.lock().unwrap_or_else(|e| e.into_inner());
            if spare.len() < IDLE_MOST.0 {
                spare.push(state);
            }
        }
        drop(_uploads);
        if !keep_all && !ran.contains(&i) {
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::HostListsNotRun, 1);
            continue;
        }
        if !keep_all && IDLE.lock().unwrap_or_else(|e| e.into_inner()).0.len() >= IDLE_MOST.0 {
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::HostListsOver, 1);
            continue;
        }
        // As the title's reset does: what the list kept for its commands
        // goes; and its allocators' leases.
        host.release();
        let bytes = host.scratch_kept();
        let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
        if keep_all || idle.0.len() < IDLE_MOST.0 && idle.1 + bytes <= IDLE_MOST.1 {
            idle.0.push(Idle(host, bytes));
            idle.1 += bytes;
        } else {
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::HostListsOver, 1);
        }
    }
}

/// A wait for a memory value recorded into list `this`: the list is cut
/// there (`crate::queue`). On the console the queue runs the
/// list up to the wait, stands there until the value is in memory, and
/// runs on; the list's bottom-of-pipe writes before the wait are done by
/// then, and other queues may be waiting for exactly those. So the
/// recording is cut here: the host list so far is closed and kept as a
/// part of its own ([`Part`]), the title's calls record into a new host
/// list from here on, and the wait stands before that one. A submission
/// then gives the queue the parts in order ([`detach_parts`]).
///
/// A wait before any work (the first call after a reset, or a wait right
/// after another) cuts nothing: it joins the waits before the current
/// host list.
///
/// The host list after a wait begins with no barrier: what another queue
/// wrote before the value, ordered on the console by the signal and the
/// wait alone, ran in an earlier `ExecuteCommandLists` call, whose
/// completion orders it (`crate::barriers`, the module header).
///
/// A bottom-of-pipe value write that a queue may wait for ends its host
/// list too ([`end_at_write`]), so that a waiter goes behind what was
/// recorded before the write and nothing after it.
fn cut(this: This, wait: ValueWait) {
    cut_with(this, wait, crate::pix::forward_enabled(), fresh_list);
}

fn cut_with(
    this: This,
    wait: ValueWait,
    forward_pix: bool,
    make_fresh: impl FnOnce() -> Option<crate::host::HostList>,
) {
    waited_at(&wait);
    if this.is_null() {
        return;
    }
    // SAFETY: the title passes one of our lists; a list is recorded by one
    // thread at a time and is not submitted while it records.
    let list = unsafe { &mut *this.cast_mut().cast::<List>() };
    let Some(current) = list.host.as_ref() else {
        return;
    };
    if current.untouched() {
        list.gate.push(wait);
        return;
    }
    let Some(fresh) = make_fresh() else {
        // shortcut: without a new host list the wait stands before the part
        // it was recorded in.
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!("command lists: no host list for the part after a wait; the wait moves to the part's start (said once)"));
        list.gate.push(wait);
        return;
    };
    // The title's queries open here go on in the next part.
    let open = crate::query::hand_over(current);
    current.close();
    static CUTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if CUTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 4 {
        tracing::debug!(parts = list.earlier.len() + 2, "command lists: a list is cut at a wait for a memory value");
    }
    if let Some(done) = list.host.replace(fresh) {
        let waits = std::mem::replace(&mut list.gate, vec![wait]);
        list.earlier.push(Part { waits, host: done });
    }
    list.length = 0;
    // What the title set so far, on the new host list.
    if let Some(host) = list.host.as_ref() {
        list.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replay(host);
        crate::query::take_over(host, open);
        replay_open_pix_if(list, host, forward_pix);
    }
}

/// The memory value waits have named, as the 8-byte words they read: a
/// bottom-of-pipe value write into one of them ends its host list
/// ([`end_at_write`]). The title waits for values in slots it keeps for
/// the purpose and writes them every frame (its cross-queue fences), so a
/// slot is named by the first frame's waits; a write into a slot no wait
/// has named yet counts when its flight has run, later than its place,
/// never earlier.
static WAITED: std::sync::Mutex<Option<std::collections::HashSet<u64>>> = std::sync::Mutex::new(None);

/// Notes the memory `wait` reads ([`WAITED`]).
fn waited_at(wait: &ValueWait) {
    let (address, bytes) = wait.place();
    if address == 0 {
        return;
    }
    let mut waited = WAITED.lock().unwrap_or_else(|e| e.into_inner());
    let words = waited.get_or_insert_with(Default::default);
    for word in (address as u64 & !7..address as u64 + bytes as u64).step_by(8) {
        words.insert(word);
    }
}

/// Whether a value wait has named any of the `bytes` at `address`
/// ([`WAITED`]).
fn waited(address: u64, bytes: usize) -> bool {
    let waited = WAITED.lock().unwrap_or_else(|e| e.into_inner());
    let Some(words) = waited.as_ref() else {
        return false;
    };
    (address & !7..address + bytes as u64).step_by(8).any(|word| words.contains(&word))
}

/// A bottom-of-pipe value write into memory a value wait has named
/// ([`WAITED`]), recorded into list `this`: on the console it is made when
/// the work recorded before it in the queue has run, and a queue waiting
/// for it goes on from there, while the work recorded after it runs on.
/// So the host list so far takes the write as its last thing, is closed
/// and kept as a part of its own ([`Part`], with no wait before the part
/// after it), and the title's calls record into a new host list from here
/// on, which takes what the title set so far, as at a wait ([`cut`]). The
/// submission sends the lists in groups, a fence signal behind each list
/// that ends at such a write (`crate::host::Host::submit`), and a queue
/// waiting for the value goes behind that signal.
///
/// With nothing recorded since a part that ended at a write, and no wait
/// between, the write joins that part: nothing lies between the two
/// places. Without a new host list the write stays in the host list it was
/// recorded in and counts when that one has run (said once, counted).
fn end_at_write(this: This, address: u64, what: Written, bytes: usize) {
    end_at_write_with(
        this,
        address,
        what,
        bytes,
        crate::pix::forward_enabled(),
        fresh_list,
    );
}

fn end_at_write_with(
    this: This,
    address: u64,
    what: Written,
    bytes: usize,
    forward_pix: bool,
    make_fresh: impl FnOnce() -> Option<crate::host::HostList>,
) {
    use crate::queues::{WRITE_ENDED, WRITE_JOINED, WRITE_NO_LIST, write};
    // SAFETY: the title passes one of our lists; a list is recorded by one
    // thread at a time and is not submitted while it records.
    let list = unsafe { &mut *this.cast_mut().cast::<List>() };
    let Some(current) = list.host.as_ref() else {
        return;
    };
    if list.gate.is_empty()
        && current.untouched()
        && let Some(last) = list.earlier.last()
        && last.host.ends_at_write()
    {
        defer_write_on(&last.host, address, what, bytes);
        write(WRITE_JOINED);
        return;
    }
    defer_write_on(current, address, what, bytes);
    let Some(fresh) = make_fresh() else {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(
                "command lists: no host list for the part after a bottom-of-pipe write; it counts when its list has run \
                 (said once)"
            )
        });
        write(WRITE_NO_LIST);
        return;
    };
    // The title's queries open here go on in the next part.
    let open = crate::query::hand_over(current);
    current.end_at_write();
    current.close();
    static ENDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if ENDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 4 {
        tracing::debug!(
            parts = list.earlier.len() + 2,
            address = format_args!("{address:#x}"),
            "command lists: a host list ends at a bottom-of-pipe write a queue may wait for"
        );
    }
    if let Some(done) = list.host.replace(fresh) {
        let waits = std::mem::take(&mut list.gate);
        list.earlier.push(Part { waits, host: done });
    }
    list.length = 0;
    // What the title set so far, on the new host list.
    if let Some(host) = list.host.as_ref() {
        list.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replay(host);
        crate::query::take_over(host, open);
        replay_open_pix_if(list, host, forward_pix);
    }
    write(WRITE_ENDED);
}

/// Whether title list `list` recorded a wait for a memory value: then a
/// submission gives it to its queue part by part ([`detach_parts`]).
fn waits_in(list: &List) -> bool {
    !list.gate.is_empty() || list.earlier.iter().any(|p| !p.waits.is_empty())
}

/// Whether list `this` recorded a wait for a memory value (with waits cut
/// into lists).
pub(crate) fn cut_list(this: This) -> bool {
    if this.is_null() {
        return false;
    }
    // SAFETY: one of our lists, closed and submitted: nothing records
    // into it.
    waits_in(unsafe { &*this.cast::<List>() })
}

/// What a queue is given for submitted lists that were cut at their waits:
/// the waits it stands at, the host lists it runs once they are met, and
/// the order those run in.
pub(crate) type Parts = Vec<(Vec<ValueWait>, Vec<Detached>, Vec<usize>)>;

/// Takes the host sides of the submitted `lists`, part by part ([`cut`]),
/// and leaves each list a closed host list for its next reset, as
/// [`detach`] does. What comes back is in the order the queue runs it: a
/// new entry starts at every part that has waits; host lists without
/// waits join the entry before them. The list's upload memory and draw
/// state (its dynamic descriptor slots) go with its last part, which runs
/// last.
/// shortcut: a list the submission names a second time runs again only if
/// it has no wait and its host lists are in the entry being filled;
/// otherwise the second naming is dropped (logged once).
pub(crate) fn detach_parts(lists: &[This]) -> Parts {
    let _taking = take_guard();
    let mut parts: Parts = vec![(Vec::new(), Vec::new(), Vec::new())];
    // The lists taken: where its host lists are (entry, places), or none
    // for a list with a wait.
    let mut seen: Vec<(This, Option<(usize, Vec<usize>)>)> = Vec::new();
    for &this in lists {
        if this.is_null() {
            continue;
        }
        if let Some((_, at)) = seen.iter().find(|(t, _)| *t == this) {
            match at {
                Some((entry, places)) if entry + 1 == parts.len() => parts[*entry].2.extend_from_slice(places),
                _ => {
                    static ONCE: std::sync::Once = std::sync::Once::new();
                    ONCE.call_once(|| {
                        tracing::warn!(
                            "command lists: a list named twice by a submission that waits for memory values runs once \
                             (said once)"
                        )
                    });
                }
            }
            continue;
        }
        // SAFETY: one of our lists, closed and submitted: nothing records
        // into it until the title resets it.
        let list = unsafe { &mut *this.cast_mut().cast::<List>() };
        let again = list.taken.load(std::sync::atomic::Ordering::Relaxed);
        let Some(host) = take_host(&mut list.host, again, crate::perf_flags::list_spare_lazy(), spare_list) else {
            continue;
        };
        taking(list, list.earlier.first().map_or(&host, |part| &part.host));
        let earlier = std::mem::take(&mut list.earlier);
        list.length = 0;
        let gate = std::mem::take(&mut list.gate);
        let uploads = std::mem::take(&mut *list.uploads.lock().unwrap_or_else(|e| e.into_inner()));
        let spare = spare_state();
        let mut state = std::mem::replace(&mut *list.state.lock().unwrap_or_else(|e| e.into_inner()), spare);
        state.submitted();
        let single = gate.is_empty() && earlier.iter().all(|part| part.waits.is_empty());
        let mut pieces: Vec<(Vec<ValueWait>, Detached)> = earlier
            .into_iter()
            .map(|part| {
                (
                    part.waits,
                    Detached {
                        host: part.host,
                        _uploads: Vec::new(),
                        _state: None,
                    },
                )
            })
            .collect();
        pieces.push((
            gate,
            Detached {
                host,
                _uploads: uploads,
                _state: Some(state),
            },
        ));
        let mut places = Vec::new();
        for (waits, detached) in pieces {
            if !waits.is_empty() {
                parts.push((waits, Vec::new(), Vec::new()));
            }
            let entry = parts.len() - 1;
            let (_, taken, order) = &mut parts[entry];
            let place = taken.len();
            order.push(place);
            taken.push(detached);
            places.push(place);
        }
        seen.push((this, single.then(|| (parts.len() - 1, places))));
    }
    // (The first entry is empty if the first list begins with a wait.)
    parts.retain(|(_, taken, _)| !taken.is_empty());
    parts
}

/// A submission takes `host`, the first host list of title list `list`:
/// it is told what the title's list holds that the host lists do not show
/// ([`crate::host::Repeat`]). A list submitted again with no reset since
/// (the title's setup lists, recorded once) has a host side given back by
/// then, holding nothing (it is not run): what its first submission ran is
/// not run again, but its pipeline syncs are ([`crate::host::Host`]'s
/// submission).
fn taking(list: &List, host: &crate::host::HostList) {
    use std::sync::atomic::Ordering::Relaxed;
    let again = list.taken.swap(true, Relaxed);
    if !again {
        list.worked.store(!host.untouched(), Relaxed);
    }
    host.mark(crate::host::Repeat {
        syncs: list.syncs.load(Relaxed) > 0,
        again,
        worked: again && list.worked.load(Relaxed),
    });
}

/// Takes the host sides of submitted lists without waits for memory values
/// (each once, however often the submission names it) and leaves each list
/// a closed host list for its next reset ([`spare_list`]): what was taken,
/// and which of them run in what order. A list cut at its bottom-of-pipe
/// writes ([`end_at_write`]) gives its parts in order, its upload memory and
/// draw state going with the last.
pub(crate) fn detach(lists: &[This]) -> (Vec<Detached>, Vec<usize>) {
    let _taking = take_guard();
    let mut taken: Vec<Detached> = Vec::new();
    // The lists taken, with the places of their host lists in `taken`.
    let mut seen: Vec<(This, Vec<usize>)> = Vec::new();
    let mut order = Vec::new();
    for &this in lists {
        if this.is_null() {
            continue;
        }
        if let Some((_, places)) = seen.iter().find(|(t, _)| *t == this) {
            order.extend_from_slice(places);
            continue;
        }
        // SAFETY: one of our lists, closed and submitted: nothing records
        // into it until the title resets it.
        let list = unsafe { &mut *this.cast_mut().cast::<List>() };
        let again = list.taken.load(std::sync::atomic::Ordering::Relaxed);
        let Some(host) = take_host(&mut list.host, again, crate::perf_flags::list_spare_lazy(), spare_list) else {
            continue;
        };
        taking(list, list.earlier.first().map_or(&host, |part| &part.host));
        let earlier = std::mem::take(&mut list.earlier);
        list.length = 0;
        let uploads = std::mem::take(&mut *list.uploads.lock().unwrap_or_else(|e| e.into_inner()));
        let spare = spare_state();
        let mut state = std::mem::replace(&mut *list.state.lock().unwrap_or_else(|e| e.into_inner()), spare);
        state.submitted();
        let mut places = Vec::with_capacity(earlier.len() + 1);
        for part in earlier {
            places.push(taken.len());
            taken.push(Detached {
                host: part.host,
                _uploads: Vec::new(),
                _state: None,
            });
        }
        places.push(taken.len());
        taken.push(Detached {
            host,
            _uploads: uploads,
            _state: Some(state),
        });
        order.extend_from_slice(&places);
        seen.push((this, places));
    }
    (taken, order)
}

pub(crate) extern "system" fn create_allocator(
    _: This,
    kind: u32,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    let allocator = Box::new(Allocator {
        object: Object::new(&ALLOCATOR_FUNCTIONS),
        kind,
    });
    object::hand_out(ALLOCATOR, allocator, iid, &ALLOCATOR_IIDS, out)
}

/// Lists start open, as in D3D12.
pub(crate) extern "system" fn create_list(
    _: This,
    _nodes: u32,
    kind: u32,
    allocator: This,
    pipeline: This,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    new_list(kind, allocator, pipeline, iid, out)
}

/// The console's list creation: type, flags, node mask and barrier batch
/// size in a description.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct ListDesc {
    kind: u32,
    flags: u32,
    nodes: u32,
    barrier_batch: u32,
}

pub(crate) extern "system" fn create_list_x(
    _: This,
    desc: *const ListDesc,
    allocator: This,
    pipeline: This,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    tracing::debug!(?desc, "command lists: console command list made");
    new_list(desc.kind, allocator, pipeline, iid, out)
}

/// `pipeline` is the list's initial pipeline (null: none), bound until the
/// title sets another, as after a reset.
fn new_list(
    kind: u32,
    allocator: This,
    pipeline: This,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    if allocator.is_null() {
        return E_INVALIDARG;
    }
    tracing::debug!(kind, "command lists: made");
    let notes = notes::made();
    let list = Box::new(List {
        object: match (crate::device::newer(), &notes) {
            (true, None) => Object::new(&NEWER_LIST_FUNCTIONS),
            (false, None) => Object::new(&LIST_FUNCTIONS),
            (true, Some(_)) => Object::new(&notes::NEWER_LIST_FUNCTIONS),
            (false, Some(_)) => Object::new(&notes::LIST_FUNCTIONS),
        },
        kind,
        put: [0; 5],
        reserved: [0; 64],
        graphics_root_headers: [0; 128],
        compute_root_headers: [0; 128],
        pipeline_shadow: [0; 8],
        newer: [0; 256],
        uploads: Default::default(),
        host: crate::host::host().and_then(|h| match h.new_list() {
            Ok(mut list) => {
                list.mark_title();
                Some(list)
            }
            Err(e) => {
                tracing::warn!(error = %e, "command lists: no host command list");
                None
            }
        }),
        state: {
            let mut state = Box::<crate::draw::State>::default();
            state.set_pipeline(pipeline);
            std::sync::Mutex::new(state)
        },
        earlier: Vec::new(),
        gate: Vec::new(),
        taken: std::sync::atomic::AtomicBool::new(false),
        worked: std::sync::atomic::AtomicBool::new(false),
        syncs: std::sync::atomic::AtomicU32::new(0),
        open_events: std::sync::Mutex::new(OpenEvents::default()),
        phase: Default::default(),
        length: 0,
        notes,
    });
    notes::belong_to(&list);
    object::hand_out(LIST, list, iid, &LIST_IIDS, out)
}

extern "system" fn allocator_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    let found = object::is(iid, &ALLOCATOR_IIDS).then_some(this);
    object::answer(ALLOCATOR, iid, found, out)
}
extern "system" fn allocator_release(this: This) -> u32 {
    object::release_boxed_unnamed::<Allocator>(this)
}
/// Nothing is recorded, so there is nothing to free.
extern "system" fn allocator_reset(_: This) -> HRESULT {
    S_OK
}

extern "system" fn list_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    object::answer(LIST, iid, object::is(iid, &LIST_IIDS).then_some(this), out)
}
extern "system" fn list_release(this: This) -> u32 {
    object::release_boxed::<List>(this)
}
extern "system" fn list_type(this: This) -> u32 {
    // SAFETY: `this` is one of our lists.
    unsafe { (*this.cast::<List>()).kind }
}
extern "system" fn close(this: This) -> HRESULT {
    end_recording(this);
    phase_closed(this);
    S_OK
}

/// Of a list's close, what ends the recording.
fn end_recording(this: This) {
    let _zone = leonida_tracy::zone!("list: close");
    let _work = crate::phasework::enter(crate::phasework::Kind::ListEnds);
    if let Some(host) = host_list(this) {
        crate::descriptor::host::clear_list_memo(std::ptr::from_ref(host) as usize);
        host.close();
        // SAFETY: the title passes one of our lists.
        rooms::closed(unsafe { &(*this.cast::<List>()).state });
    }
}

/// And what the title's render phase it was recorded in counts of it.
fn phase_closed(this: This) {
    if crate::phasestats::on() && !this.is_null() {
        // SAFETY: the title passes one of our lists.
        crate::phasestats::list_closed(unsafe { &(*this.cast::<List>()).phase });
    }
}
extern "system" fn reset(this: This, allocator: This, pipeline: This) -> HRESULT {
    if allocator.is_null() {
        return E_INVALIDARG;
    }
    empty(this);
    begin_recording(this, pipeline);
    S_OK
}

/// Of a list's reset, what lets the recording before go.
fn empty(this: This) {
    leonida_tracy::title_thread_name("title: records lists");
    let _zone = leonida_tracy::zone!("list: reset");
    let _work = crate::phasework::enter(crate::phasework::Kind::ListEnds);
    crate::dlssfg::discard_recording(this);
    // Every submission of the list has run (submissions are waited for).
    // SAFETY: the title passes one of our lists.
    let uploads = unsafe { &(*this.cast::<List>()).uploads };
    uploads.lock().unwrap_or_else(|e| e.into_inner()).clear();
    // SAFETY: as above.
    crate::phasestats::list_reset(unsafe { &(*this.cast::<List>()).phase });
    // The parts of a recording that was cut and never submitted go with it
    // (a submission takes the parts it runs).
    {
        // SAFETY: the title passes one of our lists, and neither records
        // into it nor submits it during its reset.
        let list = unsafe { &mut *this.cast_mut().cast::<List>() };
        if keep_command_memory() {
            list.earlier.drain(..).for_each(|part| keep(part.host));
        }
        list.earlier.clear();
        list.gate.clear();
        list.length = 0;
        // (Left without a host side by its last submission: [`take_host`].)
        if list.host.is_none() && list.taken.load(std::sync::atomic::Ordering::Relaxed) {
            list.host = spare_list();
        }
        list.taken.store(false, std::sync::atomic::Ordering::Relaxed);
        list.worked.store(false, std::sync::atomic::Ordering::Relaxed);
        list.syncs.store(0, std::sync::atomic::Ordering::Relaxed);
        list.open_events
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

/// And what begins the next one, on the thread that records it.
fn begin_recording(this: This, pipeline: This) {
    let _work = crate::phasework::enter(crate::phasework::Kind::ListEnds);
    if !this.is_null() {
        // SAFETY: the title passes one of our lists.
        rooms::opened(unsafe { &(*this.cast::<List>()).state });
    }
    with_state_raw(this, false, |host, state| {
        crate::descriptor::host::clear_list_memo(std::ptr::from_ref(host) as usize);
        host.reset();
        crate::cardzones::own(host, crate::cardzones::START);
        state.reset(pipeline);
    });
}

/// A resource barrier as titles pass it: type, flags, then a resource and
/// either a subresource and two states (transition) or a second resource
/// (aliasing). The same layout as the host's.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Barrier {
    kind: u32,
    flags: u32,
    first: This,
    second: u64,
    last: u64,
}

enum LegacyBarrierHost<T, H> {
    Null,
    Owned(This, H),
    Twin(This, T),
}

/// Resolves a legacy aliasing (`kind == 1`) or UAV (`kind == 2`) barrier to
/// host resource pointers and commits list retention (`hold_twin` / `hold_owned`)
/// only if every non-null resource on the barrier resolves.
fn resolve_legacy_barrier<T, H>(
    b: &Barrier,
    mut resolve: impl FnMut(This, bool) -> Option<LegacyBarrierHost<T, H>>,
    mut hold_twin: impl FnMut(T),
    mut hold_owned: impl FnMut(H),
) -> Option<Barrier> {
    let mut commit = |resolved: Option<LegacyBarrierHost<T, H>>, fallback: This| -> This {
        match resolved {
            None => fallback,
            Some(LegacyBarrierHost::Null) => std::ptr::null(),
            Some(LegacyBarrierHost::Owned(ptr, owned)) => {
                hold_owned(owned);
                ptr
            }
            Some(LegacyBarrierHost::Twin(ptr, twin)) => {
                hold_twin(twin);
                ptr
            }
        }
    };
    match b.kind {
        1 => {
            let first = if b.first.is_null() { None } else { Some(resolve(b.first, false)?) };
            let second = if b.second == 0 { None } else { Some(resolve(b.second as This, false)?) };
            Some(Barrier {
                first: commit(first, b.first),
                second: commit(second, std::ptr::null()) as u64,
                ..*b
            })
        }
        2 => {
            let first = if b.first.is_null() { None } else { Some(resolve(b.first, true)?) };
            Some(Barrier {
                first: commit(first, b.first),
                ..*b
            })
        }
        _ => None,
    }
}

/// The barrier on host resources, or `None` if it names a resource the host
/// GPU does not have (buffers so far), or is a transition of a texture:
/// recorded here as the texture barrier it stands for
/// (`crate::barriers::title_transition`), or kept in `moved` to be recorded
/// with the call's other transitions (`LEONIDA_BARRIER_GROUPS`).
fn host_barrier(
    list: &crate::host::HostList,
    b: &Barrier,
    moved: Option<&mut Vec<(usize, u32, u32, u32)>>,
) -> Option<Barrier> {
    use windows::core::Interface;
    if b.kind == 0 {
        // A split barrier's first half: its second half transitions.
        const BEGIN_ONLY: u32 = 1;
        if b.flags & BEGIN_ONLY != 0 {
            return None;
        }
        if crate::resource::host_side(b.first).is_some() {
            let (subresource, before) = (b.second as u32, (b.second >> 32) as u32);
            match moved {
                Some(moved) => moved.push((b.first as usize, subresource, before, b.last as u32)),
                None => crate::barriers::title_transition(list, b.first as usize, subresource, before, b.last as u32),
            }
        }
        return None;
    }
    // A title texture's host texture is named by enhanced barriers alone
    // (`crate::barriers`): a legacy barrier that names one names no
    // resource on the host. A texture of the layer's own (an object at a
    // loaded handle) or a depth texture's colour twin is retained on the
    // host list until reset so the host resource outlives any title release.
    let resolve = |r: This, prefer_twin: bool| -> Option<
        LegacyBarrierHost<
            std::sync::Arc<crate::resource::Twin>,
            std::sync::Arc<crate::resource::HostTexture>,
        >,
    > {
        let (copy, twin) = crate::resource::host_side(r)?;
        if prefer_twin
            && let Some(twin) = twin.as_ref().and_then(|late| late.there())
        {
            #[cfg(feature = "diagnostics")]
            let _ = crate::resource::twin_resource(r);
            return Some(LegacyBarrierHost::Twin(
                twin.colour.texture.as_raw().cast_const().cast(),
                twin.clone(),
            ));
        }
        if copy.rest().is_some() {
            Some(LegacyBarrierHost::Owned(
                copy.texture.as_raw().cast_const().cast(),
                copy.clone(),
            ))
        } else {
            Some(LegacyBarrierHost::Null)
        }
    };
    resolve_legacy_barrier(
        b,
        resolve,
        |twin| list.holds_twin(&twin),
        |copy| list.hold(Box::new(copy)),
    )
}

/// An unordered access barrier on every resource: earlier shader writes
/// finish before later work reads or writes.
const UAV_BARRIER: Barrier = Barrier {
    kind: 2,
    flags: 0,
    first: std::ptr::null(),
    second: 0,
    last: 0,
};

/// Returns the console's barrier "actions" (none).
extern "system" fn barrier(this: This, count: u32, barriers: *const Barrier) -> u32 {
    let _zone = leonida_tracy::zone_fine!("list: barrier");
    let _work = crate::phasework::enter(crate::phasework::Kind::Barriers);
    cut_long(this, || 1);
    if let Some(list) = host_list(this)
        && !barriers.is_null()
    {
        // SAFETY: the title passes `count` barriers.
        let barriers = unsafe { std::slice::from_raw_parts(barriers, count as usize) };
        // The call's transitions go to the host together, in the order the
        // title gave them (`crate::barriers::title_transitions`).
        let grouped = crate::perf_flags::barrier_groups();
        let mut moved: Vec<(usize, u32, u32, u32)> = Vec::new();
        let mut host: Vec<Barrier> = barriers
            .iter()
            .filter_map(|b| host_barrier(list, b, grouped.then_some(&mut moved)))
            .collect();
        crate::barriers::title_transitions(list, &moved);
        // Buffers have host copies, not resources the barrier can name:
        // a barrier on one waits for every shader write before it (and, where
        // shaders read constants through constant buffer views, every access
        // waits for every access: `crate::barriers::buffer_waits`).
        let buffers = barriers.iter().any(|b| {
            b.kind != 1 && !b.first.is_null() && crate::resource::buffer_bytes(b.first).is_some()
        });
        let (uav, global) = crate::barriers::buffer_waits(buffers, leonida_shader::emit::constants_as_cbv());
        if uav {
            host.push(UAV_BARRIER);
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::WaitsForBuffers, 1);
        }
        if !host.is_empty() {
            list.noted_barrier();
            #[cfg(feature = "diagnostics")]
            crate::barriers::other_barrier(list);
            use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER;
            const _: () = assert!(size_of::<Barrier>() == size_of::<D3D12_RESOURCE_BARRIER>());
            // SAFETY: the same layout; borrowed resource pointers, never
            // released through this slice.
            let host = unsafe {
                std::slice::from_raw_parts(
                    host.as_ptr().cast::<D3D12_RESOURCE_BARRIER>(),
                    host.len(),
                )
            };
            // SAFETY: an open list and live resources.
            unsafe { list.list.ResourceBarrier(host) };
        }
        if let Some(global) = global {
            crate::barriers::buffer_wait(list, global);
        }
    }
    0
}

/// A command of the title's about to be recorded into the list uses
/// title texture `resource` in a way that needs legacy state `state`
/// (`crate::host::HostList::uses`): nothing for a resource with no host
/// texture.
#[cfg_attr(feature = "diagnostics", track_caller)]
pub(crate) fn uses(list: &crate::host::HostList, resource: This, state: u32) {
    if let Some((copy, _)) = crate::resource::host_side(resource) {
        list.uses(resource, copy, state);
    }
}

const COPY_DEST: u32 = 0x400;
const COPY_SOURCE: u32 = 0x800;

/// `len` bytes at `offset` of a title buffer, if they are inside it.
fn buffer_range(buffer: This, offset: u64, len: u64) -> Option<*mut u8> {
    let (data, size) = crate::resource::buffer_bytes(buffer)?;
    let end = offset.checked_add(len)?;
    if end > size {
        tracing::warn!(offset, len, size, "copies: a range reaches outside its buffer");
        return None;
    }
    // SAFETY: inside the buffer, checked above.
    Some(unsafe { data.add(offset as usize) })
}

/// A GPU copy of the title's, `len` bytes from title address `src` to
/// `dst`, of which a side is memory the GPU owns
/// (`crate::regions::owned`), or whose source lies in a buffer object of
/// `crate::bufobj`'s class: recorded where the list stands, on the card,
/// from the source's host copy into the destination's. A side the GPU does
/// not own is handled as a shader's read or write of its copy: the source
/// brought up to date from title memory before the lists, the destination
/// declared written and put back into title memory after the submission. A
/// buffer object's copy holds the object's bytes as they were at the
/// recording (its first use uploads them; `tex_cmd_copy`'s staging buffer
/// is released right after the copy is recorded). False otherwise: the copy
/// is done in title memory at submission, as before.
fn copy_owned(list: &crate::host::HostList, dst: u64, src: u64, len: u64) -> bool {
    let n = len as usize;
    // A buffer object of the class as the destination leaves it first: the
    // copy then finds its mirrored copy.
    crate::bufobj::destination(dst as usize, n);
    // The fed heap (`crate::heapfeed`) as either side: its card buffer holds
    // what the card wrote there, and a copy into it made in title memory
    // would not reach it.
    // A piece (`crate::pieces`) as either side: its bytes are on the card
    // only.
    let owned_side = crate::regions::owned(dst as usize, n)
        || crate::regions::owned(src as usize, n)
        || crate::heapfeed::holds(dst, len)
        || crate::heapfeed::holds(src, len)
        || crate::pieces::holds(dst, len)
        || crate::pieces::holds(src, len);
    if len == 0 || !(owned_side || crate::bufobj::in_one(src as usize, n)) {
        // Partly over a taken buffer (`crate::wcheap`): made in title
        // memory, whose bytes there are not the GPU's (counted).
        if len > 0 && (crate::regions::touches_taken(dst as usize, n) || crate::regions::touches_taken(src as usize, n)) {
            crate::regions::refused(crate::regions::Refused::CopyPart, dst as usize, n);
        }
        return false;
    }
    let (Some(from), Some(to), Some(host)) =
        (crate::shadow::find(src, len), crate::shadow::find(dst, len), crate::host::host())
    else {
        // Only a buffer object's source: done in title memory, which holds
        // its bytes.
        if !owned_side {
            return false;
        }
        crate::regions::refused(crate::regions::Refused::Copy, dst as usize, n);
        return true;
    };
    if from.left(src) < len || to.left(dst) < len {
        if !owned_side {
            return false;
        }
        crate::regions::refused(crate::regions::Refused::Copy, dst as usize, n);
        return true;
    }
    from.refresh(list, src, len, crate::askwhy::Ask::sized(crate::askwhy::Who::CopySource, len));
    to.refresh(list, dst, len, crate::askwhy::Ask::sized(crate::askwhy::Who::CopyDest, len));
    to.gpu_writes(list, dst, len);
    let (at, into) = (from.offset(src), to.offset(dst));
    #[cfg(feature = "diagnostics")]
    if owned_side {
        crate::regions::on_card(dst as usize, src as usize, n);
        list.note_op(|| format!("title copy {src:#x} -> {dst:#x} ({len:#x} bytes) on the card, memory the GPU owns"));
    } else {
        list.note_op(|| format!("title copy {src:#x} -> {dst:#x} ({len:#x} bytes) on the card, from a buffer object's copy"));
    }
    crate::barriers::wait_ahead_of_copy(list);
    // SAFETY: an open list; the ranges lie in the live buffers (checked
    // above), which the list keeps.
    unsafe {
        if std::sync::Arc::ptr_eq(&from, &to) {
            // One buffer: through one of the list's own.
            use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE};
            let Some(through) = host.uav_buffer(crate::hostmem::Pool::Bind, len) else {
                crate::regions::refused(crate::regions::Refused::Copy, dst as usize, n);
                if crate::perf_flags::copy_batch_barriers() {
                    // (the wait ahead may have taken the one behind the copy before)
                    crate::barriers::wait_behind_copy(list);
                }
                return true;
            };
            list.list.CopyBufferRegion(&through, 0, &from.buffer, at, len);
            list.list.ResourceBarrier(&[crate::host::transition(
                &through,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            crate::barriers::wait(list, crate::barriers::Wait::CopyBetween);
            list.list.CopyBufferRegion(&to.buffer, into, &through, 0, len);
            list.keep(&through);
        } else {
            list.list.CopyBufferRegion(&to.buffer, into, &from.buffer, at, len);
        }
    }
    crate::barriers::wait_behind_copy(list);
    true
}

/// Buffer to buffer: both are host memory, copied at submission (on the
/// card where a side is memory the GPU owns, [`copy_owned`]).
extern "system" fn copy_buffer_region(
    this: This,
    dst: This,
    dst_offset: u64,
    src: This,
    src_offset: u64,
    len: u64,
) {
    let _zone = leonida_tracy::zone_fine!("list: copy buffer region");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || COPY);
    if let Some(list) = host_list(this)
        && let Some(to) = buffer_range(dst, dst_offset, len)
        && let Some(from) = buffer_range(src, src_offset, len)
        && !crate::rt::size_copied(list, to as usize, from as usize, len)
        && !copy_owned(list, to as u64, from as u64, len)
    {
        list.defer_copy(to, from, len as usize, crate::host::StepFrom::CopyRegion);
    }
}

/// Whether one of two resources is a target in a stand-in format
/// ([`crate::resource::target_format`]), or a 16-bit depth texture made in 32
/// bits (`crate::depth16`), and the other is not: their texels differ in size,
/// so the host cannot copy between them (logged once).
fn unlike(dst: This, src: This) -> bool {
    use crate::resource::{stands_in, widened};
    let unlike = stands_in(dst) != stands_in(src) || widened(dst) != widened(src);
    if unlike {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(?dst, ?src, "copies: a copy between a stand-in target and title-format texels skipped (said once)")
        });
    }
    unlike
}

extern "system" fn copy_resource(this: This, dst: This, src: This) {
    let _zone = leonida_tracy::zone_fine!("list: copy resource");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || COPY);
    use windows::core::Interface;
    let Some(list) = host_list(this) else {
        return;
    };
    if let (Some(to), Some(from)) = (
        crate::resource::host_resource(dst),
        crate::resource::host_resource(src),
    ) {
        // A resource copied onto itself is an invalid call for D3D12 (the
        // debug layer refuses it; a driver may fault): it would change
        // nothing, so it is left out.
        if to.as_raw() == from.as_raw() || unlike(dst, src) {
            return;
        }
        // A source the title fills holds what its statements put there
        // (diagnostics: a use before any, counted).
        #[cfg(feature = "diagnostics")]
        if crate::texture::title_written(from) {
            crate::texture::used(src);
        }
        uses(list, dst, COPY_DEST);
        uses(list, src, COPY_SOURCE);
        crate::texture::host_written(dst);
        #[cfg(feature = "diagnostics")]
        list.note_op(|| format!("copy resource {src:?} to {dst:?}"));
        // SAFETY: an open list and live textures.
        unsafe { list.list.CopyResource(to, from) };
    } else if let (Some((to, a)), Some((from, b))) = (
        crate::resource::buffer_bytes(dst),
        crate::resource::buffer_bytes(src),
    ) && !copy_owned(list, to as u64, from as u64, a.min(b))
    {
        list.defer_copy(to, from, a.min(b) as usize, crate::host::StepFrom::CopyResource);
    }
}

extern "system" fn copy_resource_x(this: This, dst: This, src: This, _flags: u32) {
    copy_resource(this, dst, src);
}

/// A copy location as titles pass it, laid out as the host's: a resource,
/// then a subresource index (type 0) or a placed footprint (type 1).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct CopyLocation {
    resource: This,
    kind: u32,
    footprint: crate::resource::PlacedFootprint,
}

/// Whether a copy's rows are read from title memory as it is recorded, not when the list is submitted
/// (`crate::hairtables`).
fn rows_read_now(dst: *const CopyLocation, src: *const CopyLocation) -> bool {
    const FOOTPRINT: u32 = 1;
    // SAFETY: the title passes both locations (null is tolerated).
    match unsafe { (dst.as_ref(), src.as_ref()) } {
        (Some(dst), Some(src)) => {
            src.kind == FOOTPRINT && crate::hairtables::read_at_recording(dst.kind == FOOTPRINT, dst.resource as usize)
        }
        _ => false,
    }
}

/// The most bytes of a buffer-to-texture copy that go through a list's scratch
/// memory; more take an upload buffer of their own.
const FOOTPRINT_SCRATCH_MOST: u64 = 64 << 10;

/// The size of one host colour subresource, in texels, and its block width.
fn texture_copy_size(
    texture: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    index: u32,
) -> Option<([u32; 3], u32)> {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    };
    // SAFETY: a plain query of a live texture.
    let desc = unsafe { texture.GetDesc() };
    let format = desc.Format.0 as u32;
    // Depth families and packed 4:2:2 formats do not use this box math.
    if desc.SampleDesc.Count != 1
        || (desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL).0 != 0
        || matches!(format, 19..=22 | 40 | 44..=47 | 55 | 68..=69)
    {
        return None;
    }
    let (_, block) = crate::resource::element(format)?;
    let layers = u32::from(desc.DepthOrArraySize);
    let (slices, depth) = match desc.Dimension {
        D3D12_RESOURCE_DIMENSION_TEXTURE1D | D3D12_RESOURCE_DIMENSION_TEXTURE2D => (layers, 1),
        D3D12_RESOURCE_DIMENSION_TEXTURE3D => (1, layers),
        _ => return None,
    };
    let mips = u32::from(desc.MipLevels).max(1);
    // Mip first, then array slice. Leave other planes alone.
    if index / mips >= slices {
        return None;
    }
    let mip = index % mips;
    let base = [u32::try_from(desc.Width).ok()?, desc.Height, depth];
    Some((base.map(|n| n.checked_shr(mip).unwrap_or(0).max(1)), block as u32))
}

/// The part of the title's copy that fits the destination level. `None` if
/// there is no room, `Some(None)` to use the title's box as it was given.
/// A compressed block takes one texel when copied into an uncompressed one.
fn what_fits(
    to: ([u32; 3], u32),
    at: [u32; 3],
    from: ([u32; 3], u32),
    cut: Option<D3D12_BOX>,
) -> Option<Option<D3D12_BOX>> {
    let [right, bottom, back] = from.0;
    let asked = cut.unwrap_or(D3D12_BOX { left: 0, top: 0, front: 0, right, bottom, back });
    let end = |axis: usize, first: u32, last: u32, into: u32, of: u32| {
        let room = to.0[axis].div_ceil(into).saturating_sub(at[axis] / into);
        (at[axis] < to.0[axis] && room != 0 && first < last).then(|| {
            if (last - first).div_ceil(of) <= room { last } else { first + room * of }
        })
    };
    let right = end(0, asked.left, asked.right, to.1, from.1)?;
    let bottom = end(1, asked.top, asked.bottom, to.1, from.1)?;
    let back = end(2, asked.front, asked.back, 1, 1)?;
    Some(([right, bottom, back] != [asked.right, asked.bottom, asked.back])
        .then_some(D3D12_BOX { right, bottom, back, ..asked }))
}

#[cfg(test)]
#[test]
fn a_texture_copy_is_cut_to_its_destination_level() {
    let bounds = |cut: D3D12_BOX| [cut.left, cut.top, cut.front, cut.right, cut.bottom, cut.back];
    let fit = |to, at, from, cut| what_fits(to, at, from, cut).map(|box_| box_.map(bounds));

    let scratch = ([32, 16, 1], 1);
    assert_eq!(fit(scratch, [0; 3], scratch, None), Some(None));
    assert_eq!(fit(([8, 4, 1], 1), [0; 3], scratch, None), Some(Some([0, 0, 0, 8, 4, 1])));
    assert_eq!(fit(([8, 4, 1], 1), [8, 0, 0], scratch, None), None);

    let part = D3D12_BOX { left: 4, top: 2, front: 1, right: 12, bottom: 8, back: 5 };
    assert_eq!(fit(([16, 16, 8], 1), [0; 3], ([16, 16, 8], 1), Some(part)), Some(None));
    assert_eq!(fit(([8, 8, 4], 1), [2, 4, 3], ([16, 16, 8], 1), Some(part)), Some(Some([4, 2, 1, 10, 6, 2])));

    let blocks = ([32, 16, 1], 4);
    assert_eq!(fit(([2, 1, 1], 4), [0; 3], blocks, None), Some(Some([0, 0, 0, 4, 4, 1])));
    assert_eq!(fit(([2, 1, 1], 1), [0; 3], blocks, None), Some(Some([0, 0, 0, 8, 4, 1])));
    assert_eq!(fit(([8, 4, 1], 4), [0; 3], scratch, None), Some(Some([0, 0, 0, 2, 1, 1])));
}

/// Texture to texture on the GPU; buffer to texture through an upload
/// buffer filled at submission; texture to buffer is [`read_back`]'s.
extern "system" fn copy_texture_region(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
) {
    let _zone = leonida_tracy::zone_fine!("list: copy texture region");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || COPY);
    use windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_COPY_LOCATION;
    use windows::core::Interface;
    const FOOTPRINT: u32 = 1;
    // SAFETY: the title passes both locations (null is tolerated).
    let (Some(list), Some(&dst), Some(&src)) = (host_list(this), unsafe { dst.as_ref() }, unsafe {
        src.as_ref()
    }) else {
        return;
    };
    let Some(to) = crate::resource::host_resource(dst.resource) else {
        // Texture to buffer: a read back. The list copies the texels
        // into a host buffer of ours; once it has run they go to the
        // title's buffer (`HostList::defer_read_back`).
        // The title reads two tiny float targets back every frame (5x1
        // and 1x1 RGBA32F, 80 and 16 bytes: one run), and read a buffer
        // nobody wrote.
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let made = read_back(list, dst, x, y, z, src, source_box);
        if n <= 16 || n.is_multiple_of(4096) || made.is_err() {
            static REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            if made.is_err() && REFUSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 16 {
                return;
            }
            let source = crate::resource::host_resource(src.resource).map(|r| {
                // SAFETY: a live resource.
                let d = unsafe { r.GetDesc() };
                format!("{}x{} f{} mips {}", d.Width, d.Height, d.Format.0, d.MipLevels)
            });
            tracing::debug!(
                copies = n,
                made = ?made,
                source = ?source,
                source_kind = src.kind,
                destination_kind = dst.kind,
                destination_offset = dst.footprint.offset,
                destination_bytes = ?dst.footprint.bytes(),
                "copies: a texture to buffer copy (a read back)"
            );
        }
        return;
    };
    if unlike(dst.resource, src.resource) {
        return;
    }
    let mut from = src;
    let mut clipped = None;
    let host_box = (!source_box.is_null()).then(|| source_box.cast::<D3D12_BOX>());
    let _upload; // keeps the source alive while this call records it
    #[cfg(feature = "diagnostics")]
    let mut read = None;
    if src.kind == FOOTPRINT {
        let (Some(host), Some(bytes)) = (crate::host::host(), src.footprint.bytes()) else {
            return;
        };
        let Some(data) = buffer_range(src.resource, src.footprint.offset, bytes) else {
            return;
        };
        // Memory the GPU owns: from its host copy, on the card.
        let (buffer, offset) = if crate::regions::owned(data as usize, bytes as usize) {
            let Some(placed) = owned_footprint_source(list, host, data as u64, bytes) else {
                return;
            };
            placed
        } else {
            // A few rows go in the list's scratch: a buffer made for each
            // cost the recording thread some 30 us.
            let made = if bytes <= FOOTPRINT_SCRATCH_MOST {
                list.scratch_texels(bytes).map(|(buffer, at, staging)| (buffer.to_owned(), at, staging))
            } else {
                list.upload(host, bytes).map(|(buffer, staging)| (buffer, 0, staging))
            };
            let Some((buffer, at, staging)) = made else {
                return;
            };
            // The list owns this mapped D3D12 upload buffer. Wine can report
            // its address as MEM_FREE, so use the host-upload path.
            if crate::hairtables::read_at_recording(dst.kind == FOOTPRINT, dst.resource as usize) {
                // The title may write the next frame's rows there before the submission.
                crate::hairtables::fill(staging, data, bytes as usize);
            } else {
                list.defer_fill(staging, data, bytes as usize, crate::host::StepFrom::FillFootprint);
            }
            (buffer, at)
        };
        from.resource = buffer.as_raw().cast_const().cast();
        from.footprint.offset = offset;
        #[cfg(feature = "diagnostics")]
        {
            // SAFETY: a live buffer.
            read = Some((unsafe { buffer.GetGPUVirtualAddress() } + offset, bytes));
        }
        _upload = buffer;
    } else {
        let Some(texture) = crate::resource::host_resource(src.resource) else {
            return;
        };
        // Both copy locations must name subresources. The low word of the
        // footprint union's offset is then the subresource index. The
        // unlike check above has already matched both substitution flags.
        if src.kind == 0
            && dst.kind == 0
            && !crate::resource::stands_in(dst.resource)
            && !crate::resource::widened(dst.resource)
            && let Some(to_size) = texture_copy_size(to, dst.footprint.offset as u32)
            && let Some(from_size) = texture_copy_size(texture, src.footprint.offset as u32)
        {
            // SAFETY: the title's box, if present, has the host's layout.
            let cut = host_box.map(|b| unsafe { *b });
            let Some(fits) = what_fits(to_size, [x, y, z], from_size, cut) else {
                return;
            };
            clipped = fits;
        }
        #[cfg(feature = "diagnostics")]
        if crate::texture::title_written(texture) {
            crate::texture::used(src.resource);
        }
        uses(list, src.resource, COPY_SOURCE);
        from.resource = texture.as_raw().cast_const().cast();
    }
    uses(list, dst.resource, COPY_DEST);
    crate::texture::host_written(dst.resource);
    let mut to_location = dst;
    to_location.resource = to.as_raw().cast_const().cast();
    let host_box = clipped.as_ref().map(std::ptr::from_ref).or(host_box);
    #[cfg(feature = "diagnostics")]
    {
        let text = || {
            // SAFETY: a live texture; the box is local, the title's, or null.
            let (d, b) = unsafe { (to.GetDesc(), host_box.map(|b| *b)) };
            format!(
                "copy to {:?} {}x{} f{} sub/kind {} at {x},{y},{z} from {:?} kind {} footprint {:?} box {b:?}",
                dst.resource,
                d.Width,
                d.Height,
                d.Format.0,
                dst.kind,
                src.resource,
                src.kind,
                (src.kind == FOOTPRINT).then_some(src.footprint)
            )
        };
        match read {
            Some(range) => list.note_read(text, range),
            None => list.note_op(text),
        }
    }
    const _: () = assert!(size_of::<CopyLocation>() == size_of::<D3D12_TEXTURE_COPY_LOCATION>());
    // SAFETY: an open list; both locations in the host's layout, naming
    // live resources; the box is local or the title's (same layout).
    unsafe {
        list.list.CopyTextureRegion(
            (&raw const to_location).cast(),
            x,
            y,
            z,
            (&raw const from).cast(),
            host_box,
        )
    };
}

/// The buffer and offset a buffer-to-texture copy reads `bytes` of title
/// memory at `data` from, memory the GPU owns: its host copy, where the
/// offset suits a placed footprint (512 bytes); else a buffer of the list's
/// own the bytes are first copied into on the card. `None` (said once) if
/// there is no host copy.
fn owned_footprint_source(
    list: &crate::host::HostList,
    host: &crate::host::Host,
    data: u64,
    bytes: u64,
) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, u64)> {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT,
    };
    let Some(shadow) = crate::shadow::find(data, bytes).filter(|s| s.left(data) >= bytes) else {
        crate::regions::refused(crate::regions::Refused::Copy, data as usize, bytes as usize);
        return None;
    };
    shadow.refresh(list, data, bytes, crate::askwhy::Ask::sized(crate::askwhy::Who::CopySource, bytes));
    #[cfg(feature = "diagnostics")]
    crate::regions::on_card(0, data as usize, bytes as usize);
    let at = shadow.offset(data);
    crate::barriers::wait(list, crate::barriers::Wait::CopyBefore);
    if at.is_multiple_of(u64::from(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT)) {
        return Some((shadow.buffer.clone(), at));
    }
    let Some(through) = host.uav_buffer(crate::hostmem::Pool::Bind, bytes) else {
        crate::regions::refused(crate::regions::Refused::Copy, data as usize, bytes as usize);
        return None;
    };
    // SAFETY: an open list; the range lies in the live copy (checked
    // above); `through` is fresh, so in the common state until this copy.
    unsafe {
        list.list.CopyBufferRegion(&through, 0, &shadow.buffer, at, bytes);
        list.list.ResourceBarrier(&[crate::host::transition(
            &through,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        )]);
    }
    list.keep(&through);
    Some((through, 0))
}

/// The texels a read back copies: the box's, or with none all of the source's
/// subresource (`whole`), which may be less than the destination's footprint.
/// `None` for a box with nothing in it.
fn read_back_extent(source_box: Option<[u32; 6]>, whole: impl FnOnce() -> [u32; 3]) -> Option<[u32; 3]> {
    let Some([left, top, front, right, bottom, back]) = source_box else { return Some(whole()) };
    (left < right && top < bottom && front < back).then(|| [right - left, bottom - top, back - front])
}

/// Records a texture to buffer copy (a read back) of [`copy_texture_region`]
/// into `list`, or says why not. Only the texels copied are written in the
/// title's buffer.
#[allow(clippy::too_many_arguments)] // the method's own arguments
fn read_back(
    list: &crate::host::HostList,
    dst: CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: CopyLocation,
    source_box: *const [u32; 6],
) -> Result<(), &'static str> {
    use windows::Win32::Graphics::Direct3D12::{D3D12_BOX, D3D12_PLACED_SUBRESOURCE_FOOTPRINT};
    use windows::core::Interface;
    const FOOTPRINT: u32 = 1;
    if dst.kind != FOOTPRINT || src.kind == FOOTPRINT {
        return Err("not a texture subresource into a placed footprint");
    }
    let host = crate::host::host().ok_or("no host")?;
    let texture = crate::resource::host_resource(src.resource).ok_or("no host texture")?;
    if crate::resource::widened(src.resource) {
        return Err("a 16-bit depth texture made in 32 bits");
    }
    // SAFETY: the title's box, or null.
    let region = unsafe { source_box.as_ref() }.copied();
    let Some(extent) = read_back_extent(region, || {
        let mut its = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        // SAFETY: a live texture; one footprint into a local.
        unsafe {
            let desc = texture.GetDesc();
            host.device.GetCopyableFootprints(&desc, src.footprint.offset as u32, 1, 0, Some(&mut its), None, None, None);
        }
        [its.Footprint.Width, its.Footprint.Height, its.Footprint.Depth]
    }) else {
        return Ok(());
    };
    let back = dst.footprint.read_back([x, y, z], extent).ok_or("an unknown format, or texels outside the footprint")?;
    // The title's buffer holds every row of the footprint at its own pitch.
    let bytes = dst.footprint.bytes().ok_or("an unknown format")?;
    let data = buffer_range(dst.resource, dst.footprint.offset, bytes).ok_or("a destination outside its buffer")?;
    // A buffer object of `crate::bufobj`'s class there leaves it: the texels
    // go to title memory.
    crate::bufobj::destination(data as usize, bytes as usize);
    // Memory the GPU owns: straight into its host copy, on the card, where
    // the title's rows are pitched as the host's and the offset suits a
    // placed footprint; else not made (said once).
    let owned = if crate::regions::owned(data as usize, bytes as usize) {
        use windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT;
        let mut title = dst.footprint;
        title.offset = 0;
        let copy = crate::shadow::find(data as u64, bytes).filter(|s| s.left(data as u64) >= bytes);
        let Some(copy) = copy.filter(|c| {
            Some(title) == title.host_pitched() && c.offset(data as u64).is_multiple_of(u64::from(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT))
        }) else {
            crate::regions::refused(crate::regions::Refused::ReadBack, data as usize, bytes as usize);
            return Err("into memory the GPU owns, with rows or an offset the host cannot copy to");
        };
        copy.refresh(list, data as u64, bytes, crate::askwhy::Ask::sized(crate::askwhy::Who::CopyDest, bytes as u64));
        copy.gpu_writes(list, data as u64, bytes);
        #[cfg(feature = "diagnostics")]
        crate::regions::on_card(data as usize, 0, bytes as usize);
        title.offset = copy.offset(data as u64);
        Some((copy.buffer.clone(), title))
    } else {
        None
    };
    if let Some((buffer, placed)) = owned {
        #[cfg(feature = "diagnostics")]
        if crate::texture::title_written(texture) {
            crate::texture::used(src.resource);
        }
        uses(list, src.resource, COPY_SOURCE);
        let mut from = src;
        from.resource = texture.as_raw().cast_const().cast();
        let mut to = dst;
        to.resource = buffer.as_raw().cast_const().cast();
        to.footprint = placed;
        let host_box = (!source_box.is_null()).then(|| source_box.cast::<D3D12_BOX>());
        crate::barriers::wait_ahead_of_copy(list);
        // SAFETY: an open list; both locations in the host's layout, naming
        // a live texture and the live host copy, which the list keeps; the
        // footprint lies in the copy (checked above); the corner and the box
        // are the title's.
        unsafe {
            list.list
                .CopyTextureRegion((&raw const to).cast(), x, y, z, (&raw const from).cast(), host_box)
        };
        crate::barriers::wait_behind_copy(list);
        return Ok(());
    }
    let buffers: Vec<_> = (0..back.pieces)
        .map_while(|_| host.read_back_buffer(crate::hostmem::Pool::ReadBack, back.size))
        .collect();
    if buffers.len() < back.pieces as usize {
        return Err("no read-back buffer");
    }
    #[cfg(feature = "diagnostics")]
    if crate::texture::title_written(texture) {
        crate::texture::used(src.resource);
    }
    uses(list, src.resource, COPY_SOURCE);
    let mut from = src;
    from.resource = texture.as_raw().cast_const().cast();
    #[cfg(feature = "diagnostics")]
    list.note_op(|| {
        format!(
            "read back of {:?} sub {} into buffer {:?}+{:#x} at {x},{y},{z}: {extent:?} texels, box {region:?}",
            src.resource, src.footprint.offset as u32, dst.resource, dst.footprint.offset
        )
    });
    let [left, top, front, ..] = region.unwrap_or_default();
    for (n, buffer) in (0..).zip(buffers) {
        let mut to = dst;
        to.resource = buffer.as_raw().cast_const().cast();
        to.footprint = back.footprint;
        let slice = D3D12_BOX {
            left,
            top,
            front: front + n,
            right: left + extent[0],
            bottom: top + extent[1],
            back: front + n + 1,
        };
        let host_box =
            if back.pieces > 1 { Some(&raw const slice) } else { region.map(|_| source_box.cast::<D3D12_BOX>()) };
        // SAFETY: an open list; both locations in the host's layout (asserted
        // in `copy_texture_region`), naming a live texture and our buffer,
        // which the list keeps until it is reset and which holds the texels
        // copied and no others; the box is the title's, or a slice of it.
        unsafe {
            list.list
                .CopyTextureRegion((&raw const to).cast(), 0, 0, 0, (&raw const from).cast(), host_box)
        };
        // SAFETY: inside the title's footprint, which its buffer holds.
        let into = unsafe { data.add(back.place(n)) };
        list.defer_read_back(buffer, into, back.rows);
    }
    Ok(())
}

#[test]
fn a_read_back_copies_its_box_or_the_whole_source_level() {
    assert_eq!(read_back_extent(None, || [16, 8, 1]), Some([16, 8, 1]));
    assert_eq!(read_back_extent(Some([9, 3, 1, 11, 5, 3]), || unreachable!()), Some([2, 2, 2]));
    for empty in [[9, 3, 1, 8, 5, 3], [9, 3, 1, 9, 5, 3], [0, 0, 1, 1, 1, 1]] {
        assert_eq!(read_back_extent(Some(empty), || unreachable!()), None);
    }
}

/// The title's copy of a readback item's level, where it states it
/// (`gctx_copy_from_texture_memory_q`, `crate::copyback::buffers`
/// `item_copy`): subresource `subresource` of title texture `resource` into
/// the item's block `buffer` at `footprint`, recorded in title list `this`
/// where it stands, as a read back of [`copy_texture_region`]'s.
/// False if there is no list or host copy.
pub(crate) fn copy_into_block(
    this: This,
    resource: This,
    subresource: u32,
    buffer: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    footprint: windows::Win32::Graphics::Direct3D12::D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) -> bool {
    use windows::Win32::Graphics::Direct3D12::*;
    let (Some(list), Some(texture)) = (host_list(this), crate::resource::host_resource(resource)) else {
        return false;
    };
    #[cfg(feature = "diagnostics")]
    if crate::texture::title_written(texture) {
        crate::texture::used(resource);
    }
    uses(list, resource, COPY_SOURCE);
    #[cfg(feature = "diagnostics")]
    list.note_op(|| format!("copy of {resource:?} sub {subresource} into a readback item's block"));
    // (A texture of the layer's own is moved by `uses` above.)
    let title = crate::barriers::copy_layouts()
        .then(|| crate::resource::host_copy(resource).filter(|copy| copy.rest().is_none()))
        .flatten();
    let mut around = None;
    if let Some(copy) = &title {
        // Either the level goes to a layout that holds the copy's read, and back, or, where it
        // has one, the copy waits for what wrote the level before it, and what follows for it.
        match crate::barriers::copy_bracket(list.layout_of_now(copy, subresource)) {
            crate::barriers::CopyBracket::Invalid => return false,
            crate::barriers::CopyBracket::Unbracketed => crate::barriers::wait(list, crate::barriers::Wait::CopyBefore),
            crate::barriers::CopyBracket::Around(layout) => {
                let [there, back] =
                    crate::barriers::around(texture, [subresource, 0, 0, 0, 0, 0], layout, crate::barriers::ACCESS_COPY_SOURCE);
                crate::barriers::record_textures(&list.list, &[there]);
                around = Some(back);
            }
        }
    }
    // SAFETY: an open list; a live texture and our buffer, which the list
    // keeps until it is reset; the footprint lies in the buffer.
    unsafe {
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(buffer),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(texture),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: subresource },
        };
        list.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
    }
    match around {
        Some(back) => crate::barriers::record_textures(&list.list, &[back]),
        None if title.is_some() => crate::barriers::wait(list, crate::barriers::Wait::CopyAfter),
        None => {}
    }
    list.keep(buffer);
    true
}

#[allow(clippy::too_many_arguments)] // the method's own arguments
extern "system" fn copy_texture_region_x(
    this: This,
    dst: *const CopyLocation,
    x: u32,
    y: u32,
    z: u32,
    src: *const CopyLocation,
    source_box: *const [u32; 6],
    _flags: u32,
) {
    copy_texture_region(this, dst, x, y, z, src, source_box);
}

extern "system" fn resolve(
    this: This,
    dst: This,
    dst_sub: u32,
    src: This,
    src_sub: u32,
    format: u32,
) {
    let _zone = leonida_tracy::zone_fine!("list: resolve");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || COPY);
    if let Some(list) = host_list(this)
        && let (Some(to), Some(from)) = (
            crate::resource::host_resource(dst),
            crate::resource::host_resource(src),
        )
    {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_RESOLVE_MODE_AVERAGE, ID3D12GraphicsCommandList1,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
        use windows::core::Interface;
        const RESOLVE_DEST: u32 = 0x1000;
        const RESOLVE_SOURCE: u32 = 0x2000;
        if unlike(dst, src) {
            return;
        }
        uses(list, dst, RESOLVE_DEST);
        uses(list, src, RESOLVE_SOURCE);
        crate::texture::host_written(dst);
        #[cfg(feature = "diagnostics")]
        list.note_op(|| format!("resolve {src:?} to {dst:?} format {format}"));
        // SAFETY: an open list and live textures; the region is inside both.
        unsafe {
            let (a, b) = (to.GetDesc(), from.GetDesc());
            let format = if crate::resource::stands_in(dst) { a.Format } else { DXGI_FORMAT(format as i32) };
            if (a.Width, a.Height) == (b.Width, b.Height) {
                list.list
                    .ResolveSubresource(to, dst_sub, from, src_sub, format);
            } else if let Ok(list1) = list.list.cast::<ID3D12GraphicsCommandList1>() {
                // The console clips a larger source to the destination.
                let rect = RECT {
                    left: 0,
                    top: 0,
                    right: a.Width.min(b.Width) as i32,
                    bottom: a.Height.min(b.Height) as i32,
                };
                list1.ResolveSubresourceRegion(
                    to,
                    dst_sub,
                    0,
                    0,
                    from,
                    src_sub,
                    Some(&rect),
                    format,
                    D3D12_RESOLVE_MODE_AVERAGE,
                );
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

extern "system" fn clear_rtv(
    this: This,
    handle: u64,
    color: *const [f32; 4],
    count: u32,
    rects: *const Rect,
) {
    let _zone = leonida_tracy::zone_fine!("list: clear");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || COPY);
    let (Some(list), Some(record)) = (host_list(this), crate::descriptor::rtv_record(handle))
    else {
        return;
    };
    let (Some(texture), Some(host)) = (
        crate::resource::host_resource(record.resource),
        crate::host::host(),
    ) else {
        return;
    };
    // SAFETY: the title passes four floats (null is tolerated).
    let Some(color) = (unsafe { color.as_ref() }) else {
        return;
    };
    let rects = (count > 0 && !rects.is_null()).then(|| {
        // SAFETY: the title passes `count` rectangles, laid out as the host's.
        unsafe { std::slice::from_raw_parts(rects.cast(), count as usize) }
    });
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || {
        // SAFETY: a live resource.
        let d = unsafe { texture.GetDesc() };
        format!(
            "clear colour of {:#x} {}x{} f{} to {color:?}, {count} rectangles",
            record.resource as usize, d.Width, d.Height, d.Format.0
        )
    });
    #[cfg(feature = "diagnostics")]
    crate::passrec::clear(list, record.resource as usize, || format!("colour to {color:?}, {count} rectangles"));
    const RENDER_TARGET: u32 = 0x4;
    uses(list, record.resource, RENDER_TARGET);
    if list.list.note_clear_colour(|| crate::deferrec::ClearColour {
        texture: texture.clone(),
        desc: record.desc(),
        colour: *color,
        rects: rects.map(<[_]>::to_vec),
    }) {
        return;
    }
    let rtv = host.rtv(0, Some(texture), record.desc().as_ref());
    // SAFETY: an open list, a fresh view of a live texture.
    unsafe { list.list.ClearRenderTargetView(rtv, color, rects) };
}

/// `ClearDepthStencilView(handle, flags, depth, stencil, count, rects)`;
/// flags: 1 depth, 2 stencil.
extern "system" fn clear_dsv(
    this: This,
    handle: u64,
    flags: u32,
    depth: f32,
    stencil: u8,
    count: u32,
    rects: *const Rect,
) {
    let _zone = leonida_tracy::zone_fine!("list: clear");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || COPY);
    use windows::Win32::Graphics::Direct3D12::D3D12_CLEAR_FLAGS;
    // Neither depth nor stencil: a clear of nothing, which D3D12 takes as an
    // invalid call. Nothing to do.
    if !clears_a_plane(flags) {
        return;
    }
    let (Some(list), Some(record)) = (host_list(this), crate::descriptor::dsv_record(handle))
    else {
        return;
    };
    let (Some(texture), Some(_)) = (
        crate::resource::host_resource(record.resource),
        crate::host::host(),
    ) else {
        return;
    };
    let rects = (count > 0 && !rects.is_null()).then(|| {
        // SAFETY: the title passes `count` rectangles, laid out as the host's.
        unsafe { std::slice::from_raw_parts(rects.cast(), count as usize) }
    });
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || {
        // SAFETY: a live resource.
        let d = unsafe { texture.GetDesc() };
        format!(
            "clear depth of {:#x} {}x{} f{} flags {flags:#x} to {depth} stencil {stencil}, {count} rectangles",
            record.resource as usize, d.Width, d.Height, d.Format.0
        )
    });
    #[cfg(feature = "diagnostics")]
    crate::passrec::clear(list, record.resource as usize, || {
        format!("depth flags {flags:#x} to {depth} stencil {stencil}, {count} rectangles")
    });
    const DEPTH_WRITE: u32 = 0x10;
    uses(list, record.resource, DEPTH_WRITE);
    if crate::resource::depth_and_unordered(record.resource) {
        crate::resource::DEPTH_UNORDERED[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    clear_depth(list, texture, record.depth_desc(), D3D12_CLEAR_FLAGS(flags as i32 & 3), depth, stencil, rects);
}

/// Records a clear of `view` of the depth texture `texture`, which the list holds, or has it noted for a thread of ours.
pub(crate) fn clear_depth(
    list: &crate::host::HostList,
    texture: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    view: Option<windows::Win32::Graphics::Direct3D12::D3D12_DEPTH_STENCIL_VIEW_DESC>,
    flags: windows::Win32::Graphics::Direct3D12::D3D12_CLEAR_FLAGS,
    depth: f32,
    stencil: u8,
    rects: Option<&[windows::Win32::Foundation::RECT]>,
) {
    if list.list.note_clear_depth(|| crate::deferrec::ClearDepth {
        texture: texture.clone(),
        desc: view,
        flags,
        depth,
        stencil,
        rects: rects.map(<[_]>::to_vec),
    }) {
        return;
    }
    let Some(host) = crate::host::host() else { return };
    let dsv = host.dsv(texture, view.as_ref());
    // SAFETY: an open list, a fresh view of a live texture.
    unsafe { list.list.ClearDepthStencilView(dsv, flags, depth, stencil, rects) };
}

/// `CopyMemoryToMemoryX(destination, source, size, flags)`: GPU addresses
/// are title memory, copied at submission like buffer copies (if mapped).
extern "system" fn copy_memory(this: This, dst: u64, src: u64, len: u64, _flags: u32) {
    let _zone = leonida_tracy::zone_fine!("list: copy memory");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || COPY);
    if let Some(list) = host_list(this)
        && dst != 0
        && src != 0
        && !copy_owned(list, dst, src, len)
    {
        let len = len as usize;
        list.defer(move || {
            if crate::texture::committed(src as *const u8, len)
                && crate::texture::committed(dst as *const u8, len)
            {
                // SAFETY: both ranges are committed title memory.
                unsafe { std::ptr::copy(src as *const u8, dst as *mut u8, len) };
            }
        });
    }
}

/// `DriverHintX(feature, value)`: no hints for the host.
extern "system" fn driver_hint(_: This, _feature: u64, _value: u64) -> u64 {
    0
}

/// `DispatchX` calls since the last report line, by the value of their
/// flags.
#[cfg(feature = "diagnostics")]
static DISPATCH_X: std::sync::Mutex<std::collections::BTreeMap<u32, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Of the `DispatchX` calls with [`USE_THREAD_DIMENSIONS`] that reached the
/// host since the last report line: the threads they asked for and the
/// groups dispatched for them.
#[cfg(feature = "diagnostics")]
static DISPATCH_X_RUN: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// A `DispatchX` call with [`USE_THREAD_DIMENSIONS`] goes to the host: the
/// threads it asked for and the groups dispatched for it.
#[cfg(feature = "diagnostics")]
pub(crate) fn note_dispatch_x(threads: u64, groups: u64) {
    DISPATCH_X_RUN[0].fetch_add(threads, std::sync::atomic::Ordering::Relaxed);
    DISPATCH_X_RUN[1].fetch_add(groups, std::sync::atomic::Ordering::Relaxed);
}

/// The report's line of `DispatchX` calls by flags.
#[cfg(feature = "diagnostics")]
pub(crate) fn dispatch_x_line(frames: f64) {
    let by = std::mem::take(&mut *DISPATCH_X.lock().unwrap_or_else(|e| e.into_inner()));
    let by: Vec<String> = by.iter().map(|(flags, n)| format!("{flags:#x}: {:.1}", *n as f64 / frames)).collect();
    let [threads, groups] =
        [0, 1].map(|k| DISPATCH_X_RUN[k].swap(0, std::sync::atomic::Ordering::Relaxed) as f64 / frames);
    tracing::debug!(
        "  DispatchX calls per frame by their flags: [{}]; those with bit 5 (x y z count threads) that ran asked for \
         {threads:.1} threads and {groups:.1} groups were dispatched (each count divided by the program's group size, \
         rounded up)",
        by.join(", ")
    );
}

/// `COMPUTE_DISPATCH_INITIATOR.USE_THREAD_DIMENSIONS` in `DispatchX`'s
/// flags: x, y and z count threads, not thread groups; such a dispatch
/// runs the groups that hold the threads it counts.
const USE_THREAD_DIMENSIONS: u32 = 1 << 5;

/// `DispatchX(x, y, z, flags)`: a dispatch with the hardware's
/// `COMPUTE_DISPATCH_INITIATOR` bits in `flags` (the ray-tracing builder
/// dispatches this way). Of them [`USE_THREAD_DIMENSIONS`] is followed;
/// bit 15, waves of 32 lanes, is the program's own.
extern "system" fn dispatch_x(this: This, x: u32, y: u32, z: u32, flags: u32) {
    let _zone = leonida_tracy::zone_fine!("list: dispatch");
    let _work = crate::phasework::enter(crate::phasework::Kind::Dispatch);
    #[cfg(feature = "diagnostics")]
    {
        *DISPATCH_X.lock().unwrap_or_else(|e| e.into_inner()).entry(flags).or_default() += 1;
    }
    state::dispatch_x(this, x, y, z, flags & USE_THREAD_DIMENSIONS != 0);
}

/// `BeginQuery(heap, type, index)`: an occlusion query runs on the host
/// (`crate::query`).
extern "system" fn begin_query(this: This, heap: This, kind: u32, index: u32) {
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    cut_long(this, || 1);
    if let Some(host) = host_list(this) {
        crate::query::begin(host, heap, kind, index);
    }
}

/// `EndQuery(heap, type, index)`, likewise.
extern "system" fn end_query(this: This, heap: This, kind: u32, index: u32) {
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    if let Some(host) = host_list(this) {
        crate::query::end(host, heap, kind, index);
    }
}

/// Whether `ClearDepthStencilView`'s `flags` clear depth (1) or stencil (2).
fn clears_a_plane(flags: u32) -> bool {
    flags & 3 != 0
}

/// Whether `count` results of `bytes` each fit in a buffer of `size` bytes
/// from `offset`, with no sum or product past `u64` (which wrapped before
/// and let a huge count through to write past the buffer).
fn resolve_fits(offset: u64, count: u64, bytes: u64, size: u64) -> bool {
    count.checked_mul(bytes).and_then(|n| n.checked_add(offset)).is_some_and(|end| end <= size)
}

/// `ResolveQueryData(heap, type, first, count, buffer, offset)`: writes
/// each query's result into the buffer once the list has run. Occlusion
/// counts (0) of an occlusion heap are the answers the host counted
/// (`crate::query`), each as it is when this list has run: the lists that
/// counted them ran before it. Otherwise timestamps (type 2) are the GPU
/// clock then; occlusion counts of a heap the layer does not answer say a
/// million samples passed and binary occlusion (1) visible, so nothing is
/// culled by a query.
/// shortcut: timestamps, binary occlusion and pipeline statistics are not
/// run on the host GPU; their results are plausible values, not measured
/// ones (time spans come out as the submission's length). The title
/// resolves none of them.
extern "system" fn resolve_queries(
    this: This,
    heap: This,
    kind: u32,
    first: u32,
    count: u32,
    buffer: This,
    offset: u64,
) {
    let _zone = leonida_tracy::zone_fine!("list: resolve queries");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    use crate::query::{BINARY_OCCLUSION as BINARY, OCCLUSION, PIPELINE_STATISTICS, TIMESTAMP};
    let Some((data, size)) = crate::resource::buffer_bytes(buffer) else {
        return;
    };
    if let Some((answers, at)) = crate::query::resolved(heap, kind, first, count) {
        if !resolve_fits(offset, at.len() as u64, 8, size) {
            return;
        }
        if let Some(list) = host_list(this) {
            list.queries().hold(answers);
        }
        for (i, &from) in at.iter().enumerate() {
            // SAFETY: inside the buffer, checked above.
            let to = unsafe { data.add((offset + i as u64 * 8) as usize) };
            defer_write(this, to as u64, Written::Answer(from), 8);
        }
        return;
    }
    let (what, bytes) = match kind {
        OCCLUSION => (Written::Value(1 << 20), 8),
        BINARY => (Written::Value(1), 8),
        TIMESTAMP => (Written::GpuTimestamp, 8),
        PIPELINE_STATISTICS => (Written::Value(0), 88),
        _ => (Written::Value(0), 16),
    };
    if !resolve_fits(offset, u64::from(count), bytes, size) {
        return;
    }
    for i in 0..u64::from(count) {
        // Wider results are written as 8-byte pieces.
        for piece in 0..bytes / 8 {
            // SAFETY: inside the buffer, checked above.
            let at = unsafe { data.add((offset + i * bytes + piece * 8) as usize) };
            let what = if piece == 0 { what } else { Written::Value(0) };
            defer_write(this, at as u64, what, 8);
        }
    }
}

/// IUnknown 3, object 4, device child 1, allocator 2.
static ALLOCATOR_FUNCTIONS: Table<24> = {
    let mut f = object::d3d12_object(object::missing_table::<ALLOCATOR, 24>());
    f[0] = allocator_query as *const ();
    f[2] = allocator_release as *const ();
    f[7] = object::parent_device as *const (); // 0x38
    f[8] = allocator_reset as *const (); // 0x40
    f[9] = object::ignore as *const (); // 0x48 allocation callback
    Table(f)
};

extern "system" fn set_pipeline(this: This, pipeline: This) {
    let _zone = leonida_tracy::zone_fine!("list: set pipeline");
    let _work = crate::phasework::enter(crate::phasework::Kind::State);
    crate::pipeline::bound(pipeline);
    with_state(this, |_, state| state.set_pipeline(pipeline));
}

/// Pipeline syncs `(flags, control, address, size)`: the cache
/// write-back or invalidate (vt+0x418 on newer lists) and the wait for
/// earlier work (vt+0x420) of the title's setup lists, and one cache action
/// a list after a texture is created.
/// The title orders no shader write before a read with a sync (it
/// uses barriers). The cache action records nothing (the host's barriers
/// make memory visible).
extern "system" fn sync_cache(this: This, flags: u32, control: u32, _address: u64, _size: u64) {
    #[cfg(feature = "diagnostics")]
    if let Some(list) = host_list(this) {
        crate::barriers::sync_seen(list, true, flags, control, "nothing recorded");
    }
    let _ = (this, flags, control);
}

/// The wait for earlier work of the pipeline syncs ([`sync_cache`]): a
/// global barrier ALL / COMMON to ALL / COMMON (`crate::barriers::sync_wait`).
extern "system" fn sync_wait(this: This, flags: u32, control: u32, _address: u64, _size: u64) {
    let _work = crate::phasework::enter(crate::phasework::Kind::Barriers);
    if !this.is_null() {
        // SAFETY: the title passes one of our lists.
        unsafe { &*this.cast::<List>() }.syncs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    if let Some(list) = host_list(this) {
        #[cfg(feature = "diagnostics")]
        crate::barriers::sync_seen(list, false, flags, control, "a global barrier ALL>ALL access COMMON>COMMON");
        crate::barriers::sync_wait(list);
        #[cfg(feature = "diagnostics")]
        crate::barriers::title_ordered_indirect(list);
    }
    let _ = (this, flags, control);
}

/// Reset with console flags `(allocator, pipeline, flags)`; the flags only
/// tune the console's command memory.
extern "system" fn reset_x(this: This, allocator: This, pipeline: This, _flags: u32) -> HRESULT {
    reset(this, allocator, pipeline)
}

/// Newer lists' 0x4a0 `(size, alignment) -> pointer`: memory the list
/// owns until it is reset, which the CPU writes and the GPU reads at the
/// same address; null on failure. The title's BVH builder puts
/// its instance descriptions and its per-geometry records there and binds
/// them as root views (and wrote through our old `E_NOTIMPL` as a
/// pointer). The block is ours, from our heap: the list's state is told
/// its range, and a root view bound inside it takes the block's bytes
/// (`crate::draw::State::upload_block`).
extern "system" fn allocate_upload(this: This, size: u32, alignment: u32) -> *mut u8 {
    let at = upload_block(this, size, alignment);
    if !at.is_null() {
        upload_block_given(this, at as u64, u64::from(size));
    }
    at
}

/// The list's state is told of a block of its upload memory the title has.
fn upload_block_given(this: This, at: u64, size: u64) {
    with_state(this, |_, s| s.upload_block(at, size));
}

/// The block of [`allocate_upload`], the list's until its reset.
fn upload_block(this: This, size: u32, alignment: u32) -> *mut u8 {
    let _zone = leonida_tracy::zone_fine!("list: allocate upload");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    // (both 32 bits wide: the upper halves of their registers are not the title's)
    let (size, align) = (u64::from(size), (alignment as usize).max(16));
    let Some(len) = usize::try_from(size).ok().and_then(|s| s.checked_add(align)) else {
        return std::ptr::null_mut();
    };
    if this.is_null() || !align.is_power_of_two() {
        return std::ptr::null_mut();
    }
    let mut block = vec![0u8; len];
    let start = block.as_mut_ptr();
    // SAFETY: the offset is below `align`, so `size` bytes fit after it.
    let at = unsafe { start.add(start.align_offset(align)) };
    // SAFETY: the title passes one of our lists.
    let uploads = unsafe { &(*this.cast::<List>()).uploads };
    // Moving the vector keeps its heap block where it is.
    uploads.lock().unwrap_or_else(|e| e.into_inner()).push(block);
    at
}

/// Draw state the host has no use for (root signatures: ours come with
/// the pipeline; depth order and shading rate hints): any arguments,
/// nothing returned.
extern "system" fn ignored_state(_: This) {}

/// The title's draw state (decision 0007, step 3), kept for its draws or
/// set on the host list at once. Without a host GPU these do nothing.
mod state {
    use super::{This, with_state};
    use crate::draw::{IndexView, VertexView};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT;

    /// `count` items at `items`, or none.
    fn items<'a, T>(items: *const T, count: u32) -> &'a [T] {
        if items.is_null() || count == 0 {
            return &[];
        }
        // SAFETY: the title passes `count` items.
        unsafe { std::slice::from_raw_parts(items, count as usize) }
    }

    pub(super) extern "system" fn topology(this: This, topology: u32) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |list, s| s.set_topology(list, topology));
    }
    pub(super) extern "system" fn viewports(
        this: This,
        count: u32,
        viewports: *const D3D12_VIEWPORT,
    ) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        // (Through the draw state, which keeps them for the host list
        // that continues this one after a cut: `State::replay`.)
        with_state(this, |list, s| s.set_viewports(list, items(viewports, count)));
    }
    pub(super) extern "system" fn scissors(this: This, count: u32, rects: *const RECT) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |list, s| s.set_scissors(list, items(rects, count)));
    }
    pub(super) extern "system" fn blend_factor(this: This, factor: *const [f32; 4]) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |list, s| {
            // SAFETY: the title passes four floats or null.
            s.set_blend_factor(list, unsafe { factor.as_ref() })
        });
    }
    pub(super) extern "system" fn stencil_ref(this: This, reference: u32) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |list, s| s.set_stencil_ref(list, reference));
    }
    pub(super) extern "system" fn depth_bounds(this: This, min: f32, max: f32) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |list, s| s.set_depth_bounds(list, min, max));
    }
    pub(super) extern "system" fn quad_mask(this: This, mask: u64) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| s.set_quad_mask(mask));
    }
    pub(super) extern "system" fn heaps(this: This, count: u32, heaps: *const This) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| s.set_heaps(items(heaps, count)));
    }
    pub(super) extern "system" fn compute_table(this: This, slot: u32, handle: u64) {
        let _zone = leonida_tracy::zone_fine!("list: table");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| s.set_table(true, slot, handle));
    }
    pub(super) extern "system" fn graphics_table(this: This, slot: u32, handle: u64) {
        let _zone = leonida_tracy::zone_fine!("list: table");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| s.set_table(false, slot, handle));
    }
    pub(super) extern "system" fn compute_constant(this: This, slot: u32, value: u32, offset: u32) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| s.set_constants(true, slot, &[value], offset));
    }
    pub(super) extern "system" fn graphics_constant(
        this: This,
        slot: u32,
        value: u32,
        offset: u32,
    ) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| s.set_constants(false, slot, &[value], offset));
    }
    pub(super) extern "system" fn compute_constants(
        this: This,
        slot: u32,
        count: u32,
        values: *const u32,
        offset: u32,
    ) {
        let _zone = leonida_tracy::zone_fine!("list: constants");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| {
            s.set_constants(true, slot, items(values, count), offset)
        });
    }
    pub(super) extern "system" fn graphics_constants(
        this: This,
        slot: u32,
        count: u32,
        values: *const u32,
        offset: u32,
    ) {
        let _zone = leonida_tracy::zone_fine!("list: constants");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| {
            s.set_constants(false, slot, items(values, count), offset)
        });
    }
    /// Root constant buffer, shader resource and unordered access views.
    pub(super) extern "system" fn compute_view(this: This, slot: u32, address: u64) {
        let _zone = leonida_tracy::zone_fine!("list: root view");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        #[cfg(feature = "diagnostics")]
        crate::writers::view(true, slot, address, false);
        with_state(this, |_, s| s.set_view(true, slot, address, 0));
    }
    pub(super) extern "system" fn graphics_view(this: This, slot: u32, address: u64) {
        let _zone = leonida_tracy::zone_fine!("list: root view");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        #[cfg(feature = "diagnostics")]
        crate::writers::view(false, slot, address, false);
        with_state(this, |_, s| s.set_view(false, slot, address, 0));
    }
    /// The size the engine's setter stored for a root view bound now on
    /// this thread (`crate::rootsize::bound`; 0: none, and always 0 on a
    /// build without the hooks): it goes with the view to the draws that
    /// use it. Diagnostics: the bind is counted, and with
    /// `LEONIDA_WRITERS=1` its binder noted, apart if the hooks are in and
    /// gave no size.
    pub(super) fn root_size(compute: bool, uav: bool, slot: u32, address: u64) -> u64 {
        let size = crate::rootsize::bound(compute, uav, slot, address);
        #[cfg(feature = "diagnostics")]
        {
            let sizeless = crate::rootsize::is_hooked() && address != 0 && size.is_none();
            crate::writers::view(compute, slot, address, sizeless);
        }
        size.unwrap_or(0)
    }
    /// A root view with the size [`root_size`] gave when it was bound.
    pub(super) fn sized_view(this: This, compute: bool, slot: u32, address: u64, size: u64) {
        with_state(this, |_, s| s.set_view(compute, slot, address, size));
    }
    /// Root shader resource and unordered access views have entries of
    /// their own: bound as the views above, with the size the engine has
    /// for a shader resource view (`crate::rootsize`).
    pub(super) extern "system" fn compute_srv(this: This, slot: u32, address: u64) {
        let _zone = leonida_tracy::zone_fine!("list: root view");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        let size = root_size(true, false, slot, address);
        with_state(this, |_, s| s.set_view(true, slot, address, size));
    }
    pub(super) extern "system" fn graphics_srv(this: This, slot: u32, address: u64) {
        let _zone = leonida_tracy::zone_fine!("list: root view");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        let size = root_size(false, false, slot, address);
        with_state(this, |_, s| s.set_view(false, slot, address, size));
    }
    pub(super) extern "system" fn compute_uav(this: This, slot: u32, address: u64) {
        let _zone = leonida_tracy::zone_fine!("list: root view");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        let size = root_size(true, true, slot, address);
        with_state(this, |_, s| s.set_view(true, slot, address, size));
    }
    pub(super) extern "system" fn graphics_uav(this: This, slot: u32, address: u64) {
        let _zone = leonida_tracy::zone_fine!("list: root view");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        let size = root_size(false, true, slot, address);
        with_state(this, |_, s| s.set_view(false, slot, address, size));
    }
    pub(super) extern "system" fn index_buffer(this: This, view: *const IndexView) {
        let _zone = leonida_tracy::zone_fine!("list: index buffer");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        // SAFETY: the title passes a view or null.
        with_state(this, |_, s| s.set_index_buffer(unsafe { view.as_ref() }));
    }
    pub(super) extern "system" fn vertex_buffers(
        this: This,
        start: u32,
        count: u32,
        views: *const VertexView,
    ) {
        let _zone = leonida_tracy::zone_fine!("list: vertex buffers");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |_, s| {
            if views.is_null() {
                s.clear_vertex_buffers(start, count);
            } else {
                s.set_vertex_buffers(start, items(views, count));
            }
        });
    }
    /// `(count, handles, one range, depth)`: with one range, the handles
    /// follow the first at the render target view size (128 bytes).
    pub(super) extern "system" fn targets(
        this: This,
        count: u32,
        handles: *const u64,
        one_range: i32,
        depth: *const u64,
    ) {
        let _zone = leonida_tracy::zone_fine!("list: targets");
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_handles(count, handles, one_range, depth, |handles, depth| {
            with_state(this, |list, s| s.set_targets(list, handles, depth));
        });
    }
    /// [`targets`] of handles whose views were read when the title set them.
    pub(super) fn viewed_targets(
        this: This,
        handles: &[u64],
        views: &[Option<crate::descriptor::RtvRecord>],
        depth: u64,
        depth_view: Option<crate::descriptor::RtvRecord>,
    ) {
        let _work = crate::phasework::enter(crate::phasework::Kind::State);
        with_state(this, |list, s| s.set_viewed_targets(list, handles, views, depth, depth_view));
    }
    /// The render target handles and the depth handle [`targets`] is given, to `f`.
    pub(super) fn with_handles<R>(
        count: u32,
        handles: *const u64,
        one_range: i32,
        depth: *const u64,
        f: impl FnOnce(&[u64], u64) -> R,
    ) -> R {
        // A copy of the handles, on the stack up to the eight targets a
        // list sets at most.
        let mut fixed = [0u64; 8];
        let more: Vec<u64>;
        let handles: &[u64] = if one_range != 0 && !handles.is_null() {
            // SAFETY: the title passes the first handle.
            let first = unsafe { *handles };
            match fixed.get_mut(..count as usize) {
                Some(fixed) => {
                    for (i, h) in fixed.iter_mut().enumerate() {
                        *h = first + 128 * i as u64;
                    }
                    fixed
                }
                None => {
                    more = (0..u64::from(count)).map(|i| first + 128 * i).collect();
                    &more
                }
            }
        } else {
            let given = items(handles, count);
            match fixed.get_mut(..given.len()) {
                Some(fixed) => {
                    fixed.copy_from_slice(given);
                    fixed
                }
                None => {
                    more = given.to_vec();
                    &more
                }
            }
        };
        // SAFETY: the title passes a handle or null.
        let depth = unsafe { depth.as_ref() }.copied().unwrap_or(0);
        f(handles, depth)
    }
    pub(super) extern "system" fn draw(
        this: This,
        vertices: u32,
        instances: u32,
        first: u32,
        first_instance: u32,
    ) {
        let _zone = leonida_tracy::zone_fine!("list: draw");
        let _work = crate::phasework::enter(crate::phasework::Kind::Draw);
        super::count_draw();
        super::cut_long(this, || super::DRAW);
        with_state(this, |list, s| {
            s.draw(list, vertices, instances, first, first_instance)
        });
    }
    pub(super) extern "system" fn dispatch(this: This, x: u32, y: u32, z: u32) {
        let _zone = leonida_tracy::zone_fine!("list: dispatch");
        let _work = crate::phasework::enter(crate::phasework::Kind::Dispatch);
        super::count_dispatch();
        super::cut_long(this, || super::DRAW);
        with_state(this, |list, s| s.dispatch(list, x, y, z, false));
    }
    /// `DispatchX`; `threads`: x, y and z count threads.
    pub(super) fn dispatch_x(this: This, x: u32, y: u32, z: u32, threads: bool) {
        super::count_dispatch();
        super::cut_long(this, || super::DRAW);
        with_state(this, |list, s| s.dispatch(list, x, y, z, threads));
    }
    /// `DispatchMesh(x, y, z)` (the PC method of List6); the title's mesh
    /// programs take `x` groups only.
    pub(super) extern "system" fn dispatch_mesh(this: This, x: u32, y: u32, z: u32) {
        let _zone = leonida_tracy::zone_fine!("list: mesh dispatch");
        let _work = crate::phasework::enter(crate::phasework::Kind::Draw);
        super::count_draw();
        if y * z != 1 {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!(x, y, z, "mesh dispatches: one with y or z groups; only x is run (said once)"));
        }
        super::cut_long_mesh(this);
        // (One of no groups is no first draw.)
        if x == 0 {
            return with_state(this, |list, s| s.dispatch_mesh(list, x));
        }
        super::mesh_draw(this, crate::firstalone::Kind::Direct(x), |list, s| s.dispatch_mesh(list, x));
    }
    /// `DispatchMeshX(x, flags, indirect arguments, payload)`.
    /// shortcut: dispatches whose group count is in GPU memory (indirect)
    /// are dropped; make them ExecuteIndirect when the title uses them.
    pub(super) extern "system" fn dispatch_mesh_x(
        this: This,
        x: u32,
        _flags: u64,
        indirect: u64,
        _payload: u64,
    ) {
        let _zone = leonida_tracy::zone_fine!("list: mesh dispatch");
        let _work = crate::phasework::enter(crate::phasework::Kind::Draw);
        super::count_draw();
        if indirect != 0 {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!("mesh dispatches: an indirect one dropped (said once)"));
            return;
        }
        super::cut_long_mesh(this);
        // (One of no groups is no first draw.)
        if x == 0 {
            return with_state(this, |list, s| s.dispatch_mesh(list, x));
        }
        super::mesh_draw(this, crate::firstalone::Kind::Direct(x), |list, s| s.dispatch_mesh(list, x));
    }
    pub(super) extern "system" fn draw_indexed(
        this: This,
        indices: u32,
        instances: u32,
        first: u32,
        base: i32,
        first_instance: u32,
    ) {
        let _zone = leonida_tracy::zone_fine!("list: draw");
        let _work = crate::phasework::enter(crate::phasework::Kind::Draw);
        super::count_draw();
        super::cut_long(this, || super::DRAW);
        with_state(this, |list, s| {
            s.draw_indexed(list, indices, instances, first, base, first_instance)
        });
    }
}

fn count_draw() {
    // Only the debug report of attempted commands reads these counters.
    // Leave the native-frame and optional card timing measurements alone.
    if cfg!(feature = "diagnostics") { DRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
    crate::framewaits::happened(crate::framewaits::Then::Draw);
    crate::phasestats::draw();
}

/// Says once, and again at twice as many, that one indirect call of the title's may ask for `max` draws or dispatches: such a call takes a
/// good part of a list's memory on an Intel card ([`crate::barriers::weight::further`]).
#[cold]
fn grouped(kind: u32, max: u32) {
    static MOST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    let before = MOST.load(std::sync::atomic::Ordering::Relaxed);
    if max >= before.saturating_mul(2)
        && MOST.compare_exchange(before, max, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed).is_ok()
    {
        tracing::info!(kind, max, "an indirect call of the title's may ask for several draws or dispatches (kind 2: dispatches, 10: mesh dispatches)");
    }
}

/// `ExecuteIndirect(signature, max count, arguments, offset, count buffer,
/// offset)`. The title's signatures (title+0x2479466)
/// hold one argument each: draw (stride 16), indexed draw (20), dispatch
/// (12), mesh dispatch (12), and the console's single-pass dispatch, type
/// 105 (stride 12: the three group counts; its flags live in the
/// signature, the title passes none), run as a plain dispatch. They run
/// through the host's indirect execution (`State::execute_indirect`).
/// shortcut: signatures that change root arguments are dropped (logged
/// once per signature).
extern "system" fn execute_indirect(
    this: This,
    signature: This,
    max: u32,
    arguments: This,
    offset: u64,
    count: This,
    count_offset: u64,
) {
    let _zone = leonida_tracy::zone_fine!("list: ExecuteIndirect");
    let _work = crate::phasework::enter(crate::phasework::Kind::Indirect);
    count_draw();
    let Some((stride, args)) = crate::signature::layout(signature) else {
        return;
    };
    let address = crate::resource::buffer_bytes(arguments).map(|(p, _)| p as u64 + offset);
    let counter = crate::resource::buffer_bytes(count).map(|(p, _)| p as u64 + count_offset);
    let mut ran = false;
    if let ([[kind, ..]], Some(address)) = (args, address)
        && (count.is_null() || counter.is_some())
    {
        const DISPATCH: u32 = 2;
        const DISPATCH_SINGLE: u32 = 105;
        const MESH: u32 = 10;
        let kind = if *kind == DISPATCH_SINGLE { DISPATCH } else { *kind };
        if max > 1 {
            grouped(kind, max);
        }
        let further = crate::barriers::weight::further(kind == MESH, max);
        if kind == MESH { cut_long_meshes(this, further) } else { cut_long(this, || DRAW.saturating_add(further)) }
        let drew = std::cell::Cell::new(false);
        let draw = |list: &crate::host::HostList, s: &mut crate::draw::State| {
            drew.set(s.execute_indirect(list, (kind, stride, max), address, counter));
            if kind != DISPATCH && !s.alone.asks() {
                s.queried(list, drew.get());
            }
        };
        if kind == MESH { mesh_draw(this, crate::firstalone::Kind::Indirect, draw) } else { with_state(this, draw) }
        ran = drew.get();
    } else {
        #[cfg(feature = "diagnostics")]
        crate::pipeline::note_why(format!(
            "indirect signature {args:?}: arguments in a buffer {}, count in a buffer {}",
            address.is_some(),
            count.is_null() || counter.is_some()
        ));
    }
    if ran {
        return;
    }
    INDIRECT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    static SEEN: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&(signature as usize)) {
        seen.push(signature as usize);
        tracing::warn!(
            stride,
            ?args,
            max,
            address = ?address.map(|a| format!("{a:#x}")),
            counted = !count.is_null(),
            "indirect execution: dropped (said once per signature)"
        );
    }
}

/// Indirect executions dropped since the last call.
pub(crate) fn take_indirect() -> u64 {
    INDIRECT.swap(0, std::sync::atomic::Ordering::Relaxed)
}
static INDIRECT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn count_dispatch() {
    if cfg!(feature = "diagnostics") { DISPATCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
}
static DRAWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DISPATCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Draws (any kind, mesh and indirect included) and compute dispatches
/// recorded since the last call.
pub(crate) fn take_counts() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (DRAWS.swap(0, Relaxed), DISPATCHES.swap(0, Relaxed))
}

/// A GPU wait for a memory value: the list's commands after it run when
/// the value at `address` compares as asked with `reference`. Only
/// 32-bit waits mask the observed word.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ValueWait {
    address: u64,
    comparison: u32,
    reference: u64,
    mask: Option<u32>,
}

impl ValueWait {
    /// Whether the memory holds what is waited for now.
    /// shortcut: the comparison codes are taken to be the comparison
    /// functions' (1 never .. 8 always, value against reference); one not
    /// known counts as met, and so does memory that is not mapped.
    ///
    /// The value is read through the kernel, which reports memory that is
    /// not there instead of faulting (as the copies of title memory are
    /// read, `crate::host::copy_mapped`). Asking Windows first whether the
    /// memory is committed (`VirtualQuery`) walks the page tables to the
    /// end of the region: the title keeps these values in a 1.1 GB
    /// allocation (0xd00000000), where one question took about 8 ms, and a
    /// queue asks at every submission and every signal, for each queue that
    /// stands at a wait (the title has five queues). That was
    /// 1.0-2.2 s of every cutscene frame on the thread that submits (several
    /// runs: "between its submissions ... kernel"; 47 of 110 looks at
    /// that thread in one run found it in this question).
    pub(crate) fn met(&self) -> bool {
        #[cfg(feature = "diagnostics")]
        let started = std::time::Instant::now();
        let met = self.holds();
        #[cfg(feature = "diagnostics")]
        {
            use crate::copystat::{C, add};
            add(C::WaitChecks, 1);
            add(C::WaitCheckNs, started.elapsed().as_nanos() as u64);
        }
        met
    }

    fn holds(&self) -> bool {
        let (address, bytes) = self.place();
        if address == 0 {
            return true;
        }
        // The low `bytes` bytes; the rest stays zero.
        let mut raw = [0u8; 8];
        if !crate::host::read_into(address as *const u8, &mut raw[..bytes]) {
            return true;
        }
        self.holds_for(u64::from_le_bytes(raw))
    }

    /// The raw value at the address now, if the memory is there: for the
    /// stall report.
    pub(crate) fn now(&self) -> Option<u64> {
        let (address, bytes) = self.place();
        let mut raw = [0u8; 8];
        (address != 0 && crate::host::read_into(address as *const u8, &mut raw[..bytes]))
            .then(|| u64::from_le_bytes(raw))
    }

    /// Where the value waited for is: address and bytes.
    pub(crate) fn place(&self) -> (usize, usize) {
        (self.address as usize, if self.mask.is_some() { 4 } else { 8 })
    }

    /// Whether the wait is met with `value` at its address.
    pub(crate) fn holds_for(&self, value: u64) -> bool {
        let value = self.mask.map_or(value, |mask| u64::from(value as u32 & mask));
        let reference = self.reference;
        match self.comparison {
            1 => false,
            2 => value < reference,
            3 => value == reference,
            4 => value <= reference,
            5 => value > reference,
            6 => value != reference,
            7 => value >= reference,
            _ => true,
        }
    }
}

fn wait_for(this: This, address: u64, comparison: u32, reference: u64, mask: Option<u32>) {
    let _zone = leonida_tracy::zone_fine!("list: wait for a memory value");
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    let wait = ValueWait {
        address,
        comparison,
        reference,
        mask,
    };
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12 {
        tracing::debug!(
            address = format_args!("{address:#x}"),
            comparison,
            reference,
            ?mask,
            met = wait.met(),
            "command lists: a list waits for a memory value"
        );
    }
    #[cfg(feature = "diagnostics")]
    if let Some(host) = host_list(this) {
        crate::capture::op(std::ptr::from_ref(host) as usize, || {
            format!(
                "WAIT VALUE at {address:#x} comparison {comparison} reference {reference:#x} mask {mask:#x?} met {}",
                wait.met()
            )
        });
    }
    // The list is cut here, and the wait stands before what follows.
    cut(this, wait);
}
extern "system" fn wait_value(
    this: This,
    address: u64,
    comparison: u32,
    reference: u32,
    mask: u32,
    _flags: u32,
) {
    wait_for(this, address, comparison, u64::from(reference), Some(mask));
}
extern "system" fn wait_value64(
    this: This,
    address: u64,
    comparison: u32,
    reference: u64,
    _flags: u32,
) {
    wait_for(this, address, comparison, reference, None);
}

/// The enhanced barriers `(group count, groups)`: the title's barrier
/// groups, PC `D3D12_BARRIER_GROUP`s of buffer and texture barriers,
/// passed to the host: the buffer barriers as global barriers with their
/// syncs and accesses, the texture barriers on the textures' host copies,
/// which are in the layouts the title states (`crate::barriers`).
extern "system" fn barrier_groups(this: This, count: u32, groups: *const u8) {
    let _zone = leonida_tracy::zone_fine!("list: barrier groups");
    let _work = crate::phasework::enter(crate::phasework::Kind::Barriers);
    // Diagnostics: counted.
    #[cfg(feature = "diagnostics")]
    if count > 0 {
        crate::copystat::add(crate::copystat::C::WaitsForGroups, 1);
    }
    if count > 0 {
        cut_long(this, || 1);
    }
    if count > 0
        && let Some(list) = host_list(this)
    {
        let _orders = crate::barriers::title_groups(list, count, groups);
        #[cfg(feature = "diagnostics")]
        if _orders {
            crate::barriers::title_ordered_indirect(list);
        }
    }
}

/// The bottom-of-pipe value writes `(address, value, flush, flags)`, 32 and
/// 64 bits: made when the work recorded before them has run. Flag 1 writes
/// the GPU timestamp instead (64-bit form), flag 2 the system timestamp.
///
/// A value write into memory a value wait has named ends its host list
/// there ([`end_at_write`]): a queue waiting for it goes on when the work
/// recorded before it has run. Every write is stored in title memory when
/// its flight has run, later than its place and never earlier; for the
/// others that is all there is, which none of their readers can tell: no
/// queue waits for them, and the title's CPU reads them without a fence
/// (the clocks a few frames later for its frame statistics, the
/// watchdog's location markers at a crash).
extern "system" fn write32(this: This, address: u64, value: u32, _flush: u32, _flags: u32) {
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    crate::queues::write(crate::queues::WRITE_VALUE32);
    value_written(this, address, u64::from(value));
    write_value(this, address, Written::Value(u64::from(value)), 4);
}
extern "system" fn write64(this: This, address: u64, value: u64, _flush: u32, flags: u32) {
    let _work = crate::phasework::enter(crate::phasework::Kind::Copies);
    const GPU_TIMESTAMP: u32 = 1;
    const SYSTEM_TIMESTAMP: u32 = 2;
    let what = match flags {
        GPU_TIMESTAMP => Written::GpuTimestamp,
        SYSTEM_TIMESTAMP => Written::SystemTimestamp,
        _ => Written::Value(value),
    };
    crate::queues::write(match what {
        Written::GpuTimestamp => crate::queues::WRITE_GPU_CLOCK,
        Written::SystemTimestamp => crate::queues::WRITE_SYSTEM_CLOCK,
        _ => crate::queues::WRITE_VALUE64,
    });
    if let Written::Value(value) = what {
        value_written(this, address, value);
        write_value(this, address, what, 8);
    } else {
        defer_write(this, address, what, 8);
    }
}

/// A bottom-of-pipe value write: at its place if a value wait has named
/// its memory ([`end_at_write`]), else when its flight has run. Only where
/// submissions are sent ahead (`crate::host::late`): a submission that
/// runs at once has nothing in the air for a queue to wait behind.
fn write_value(this: This, address: u64, what: Written, bytes: usize) {
    if address != 0 && crate::host::late() && host_list(this).is_some() && waited(address, bytes) {
        crate::queues::write(crate::queues::WRITE_WAITED);
        end_at_write(this, address, what, bytes);
        return;
    }
    defer_write(this, address, what, bytes);
}

/// The title wrote a value at the bottom of the pipe (not a timestamp, not
/// a query result): listed (diagnostics).
fn value_written(this: This, address: u64, value: u64) {
    let _zone = leonida_tracy::zone_fine!("list: write a value");
    if address == 0 || this.is_null() {
        return;
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = value;
    #[cfg(feature = "diagnostics")]
    if let Some(host) = host_list(this) {
        crate::capture::op(std::ptr::from_ref(host) as usize, || {
            format!("WRITE VALUE at {address:#x} value {value:#x}")
        });
    }
}

fn defer_write(this: This, address: u64, what: Written, bytes: usize) {
    if address == 0 {
        return;
    }
    if let Some(list) = host_list(this) {
        defer_write_on(list, address, what, bytes);
        return;
    }
    let _ = this;
    // Without a host GPU nothing runs later: write now.
    what.write(address as *mut u8, bytes);
}

/// [`defer_write`] into host list `list`.
fn defer_write_on(list: &crate::host::HostList, address: u64, what: Written, bytes: usize) {
    // At a piece's address (`crate::pieces`): not memory; refused (counted).
    if crate::pieces::holds(address, bytes as u64) {
        crate::pieces::refused(crate::pieces::Refused::ListWrite, address, bytes as u64);
        return;
    }
    // Into a buffer object of `crate::bufobj`'s class: it leaves the
    // class (the write lands in title memory).
    crate::bufobj::destination(address as usize, bytes);
    // Into memory the GPU owns: its host copy does not see it (said
    // once, counted).
    if crate::regions::touches_owned(address as usize, bytes) {
        crate::regions::refused(crate::regions::Refused::Write, address as usize, bytes);
    }
    list.defer_write(address as *mut u8, what, bytes);
}

fn replay_open_pix_if(list: &List, host: &crate::host::HostList, forward: bool) {
    if !forward {
        return;
    }
    for name in &list
        .open_events
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .names
    {
        host.pix_begin_event(name);
    }
}

fn apply_pix_marker(this: This, marker: crate::pix::DecodedMarker) {
    apply_pix_marker_if(this, marker, crate::pix::forward_enabled());
}

fn apply_pix_marker_if(this: This, marker: crate::pix::DecodedMarker, forward: bool) {
    crate::pix::log_marker("list", &marker);
    if !forward || this.is_null() {
        return;
    }
    notes::settle(this);
    // SAFETY: `this` is non-null and points to one of our live `List`s.
    let list = unsafe { &*this.cast::<List>() };
    let Some(host) = list.host.as_ref() else {
        return;
    };
    match marker.kind {
        crate::pix::EventKind::SetMarker => host.pix_set_marker(&marker.name),
        crate::pix::EventKind::BeginEvent => {
            let mut open = list.open_events.lock().unwrap_or_else(|e| e.into_inner());
            if open.names.len() >= crate::pix::MAX_LIST_EVENT_DEPTH {
                open.overflow = open.overflow.saturating_add(1);
                return;
            }
            host.pix_begin_event(&marker.name);
            open.names.push(marker.name);
        }
        crate::pix::EventKind::EndEvent => {
            let mut open = list.open_events.lock().unwrap_or_else(|e| e.into_inner());
            if open.overflow > 0 {
                open.overflow -= 1;
                return;
            }
            if open.names.pop().is_some() {
                host.pix_end_event();
            }
        }
    }
}

extern "system" fn set_marker(
    this: This,
    metadata: u32,
    data: *const std::ffi::c_void,
    size: u32,
) {
    // SAFETY: caller passes `data` readable for `size` bytes (or null/0) while recording.
    if let Some(decoded) = unsafe {
        crate::pix::decode_marker_ptr(crate::pix::EventKind::SetMarker, metadata, data, size)
    } {
        apply_pix_marker(this, decoded);
    }
}

extern "system" fn begin_event(
    this: This,
    metadata: u32,
    data: *const std::ffi::c_void,
    size: u32,
) {
    // SAFETY: caller passes `data` readable for `size` bytes (or null/0) while recording.
    if let Some(decoded) = unsafe {
        crate::pix::decode_marker_ptr(crate::pix::EventKind::BeginEvent, metadata, data, size)
    } {
        apply_pix_marker(this, decoded);
    }
}

extern "system" fn end_event(this: This) {
    if crate::pix::enabled() {
        apply_pix_marker(this, crate::pix::DecodedMarker::end_event());
    }
}

extern "system" fn insert_gpu_marker(
    this: This,
    opcode: u8,
    data: *const std::ffi::c_void,
    size: u32,
) {
    // SAFETY: caller passes `data` readable for `size` bytes (or null/0) while recording.
    if let Some(decoded) = unsafe { crate::pix::decode_gpu_marker_ptr(opcode, data, size) } {
        apply_pix_marker(this, decoded);
    }
}

extern "system" fn insert_timing_marker(_this: This, opcode: u8) {
    if crate::pix::enabled() {
        crate::pix::log_timing_marker("list", opcode);
    }
}

/// The list methods by their slot in older titles' lists (the 2020-era
/// layout): IUnknown 3, object 4, device child 1, list 1, graphics list 96
/// (59 as on PC, then console ones), then versions 1-6 (6 + 1 + 1 + 11 + 3
/// + 13): 140 slots.
const METHODS: [(usize, *const ()); 55] = [
    (0, list_query as *const ()),
    (2, list_release as *const ()),
    (7, object::parent_device as *const ()),      // 0x38
    (8, list_type as *const ()),                  // 0x40
    (9, close as *const ()),                      // 0x48
    (10, reset as *const ()),                     // 0x50
    (12, state::draw as *const ()),               // 0x60 instanced
    (13, state::draw_indexed as *const ()),       // 0x68 indexed
    (14, state::dispatch as *const ()),           // 0x70
    (15, copy_buffer_region as *const ()),        // 0x78
    (16, copy_texture_region as *const ()),       // 0x80
    (17, copy_resource as *const ()),             // 0x88
    (19, resolve as *const ()),                   // 0x98
    (20, state::topology as *const ()),           // 0xa0
    (21, state::viewports as *const ()),          // 0xa8
    (22, state::scissors as *const ()),           // 0xb0
    (23, state::blend_factor as *const ()),       // 0xb8
    (24, state::stencil_ref as *const ()),        // 0xc0
    (25, set_pipeline as *const ()),              // 0xc8
    (26, barrier as *const ()),                   // 0xd0
    (32, state::heaps as *const ()),              // 0x100
    (33, ignored_state as *const ()),             // 0x108 compute root signature
    (34, ignored_state as *const ()),             // 0x110 graphics root signature
    (35, state::compute_table as *const ()),      // 0x118
    (36, state::graphics_table as *const ()),     // 0x120
    (37, state::compute_constant as *const ()),   // 0x128
    (38, state::graphics_constant as *const ()),  // 0x130
    (39, state::compute_constants as *const ()),  // 0x138
    (40, state::graphics_constants as *const ()), // 0x140
    (41, state::compute_view as *const ()),       // 0x148 CBV
    (42, state::graphics_view as *const ()),      // 0x150 CBV
    (43, state::compute_srv as *const ()),        // 0x158 SRV
    (44, state::graphics_srv as *const ()),       // 0x160 SRV
    (45, state::compute_uav as *const ()),        // 0x168 UAV
    (46, state::graphics_uav as *const ()),       // 0x170 UAV
    (47, state::index_buffer as *const ()),       // 0x178
    (48, state::vertex_buffers as *const ()),     // 0x180
    (50, state::targets as *const ()),            // 0x190
    (51, clear_dsv as *const ()),                 // 0x198
    (52, clear_rtv as *const ()),                 // 0x1a0
    (56, set_marker as *const ()),                // 0x1c0 PIX SetMarker
    (57, begin_event as *const ()),               // 0x1c8 PIX BeginEvent
    (58, end_event as *const ()),                 // 0x1d0 PIX EndEvent
    (59, execute_indirect as *const ()),          // 0x1d8 indirect
    (60, copy_memory as *const ()),               // 0x1e0
    (68, state::depth_bounds as *const ()),       // 0x220 depth bounds
    (69, write32 as *const ()),                   // 0x228
    (70, write64 as *const ()),                   // 0x230
    (71, wait_value as *const ()),                // 0x238, 32 bits
    (72, wait_value64 as *const ()),              // 0x240, 64 bits
    (73, ignored_state as *const ()),             // 0x248 pixel shader depth order
    (83, copy_texture_region_x as *const ()),     // 0x298
    (84, copy_resource_x as *const ()),           // 0x2a0
    (124, ignored_state as *const ()),            // 0x3e0 shading rate
    (127, state::dispatch_mesh as *const ()),     // 0x3f8 mesh dispatch
];
/// The rest of [`METHODS`], kept apart only to stay readable.
const MORE_METHODS: [(usize, *const ()); 9] = [
    (28, begin_query as *const ()),            // 0xe0 BeginQuery
    (29, end_query as *const ()),              // 0xe8 EndQuery
    (30, resolve_queries as *const ()),        // 0xf0
    (78, dispatch_x as *const ()),             // 0x270
    (98, state::dispatch_mesh_x as *const ()), // 0x310
    (99, driver_hint as *const ()),            // 0x318
    // Pipeline syncs, 0x408 and 0x410 (0x418 and 0x420 on newer lists):
    // a cache action, a wait for earlier work.
    (129, sync_cache as *const ()),
    (130, sync_wait as *const ()),
    (137, reset_x as *const ()), // 0x448
];

/// Newer titles' lists (`ID3D12GraphicsCommandList` and
/// `ID3D12XboxDmaCommandList`) insert two PIX/marker methods right after
/// `SetMarker` (56 / 0x1c0), `BeginEvent` (57 / 0x1c8), and `EndEvent`
/// (58 / 0x1d0), and before `ExecuteIndirect`: slot 59 (0x1d8) =
/// `InsertGpuMarker` and slot 60 (0x1e0) = `InsertTimingMarker`. That shifts
/// `ExecuteIndirect` from 0x1d8 (59) to 0x1e8 (61) and every slot from
/// 0x1d8 (`>= 59`) on by `+2`, matching what is inferred from the title's
/// call shapes: `ExecuteIndirect` 0x1e8, bottom-of-pipe writes 0x238/0x240,
/// waits 0x248/0x250, depth bounds 0x230, shading rate 0x3f0/0x400, syncs
/// 0x418/0x420, `ResetX` 0x458 (asserts on failure).
const fn newer_slot(slot: usize) -> usize {
    if slot >= 59 { slot + 2 } else { slot }
}

/// Methods only newer titles' lists have. Slots 59/60 (`0x1d8`/`0x1e0`)
/// are Xbox `InsertGpuMarker` / `InsertTimingMarker`. `0x490` (146): the enhanced barrier
/// `(group count, groups)`, with 16-byte groups `(type, count, barriers)`
/// and 40-byte buffer barriers (title+0x95e0 builds them). `0x470` (142) `(u64)`:
/// the quad sample mask, sixteen bits of sample enables for each pixel of a
/// 2 x 2 quad, in place of the pipeline's sample mask until the next
/// pipeline set; the title sends it from its state flush before a draw, and
/// fades entities and cross-fades levels of detail with it.
/// Kept by the draw state
/// (`crate::draw::State::set_quad_mask`), which draws with a pipeline's
/// variant that kills the pixels it leaves out.
const NEWER_METHODS: [(usize, *const ()); 5] = [
    (59, insert_gpu_marker as *const ()),
    (60, insert_timing_marker as *const ()),
    (142, state::quad_mask as *const ()),
    (146, barrier_groups as *const ()),
    (148, allocate_upload as *const ()),
];

const fn list_table(newer: bool) -> [*const (); 160] {
    let mut f = object::d3d12_object(object::missing_table::<LIST, 160>());
    let mut i = 0;
    while i < METHODS.len() + MORE_METHODS.len() {
        let (slot, method) = if i < METHODS.len() {
            METHODS[i]
        } else {
            MORE_METHODS[i - METHODS.len()]
        };
        f[if newer { newer_slot(slot) } else { slot }] = method;
        i += 1;
    }
    let mut i = 0;
    while newer && i < NEWER_METHODS.len() {
        f[NEWER_METHODS[i].0] = NEWER_METHODS[i].1;
        i += 1;
    }
    f
}

/// Every slot up to the limit exists and logs, for the methods newer
/// titles add.
static LIST_FUNCTIONS: Table<160> = Table(list_table(false));
static NEWER_LIST_FUNCTIONS: Table<160> = Table(list_table(true));

#[cfg(test)]
mod alone_tests;
#[cfg(test)]
mod wait_tests;

#[cfg(test)]
mod pix_table_tests {
    use super::*;
    use crate::host::pix_test_support::{MockListPixOp, mock_host_list};
    use crate::pix::{DecodedMarker, EventKind, MAX_LIST_EVENT_DEPTH, MarkerColor};

    pub(super) fn test_list(host: crate::host::HostList) -> Box<List> {
        Box::new(List {
            object: Object::new(&NEWER_LIST_FUNCTIONS),
            kind: 0,
            put: [0; 5],
            reserved: [0; 64],
            graphics_root_headers: [0; 128],
            compute_root_headers: [0; 128],
            pipeline_shadow: [0; 8],
            newer: [0; 256],
            uploads: Default::default(),
            host: Some(host),
            state: Default::default(),
            earlier: Vec::new(),
            gate: Vec::new(),
            taken: std::sync::atomic::AtomicBool::new(false),
            worked: std::sync::atomic::AtomicBool::new(false),
            syncs: std::sync::atomic::AtomicU32::new(0),
            open_events: std::sync::Mutex::new(OpenEvents::default()),
            phase: Default::default(),
            length: 0,
            notes: None,
        })
    }

    fn marker(kind: EventKind, name: &str) -> DecodedMarker {
        DecodedMarker {
            kind,
            name: name.to_owned(),
            color: MarkerColor::None,
            timestamp: 0,
        }
    }

    #[test]
    fn old_and_newer_list_marker_slots_match_title_layout() {
        let older = list_table(false);
        assert_eq!(older[56], set_marker as *const ());
        assert_eq!(older[57], begin_event as *const ());
        assert_eq!(older[58], end_event as *const ());
        assert_eq!(older[59], execute_indirect as *const ());
        assert_eq!(older[60], copy_memory as *const ());

        let newer = list_table(true);
        assert_eq!(newer[56], set_marker as *const ());
        assert_eq!(newer[57], begin_event as *const ());
        assert_eq!(newer[58], end_event as *const ());
        assert_eq!(newer[59], insert_gpu_marker as *const ());
        assert_eq!(newer[60], insert_timing_marker as *const ());
        assert_eq!(newer[61], execute_indirect as *const ());
        assert_eq!(newer[62], copy_memory as *const ());
        assert_eq!(newer[142], state::quad_mask as *const ());
        assert_eq!(newer[146], barrier_groups as *const ());
        assert_eq!(newer[148], allocate_upload as *const ());
    }

    #[test]
    fn replay_open_pix_restores_scopes_across_cut_and_end_at_write() {
        let (part0, log0) = mock_host_list();
        let mut list = test_list(part0);
        let this: This = std::ptr::from_mut::<List>(&mut *list).cast();

        apply_pix_marker_if(this, marker(EventKind::BeginEvent, "Frame"), true);
        apply_pix_marker_if(this, marker(EventKind::BeginEvent, "Shadows"), true);
        apply_pix_marker_if(this, marker(EventKind::SetMarker, "Cascade0"), true);

        // Touch part0 so `cut` splits the recording instead of merging into `gate`.
        let mut scratch_word: u64 = 0;
        let scratch_addr = (&raw mut scratch_word) as u64;
        list.host
            .as_ref()
            .unwrap()
            .defer_write(scratch_addr as *mut u8, Written::Value(1), 4);

        let (part1, log1) = mock_host_list();
        let zero_wait = ValueWait {
            address: 0,
            comparison: 0,
            reference: 0,
            mask: None,
        };
        cut_with(this, zero_wait, true, || Some(part1));

        // Part 0 closed with 2 balanced EndEvents; Part 1 immediately replayed
        // both open BeginEvent scopes in stack order.
        log0.assert_no_failures();
        assert_eq!(
            *log0.ops.lock().unwrap(),
            vec![
                MockListPixOp::BeginEvent("Frame".to_owned()),
                MockListPixOp::BeginEvent("Shadows".to_owned()),
                MockListPixOp::SetMarker("Cascade0".to_owned()),
                MockListPixOp::EndEvent,
                MockListPixOp::EndEvent,
                MockListPixOp::Close,
            ]
        );
        assert_eq!(list.host.as_ref().unwrap().pix_depth(), 2);
        log1.assert_no_failures();
        assert_eq!(
            *log1.ops.lock().unwrap(),
            vec![
                MockListPixOp::BeginEvent("Frame".to_owned()),
                MockListPixOp::BeginEvent("Shadows".to_owned()),
            ]
        );

        // Close "Shadows" and open "Lighting" on Part 1, then split via `end_at_write`.
        apply_pix_marker_if(this, DecodedMarker::end_event(), true);
        apply_pix_marker_if(this, marker(EventKind::BeginEvent, "Lighting"), true);
        let (part2, log2) = mock_host_list();
        end_at_write_with(this, scratch_addr, Written::Value(2), 4, true, || {
            Some(part2)
        });

        log1.assert_no_failures();
        assert_eq!(
            *log1.ops.lock().unwrap(),
            vec![
                MockListPixOp::BeginEvent("Frame".to_owned()),
                MockListPixOp::BeginEvent("Shadows".to_owned()),
                MockListPixOp::EndEvent,
                MockListPixOp::BeginEvent("Lighting".to_owned()),
                MockListPixOp::EndEvent,
                MockListPixOp::EndEvent,
                MockListPixOp::Close,
            ]
        );
        assert_eq!(list.host.as_ref().unwrap().pix_depth(), 2);
        log2.assert_no_failures();
        assert_eq!(
            *log2.ops.lock().unwrap(),
            vec![
                MockListPixOp::BeginEvent("Frame".to_owned()),
                MockListPixOp::BeginEvent("Lighting".to_owned()),
            ]
        );

        // Final close balances the 2 open scopes on Part 2.
        assert_eq!(close(this), S_OK);
        assert_eq!(list.host.as_ref().unwrap().pix_depth(), 0);
        log2.assert_no_failures();
        assert_eq!(
            *log2.ops.lock().unwrap(),
            vec![
                MockListPixOp::BeginEvent("Frame".to_owned()),
                MockListPixOp::BeginEvent("Lighting".to_owned()),
                MockListPixOp::EndEvent,
                MockListPixOp::EndEvent,
                MockListPixOp::Close,
            ]
        );
    }

    /// A long list goes on in another behind the length asked for, never with nothing recorded; the waits before it
    /// stay before its first part, and a part that ends for another reason starts the count anew.
    #[test]
    fn a_list_is_cut_at_its_length_and_keeps_its_waits_first() {
        let work = |host: &crate::host::HostList| host.defer(|| {});
        let (host, _log) = mock_host_list();
        let mut list = test_list(host);
        let this: This = std::ptr::from_mut::<List>(&mut *list).cast();
        let no_more = || panic!("cut too early");
        let wait = ValueWait { address: 0, comparison: 0, reference: 0, mask: None };
        // (Before any work: it stands before the first part, and cuts nothing.)
        cut_with(this, wait, false, || panic!("nothing to cut"));

        // Ever so long, but of state alone: not cut.
        cut_long_with(this, 40, 0, 16, no_more);
        assert_eq!((list.earlier.len(), list.length), (0, 40));
        list.length = 0;

        for _ in 0..3 {
            cut_long_with(this, DRAW, 0, 16, no_more);
            work(list.host.as_ref().unwrap());
        }
        assert_eq!((list.earlier.len(), list.length), (0, 12));
        let (part, _log1) = mock_host_list();
        cut_long_with(this, DRAW, 0, 16, || Some(part));
        assert_eq!((list.earlier.len(), list.length), (1, DRAW), "the draw that went past goes to the new one");
        assert_eq!((list.earlier[0].waits.len(), list.gate.len()), (1, 0), "the wait stays before what follows it");
        assert!(list.host.as_ref().unwrap().untouched());

        // Cut at a wait meanwhile: a new count.
        work(list.host.as_ref().unwrap());
        let (part, _log2) = mock_host_list();
        cut_with(this, wait, false, || Some(part));
        assert_eq!((list.earlier.len(), list.length), (2, 0));
        // Without another list it stays whole, however long.
        work(list.host.as_ref().unwrap());
        cut_long_with(this, 99, 0, 16, || None);
        assert_eq!(list.earlier.len(), 2);
    }

    /// Every card's lists keep the count, for the report of a lost one; it cuts Intel's alone.
    #[test]
    fn a_lists_own_count_cuts_it_on_intel_cards_alone() {
        for intel in [false, true] {
            let (mut host, _log) = mock_host_list();
            host.list.as_on_intel(intel);
            let mut list = test_list(host);
            let this: This = std::ptr::from_mut::<List>(&mut *list).cast();
            let host = list.host.as_ref().unwrap();
            host.defer(|| {});
            host.list.weighs(1000);
            let cut = std::cell::Cell::new(false);
            cut_long_with(this, DRAW, 0, 16, || {
                cut.set(true);
                None
            });
            assert_eq!(cut.get(), intel);
            // (The list held itself.)
            list.host.as_mut().unwrap().list.as_on_intel(false);
        }
    }

    /// A long list is cut between a dispatch that writes what a draw is to do and that draw. The title's wait between the
    /// two is put off until the next command, and the cut comes ahead of that one: it stands whole at the end of the first
    /// part, behind the dispatch, and the second part begins behind it. (The wait is put off here by hand, not read from a
    /// barrier call of the title's. In a process of its own, whose host is the software
    /// card: what the title set so far is set on the second part, which asks for the host.)
    #[test]
    fn a_wait_put_off_stands_whole_ahead_of_a_cut() {
        const CHILD: &str = "LEONIDA_TEST_CUT_WAIT";
        if crate::cardwrite::tests::software_adapter().is_none() {
            return;
        }
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "list::pix_table_tests::a_wait_put_off_stands_whole_ahead_of_a_cut", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && said.contains("whole and once"), "{said}");
            return;
        }
        crate::host::ON_SOFTWARE.store(true, std::sync::atomic::Ordering::Relaxed);
        let ((host, first), (part, second)) = (mock_host_list(), mock_host_list());
        let mut list = test_list(host);
        let this: This = std::ptr::from_mut::<List>(&mut *list).cast();
        let host = list.host.as_ref().unwrap();
        // (What tells a list with work from one of state alone.)
        host.defer(|| {});
        // SAFETY: an open list of the test's, which only writes down what it is given.
        unsafe { host.list.Dispatch(4, 1, 1) };
        let wait = crate::barriers::owe_an_indirect_call_its_wait(host);
        let ops = |log: &crate::host::pix_test_support::MockListLog| log.ops.lock().unwrap().clone();
        assert_eq!(ops(&first), [MockListPixOp::Dispatch([4, 1, 1])], "put off");

        cut_long_with(this, DRAW, 0, DRAW, || Some(part));
        assert_eq!(list.earlier.len(), 1);
        assert_eq!(ops(&first), [MockListPixOp::Dispatch([4, 1, 1]), MockListPixOp::Barrier(vec![wait]), MockListPixOp::Close]);
        assert!(!ops(&second).iter().any(|op| matches!(op, MockListPixOp::Barrier(_))), "not once more: {:?}", ops(&second));
        first.assert_no_failures();
        eprintln!("whole and once");
    }

    #[test]
    fn lists_are_cut_on_an_arc_of_the_b_series_and_on_no_other_card_unless_asked() {
        let card = crate::arc::of_ids;
        assert_eq!(list_cut_for(None, card(0x8086, 0xE20B)), 256, "B580");
        assert_eq!(list_cut_for(None, card(0x8086, 0xB080)), 256, "an Intel card not known here");
        assert_eq!(list_cut_for(None, card(0x8086, 0x56A1)), 0, "A750");
        for other in [card(0x10DE, 0x2684), card(0x1002, 0x744C), None] {
            assert_eq!(list_cut_for(None, other), 0);
        }
        assert_eq!(list_cut_for(Some("0"), card(0x8086, 0xE20B)), 0);
        assert_eq!(list_cut_for(Some(" 128 "), None), 128);
        assert_eq!(list_cut_for(Some("?"), card(0x8086, 0xE20B)), 256, "a word that says nothing");
    }

    #[test]
    fn list_event_cap_keeps_open_events_and_host_pix_depth_in_sync() {
        let (host, log) = mock_host_list();
        let mut list = test_list(host);
        let this: This = std::ptr::from_mut::<List>(&mut *list).cast();

        // Stray EndEvent on an empty list must never reach the host.
        apply_pix_marker_if(this, DecodedMarker::end_event(), true);
        assert!(log.ops.lock().unwrap().is_empty());

        for i in 0..(MAX_LIST_EVENT_DEPTH + 8) {
            apply_pix_marker_if(this, marker(EventKind::BeginEvent, &format!("s-{i}")), true);
        }

        {
            let open = list.open_events.lock().unwrap();
            assert_eq!(open.names.len(), MAX_LIST_EVENT_DEPTH);
            assert_eq!(open.overflow, 8);
        }
        assert_eq!(
            list.host.as_ref().unwrap().pix_depth() as usize,
            MAX_LIST_EVENT_DEPTH
        );
        assert_eq!(log.ops.lock().unwrap().len(), MAX_LIST_EVENT_DEPTH);

        // First 8 EndEvents consume the overflowed BeginEvents with zero host EndEvents.
        for _ in 0..8 {
            apply_pix_marker_if(this, DecodedMarker::end_event(), true);
        }
        {
            let open = list.open_events.lock().unwrap();
            assert_eq!(open.names.len(), MAX_LIST_EVENT_DEPTH);
            assert_eq!(open.overflow, 0);
        }
        assert_eq!(
            list.host.as_ref().unwrap().pix_depth() as usize,
            MAX_LIST_EVENT_DEPTH
        );
        assert_eq!(log.ops.lock().unwrap().len(), MAX_LIST_EVENT_DEPTH);

        // One more EndEvent now closes exactly one real scope.
        apply_pix_marker_if(this, DecodedMarker::end_event(), true);
        assert_eq!(
            list.open_events.lock().unwrap().names.len(),
            MAX_LIST_EVENT_DEPTH - 1
        );
        assert_eq!(
            list.host.as_ref().unwrap().pix_depth() as usize,
            MAX_LIST_EVENT_DEPTH - 1
        );
        assert_eq!(
            log.ops.lock().unwrap().last(),
            Some(&MockListPixOp::EndEvent)
        );

        // Reopen 1 to reach cap, then overflow by 2, then close those 2 overflowed scopes.
        for i in 0..3 {
            apply_pix_marker_if(
                this,
                marker(EventKind::BeginEvent, &format!("reopen-{i}")),
                true,
            );
        }
        {
            let open = list.open_events.lock().unwrap();
            assert_eq!(open.names.len(), MAX_LIST_EVENT_DEPTH);
            assert_eq!(open.overflow, 2);
        }
        assert_eq!(
            list.host.as_ref().unwrap().pix_depth() as usize,
            MAX_LIST_EVENT_DEPTH
        );

        for _ in 0..2 {
            apply_pix_marker_if(this, DecodedMarker::end_event(), true);
        }
        {
            let open = list.open_events.lock().unwrap();
            assert_eq!(open.names.len(), MAX_LIST_EVENT_DEPTH);
            assert_eq!(open.overflow, 0);
        }
        assert_eq!(
            list.host.as_ref().unwrap().pix_depth() as usize,
            MAX_LIST_EVENT_DEPTH
        );

        assert_eq!(close(this), S_OK);
        assert_eq!(list.host.as_ref().unwrap().pix_depth(), 0);
        log.assert_no_failures();
        let recorded = log.ops.lock().unwrap();
        let begins = recorded
            .iter()
            .filter(|op| matches!(op, MockListPixOp::BeginEvent(_)))
            .count();
        let ends = recorded
            .iter()
            .filter(|op| matches!(op, MockListPixOp::EndEvent))
            .count();
        assert_eq!(begins, MAX_LIST_EVENT_DEPTH + 1);
        assert_eq!(begins, ends);
    }
}

#[cfg(test)]
mod legacy_barrier_tests {
    use super::{Barrier, LegacyBarrierHost, This, resolve_legacy_barrier};
    use std::sync::Arc;

    #[test]
    fn uav_barrier_on_depth_twin_retains_twin_and_rewrites_pointer() {
        let twin = Arc::new(10u32);
        let title_depth = 0x1000usize as This;
        let host_twin_ptr = 0x2000usize as This;
        let b = Barrier { kind: 2, flags: 0, first: title_depth, second: 0, last: 0 };

        let mut held_twins: Vec<Arc<u32>> = Vec::new();
        let mut held_owned: Vec<Arc<u32>> = Vec::new();
        let out = resolve_legacy_barrier(
            &b,
            |r, prefer_twin| {
                assert_eq!(r, title_depth);
                assert!(prefer_twin);
                Some(LegacyBarrierHost::Twin(host_twin_ptr, Arc::clone(&twin)))
            },
            |t| held_twins.push(t),
            |o| held_owned.push(o),
        )
        .expect("resolved UAV barrier");

        assert_eq!(out.first, host_twin_ptr);
        assert_eq!(held_twins.len(), 1);
        assert!(held_owned.is_empty());

        let weak = Arc::downgrade(&twin);
        drop(twin);
        assert!(weak.upgrade().is_some(), "twin must remain alive while list holds it");
        held_twins.clear();
        assert!(weak.upgrade().is_none(), "twin must drop once list clears");
    }

    #[test]
    fn uav_and_aliasing_barriers_on_owned_textures_retain_owners() {
        let owned_a = Arc::new(1u32);
        let owned_b = Arc::new(2u32);
        let title_a = 0x1000usize as This;
        let title_b = 0x2000usize as This;
        let host_a = 0xA000usize as This;
        let host_b = 0xB000usize as This;

        let alias = Barrier {
            kind: 1,
            flags: 0,
            first: title_a,
            second: title_b as u64,
            last: 0,
        };
        let mut held_twins: Vec<Arc<u32>> = Vec::new();
        let mut held_owned: Vec<Arc<u32>> = Vec::new();
        let out_alias = resolve_legacy_barrier(
            &alias,
            |r, prefer_twin| {
                assert!(!prefer_twin);
                if r == title_a {
                    Some(LegacyBarrierHost::Owned(host_a, Arc::clone(&owned_a)))
                } else {
                    Some(LegacyBarrierHost::Owned(host_b, Arc::clone(&owned_b)))
                }
            },
            |t| held_twins.push(t),
            |o| held_owned.push(o),
        )
        .expect("resolved aliasing barrier");

        assert_eq!(out_alias.first, host_a);
        assert_eq!(out_alias.second, host_b as u64);
        assert!(held_twins.is_empty());
        assert_eq!(held_owned.len(), 2);

        let uav = Barrier { kind: 2, flags: 0, first: title_a, second: 0, last: 0 };
        let out_uav = resolve_legacy_barrier(
            &uav,
            |r, prefer_twin| {
                assert_eq!(r, title_a);
                assert!(prefer_twin);
                Some(LegacyBarrierHost::Owned(host_a, Arc::clone(&owned_a)))
            },
            |t| held_twins.push(t),
            |o| held_owned.push(o),
        )
        .expect("resolved owned UAV barrier");

        assert_eq!(out_uav.first, host_a);
        assert_eq!(Arc::strong_count(&owned_a), 3);
        assert_eq!(Arc::strong_count(&owned_b), 2);
    }

    #[test]
    fn aliasing_barrier_rejecting_second_resource_retains_nothing() {
        let owned_a = Arc::new(1u32);
        let title_a = 0x1000usize as This;
        let title_b = 0x2000usize as This;
        let host_a = 0xA000usize as This;
        let alias = Barrier {
            kind: 1,
            flags: 0,
            first: title_a,
            second: title_b as u64,
            last: 0,
        };

        let mut held_twins: Vec<Arc<u32>> = Vec::new();
        let mut held_owned: Vec<Arc<u32>> = Vec::new();
        let out = resolve_legacy_barrier(
            &alias,
            |r, _| {
                if r == title_a {
                    Some(LegacyBarrierHost::Owned(host_a, Arc::clone(&owned_a)))
                } else {
                    None
                }
            },
            |t| held_twins.push(t),
            |o| held_owned.push(o),
        );

        assert!(out.is_none());
        assert!(held_twins.is_empty());
        assert!(held_owned.is_empty());
        assert_eq!(Arc::strong_count(&owned_a), 1);
    }

    #[test]
    fn null_and_title_managed_barriers_retain_nothing() {
        let null_uav = Barrier { kind: 2, flags: 0, first: std::ptr::null(), second: 0, last: 0 };
        let mut held_twins: Vec<Arc<u32>> = Vec::new();
        let mut held_owned: Vec<Arc<u32>> = Vec::new();
        let out_null = resolve_legacy_barrier(
            &null_uav,
            |_, _| -> Option<LegacyBarrierHost<Arc<u32>, Arc<u32>>> {
                panic!("null barrier should not resolve")
            },
            |t| held_twins.push(t),
            |o| held_owned.push(o),
        )
        .expect("null UAV barrier");
        assert!(out_null.first.is_null());

        let title_uav = Barrier { kind: 2, flags: 0, first: 0x3000usize as This, second: 0, last: 0 };
        let out_title = resolve_legacy_barrier(
            &title_uav,
            |_, _| Some(LegacyBarrierHost::<Arc<u32>, Arc<u32>>::Null),
            |t| held_twins.push(t),
            |o| held_owned.push(o),
        )
        .expect("title-managed UAV barrier");
        assert!(out_title.first.is_null());
        assert!(held_twins.is_empty());
        assert!(held_owned.is_empty());
    }
}

/// The legacy barrier hook is an extern function on a host list: its wiring is read from its
/// source, as `draw.rs` `binding_the_positions_pool_notes_an_rt_read` reads its own.
#[cfg(test)]
mod legacy_buffer_barrier_tests {
    /// A title's legacy barrier that names a buffer: `crate::barriers::buffer_waits` decides, the
    /// UAV barrier is pushed where it says, the legacy barriers are recorded, and
    /// `crate::barriers::buffer_wait` records the global barrier behind them, where it says.
    #[test]
    fn a_legacy_barrier_on_a_buffer_is_followed_by_buffer_wait() {
        let source = include_str!("list.rs");
        let start = source.find("extern \"system\" fn barrier(this: This").expect("the hook");
        let body = &source[start..];
        let body = &body[..body.find("\n}").expect("its end")];
        let decided = body.find("crate::barriers::buffer_waits(buffers,").expect("buffer_waits");
        let uav = body.find("host.push(UAV_BARRIER);").expect("the UAV barrier");
        let recorded = body.find("list.list.ResourceBarrier(host)").expect("the legacy barriers recorded");
        assert_eq!(body.matches("buffer_wait(").count(), 1, "one buffer_wait");
        let wait = body.find("crate::barriers::buffer_wait(list, global);").expect("buffer_wait");
        assert!(decided < uav && uav < recorded && recorded < wait, "buffer_wait behind the recorded legacy barriers");
        assert!(body[..uav].trim_end().ends_with("if uav {"), "the UAV barrier where buffer_waits says");
        assert!(body[..wait].trim_end().ends_with("if let Some(global) = global {"), "buffer_wait where buffer_waits says");
    }
}

#[cfg(test)]
mod spare_tests {
    use super::take_host;

    #[test]
    fn a_taken_list_gets_its_spare_at_once_or_only_for_a_repeat() {
        let mut host = Some(1);
        assert_eq!(take_host(&mut host, false, false, || Some(2)), Some(1));
        assert_eq!(host, Some(2));
        // No spare to be had: the list keeps its host side, not submitted.
        assert_eq!(take_host(&mut host, false, false, || None), None);
        assert_eq!(host, Some(2));
        assert_eq!(take_host(&mut host, false, true, || panic!("eager spare")), Some(2));
        assert_eq!(host, None);
        // The setup list submitted again: a spare for its syncs alone.
        assert_eq!(take_host(&mut host, true, true, || Some(3)), Some(3));
        assert_eq!(host, None);
        assert_eq!(take_host(&mut host, true, true, || None), None);
        // A list that never had a host side has none to give.
        assert_eq!(take_host(&mut host, false, true, || panic!("no host")), None);
    }
}

#[cfg(test)]
mod guard_tests {
    use super::{clears_a_plane, resolve_fits};

    #[test]
    fn a_depth_stencil_clear_needs_depth_or_stencil() {
        assert!(!clears_a_plane(0));
        assert!(!clears_a_plane(4));
        assert!(clears_a_plane(1));
        assert!(clears_a_plane(2));
        assert!(clears_a_plane(3));
        assert!(clears_a_plane(0x13));
    }

    #[test]
    fn resolved_queries_fit_the_buffer_without_wrapping() {
        assert!(resolve_fits(0, 4, 8, 32));
        assert!(resolve_fits(8, 3, 8, 32));
        assert!(!resolve_fits(8, 4, 8, 32));
        assert!(resolve_fits(0, 0, 8, 0));
        assert!(!resolve_fits(u64::MAX - 7, 2, 8, u64::MAX));
        assert!(!resolve_fits(0, u64::MAX / 4, 8, u64::MAX));
        assert!(!resolve_fits(16, u64::from(u32::MAX), 88, 1 << 20));
    }
}
