//! Buffers and textures the GPU writes and the title's CPU reads.
//!
//! **Readback buffers of textures** ([`buffers`]): one per texture the card writes and the title's CPU reads, a
//! readback buffer of the layer's that the title's readers read directly, filled by a copy behind each submission
//! that wrote the texture ([`behind`]; an item's block, by its copy in the title's list). The host keeps what it
//! writes into a texture on the host, so the texture's title memory holds what it held before; nothing is landed
//! there. The title reaches a buffer by a read Map ([`mapped`]): the textures it Maps with a read lock (the exposure
//! value targets, the trail map's byte grids, the 1k block), whose Map is answered with the buffer's address in
//! place of the texture's memory. A read never waits for a copy: the title reads the Mapped targets a frame after
//! recording their write, with no fence (the targets alternate between two, so what it reads on the console is the
//! previous write of the same target), and a wait at the Map would hold the recording thread until the card
//! finished the frame before. The title also reaches a buffer by address: the water's targets and the readback items
//! over a texture the card writes, where the title took the texture's own memory (the loader's `event_copyback`
//! replaces those functions with `LEONIDA_EVENT_MEMORY`). `crate::texback` still lands its kinds into title memory
//! either way; when those functions are not replaced, it is what serves those textures.
//!
//! In diagnostics builds the title's read points judge the buffer they read: a read Map, the water's samplers and the
//! query step, whether a copy into it had run, or one two frames old or more is still in the air ([`check`],
//! `buffers::judge_read`).
//!
//! **Readback objects** ([`Readback`](readbacks::Readback)): the buffers the title creates with the readback mark and
//! a GPU-write bind, in either heap (the readback rings). Each is taken as the GPU's at its creation
//! (`crate::wcheap::registering`): one card buffer, never refreshed, asked about, snapshotted or compared. The ranges
//! a list declares written in it (shader writes, copies into it: `crate::shadow::Shadow::gpu_writes`) are copied
//! behind the submission, in a list of this module's, and land at the title's address once it has run. The title's
//! read lock waits for nothing: it finds the newest copy landed. A lock's close compares title memory with what the
//! layer last left there: a CPU write (the particle triangle collection's seed) goes up whole to the card.

use windows::Win32::Graphics::Direct3D12::*;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::host::{Host, HostList};
use crate::resource::HostTexture;

pub mod buffers;
pub(crate) mod readbacks;

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

/// Whether host state `state` writes the texture: render target, unordered access, depth write, copy or resolve
/// destination.
pub(crate) fn writes(state: u32) -> bool {
    const WRITE_STATES: u32 = 0x4 | 0x8 | 0x10 | 0x400 | 0x1000;
    state & WRITE_STATES != 0
}

/// A copy into a texture's readback buffer recorded behind a submission, sent in that frame: counted once the
/// submission has run ([`ran`]).
pub(crate) struct Back(Arc<buffers::Kept>, u64);

// ----- Counts -----

/// Texture Maps seen ([`mapped`]): of a read lock of a texture the host writes or wrote; of a read lock of one the
/// title fills that the host never wrote (left alone); of a lock that may write; whose out pointer is not a lock of
/// the title's for this resource (mode not known, left alone).
const MAP_READ: usize = 0;
const MAP_READ_TITLE: usize = 1;
const MAP_WRITE: usize = 2;
const MAP_NO_LOCK: usize = 3;
/// Read Maps of a texture the host writes or wrote: answered with its readback buffer; with title memory, as the
/// buffer was refused, or as the lock's offset of the subresource is not 0 (a premise).
const MAP_BUFFER: usize = 4;
const MAP_REFUSED: usize = 5;
const MAP_OFFSET: usize = 6;
/// The water samplers' calls the check saw (diagnostics), by set; of set B's, those of a slot whose written flag is
/// not set (the title reads zeros by its own rule).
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

