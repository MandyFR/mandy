//! Textures the GPU writes and the title's CPU reads.
//!
//! **Readback buffers** ([`buffers`]): one per texture the card writes and
//! the title's CPU reads, a readback buffer of the layer's that the title's
//! readers read directly, filled by a copy behind each submission that
//! wrote the texture ([`behind`]; an item's block, by its copy in the
//! title's list). The host keeps what it writes into a texture on the
//! host, so the texture's title memory holds what it held before; nothing
//! is landed there. The title reaches a buffer two ways:
//! - by address: the water's targets and the readback items over a texture
//!   the card writes, where the title took the texture's own memory (the
//!   front end replaces those functions);
//! - by a read Map ([`mapped`]): the textures the title Maps with a read
//!   lock (the exposure value targets, the trail map's byte grids, the 1k
//!   block), whose Map is answered with the buffer's address in place of
//!   the texture's memory.
//!
//! A read never waits for a copy. The title reads the Mapped targets a
//! frame after recording their write, with no fence (the exposure targets
//! and the byte grids alternate between two targets, so what it reads on
//! the console is the previous write of the same target), and a wait at
//! the Map would hold the recording thread until the card finished the
//! frame before.
//!
//! In diagnostics builds the title's read points
//! judge the buffer they read: a read Map, the water's samplers and the
//! query step, whether a copy into it had run, or one two frames old or
//! more is still in the air ([`check`], `buffers::judge_read`).
//!
//! **Readback objects** ([`Readback`]):
//! the buffers the title creates with the readback mark and a
//! GPU-write bind, in either heap (the readback rings of
//! `gbuf_readback_create`). Each is taken as the GPU's at its creation
//! (`crate::wcheap::registering`): one card buffer, never refreshed, asked
//! about, snapshotted or compared. The ranges a list declares written in
//! it (shader writes, copies into it: `crate::shadow::Shadow::gpu_writes`)
//! are copied behind the submission, in the same list as the textures', and
//! land at the title's address once it has run. The title's read lock
//! (`gbuf_readback_try_lock`, 2 to 3 frames after the mark, no fence) waits
//! for nothing: it finds the newest copy landed. A lock's close compares
//! title memory with what the layer last left there: a CPU write (the vfx
//! triangle collection's seed) goes up whole to the card.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[cfg(feature = "diagnostics")]
use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D12::*;

use crate::host::{Host, HostList};

pub mod buffers;
pub(crate) mod readbacks;

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

/// Whether host state `state` writes the texture: render target,
/// unordered access, depth write, copy or resolve destination.
pub(crate) fn writes(state: u32) -> bool {
    const WRITE_STATES: u32 = 0x4 | 0x8 | 0x10 | 0x400 | 0x1000;
    state & WRITE_STATES != 0
}

/// A copy into a texture's readback buffer recorded behind a submission,
/// sent in that frame: counted once the submission has run ([`ran`]).
pub(crate) struct Back(Arc<buffers::Kept>, u64);

/// Whether an `Arc` in `items[index]` is the first occurrence of that allocation.
fn first_pointer<T>(items: &[T], index: usize, pointer: impl Fn(&T) -> usize) -> bool {
    let current = pointer(&items[index]);
    !items[..index].iter().any(|item| pointer(item) == current)
}

// ----- Counts -----

/// Texture Maps seen ([`mapped`]): of a read lock of a texture the host
/// writes or wrote; of a read lock of one the title fills that the host
/// never wrote (left alone); of a lock that may write; whose out pointer is
/// not a lock of `tex_lock`'s for this resource (mode not known, left
/// alone).
const MAP_READ: usize = 0;
const MAP_READ_TITLE: usize = 1;
const MAP_WRITE: usize = 2;
const MAP_NO_LOCK: usize = 3;
/// Read Maps of a texture the host writes or wrote: answered with its
/// readback buffer; with title memory, as the buffer was refused, or as the
/// lock's offset of the subresource is not 0 (a premise).
const MAP_BUFFER: usize = 4;
const MAP_REFUSED: usize = 5;
const MAP_OFFSET: usize = 6;
/// The water samplers' calls the check saw (diagnostics), by set; of set
/// B's, those of a slot whose written flag is not set (the title reads
/// zeros by its own rule).
#[cfg(feature = "diagnostics")]
const WATER_READS: usize = 7; // + set
#[cfg(feature = "diagnostics")]
const WATER_UNWRITTEN: usize = 9;
const N: usize = 10;