/// The mode of the title's lock this Map of texture `resource` serves, if `out` is that lock. The title Maps a
/// texture with the out pointer being the lock record itself, so `out` is a record whose +0x30 is the title's
/// texture, whose +0x20 is this resource, and whose +0x3C is the mode the caller set (1 read, 2 write, 3 read-write,
/// 4 discard, 5 no-overwrite) [V]. Anything else has no mode here (`None`).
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
    if !crate::host::read_title(object.wrapping_add(0x20) as *const u8, &mut d3d) || usize::from_le_bytes(d3d) != resource as usize {
        return None;
    }
    Some(lock[0x3C])
}

/// A Map of texture `resource` with read range `read` and out pointer `out` (`crate::resource` `map`): the address
/// to hand the title in place of the texture's memory, if any.
///
/// A read lock (mode 1) of a texture the host writes or wrote is the title's statement that its CPU reads what the
/// GPU wrote there: the exposure value targets, the trail map's byte grids, the 1k block. It is answered with the
/// texture's readback buffer (`buffers`, [`buffers::Case::ReadMap`]), made at the first such Map and filled behind
/// each submission that writes the texture, once behind the next for a write sent before. The title adds the
/// subresource's offset in its layout to the answer, the read range's start (0 for these: one level, one slice); a
/// buffer holds subresource 0 at its start, so a Map with another offset keeps title memory (counted, said once). A
/// texture `buffers` refuses keeps title memory too, with no copies (counted, said once with the reason). Any other
/// Map is answered with the texture's memory.
pub(crate) fn mapped(resource: crate::object::This, read: *const std::ffi::c_void, out: *mut *mut u8) -> Option<*mut u8> {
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
    if crate::resource::title_fills(resource) && !crate::texture::host_wrote(resource as usize) {
        add(MAP_READ_TITLE, 1);
        return None;
    }
    add(MAP_READ, 1);
    // The read range's start (`D3D12_RANGE::Begin`): the offset the title adds to the answer.
    let mut begin = [0u8; 8];
    let offset = if read.is_null() || !crate::host::read_title(read.cast(), &mut begin) { 0 } else { usize::from_le_bytes(begin) };
    if offset != 0 {
        add(MAP_OFFSET, 1);
        once!(
            resource = resource as usize,
            offset,
            "a read Map of a texture the card writes adds an offset to its answer: answered with title memory, which holds no \
             copy of the card's"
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
                "a read Map of a texture the card writes has no readback buffer: answered with title memory, which holds no copy \
                 of the card's"
            );
            None
        }
    }
}

// ----- The copies -----