static EVER: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

fn add(i: usize, n: u64) {
    EVER[i].fetch_add(n, Relaxed);
}

// ----- Read Maps -----

/// The mode of the title's lock this Map of texture `resource` serves, if
/// `out` is that lock. `tex_lock` 0x145121690 maps a texture with Map
/// (sub 0, the subresource's range, out = the lock itself: `r9 = rsi =
/// lock` at 0x145121863), so `out` is a `rage_tex_lock` whose +0x30 is the
/// title's texture, whose +0x20 is this resource, and whose +0x3C is the
/// mode the caller set (1 read, 2 write, 3 read-write, 4 discard, 5
/// no-overwrite) [V]. Anything else has no mode here (`None`).
fn lock_mode(resource: crate::object::This, out: *mut *mut u8) -> Option<u8> {
    let mut lock = [0u8; 64];
    if out.is_null() || !crate::host::read_title(out.cast_const().cast(), &mut lock) {
        return None;
    }
    let object = usize::from_le_bytes(lock[0x30..0x38].try_into().ok()?);
    if object == 0 {
        return None;
    }
    let mut d3d = [0u8; 8];
    if !crate::host::read_title(object.wrapping_add(0x20) as *const u8, &mut d3d)
        || usize::from_le_bytes(d3d) != resource as usize
    {
        return None;
    }
    Some(lock[0x3C])
}

/// A Map of texture `resource` with read range `read` and out pointer
/// `out` (`crate::resource` `map`): the address to hand the title in place
/// of the texture's memory, if any.
///
/// A read lock (mode 1) of a texture the host writes or wrote is the
/// title's statement that its CPU reads what the GPU wrote there: the
/// exposure value targets, the trail map's byte grids, the 1k block.
/// It is answered with the
/// texture's readback buffer (`buffers`, [`buffers::Case::ReadMap`]), made
/// at the first such Map and filled behind each submission that writes the
/// texture, once behind the next for a write sent before. `tex_lock` adds
/// the subresource's offset in its layout to the answer, the read range's
/// start (0 for these: one level, one slice); a buffer holds subresource 0
/// at its start, so a Map with another offset keeps title memory (counted,
/// said once). A texture `buffers` refuses keeps title memory too, with no
/// copies (counted, said once with the reason). Any other Map is answered
/// with the texture's memory.
pub(crate) fn mapped(
    resource: crate::object::This,
    read: *const std::ffi::c_void,
    out: *mut *mut u8,
) -> Option<*mut u8> {
    const READ: u8 = 1;
    match lock_mode(resource, out) {
        None => {
            add(MAP_NO_LOCK, 1);
            return None;
        }
        Some(READ) => {}
        Some(_) => {
            add(MAP_WRITE, 1);
            return None;
        }
    }
    if crate::resource::title_fills(resource) && !crate::resource::host_wrote(resource) {
        add(MAP_READ_TITLE, 1);
        return None;
    }
    add(MAP_READ, 1);
    // The read range's start (`D3D12_RANGE::Begin`): the offset the title
    // adds to the answer.
    let mut begin = [0u8; 8];
    let offset = if read.is_null() || !crate::host::read_title(read.cast(), &mut begin) {
        0
    } else {
        usize::from_le_bytes(begin)
    };
    if offset != 0 {
        add(MAP_OFFSET, 1);
        once!(
            resource = resource as usize,
            offset,
            "a read Map of a texture the card writes adds an offset to its answer: answered with title memory, \
             which holds no copy of the card's"
        );
        return None;
    }
    match buffers::texture_buffer(resource as usize, buffers::Case::ReadMap) {
        Ok(address) => {
            add(MAP_BUFFER, 1);
            #[cfg(feature = "diagnostics")]
            buffers::judge_read(address);
            Some(address as *mut u8)
        }
        Err(why) => {
            add(MAP_REFUSED, 1);
            once!(
                resource = resource as usize,
                why,
                "a read Map of a texture the card writes has no readback buffer: answered with title memory, which \
                 holds no copy of the card's"
            );
            None
        }
    }
}

// ----- The copies -----

/// Where in a submission the copies run ([`Places`]). Both can go by turns (`crate::turns`); the second acts
/// with the first only.
///
/// A copy to the PC's memory behind a submission's last list has nothing to run beside it: the card stands until
/// the bytes have crossed the bus, and only then begins the next submission. On an RTX 4070 Laptop at 1440p 6.7
/// submissions a frame end so, with 0.30 ms in the copies and 0.53 ms before the list that follows them. Right
/// behind the last list that writes what is copied, the lists after it run beside the copies.
///
/// A readback object's bytes reach the title once the whole submission has run, wherever in it they were copied
/// ([`readbacks::land`]): nothing the title sees moves. A texture's buffer is read by the title with no wait, so an
/// earlier copy is seen earlier, by a part of a submission. That is nearer the console, where the title reads the
/// texture itself, but it is not what was played with, hence a switch of its own.
// Adapted from a GPL-3.0 port (see docs/credits.md), which moves both.
static EARLY: crate::turns::Switch = crate::turns::Switch::off_by_default("LEONIDA_COPIES_BACK_EARLY");
static EARLY_TEXTURES: crate::turns::Switch =
    crate::turns::Switch::off_by_default("LEONIDA_COPIES_BACK_EARLY_TEXTURES");

/// The place among a submission's lists of the last that wrote something copied back, where lists follow it: the
/// copies go right behind it. `None`: they go behind the submission's last list, or there are none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Places {
    objects: Option<usize>,
    textures: Option<usize>,
}

/// The place of the last list that `wrote` says yes for, and how many come after it.
fn last_writer(mut wrote: impl DoubleEndedIterator<Item = bool> + ExactSizeIterator) -> Option<(usize, usize)> {
    let lists = wrote.len();
    let at = wrote.rposition(|wrote| wrote)?;
    Some((at, lists - 1 - at))
}

impl Places {
    /// The places for a submission of `runs`. None with the switches off; what they would be is still counted
    /// where the card's times are asked for ([`line`]).
    pub(crate) fn of(runs: &[&HostList]) -> Places {
        let on = [EARLY.on(), EARLY.on() && EARLY_TEXTURES.on()];
        if !on[0] && !crate::cardzones::times() {
            return Places::default();
        }
        let objects = last_writer(runs.iter().map(|run| run.wrote_readbacks()));
        let textures = {
            let copied = buffers::copied();
            last_writer(runs.iter().map(|run| run.wrote_any(&copied)))
        };
        let found = [objects, textures];
        for (count, found) in WRITERS.iter().zip(found) {
            count.note(found);
        }
        Places::placed(on, found)
    }

    /// Those of `found` whose copies are to go early (`on`) and that have lists after them.
    fn placed(on: [bool; 2], found: [Option<(usize, usize)>; 2]) -> Places {
        let place = |kind: usize| found[kind].filter(|&(_, after)| on[kind] && after > 0).map(|(at, _)| at);
        Places { objects: place(0), textures: place(1) }
    }

    /// Whether copies go right behind the list of place `at`.
    pub(crate) fn any_at(self, at: usize) -> bool {
        self.objects == Some(at) || self.textures == Some(at)
    }

    /// The lists whose writes of readback objects, and whose writes of textures, are copied right behind the list
    /// of place `at`; with `None` behind the last list, those left. Each list is in one part of each kind: what
    /// it wrote is copied once, and never ahead of it.
    fn parts<T>(self, runs: &[T], at: Option<usize>) -> [&[T]; 2] {
        [self.objects, self.textures].map(|place| match at {
            None => &runs[place.map_or(0, |place| place + 1)..],
            Some(_) if place == at => &runs[..=place.unwrap_or(0)],
            Some(_) => &[],
        })
    }
}

/// Of the submissions prepared: those that wrote something copied back, those of them with lists after the last
/// that did, and these lists' number; for the readback objects, and for the textures' buffers.
struct Writers([AtomicU64; 3]);

static WRITERS: [Writers; 2] = [const { Writers([const { AtomicU64::new(0) }; 3]) }; 2];