/// The list behind submission `number` of `runs` that copies each texture read through a readback buffer that
/// their lists wrote (and each asked for since the last submission) into its buffer (`buffers`), and the readback
/// objects' ranges they wrote (`readbacks`), leaving each texture in the state it has. Called once the runs' preludes
/// are planned (`crate::host` `HostList::prepare_prelude`), so each host texture's state is the one the runs leave
/// it in.
///
/// Differs from the model: no `moved` out-parameter (the model orders its host queues by the textures this list
/// moves; there is one host queue here).
pub(crate) fn behind(host: &Host, runs: &[&HostList], number: u64) -> Option<ID3D12CommandList> {
    let last = runs.last()?;
    // The textures read through a buffer that the runs' lists wrote.
    let kept = buffers::written(runs);
    // The readback objects the runs' lists wrote, and the check's compares.
    let buffer_copies = readbacks::copies(host, runs, number);
    if kept.is_empty() && buffer_copies.is_empty() {
        return None;
    }
    let frame = crate::frame::current();
    // Every host texture copied, once.
    let mut sources: Vec<&Arc<HostTexture>> = Vec::new();
    for (_, copy) in &kept {
        if !sources.iter().any(|s| Arc::ptr_eq(s, copy)) {
            sources.push(copy);
        }
    }
    // Behind the runs' lists each is in the state they leave it in: taken to where a copy reads it, where that does
    // not hold it, and back.
    let mut to = Vec::new();
    let mut from = Vec::new();
    for copy in &sources {
        let (there, back) = crate::barriers::bracket(copy, crate::barriers::ACCESS_COPY_SOURCE);
        to.extend(there);
        from.extend(back);
    }
    let list = last.record_behind(|list| {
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

/// The copies into textures' readback buffers of a submission that has run: counted (`buffers::ran`); nothing else
/// is done with them.
pub(crate) fn ran(backs: Vec<Back>) {
    for Back(k, sent) in backs {
        buffers::ran(&k, sent);
    }
}

// ----- The check -----

#[cfg(feature = "diagnostics")]
pub mod check {
    use super::{WATER_READS, WATER_UNWRITTEN, add, buffers};

    /// The title reads the readback buffer at `address` (`buffers`): the water query step's read of its target.
    pub fn read_buffer(address: usize) {
        buffers::judge_read(address);
    }

    /// The region map sampler begins with `query`: the views' count is at query+12, their addresses at +24 and +120,
    /// 32 bytes apart; each a region map's readback buffer (`buffers`).
    ///
    /// # Safety
    /// `query` is 0 or the title's query object that the sampler reads, readable as far as its views' addresses.
    pub unsafe fn read_views(query: usize) {
        if query == 0 {
            return;
        }
        // SAFETY: by the caller.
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
        /// The shallow-water composite.
        A = 0,
        /// The compressed height fields' ring.
        B = 1,
    }

    /// A water sampler of the title's CPU reads the targets at `cpus` (one slot's: set B's ring slot it reads, set A's
    /// current and previous slots), each a readback buffer (`buffers`); `written` is set B's slot flag (record+0x30 ==
    /// 1; `None` for set A). Each call is counted; each target judged (`buffers::judge_read`), unless the title reads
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
    static LAST: std::sync::Mutex<[u64; N]> = std::sync::Mutex::new([0; N]);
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
         write {:.2}; not through a lock of the title's, mode not known {:.2}; since the start answered with the \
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
        "  copies back checked, the CPU water query's samplers per frame: set B (the height fields' ring) {:.1}, of them \
         of a slot whose written flag is not set {:.2} (zeros by the title's rule); set A (the composite) {:.1}; since \
         the start {} / {}",
        per(WATER_READS + 1),
        per(WATER_UNWRITTEN),
        per(WATER_READS),
        ever[WATER_READS + 1],
        ever[WATER_READS],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_write_states_are_the_targets_unordered_access_depth_and_the_copy_and_resolve_destinations() {
        for state in [0x4, 0x8, 0x10, 0x400, 0x1000, 0x4 | 0x400] {
            assert!(writes(state), "{state:#x}");
        }
        for state in [0, 0x1, 0x2, 0x20, 0x40, 0x80, 0xc0, 0x800, 0x2000, 0xac3] {
            assert!(!writes(state), "{state:#x}");
        }
    }

    #[test]
    fn a_map_with_no_out_pointer_has_no_lock_mode() {
        assert_eq!(lock_mode(std::ptr::null_mut(), std::ptr::null_mut()), None);
    }

    /// The water samplers' calls are counted by set; a set B slot whose written flag is not set is counted apart and
    /// its pointers are not judged (the title reads zeros there by its own rule); every other pointer is judged (here
    /// addresses that are no buffer's, counted as such by the judge). The flag's two values come in different numbers,
    /// so that reading it the other way round changes the counts.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_water_sampler_is_counted_by_set_and_an_unwritten_slot_apart() {
        let ever = |i: usize| EVER[i].load(Relaxed);
        let (a, b, unwritten) = (ever(WATER_READS), ever(WATER_READS + 1), ever(WATER_UNWRITTEN));
        let judged = buffers::reads_of_no_buffer();
        check::read_water(check::WaterSet::B, &[0x11, 0x12], Some(false));
        check::read_water(check::WaterSet::B, &[0x13, 0x14], Some(false));
        check::read_water(check::WaterSet::B, &[0x15, 0x16], Some(true));
        check::read_water(check::WaterSet::A, &[0x17, 0x18, 0x19], None);
        assert_eq!((ever(WATER_READS) - a, ever(WATER_READS + 1) - b, ever(WATER_UNWRITTEN) - unwritten), (1, 3, 2));
        assert_eq!(buffers::reads_of_no_buffer() - judged, 5, "set B's written slot's two and set A's three judged");
    }
}