impl Writers {
    fn note(&self, found: Option<(usize, usize)>) {
        let Some((_, after)) = found else { return };
        self.0[0].fetch_add(1, Relaxed);
        self.0[1].fetch_add(u64::from(after > 0), Relaxed);
        self.0[2].fetch_add(after as u64, Relaxed);
    }
}

/// The log's line of [`WRITERS`] and of what was copied, beside the frame line.
pub(crate) fn line(frames: f64) {
    static LAST: [[AtomicU64; 2]; 2] = [const { [const { AtomicU64::new(0) }; 2] }; 2];
    let writers: [[u64; 3]; 2] =
        std::array::from_fn(|kind| std::array::from_fn(|i| WRITERS[kind].0[i].swap(0, Relaxed)));
    let ever = [readbacks::copied_back(), buffers::copied_back()];
    let copied: [[u64; 2]; 2] = std::array::from_fn(|kind| {
        std::array::from_fn(|i| ever[kind][i].wrapping_sub(LAST[kind][i].swap(ever[kind][i], Relaxed)))
    });
    if frames <= 0.0 || writers[0][0] + writers[1][0] == 0 {
        return;
    }
    let of = |kind: usize| {
        let ([copies, bytes], [submissions, room, after]) = (copied[kind], writers[kind]);
        format!(
            "{:.1} copies of {:.3} MB in all behind {:.2} submissions, {:.2} of them with lists after the last that \
             writes any ({:.1} each)",
            copies as f64 / frames,
            bytes as f64 / 1e6 / frames,
            submissions as f64 / frames,
            room as f64 / frames,
            after as f64 / room.max(1) as f64,
        )
    };
    tracing::info!(
        "copies back to the PC's memory, per frame over {frames:.0} frames: the title's readback objects {} \
         (LEONIDA_COPIES_BACK_EARLY={}); textures its CPU reads {} (LEONIDA_COPIES_BACK_EARLY_TEXTURES={})",
        of(0),
        u8::from(EARLY.ever_on()),
        of(1),
        u8::from(EARLY.ever_on() && EARLY_TEXTURES.ever_on()),
    );
}

/// What the card's time in the lists of [`behind`] goes under (`crate::cardzones`): behind a submission's last
/// list, and among its lists ([`Places`]).
const CARD_BEHIND: &str = "layer: copies back behind the lists";
const CARD_AMONG: &str = "layer: copies back among the lists";

/// The list of submission `number` of `runs` that copies each texture
/// read through a readback buffer that their lists wrote (and each asked
/// for since the last submission) into its buffer (`buffers`), and the
/// readback objects' ranges they wrote (`readbacks`), leaving each texture
/// in the layouts it has. `at`: the one that runs right behind the list of
/// that place, for what `places` puts there; `None`: the one behind the
/// last list, for the rest. Called once the layouts of the runs up to
/// there, and of none after, are applied (`crate::host`
/// `HostList::layouts_submitted`), so each host texture's layouts are
/// those they leave it in. The textures it takes to the
/// copy layout and back go into `moved` (by host copy), for the order
/// between the host queues.
pub(crate) fn behind(
    host: &Host,
    runs: &[&HostList],
    places: Places,
    at: Option<usize>,
    number: u64,
    moved: &mut Vec<usize>,
) -> Option<ID3D12CommandList> {
    let last = match at {
        Some(at) => runs.get(at),
        None => runs.last(),
    }?;
    let [objects, textures] = places.parts(runs, at);
    // The textures read through a buffer that the runs' lists wrote.
    let kept = if textures.is_empty() { Vec::new() } else { buffers::written(textures) };
    // The readback objects the runs' lists wrote, and the check's compares.
    let buffer_copies = if objects.is_empty() { Vec::new() } else { readbacks::copies(host, objects, number) };
    if kept.is_empty() && buffer_copies.is_empty() {
        return None;
    }
    let frame = crate::frame::current();
    // Every host texture copied, once; deduplicate in-place without a second Vec.
    // Behind the runs' lists each is in the layouts they leave it in
    // (`crate::host` applied them as it took the lists): taken to where a
    // copy reads it, where those do not hold that, and back.
    let mut to = Vec::new();
    let mut from = Vec::new();
    for (i, (_, copy)) in kept.iter().enumerate() {
        if !first_pointer(&kept, i, |(_, copy)| Arc::as_ptr(copy) as usize) {
            continue;
        }
        let (there, back) = crate::barriers::bracket(copy, crate::barriers::ACCESS_COPY_SOURCE);
        if !there.is_empty() {
            moved.push(Arc::as_ptr(copy) as usize);
        }
        to.extend(there);
        from.extend(back);
    }
    let name = if at.is_some() { CARD_AMONG } else { CARD_BEHIND };
    let list = last.record_behind(name, |list| {
        // The textures are live (the runs and the work hold them).
        crate::barriers::record_textures(list, &to);
        buffers::record(list, &kept);
        crate::barriers::record_textures(list, &from);
        readbacks::record(list, &buffer_copies);
    });
    let Some(list) = list else {
        buffers::not_recorded(&kept);
        readbacks::not_recorded(&buffer_copies);
        return None;
    };
    readbacks::recorded(last, buffer_copies, frame);
    buffers::sent(&kept, frame);
    if !kept.is_empty() {
        last.defer_texture_backs(kept.into_iter().map(|(k, _)| Back(k, frame)).collect());
    }
    Some(list)
}

/// The copies into textures' readback buffers of a submission that has
/// run: counted (`buffers::ran`); nothing else is done with them.
pub(crate) fn ran(backs: Vec<Back>) {
    for Back(k, sent) in backs {
        buffers::ran(&k, sent);
    }
}

// ----- The check -----

#[cfg(feature = "diagnostics")]
pub mod check {
    use super::{WATER_READS, WATER_UNWRITTEN, add, buffers};

    /// The title reads the readback buffer at `address` (`buffers`): the
    /// water query step's read of its target.
    pub fn read_buffer(address: usize) {
        buffers::judge_read(address);
    }

    /// `tex_water_region_map_sample_q(query, ..)` begins: the views' count
    /// is at query+12, their addresses at +24 and +120, 32 bytes apart;
    /// each a region map's readback buffer (`buffers`).
    pub fn read_views(query: usize) {
        if query == 0 {
            return;
        }
        // SAFETY: the title's query object, which the sampler reads.
        unsafe {
            let count = (query as *const u8).add(12).cast::<u32>().read_unaligned().min(3) as usize;
            for k in 0..count {
                for at in [24 + 32 * k, 120 + 32 * k] {
                    buffers::judge_read((query as *const u8).add(at).cast::<usize>().read_unaligned());
                }
            }
        }
    }

    /// Which water set a sampler reads.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum WaterSet {
        /// The shallow-water composite (`tex_water_query_sample_set_a_q`).
        A = 0,
        /// The compressed height fields' ring (`tex_water_set_b_sample_cpu`).
        B = 1,
    }

    /// A water sampler of the title's CPU reads the targets at `cpus` (one
    /// slot's: set B's ring slot it reads, set A's current and previous
    /// slots), each a readback buffer (`buffers`); `written` is set B's slot
    /// flag (record+0x30 == 1; `None` for set A). Each call is counted;
    /// each target judged (`buffers::judge_read`), unless the title reads
    /// zeros by its own rule.
    pub fn read_water(set: WaterSet, cpus: &[usize], written: Option<bool>) {
        add(WATER_READS + set as usize, 1);
        if written == Some(false) {
            add(WATER_UNWRITTEN, 1);
            return;
        }
        for &cpu in cpus {
            buffers::judge_read(cpu);
        }
    }
}

// ----- The report -----

/// The frame lines (diagnostics; `crate::copystat`).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    static LAST: Mutex<[u64; N]> = Mutex::new([0; N]);
    let ever: [u64; N] = std::array::from_fn(|i| EVER[i].load(Relaxed));
    let d: [u64; N] = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::array::from_fn(|i| ever[i] - last[i]);
        *last = ever;
        d
    };
    let per = |i: usize| d[i] as f64 / frames;
    tracing::debug!(
        "  texture Maps per frame: of a read lock of a texture the host writes or wrote {:.2}: answered with its \
         readback buffer {:.2}, with title memory as the buffer was refused {:.2}, as the lock's offset is not 0 \
         {:.2}; of a read lock of one the title fills and the host never wrote, left alone {:.2}; of a lock that may \
         write {:.2}; not through a lock of tex_lock's, mode not known {:.2}; since the start answered with the \
         buffer {}, refused {}, an offset {}; the Map waits for no copy (0 ms)",
        per(MAP_READ),
        per(MAP_BUFFER),
        per(MAP_REFUSED),
        per(MAP_OFFSET),
        per(MAP_READ_TITLE),
        per(MAP_WRITE),
        per(MAP_NO_LOCK),
        ever[MAP_BUFFER],
        ever[MAP_REFUSED],
        ever[MAP_OFFSET],
    );
    buffers::report(frames);
    readbacks::report(frames);
    tracing::debug!(
        "  copies back checked, the CPU water query's samplers per frame: set B (the height fields' ring) {:.1}, \
         of them of a slot whose written flag is not set {:.2} (zeros by the title's rule); set A (the composite) \
         {:.1}; since the start {} / {}",
        per(WATER_READS + 1),
        per(WATER_UNWRITTEN),
        per(WATER_READS),
        ever[WATER_READS + 1],
        ever[WATER_READS],
    );
}


#[cfg(test)]
mod source_dedup_tests {
    use super::first_pointer;
    use std::sync::Arc;

    #[test]
    fn first_pointer_skips_only_prior_occurrences_of_the_same_allocation() {
        let shared = Arc::new(1u8);
        let items = vec![(0, shared.clone()), (1, Arc::new(2)), (2, shared.clone())];
        let pointer = |item: &(u8, Arc<u8>)| Arc::as_ptr(&item.1) as usize;

        assert!(first_pointer(&items, 0, pointer));
        assert!(first_pointer(&items, 1, pointer));
        assert!(!first_pointer(&items, 2, pointer));
    }
}

#[cfg(test)]
mod place_tests {
    use super::{Places, last_writer};
    use crate::host::pix_test_support::mock_host_list;

    #[test]
    fn the_last_list_that_writes_is_found_with_the_lists_after_it() {
        let find = |wrote: &[bool]| last_writer(wrote.iter().copied());
        assert_eq!(find(&[]), None);
        assert_eq!(find(&[false, false]), None);
        assert_eq!(find(&[true, false, true, false, false]), Some((2, 2)));
        assert_eq!(find(&[false, true]), Some((1, 0)));
    }

    #[test]
    fn copies_go_early_only_where_asked_and_with_lists_after_them() {
        let found = [Some((2, 3)), Some((4, 1))];
        assert_eq!(Places::placed([false, false], found), Places::default());
        assert_eq!(Places::placed([true, false], found), Places { objects: Some(2), textures: None });
        assert_eq!(Places::placed([true, true], found), Places { objects: Some(2), textures: Some(4) });
        let last = [Some((5, 0)), None];
        assert_eq!(Places::placed([true, true], last), Places::default(), "the last list writes: behind it, as before");
        // Both switches are off here, and the card's times are not asked for: nothing is looked for.
        let (list, _log) = mock_host_list();
        assert_eq!(Places::of(&[&list, &list]), Places::default());
    }

    /// Whatever the places, what each list wrote is copied once, behind it, and no list is made for nothing.
    #[test]
    fn what_a_list_wrote_is_copied_once_and_behind_it() {
        let runs = [0usize, 1, 2, 3, 4];
        let place = [None, Some(0), Some(1), Some(3)];
        for objects in place {
            for textures in place {
                let places = Places { objects, textures };
                let mut copied = [[0u32; 5]; 2];
                for at in (0..runs.len()).filter(|&at| places.any_at(at)).map(Some).chain([None]) {
                    let parts = places.parts(&runs, at);
                    assert!(parts.iter().any(|part| !part.is_empty()), "{places:?} at {at:?}: nothing to copy there");
                    for (copied, part) in copied.iter_mut().zip(parts) {
                        for &run in part {
                            assert!(at.is_none_or(|at| run <= at), "{places:?}: list {run} copied from ahead of it");
                            copied[run] += 1;
                        }
                    }
                }
                assert_eq!(copied, [[1; 5]; 2], "{places:?}");
            }
        }
        assert_eq!(Places::default().parts(&runs, None), [&runs[..], &runs[..]], "no place: all behind the last list");
    }
}
