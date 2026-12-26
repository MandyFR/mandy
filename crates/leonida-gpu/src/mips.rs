//! Streamed mip levels held on the card only, under handles.
//!
//! The title's mip streaming kept the address of a range of its memory in a
//! texture's memory field (+0x18) and in a job entry, read the levels' bytes
//! into that range and made its views at the address. Its functions that did
//! so are replaced whole (`apps/leonida` `mips.rs`) and ask this module for a
//! handle where they asked the pager for a range: the levels' bytes pass
//! through a buffer of this module's for the time of their read, are detiled
//! into upload memory and copied into a host texture, and the title's views
//! of the texture are host views of the handle's texture.
//!
//! A mip handle is one range of the title's: a level set the title loads whole
//! into a range of its own ([`Kind::Whole`]: one handle per load), or a
//! texture's in-place memory from its first in-place residency to its
//! release ([`Kind::InPlace`]: the handle stays while the level set changes
//! under it, [`set_levels`]). A piece of a range is named by its offset from
//! the value the title's memory field held for the range; nothing is added
//! to a handle.
//!
//! Every function here may be called on any thread and takes no lock of the
//! title's; none calls into the title. The title's mip functions call them
//! on the stream tick's thread under `g_tex_mip_lock`, the view writers on
//! whatever thread makes or views a texture.
//!
//! **Handles.** Bit 62 ([`HANDLE`]), a generation of 16 bits and an index of
//! 24 bits (bits 24-39 and 0-23); the bits between are 0, as a view's
//! record carries the 40 below them where a placed view has its address
//! (`crate::descriptor` `MIP`). An index goes back to the end of a queue at
//! its handle's release and its generation moves on (never to 0), so a
//! handle used after its release names no record (counted), and generation
//! 0 names none ever: a value of another shape is recorded so.
//!
//! **Changes.** A handle's level set changes only through a change: the
//! hand-out's (the levels from `first`), or one [`set_levels`] opens. Each
//! has a host texture of its own (`crate::texevents::Hosted`, made by the
//! first that needs it) of the levels from its first on, and the new levels
//! (those the handle did not hold before it: all of a hand-out's). A read
//! of the change ([`read_into`]) gets a buffer of the read's size; when all
//! its bytes have landed, the levels of the change whose bytes lie whole in
//! it (by the class layout's offsets, slice after slice) are detiled into
//! upload memory and their uploads into the change's texture queued, on the
//! thread that landed the last bytes. A change is complete when it was
//! [`issued`] and all its buffers are detiled, and the changes of a handle
//! complete in the order they were opened (the first waits for none; a
//! later one for the one before): at completion the levels it keeps are
//! copied on the card from the texture the handle shows (the one before
//! it), its texture becomes the handle's (the registry's entry at the
//! handle, `crate::texevents::handle_shows`), and the slots showing the
//! handle are made again at the next drain, after its copies.
//!
//! A texture per change, where the console mapped pages into one range: a
//! host texture whose levels come and go in place would be a reserved
//! (tiled) one, which Direct3D 12 guarantees at this layer's floor only for
//! a single 2D texture (an array or cube with a full chain needs tier 4, a
//! volume tier 3; vkd3d-proton refuses the same). One path serves every
//! kind. The bytes are detiled on the CPU: detiling on the card would save
//! the CPU's second pass over them, not the buffer.
//!
//! **Completion.** A buffer's bytes land in pieces (a read is cut into
//! requests that finish on several workers in any order): each request
//! that names memory in a buffer says so when it ends ([`landed`], with the
//! bytes of its destination), and the buffer is complete when every byte of
//! it has landed. A byte two requests bring (requests that overlap, or one
//! said twice) counts once, and is said: the sizes said adding up to the
//! buffer's is no completion, as bytes no request has written yet would be
//! detiled. The storage queue writes a request's status entry after that
//! call, so a change is complete, and its copies queued, before the title's
//! poll can see its reads done.
//!
//! **Order.** The uploads, card copies and exchanges are one list in the
//! order they were queued (`Host::texture_send`, ahead of the submission's
//! lists): a change's uploads come before its completion, which comes after
//! the completion of the change before it, so a card copy follows its
//! source's uploads. Until the drain that sends a new texture's copies, a
//! making of a slot showing the handle finds the texture before it
//! (`crate::texevents::handle_shows`), whose copies are ahead of every list
//! sent since; a slot made again is held on its old texture until the
//! new one's copies run before every list that can read it
//! (`crate::texevents::hold`).
//!
//! **Locks.** One lock over the handles and their buffers, taken before the
//! registry's and the upload queue's, never under either. The detiling runs
//! with no lock; what it made is queued under the handles' lock, with the
//! completion that may follow.
//!
//! **Release.** The record goes, and the entry with it
//! (`crate::texevents::handle_released`): the slots showing its texture keep
//! it until their lists have finished (`crate::texevents::linger`), and the
//! texture is retired when no list, slot or queued copy holds it
//! (`crate::host::retire`). Buffers of a released handle are kept until
//! their bytes have landed, and dropped then.
//!
//! A buffer's memory is not dropped with the buffer: what holds it is the
//! buffer (until every byte has landed) and each storage request that names
//! memory in it, from the request's enqueue, where its destination is asked
//! ([`destination`], a [`Hold`]), to its end ([`landed`], or the request
//! dropped unrun). It is freed with the last of them, so a request still to
//! start or still writing never writes memory that is gone, whatever the
//! bytes said landed; and while a request holds it no other buffer is made
//! at its address, so a request's end names its own buffer.
//!
//! **Kept textures.** A mip handle's texture is named by its content
//! ([`Name`]): the hash of its mip file's path (the file record's +36), the
//! texinfo's index in that file, and the first title level it holds; what
//! names the bytes of a level set for the whole run.
//! Not the file's index or the texinfo's address (reused
//! after an unregister), not the texture's key alone (two files may hold
//! it). The name has no kind: a level's texels on the card are the same
//! whichever read brought them, whole or in place, shifted or not (the
//! host texture of a description and first level is one shape,
//! `crate::texevents::handle_shape`; the kind and `shifted` change only
//! where the read's bytes lie, which the detiling undoes). That is a
//! premise, checked by `LEONIDA_KEPT_CHECK` ([`kept_check`]).
//!
//! The store ([`Store`], under the handles' lock) indexes every complete
//! such texture on the card by its name, with its users: the handles that
//! show it and the open changes that took it. A texture enters it when a
//! change that made it completes with every piece of its levels in it (its
//! own reads and the card copies of the levels it keeps, from a texture
//! that was whole too); one of a name whose texture a handle shows already
//! is shown, not indexed, and retired as before. A texture whose users are
//! gone is kept (the kept side): where it was retired before, at its
//! handle's release and when a completed change puts another texture in
//! its place. One the host never made is not kept; one the title's CPU
//! reads (`cpu_read`) is never named. Loaded handles have no name.
//!
//! Where a change is opened ([`hand_out`], [`set_levels`]) the store is
//! asked for the name at the change's first level. Found (shown, or kept:
//! the kept one goes back to the shown side), the change takes that
//! texture as a user: no buffer, no read, no detiling, no upload, no card
//! copy, and it is complete when it is [`issued`] (in its turn among the
//! handle's changes, as a drop in place is). The front end asks
//! ([`wants_reads`]) and makes no storage read for such a change; the
//! job's stamp, lists and the pool's count stay the title's. Not found, the
//! change is as before.
//!
//! The order that makes a found texture safe to show: a texture is in the
//! store only once the change that made it completed, and that change
//! queued every op that writes the texture (its uploads, the card copies
//! into it) before its own exchange, under the queue's lock; nothing writes
//! a texture after that. The found change's exchange is queued after them,
//! so the drain sends the texture's copies (if they are still queued: a
//! texture shown, or kept, before its first drain) ahead of the exchange
//! and of the slots it makes again; the texture's `sent` is its first
//! drain's, kept (`crate::texevents::Hosted::set_sent`), so a slot made
//! to show a texture drained long ago is not held, and one drained in the
//! same submission is held until that submission's lists are behind it, as
//! any new texture. A texture shown by two handles is two registry entries
//! of one `Hosted` (`crate::texevents::handle_shows`): the `Arc` is the
//! card resource and its drain state, shared; what is per entry (its
//! slots, their holds and lingers) is the registry's, by handle.
//!
//! **The limit.** The kept textures are a cache of the card's budget
//! (`crate::cardmem`): they may hold what the target leaves. While the
//! card's use is far under the target nothing is dropped, and the host
//! textures' heaps grow as they fill (`crate::texheap`). Near it they stop
//! growing, and the kept side is dropped least recently kept first until
//! the heaps' free space is the budget's reserve and what the use is past
//! the target less the reserve: `free >= use + reserve - target`, so that
//! what is in use and not free space fits under the target with the
//! reserve, which the next textures take ([`holes`]). With the use past the target
//! from other pools that asks for more free space than the reserve, down
//! to nothing kept: a heap all of whose textures went is given back to the
//! system by the allocator. The measure is the heaps' free space and not
//! the system's figure alone, because a dropped texture's piece goes back
//! to its heap and the heap stays while a texture is in it: the memory in
//! use does not fall at once, and dropping while it is above a limit
//! emptied the store (in a driven run with a limit of 15 GB, 3.4 GB of kept
//! textures went in six seconds with the use unchanged, and nothing was
//! kept after). Looked
//! at once a frame, where a texture is kept or a submission is sent
//! ([`submission`]); the bytes dropped count as free until their textures
//! can have gone. Nothing a user holds is dropped. The title's pool count never holds a kept texture: the release
//! counts as before.
//!
//! **Loaded handles.** A third kind beside the two above: a loaded
//! texture's (one whose place constructor is `tex_init_loaded_q`, replaced
//! whole in the front end), from its place to its release. Its bytes come
//! with its resource's physical chunk, read into the arena before the place,
//! so the handle is handed out with them ([`hand_out_loaded`]): they are
//! detiled there, on the placing thread, by the full layout of the
//! description, its upload queued with the handle's exchange, and the handle
//! is complete at once and never changes its level set (the mip handles'
//! calls refuse it, counted). Its views are the handle's as for the other
//! kinds. Its texture rests in the shader-read and copy-source states
//! (`crate::texevents::Hosted::for_loaded`): a view and a copy out of it
//! both read it there with no move.
//!
//! The handle lives while the texture's memory field or a resource object
//! of the layer's names it: the field by the front end's word
//! ([`field_names`]: once `tex_create_d3d_resource` returned, and at the
//! replaced `tex_release`), an object from its making at the handle
//! ([`object_asked`], `crate::resource` `at_handle`: its texture is the
//! handle's, which a list moves for a use its resting state does not hold
//! and back before it closes, `HostList::own_use`) to its last Release
//! ([`object_gone`]). One that nothing names when the field is first said
//! is released there, counted.
//!
//! A CPU reader's image of a level ([`level_image`]) is made when it
//! asks, since which textures are read is known only then: from the
//! upload memory while the upload has not gone to the queue, else by a copy
//! on the card into a read-back buffer that the asking thread waits for. A
//! texture with an object is refused there (said): its state between lists
//! is the title's lists' to change.
//!
//! The arena pages that hold nothing but loaded textures' bytes are given
//! up at the end of the place ([`placed_pages`], `crate::streamed::placed`):
//! the ranges handed out on the placing thread are noted until then.
//!
//! **Premises.** What the design takes from the title and could be wrong is
//! counted and said once per kind in every build, with the counts in the
//! periodic line ([`line`]): a handle not known, or used after its release;
//! a view or object of another description than the handle's; bytes
//! landing past a buffer, at a handle, or twice in a buffer (requests that
//! overlap); a buffer never completed (a view naming levels whose
//! reads have not landed, a release with reads still to land, a read that
//! failed); a level's place in the layout disagreeing with a read's or a
//! loaded texture's bytes or size; a read with no change open; a handle of
//! one kind used as the other; an object at a loaded handle in a layout
//! that writes, or mapped; a texture view or object in a resource's chunk
//! of the streaming arena;
//! a CPU reader's texture with an object; a level not read back; pages the
//! system would not take back; of the kept textures: a mip texture with no
//! name; a name found with another description than the change's (the name
//! does not name one texture); a read made for a change answered from the
//! store; levels detiled again that differ from what filled the found
//! texture (`LEONIDA_KEPT_CHECK`); no budget reported for the card.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};

use windows::Win32::Graphics::Direct3D12::*;

use crate::descriptor::View;
use crate::stall::held::Lock;
use crate::texevents::{Hosted, Shape};

mod holes;
mod pace;

/// The bit every handle has set and no address has.
pub const HANDLE: u64 = 1 << 62;

/// Whether `value`, read where the title keeps a texture's memory, is a
/// handle (of this module's making or not: [`view`] and the others count one
/// they do not know).
pub const fn is_handle(value: u64) -> bool {
    value & HANDLE != 0
}

/// Bits of a handle's index, and of its generation above it.
const INDEX_BITS: u32 = 24;
const GENERATION_BITS: u32 = 16;
/// The bits of a handle a view's record carries (`crate::descriptor`).
pub(crate) const RECORD_BITS: u32 = INDEX_BITS + GENERATION_BITS;
const RECORD_MASK: u64 = (1 << RECORD_BITS) - 1;

fn handle_of(index: u32, generation: u16) -> u64 {
    HANDLE | u64::from(generation) << INDEX_BITS | u64::from(index)
}

/// The index and generation of `value`, if it has a handle's shape.
fn parts(value: u64) -> Option<(u32, u16)> {
    if !is_handle(value) || value & !(HANDLE | RECORD_MASK) != 0 {
        return None;
    }
    Some(((value & ((1 << INDEX_BITS) - 1)) as u32, (value >> INDEX_BITS) as u16))
}

/// The bits a view's record carries for `value` (a handle where a view's
/// address was): a value of another shape is recorded with generation 0,
/// which no handle has.
pub(crate) fn to_record(value: u64) -> u64 {
    match parts(value) {
        Some(_) => value & RECORD_MASK,
        None => value & ((1 << INDEX_BITS) - 1),
    }
}

/// The handle a view's record names by [`to_record`]'s bits.
pub(crate) fn from_record(bits: u64) -> u64 {
    HANDLE | bits & RECORD_MASK
}

/// What a handle stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A level set read whole into a range of its own (the title's fresh
    /// range): the levels from `first` on, laid out from offset 0.
    Whole,
    /// A texture's in-place memory: every level at its place in the full
    /// layout, per slice, of which the levels from `first` on are resident.
    InPlace,
}

/// A range the title asks for.
#[derive(Clone, Copy, Debug)]
pub struct Range {
    pub kind: Kind,
    /// The title's texinfo (its address: a name for the diagnostics).
    pub texinfo: usize,
    /// The class's key (the class table entry's first qword).
    pub class: u64,
    /// The console description of the class's full texture, as the title's
    /// `tex_desc_to_d3d_desc_thunk(class + 8, bind 8, allow_swizzle 1)`
    /// writes it and as the title's views of the texture carry it.
    pub desc: [u32; 14],
    /// The first title level (of `desc`'s levels) the range will hold when
    /// its reads have landed.
    pub first: u32,
    /// The bytes the title asked its allocator for.
    pub size: u64,
    /// The title's CPU reads this texture's finest level
    /// ([`cpu_image`]): a plain image of level 0 is kept when it is detiled.
    pub cpu_read: bool,
    /// A whole range whose bytes are the image of the description shifted
    /// to start at `first` (width and height halved `first` times, `first`
    /// levels fewer), not a prefix of the full description's image: the
    /// title's cube view of a whole range (`desc_rewrite_texture_srv_mip_range`
    /// 0x144ECC6C6), whose faces lie one such image apart.
    pub shifted: bool,
    /// What names its content but the first level ([`Name`]); none where
    /// the front end found no file record for the texinfo.
    pub content: Option<Content>,
}

/// A mip texture's content but its first level: the hash of its mip file's
/// path (the file record's +36) and the texinfo's index in that file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Content {
    pub path: u32,
    pub index: u32,
}

/// What names a mip handle's texture: its content and the first title level
/// it holds (module comment, "Kept textures").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Name {
    path: u32,
    index: u32,
    first: u32,
}

/// With [`kept_check`]: a hash of the detiled bytes of each (level, slice)
/// piece of a texture, with the kind and `shifted` of the handle whose read
/// brought it.
type Hashes = BTreeMap<(u32, u32), (u64, Kind, bool)>;

/// A change of a handle's level set ([`hand_out`], [`set_levels`]).
struct Change {
    /// Its number in the handle's changes.
    id: u64,
    /// The first title level the handle holds once it is complete.
    first: u32,
    /// The title levels it brings, `[from, to)`: those the handle did not
    /// hold before it (none for a drop).
    new: (u32, u32),
    /// The texture of its levels; none where the layout library does not
    /// know the description, or the host makes no such texture.
    shape: Option<Arc<Shape>>,
    hosted: Option<Arc<Hosted>>,
    /// Its buffers not yet landed and detiled.
    open: u32,
    issued: bool,
    /// The new levels' pieces detiled from its buffers: one word of level
    /// bits per slice ([`LevelBits`]).
    done: LevelBits,
    /// The name of its texture, if the handle's content has one.
    name: Option<Name>,
    /// Its texture was found in the store ([`Store::find`]): the change is
    /// one of its users and reads nothing (but with [`kept_check`]); with
    /// the texture's hashes.
    found: bool,
    found_hashes: Option<Arc<Hashes>>,
    /// With [`kept_check`]: the hashes of the pieces its reads brought.
    hashes: Hashes,
}

/// A handle's record.
struct Record {
    range: Range,
    /// `range.desc` as the views' descriptions are compared
    /// (`crate::resource::placed_desc_key`).
    key: [u32; 14],
    /// The texture the handle shows (the registry's entry at the handle):
    /// its first title level, shape and texture. None before the first
    /// change is complete.
    shown: Option<(u32, Arc<Shape>, Arc<Hosted>)>,
    /// The name under which the store has the texture shown, if it is the
    /// store's (the handle is one of its users); whether it holds every
    /// piece of its levels; with [`kept_check`], its pieces' hashes.
    shown_name: Option<Name>,
    shown_whole: bool,
    shown_hashes: Option<Arc<Hashes>>,
    /// The first level of the last change opened.
    target: u32,
    /// Changes not complete, oldest first.
    changes: VecDeque<Change>,
    next_change: u64,
    /// With `range.cpu_read`: level 0's slices detiled so far, and the
    /// image once they all are.
    cpu_slices: BTreeMap<u32, Vec<u8>>,
    cpu_image: Option<CpuImage>,
    /// A loaded handle's own ([`hand_out_loaded`]); none for a mip handle.
    /// A loaded handle's `range` is its texture as one load: the texture
    /// object for the texinfo, no class, kind [`Kind::Whole`] from level 0,
    /// its bytes' size; it has no changes, and shows its one texture from
    /// its hand-out on.
    loaded: Option<Box<Loading>>,
}

/// A transient buffer: the destination of one read of a handle.
struct Buffer {
    handle: u64,
    /// The change it was asked for; none: its bytes are dropped (a handle
    /// not known, or with no change open).
    change: Option<u64>,
    /// Its place in the range's image (from the value of the memory field).
    offset: u64,
    /// Its bytes: the map's reference, given up when every byte has landed
    /// (module comment, "Release").
    memory: Arc<Memory>,
    /// The pieces said landed ([`landed`]): disjoint ranges from its start,
    /// start to end, those that meet or touch joined; the bytes they cover;
    /// whether a request into it failed.
    landed: BTreeMap<usize, usize>,
    covered: usize,
    failed: bool,
    /// A pooled buffer's (`LEONIDA_MIPS_READ_POOL`): the bytes the requests
    /// said landed actually brought ([`Hold::brought`]), disjoint ranges as
    /// in `landed`. Once every request has landed, the bytes none brought
    /// are zeroed ([`zero_unbrought`]): those a zeroed buffer held there.
    brought: BTreeMap<usize, usize>,
    /// With [`kept_check`], a read of a change answered from the store:
    /// what its bytes are compared with.
    check: Option<Box<Check>>,
}

/// A transient buffer's bytes, freed with the last reference to them: the
/// map's, and one per storage request that names memory in them, from the
/// request's enqueue to its end ([`Hold`]).
///
/// With `LEONIDA_MIPS_READ_POOL` ([`ReadPool`]) the bytes are a block of a
/// power-of-two class, one an earlier buffer gave back where there is one,
/// given back at the end; such a block is not zeroed when it is taken. That
/// is safe because each request says how many bytes of its destination it
/// brought (`leonida_hle` dstorage `into_destination`, [`Hold::brought`]),
/// a buffer is detiled only once every byte of it has landed from requests
/// none of which failed ([`landed`]), and then, before it is read, the
/// bytes no request brought are zeroed ([`zero_unbrought`]): the bytes read
/// are those the old zeroed buffer would have held, the bytes requests that
/// overlap brought included. Off: zeroed bytes of their own, as before.
struct Memory {
    at: *mut u8,
    len: usize,
    /// The class's block size of a pooled block; 0 for zeroed bytes of its
    /// own.
    block: usize,
    /// The holds of some bytes on it ([`destination`]; one of none is not
    /// counted, as [`landed`] ends it at once) whose request has not landed
    /// yet.
    /// A pooled buffer is complete only at 0 as well: a request that
    /// overlaps bytes already covered may still be writing, and the bytes
    /// none brought are zeroed at completion. Every request's hold ends in
    /// [`landed`] (`leonida_hle` dstorage: the worker, `drop_unrun`,
    /// `close_lane`), failed when it never ran.
    /// Beside the bytes, not in the buffer's entry: the thread that made the
    /// buffer counts its requests without the handles' lock ([`Asked`]).
    unlanded: AtomicUsize,
}

// SAFETY: plain heap memory, written by the storage workers through their
// requests' destinations (each request its own bytes) and read by the
// detiling once every byte has landed.
unsafe impl Send for Memory {}
unsafe impl Sync for Memory {}

impl Memory {
    /// `len` zeroed bytes.
    fn zeroed(len: usize) -> Arc<Memory> {
        let at = Box::into_raw(vec![0u8; len].into_boxed_slice()).cast::<u8>();
        Arc::new(Memory { at, len, block: 0, unlanded: AtomicUsize::new(0) })
    }

    /// `len` bytes (not 0) for a read: a block of the pool with
    /// `LEONIDA_MIPS_READ_POOL` (not zeroed when reused: [`Memory`]), else
    /// zeroed bytes of their own. Made with no lock of this module's held.
    fn for_read(len: usize) -> Arc<Memory> {
        if crate::perf_flags::mips_read_pool()
            && let Some((class, block)) = ReadPool::class_of(len)
        {
            let reused = READ_POOL.lock().unwrap_or_else(|e| e.into_inner()).take(class, block);
            let at = match reused {
                Some(at) => {
                    READ_POOL_COUNTS[0].fetch_add(1, Relaxed);
                    at as *mut u8
                }
                None => {
                    READ_POOL_COUNTS[1].fetch_add(1, Relaxed);
                    let layout = ReadPool::layout(block);
                    // Not zeroed, as a block used again: the bytes no request
                    // brings are zeroed once all have landed
                    // ([`zero_unbrought`]). Zeroing them here, a few MB a
                    // frame, was the title's thread's.
                    // SAFETY: a layout of non-zero size.
                    let at = unsafe { std::alloc::alloc(layout) };
                    if at.is_null() {
                        std::alloc::handle_alloc_error(layout);
                    }
                    at
                }
            };
            return Arc::new(Memory { at, len, block, unlanded: AtomicUsize::new(0) });
        }
        Memory::zeroed(len)
    }

    /// The bytes, to read.
    ///
    /// # Safety
    /// Every byte has landed: no request writes them but one that brings
    /// bytes already landed again (said, [`OUTSIDE`]).
    unsafe fn bytes(&self) -> &[u8] {
        // SAFETY: `zeroed`'s allocation, live while `self` is; the caller's.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        if self.block != 0 {
            // No request holds the bytes any more (this was the last
            // reference): the block goes back for a later read, or is freed
            // past the pool's cap.
            let kept = ReadPool::class_of(self.block)
                .is_some_and(|(class, _)| READ_POOL.lock().unwrap_or_else(|e| e.into_inner()).give(class, self.block, self.at as usize));
            if !kept {
                READ_POOL_FREED.fetch_add(1, Relaxed);
                // SAFETY: the block `for_read` allocated with this layout, freed
                // only here (not kept in the pool).
                unsafe { std::alloc::dealloc(self.at, ReadPool::layout(self.block)) };
            }
            return;
        }
        // SAFETY: the box `zeroed` made, freed only here.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(self.at, self.len)) });
    }
}

/// The blocks mip read buffers gave back (`LEONIDA_MIPS_READ_POOL`), by
/// power-of-two class from 4 KiB, and their bytes, at most
/// [`ReadPool::CAP`]. Adapted from skuza-oss/vodka v0.6.1 (`a3afc7a`).
struct ReadPool {
    free: [Vec<usize>; ReadPool::CLASSES],
    bytes: usize,
    /// By class, the fewest blocks there were at once since [`ReadPool::idle`]'s
    /// window began: as many at the bottom of the class were in no use since.
    fewest: [usize; ReadPool::CLASSES],
    /// Looks at the window so far; 0: none is open.
    looks: u8,
}

impl ReadPool {
    /// The smallest class: 4 KiB.
    const MIN_SHIFT: u32 = 12;
    /// Classes of 4 KiB to 2 GiB; a larger read is not pooled.
    const CLASSES: usize = 20;
    /// The most bytes kept for later reads (the PC's memory).
    const CAP: usize = 128 << 20;
    /// The alignment of a block.
    const ALIGN: usize = 64;

    const fn new() -> ReadPool {
        ReadPool {
            free: [const { Vec::new() }; ReadPool::CLASSES],
            bytes: 0,
            fewest: [0; ReadPool::CLASSES],
            looks: 0,
        }
    }

    /// The class of a read of `len` bytes and its blocks' size; `None` past
    /// the largest.
    fn class_of(len: usize) -> Option<(usize, usize)> {
        let block = len.max(1).checked_next_power_of_two()?.max(1 << Self::MIN_SHIFT);
        let class = (block.trailing_zeros() - Self::MIN_SHIFT) as usize;
        (class < Self::CLASSES).then_some((class, block))
    }

    fn layout(block: usize) -> std::alloc::Layout {
        std::alloc::Layout::from_size_align(block, Self::ALIGN).expect("a class's layout")
    }

    /// A block of `class` given back before.
    fn take(&mut self, class: usize, block: usize) -> Option<usize> {
        let free = self.free.get_mut(class)?;
        let at = free.pop()?;
        self.fewest[class] = self.fewest[class].min(free.len());
        self.bytes -= block;
        Some(at)
    }

    /// The looks a window lasts, and what one may give back at most (a block
    /// larger than that alone).
    const WINDOW: u8 = 3;
    const AT_ONCE: usize = 64 << 20;

    /// A look at the pool, once a second while the PC is short of memory: at the
    /// end of each window, the blocks (address, size) nobody took in it, the
    /// largest first, out of the pool now and the caller's to free.
    fn idle(&mut self) -> Vec<(usize, usize)> {
        if self.looks == 0 {
            self.fewest = self.free.each_ref().map(Vec::len);
        }
        self.looks += 1;
        let mut out = Vec::new();
        if self.looks <= Self::WINDOW {
            return out;
        }
        self.looks = 0;
        let mut room = Self::AT_ONCE;
        for class in (0..Self::CLASSES).rev() {
            let block = 1usize << (Self::MIN_SHIFT as usize + class);
            let most = if out.is_empty() { (room / block).max(1) } else { room / block };
            let n = self.fewest[class].min(self.free[class].len()).min(most);
            out.extend(self.free[class].drain(..n).map(|at| (at, block)));
            self.bytes -= n * block;
            room = room.saturating_sub(n * block);
        }
        out
    }

    /// Keeps the block at `at` for a later read; `false` (the caller frees
    /// it) past the cap.
    fn give(&mut self, class: usize, block: usize, at: usize) -> bool {
        if self.bytes + block > Self::CAP {
            return false;
        }
        let Some(free) = self.free.get_mut(class) else { return false };
        free.push(at);
        self.bytes += block;
        true
    }
}

static READ_POOL: Mutex<ReadPool> = Mutex::new(ReadPool::new());

/// Read buffers given a block of the pool, and given a new one.
static READ_POOL_COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Blocks freed instead of kept (past the pool's cap).
static READ_POOL_FREED: AtomicU64 = AtomicU64::new(0);

/// Once a second on `crate::ram`'s thread: while the PC is short of memory
/// (`give`), frees the blocks of the pool nobody took for some seconds, with the
/// pool's lock let go.
pub(crate) fn trim_read_pool(give: bool) {
    let idle = {
        let mut pool = READ_POOL.lock().unwrap_or_else(|e| e.into_inner());
        if !give {
            pool.looks = 0;
            return;
        }
        pool.idle()
    };
    for (at, block) in idle {
        crate::ram::gave(crate::ram::Source::ReadBuffers, block as u64);
        // SAFETY: a block `Memory::for_read` allocated with this layout, given
        // back by its last reference and taken out of the pool just above.
        unsafe { std::alloc::dealloc(at as *mut u8, ReadPool::layout(block)) };
    }
}

/// Bytes kept for later reads.
pub(crate) fn read_pool_bytes() -> u64 {
    READ_POOL.lock().unwrap_or_else(|e| e.into_inner()).bytes as u64
}

/// Blocks reused and made since the start (`crate::stallcost`'s line).
pub(crate) fn read_pool_counts() -> [u64; 2] {
    READ_POOL_COUNTS.each_ref().map(|c| c.load(Relaxed))
}

/// What a storage request whose destination lies in a transient buffer
/// holds, from its enqueue ([`destination`]) to its end ([`landed`], or the
/// request dropped unrun): the buffer's memory, and the bytes of it the
/// request writes, `[from, from + len)` from its start.
pub struct Hold {
    memory: Arc<Memory>,
    from: usize,
    len: usize,
    /// The bytes from `from` the request brought (its read or decode), at
    /// most `len`; `usize::MAX` until it says ([`Hold::brought`]): all.
    brought: AtomicUsize,
}

impl Hold {
    /// The request brought its destination's first `n` bytes (`leonida_hle`
    /// dstorage `into_destination`, once its read or decode is written).
    /// Only a pooled buffer goes by it ([`Memory`]): the bytes no request
    /// brought are zeroed before its detiling.
    pub fn brought(&self, n: usize) {
        self.brought.store(n, Relaxed);
    }

    /// What the request said it brought ([`Hold::brought`]; `usize::MAX`
    /// before it says), for tests of the storage queue.
    pub fn brought_said(&self) -> usize {
        self.brought.load(Relaxed)
    }
}

/// A read made only for [`kept_check`]: the found texture and what filled
/// it, and what the read brings had the change not been found.
struct Check {
    name: Name,
    key: [u32; 14],
    kind: Kind,
    shifted: bool,
    first: u32,
    new: (u32, u32),
    shape: Arc<Shape>,
    hosted: Arc<Hosted>,
    expected: Option<Arc<Hashes>>,
}

/// An index of handles: its next handle's generation and its record.
struct Slot {
    generation: u16,
    record: Option<Record>,
}

#[derive(Default)]
struct Mips {
    slots: Vec<Slot>,
    free: VecDeque<u32>,
    /// By the address of their bytes.
    buffers: BTreeMap<usize, Buffer>,
    store: Store,
}

static MIPS: RwLock<Option<Mips>> = RwLock::new(None);

/// Whether no thread has the handles' lock now (`crate::stall::held`).
pub(crate) fn handles_free() -> bool {
    crate::stall::held::is_free_whole(&MIPS)
}

/// The handles' lock, whole: a wait for it that lasts is said, with who took it
/// last (`crate::stall::held`).
fn whole() -> std::sync::RwLockWriteGuard<'static, Option<Mips>> {
    Lock::MipHandles.write(&MIPS)
}

/// [`whole`], if no other thread has the lock now.
fn whole_if_free() -> Option<std::sync::RwLockWriteGuard<'static, Option<Mips>>> {
    let guard = MIPS.try_write().ok()?;
    Lock::MipHandles.taken();
    Some(guard)
}

fn with_mips<R>(f: impl FnOnce(&mut Mips) -> R) -> R {
    let mut g = whole();
    let m = g.get_or_insert_with(Mips::default);
    let r = f(m);
    sync_kept_bytes(m);
    r
}

// Shared reads of the handles (`LEONIDA_MIPS_SHARED_READ`, off by default).
//
// The handles' table is one lock that the storage workers (a read's
// destination, a landed buffer's detile), the list translators (a view of a
// handle, at every descriptor write naming one) and the title's own
// questions (`wants_reads`, `reads_pending`, `is_loaded`) all take. With the
// switch on, the questions that only look ([`with_mips_read`]) take it shared,
// so several look at once and none waits behind another look, and the kept
// textures' bytes (`crate::hostmem`'s line, read every frame) are read from
// an atomic copy with no lock at all. Off, they take it whole, as before.
// What is looked at and decided is the same either way.
// Adapted from skuza-oss/vodka v0.7.3, GPL-3.0-or-later.

/// `LEONIDA_MIPS_SHARED_READ`: shared looks at the handles (comment above);
/// off by default, read once.
fn shared_read() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_MIPS_SHARED_READ");
        if on {
            tracing::info!(
                "mip handles: the questions that only look at the handles share their lock (LEONIDA_MIPS_SHARED_READ)"
            );
        }
        on
    })
}

/// A copy of `Store::kept_bytes`, written under the handles' lock after
/// every change of it.
static KEPT_BYTES: AtomicU64 = AtomicU64::new(0);

fn sync_kept_bytes(m: &Mips) {
    KEPT_BYTES.store(m.store.kept_bytes, Relaxed);
}

/// Looks taken shared by [`with_mips_read`] since the start: diagnostics
/// builds only, so that the shared looks of other builds do not all write
/// one cache line.
#[cfg(feature = "diagnostics")]
static SHARED_LOOKS: AtomicU64 = AtomicU64::new(0);

/// `f` with the handles (none made yet: `None`), the lock taken shared with
/// `LEONIDA_MIPS_SHARED_READ` and whole otherwise. `f` only looks.
fn with_mips_read<R>(f: impl FnOnce(Option<&Mips>) -> R) -> R {
    if shared_read() {
        #[cfg(feature = "diagnostics")]
        {
            let n = SHARED_LOOKS.fetch_add(1, Relaxed) + 1;
            if n.is_power_of_two() && n >= 1 << 16 {
                tracing::info!(looks = n, "mip handles: looks that shared the handles' lock so far (LEONIDA_MIPS_SHARED_READ)");
            }
        }
        let g = MIPS.read().unwrap_or_else(|e| e.into_inner());
        f(g.as_ref())
    } else {
        let mut g = whole();
        f(Some(g.get_or_insert_with(Mips::default)))
    }
}

/// The buffer a thread's last [`read_into`] made, while bytes of it are left
/// to ask a destination for: the title cuts a read into its file's chunks and
/// puts a request for each on the storage queue, on the thread that made the
/// buffer and before it makes another, so [`destination`] knows the buffer
/// with no look at the handles' map, whose lock the storage workers hold while
/// a texture is swapped. Plain data, with no destructor: a count on the memory
/// is kept by hand while `left` is not 0, given to the hold of the last bytes,
/// or given up at the next buffer.
#[derive(Clone, Copy)]
struct Asked {
    memory: *const Memory,
    left: usize,
}

thread_local! {
    static ASKED: std::cell::Cell<Asked> = const { std::cell::Cell::new(Asked { memory: std::ptr::null(), left: 0 }) };
}

/// The thread's buffer is `memory`, all its bytes to be asked for.
fn asks_for(memory: &Arc<Memory>) {
    let before = ASKED.replace(Asked { memory: Arc::into_raw(memory.clone()), left: memory.len });
    if before.left > 0 {
        // SAFETY: the count kept for it ([`Asked`]).
        drop(unsafe { Arc::from_raw(before.memory) });
    }
}

/// The hold of `[at, at + len)` where that lies in the thread's buffer
/// ([`Asked`]) and is no more than is left of it: none of a buffer that could
/// have landed whole, as each byte is asked for once.
fn asked(at: usize, len: usize) -> Option<Hold> {
    let Asked { memory, left } = ASKED.get();
    if len == 0 || len > left {
        return None;
    }
    // SAFETY: `left` is not 0: a count is kept on it.
    let (start, size) = unsafe { ((*memory).at as usize, (*memory).len) };
    let from = at.checked_sub(start).filter(|from| *from <= size && len <= size - from)?;
    ASKED.set(Asked { memory, left: left - len });
    // SAFETY: as above; the last bytes' hold takes that count, another its own.
    let memory = unsafe {
        if left > len {
            Arc::increment_strong_count(memory);
        }
        Arc::from_raw(memory)
    };
    memory.unlanded.fetch_add(1, Relaxed);
    Some(Hold { memory, from, len, brought: AtomicUsize::new(usize::MAX) })
}

/// `f` with the handles as [`with_mips_read`], if no other thread changes them
/// now; not run else.
fn with_mips_free(f: impl FnOnce(Option<&Mips>)) {
    match MIPS.try_read() {
        Ok(g) => f(g.as_ref()),
        Err(std::sync::TryLockError::Poisoned(e)) => f(e.into_inner().as_ref()),
        Err(std::sync::TryLockError::WouldBlock) => {}
    }
}

/// Buffers registered and not landed: with none, a request's destination
/// is title memory, with no look at the map ([`destination`]).
static BUFFERS: AtomicU64 = AtomicU64::new(0);

/// What a drain puts on the queue for the handles (`Host::texture_send`),
/// in the order queued.
pub(crate) enum Op {
    /// Detiled levels into a change's texture: per subresource, the
    /// footprint of its bytes in `buffer`.
    Upload { into: Arc<Hosted>, buffer: ID3D12Resource, copies: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)> },
    /// Levels a change keeps, from the texture the handle showed into the
    /// change's: (source subresource, destination subresource).
    Copy { from: Arc<Hosted>, into: Arc<Hosted>, subresources: Vec<(u32, u32)> },
    /// `hosted` is the handle's texture from now on: the copies before
    /// this go ahead of the submission whose drain has it, and the slots
    /// showing the handle are made again after them.
    Shows { handle: u64, hosted: Arc<Hosted> },
}
// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for Op {}

static OPS: Mutex<pace::Waiting> = Mutex::new(pace::Waiting::new());

fn queue(ops: impl IntoIterator<Item = Op>) {
    OPS.lock().unwrap_or_else(|e| e.into_inner()).extend(ops);
}

/// Mip handles with a record, and read buffers not landed (`crate::tickrig`).
pub(crate) fn held() -> [usize; 2] {
    with_mips_read(|m| {
        m.map_or([0; 2], |m| {
            [m.slots.iter().filter(|s| s.record.as_ref().is_some_and(|r| r.loaded.is_none())).count(), m.buffers.len()]
        })
    })
}

/// What waits for the submission about to start, in order (`LEONIDA_MIPS_PACED`:
/// less a part of a burst, [`pace`]). The uploads' bytes
/// may be on their way into the card's memory from here ([`crate::bringover`]).
pub(crate) fn take() -> Vec<Op> {
    let mut ops = OPS.lock().unwrap_or_else(|e| e.into_inner()).take();
    crate::bringover::over(ops.iter_mut().filter_map(|op| match op {
        Op::Upload { buffer, copies, .. } => Some((buffer, copies.as_mut_slice())),
        _ => None,
    }));
    ops
}

/// `LEONIDA_MIPS_SEND_HASH=0`: `Host::mips_send` looks through the textures of
/// a send for each op, as before [`first_seen`]. To measure it; on otherwise.
pub(crate) fn send_hashed() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var_os("LEONIDA_MIPS_SEND_HASH").is_none_or(|v| leonida_core::switch::value_on("LEONIDA_MIPS_SEND_HASH", Some(&v)))
    })
}

/// The place in `list` of the entry for `key`, `list` kept in the order the
/// keys were first found (`Host::mips_send`: the textures of one send, keyed
/// by their `Arc`'s address, which `list` holds alive): `at` says where each
/// key is, so a burst of thousands of ops finds each texture at once, not by
/// a look through every one before it (the square of the textures). A key
/// not there yet gets `make`'s entry at the end; one `make` has none for is
/// not recorded, and is asked again at its next op, as the look through did.
/// Adapted from a GPL-3.0 port (see docs/credits.md).
pub(crate) fn first_seen<T>(
    list: &mut Vec<T>,
    at: &mut crate::host::FastMap<usize, usize>,
    key: usize,
    make: impl FnOnce() -> Option<T>,
) -> Option<usize> {
    if let Some(&i) = at.get(&key) {
        return Some(i);
    }
    let entry = make()?;
    at.insert(key, list.len());
    list.push(entry);
    Some(list.len() - 1)
}

/// The record of `handle`, or the premise its use breaks: not of a
/// handle's shape or never handed out ([`UNKNOWN`]), released ([`STALE`]).
fn record(m: &mut Mips, handle: u64) -> Result<&mut Record, usize> {
    record_in(&mut m.slots, handle)
}

/// [`record`], to look at.
fn record_ref(m: &Mips, handle: u64) -> Result<&Record, usize> {
    let (index, generation) = parts(handle).ok_or(UNKNOWN)?;
    let slot = m.slots.get(index as usize).ok_or(UNKNOWN)?;
    if generation == 0 {
        return Err(UNKNOWN);
    }
    if slot.generation != generation {
        return Err(STALE);
    }
    slot.record.as_ref().ok_or(STALE)
}

/// [`mip_record`], to look at.
fn mip_record_ref(m: &Mips, handle: u64) -> Result<&Record, usize> {
    record_ref(m, handle).and_then(|r| if r.loaded.is_some() { Err(OTHER_KIND) } else { Ok(r) })
}

/// [`record`], in the handles' slots alone (beside the store).
fn record_in(slots: &mut [Slot], handle: u64) -> Result<&mut Record, usize> {
    let (index, generation) = parts(handle).ok_or(UNKNOWN)?;
    let slot = slots.get_mut(index as usize).ok_or(UNKNOWN)?;
    if generation == 0 {
        return Err(UNKNOWN);
    }
    if slot.generation != generation {
        return Err(STALE);
    }
    slot.record.as_mut().ok_or(STALE)
}

/// Opens a change of `r` to the levels from `first` on (of `shape`,
/// `crate::texevents::handle_shape`), bringing `new`: with the store's texture
/// of its name if it has one (no read), else a texture of its own.
fn open_change(store: &mut Store, r: &mut Record, shape: Option<Arc<Shape>>, first: u32, new: (u32, u32)) {
    let name = r.range.content.filter(|_| !r.range.cpu_read).map(|c| Name { path: c.path, index: c.index, first });
    let found = match (&shape, name) {
        (Some(_), Some(name)) => store.find(name, &r.key, r.range.texinfo),
        _ => None,
    };
    let (hosted, found, found_hashes) = match found {
        Some((hosted, hashes)) => (Some(hosted), true, hashes),
        None => (shape.as_deref().and_then(Hosted::for_handle), false, None),
    };
    if shape.is_none() {
        premise(PLACE, || {
            format!(
                "the layout library knows no console layout of texinfo {:#x}'s description (class {:#x}): its levels \
                 are not uploaded",
                r.range.texinfo, r.range.class
            )
        });
    }
    let id = r.next_change;
    r.next_change += 1;
    r.target = first;
    r.changes.push_back(Change {
        id,
        first,
        new,
        shape,
        hosted,
        open: 0,
        issued: false,
        done: LevelBits::default(),
        name,
        found,
        found_hashes,
        hashes: Hashes::new(),
    });
}

/// A handle for `range`, with a host texture of its levels being filled: the
/// change is open until [`issued`]. Never 0.
pub fn hand_out(range: &Range) -> u64 {
    hand_out_asking(range).0
}

/// [`hand_out`], and what [`wants_reads`] says of the handle's change: known
/// where it is opened, not asked again under the handles' lock.
pub fn hand_out_asking(range: &Range) -> (u64, bool) {
    add(if range.kind == Kind::Whole { HANDED_WHOLE } else { HANDED_IN_PLACE }, 1);
    let key = crate::resource::placed_desc_key(&range.desc);
    if range.content.is_none() && !range.cpu_read {
        let texinfo = range.texinfo;
        premise(KEPT_UNNAMED, || format!("texinfo {texinfo:#x} handed out with no name: its textures are not kept"));
    }
    let mut record = Record {
        range: *range,
        key,
        shown: None,
        shown_name: None,
        shown_whole: false,
        shown_hashes: None,
        target: range.first,
        // (Room for the one opened here: most handles have no other. The room
        // for four asked for at the first is near a KiB.)
        changes: VecDeque::with_capacity(1),
        next_change: 0,
        cpu_slices: BTreeMap::new(),
        cpu_image: None,
        loaded: None,
    };
    // Its layout is the full description's, whatever its first level: the
    // levels there are. Looked up once, before the handles' lock.
    let shape = crate::texevents::handle_shape(&record.key, range.first);
    let mips = shape.as_deref().map_or(0, |s| s.layout().desc.mips);
    with_mips(|m| {
        open_change(&mut m.store, &mut record, shape, range.first, (range.first, mips.max(range.first)));
        let wants = wants_in(&record);
        (insert(m, record), wants)
    })
}

/// `record` under a handle of its own: [`HANDLE`] (no record's) when every
/// index is in use.
fn insert(m: &mut Mips, record: Record) -> u64 {
    let index = match m.free.pop_front() {
        Some(i) => i,
        None if m.slots.len() < 1 << INDEX_BITS => {
            m.slots.push(Slot { generation: 1, record: None });
            m.slots.len() as u32 - 1
        }
        None => {
            premise(UNKNOWN, || "every handle index is in use: a handle of no record is handed out".into());
            let_go(&mut m.store, &record);
            return HANDLE;
        }
    };
    let slot = &mut m.slots[index as usize];
    slot.record = Some(record);
    handle_of(index, slot.generation)
}

/// The record of a mip handle, or the premise its use breaks ([`record`]'s,
/// or [`OTHER_KIND`] for a loaded handle).
fn mip_record(m: &mut Mips, handle: u64) -> Result<&mut Record, usize> {
    record(m, handle).and_then(|r| if r.loaded.is_some() { Err(OTHER_KIND) } else { Ok(r) })
}

/// `handle`'s record goes and its index is free: a handle used from now on
/// names no record. Its registry entry leaves with it
/// (`crate::texevents::handle_released`, under the handles' lock: a change
/// that completes on a worker finds the record gone, and shows nothing at
/// the handle again).
fn free(m: &mut Mips, handle: u64) {
    if let Some(record) = take_out(m, handle) {
        drop(record);
        crate::texevents::handle_released(handle);
    }
}

/// [`free`] but for the registry and the record's own drop, which the caller
/// sees to: none, with nothing done, for no handle's index.
fn take_out(m: &mut Mips, handle: u64) -> Option<Option<Record>> {
    let (index, _) = parts(handle)?;
    let slot = m.slots.get_mut(index as usize)?;
    let record = slot.record.take();
    slot.generation = slot.generation.wrapping_add(1).max(1);
    m.free.push_back(index);
    Some(record)
}

/// Whether the texture shown (its first level `base`, none before the first;
/// `whole`: it holds every piece of its levels) may not hold the levels from
/// `from` on, which a change is to keep: it lacks a piece, or begins at a
/// coarser level (a growth between was dropped, [`keeps_shown`], while
/// `Record::target` went on), or another change comes before this one
/// (`behind`) and may still fail.
fn source_lacks(base: Option<u32>, whole: bool, behind: bool, from: u32) -> bool {
    !whole || behind || base.is_none_or(|base| base > from)
}

/// The levels change `c` of `r` takes from a read of `len` bytes at `offset`:
/// those it brings, or every level from its first on, where the read holds
/// the whole texture and the texture shown may not hold the levels the change
/// keeps ([`source_lacks`]). Without this each later change copies the gap
/// on, and the texture stays incomplete, or stays the coarse one, for good.
/// Only a 2D texture or a volume in place and not shifted; the change takes
/// them once every piece has landed ([`note_pieces`]). Adapted from a GPL-3.0
/// port (see docs/credits.md).
fn read_levels(r: &Record, c: &Change, shape: &Shape, offset: u64, len: usize) -> (u32, u32) {
    use leonida_formats::texture::Dimension::{Tex2d, Tex3d};
    let layout = shape.layout();
    let whole_read = offset == 0
        && len as u64 >= layout.size
        && r.range.kind == Kind::InPlace
        && !r.range.shifted
        && matches!(layout.desc.dimension, Tex2d | Tex3d);
    let keeps_levels = !c.found && c.new.0 < c.new.1 && c.new.1 < layout.desc.mips;
    let base = r.shown.as_ref().map(|(base, ..)| *base);
    let behind = r.changes.front().is_some_and(|front| front.id != c.id);
    if whole_read && keeps_levels && source_lacks(base, r.shown_whole, behind, c.new.1) {
        (c.first, layout.desc.mips)
    } else {
        c.new
    }
}

/// Notes the pieces a read of `c` brought, detiled for the levels `new`
/// ([`read_levels`]): where those are more than the change brings, it brings
/// them all once none of their pieces is missing, and until then keeps its own
/// (the others are copied from the texture shown, as before).
fn note_pieces(c: &mut Change, new: (u32, u32), slices: u32, pieces: Vec<(u32, u32)>) {
    c.done.note(pieces, slices);
    if new.1 > c.new.1 && c.done.missing(new, slices) == 0 {
        c.new = new;
        let n = REPAIRED.fetch_add(1, Relaxed) + 1;
        if crate::perf_flags::worth_saying(n) {
            tracing::info!(
                first = c.first,
                levels = new.1,
                repaired = n,
                "mip handles: a texture that lacked levels takes them all from a read of the whole texture \
                 (LEONIDA_MIPS_REPAIR)"
            );
        }
    }
}

/// Changes that took every level from a whole read ([`note_pieces`]), since
/// the start.
static REPAIRED: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
mod repair_tests {
    use super::*;

    /// A handle of a 64x64 RGBA8 2D texture of seven levels and `slices`
    /// slices in place, that shows nothing.
    fn handle(slices: u32, kind: Kind, shifted: bool) -> Record {
        handle_of([3, 0, 0, 0, 64, 0, 64, (7 << 16) | slices, 28, 1, 0, 0x109, 0, 0], kind, shifted)
    }

    /// A handle of the texture `key` describes, that shows nothing.
    fn handle_of(key: [u32; 14], kind: Kind, shifted: bool) -> Record {
        let size = crate::texevents::handle_shape(&key, 0).expect("a console layout").layout().size;
        Record {
            range: Range { kind, texinfo: 0, class: 0, desc: key, first: 2, size, cpu_read: false, shifted, content: None },
            key,
            shown: None,
            shown_name: None,
            shown_whole: false,
            shown_hashes: None,
            target: 2,
            changes: VecDeque::new(),
            next_change: 0,
            cpu_slices: BTreeMap::new(),
            cpu_image: None,
            loaded: None,
        }
    }

    /// A change of `r` to the levels from `first` on, bringing `new`, with no
    /// host texture.
    fn change(r: &mut Record, first: u32, new: (u32, u32)) -> usize {
        r.changes.push_back(Change {
            id: r.next_change,
            first,
            new,
            shape: crate::texevents::handle_shape(&r.key, first),
            hosted: None,
            open: 1,
            issued: true,
            done: LevelBits::default(),
            name: None,
            found: false,
            found_hashes: None,
            hashes: Hashes::new(),
        });
        r.next_change += 1;
        r.changes.len() - 1
    }

    fn levels(r: &Record, at: usize, offset: u64, short: usize) -> (u32, u32) {
        let c = &r.changes[at];
        let shape = c.shape.clone().expect("a console layout");
        read_levels(r, c, &shape, offset, shape.layout().size as usize - short)
    }

    #[test]
    fn the_source_lacks_levels_where_it_is_partial_coarser_or_not_there_yet() {
        assert!(!source_lacks(Some(2), true, false, 2) && !source_lacks(Some(1), true, false, 2));
        assert!(source_lacks(Some(2), false, false, 2), "a piece missing");
        assert!(source_lacks(Some(3), true, false, 2), "coarser than the levels kept");
        assert!(source_lacks(None, false, false, 2), "nothing shown");
        assert!(source_lacks(Some(2), true, true, 2), "behind a change that may fail");
    }

    #[test]
    fn a_read_of_the_whole_texture_repairs_one_that_lacks_levels() {
        let mut r = handle(1, Kind::InPlace, false);
        let at = change(&mut r, 1, (1, 2));
        assert_eq!(levels(&r, at, 0, 0), (1, 7));
        // A read of a part of it: the change's own levels, as before.
        assert_eq!(levels(&r, at, 0, 1), (1, 2));
        assert_eq!(levels(&r, at, 512, 0), (1, 2));
        // A change found in the store, a drop, a change that keeps nothing.
        r.changes[at].found = true;
        assert_eq!(levels(&r, at, 0, 0), (1, 2));
        for new in [(3, 3), (1, 7)] {
            let mut r = handle(1, Kind::InPlace, false);
            let at = change(&mut r, new.0, new);
            assert_eq!(levels(&r, at, 0, 0), new);
        }
        // A range of its own, or a shifted one, does not hold the full layout.
        for (kind, shifted) in [(Kind::Whole, false), (Kind::InPlace, true)] {
            let mut r = handle(1, kind, shifted);
            let at = change(&mut r, 1, (1, 2));
            assert_eq!(levels(&r, at, 0, 0), (1, 2));
        }
    }

    /// A 64x64x64 RGBA8 volume of seven levels: each level is one piece.
    #[test]
    fn a_volume_is_repaired_like_a_2d_texture() {
        let mut r = handle_of([4, 0, 0, 0, 64, 0, 64, (7 << 16) | 64, 28, 1, 0, 0x109, 0, 0], Kind::InPlace, false);
        let at = change(&mut r, 1, (1, 2));
        let shape = r.changes[at].shape.clone().expect("a console layout");
        assert_eq!((shape.layout().desc.mips, piece_slices(&shape)), (7, 1));
        let new = levels(&r, at, 0, 0);
        assert_eq!(new, (1, 7));
        assert_eq!(levels(&r, at, 0, 1), (1, 2), "a part of it");
        let c = &mut r.changes[at];
        note_pieces(c, new, 1, (1..6).map(|l| (l, 0)).collect());
        assert_eq!(c.new, (1, 2));
        note_pieces(c, new, 1, vec![(6, 0)]);
        assert_eq!(c.new, new);
    }

    #[test]
    fn a_change_takes_the_levels_only_once_every_piece_has_landed() {
        for slices in [1, 2] {
            let mut r = handle(slices, Kind::InPlace, false);
            let at = change(&mut r, 1, (1, 2));
            let new = levels(&r, at, 0, 0);
            let mut pieces: Vec<(u32, u32)> = (new.0..new.1).flat_map(|l| (0..slices).map(move |s| (l, s))).collect();
            let last = pieces.pop().unwrap();
            let c = &mut r.changes[at];
            note_pieces(c, new, slices, pieces);
            // Until then the levels kept come from the texture shown.
            assert_eq!(c.new, (1, 2));
            assert_eq!(c.done.missing(c.new, slices), 0);
            note_pieces(c, new, slices, vec![last]);
            assert_eq!(c.new, new);
        }
    }
}

/// The in-place handle's level set becomes the levels from `first` on
/// (fewer than it holds: a growth, whose new levels' reads follow; more: a
/// drop, with no read). The change is open until [`issued`]; the handle
/// shows its levels as before until the change is complete. A change may be
/// opened while an earlier one of the handle still waits for its reads: they
/// complete in the order they were opened.
/// What [`wants_reads`] says of the handle from then on.
pub fn set_levels(handle: u64, first: u32) -> bool {
    with_mips(|m| {
        if let Err(kind) = mip_record(m, handle).map(|_| ()) {
            premise(kind, || format!("set_levels({handle:#x}, {first})"));
            return true;
        }
        let Ok(r) = record_in(&mut m.slots, handle) else { return true };
        let before = r.target;
        add(if first < before { GROWN } else { SHRUNK }, 1);
        let shape = crate::texevents::handle_shape(&r.key, first);
        open_change(&mut m.store, r, shape, first, (first, before.max(first)));
        wants_in(r)
    })
}

/// Whether the front end makes the storage reads of the handle's open
/// change: not for one whose texture was found in the store (but with
/// [`kept_check`], which reads it to compare). A handle not known reads, as
/// before ([`read_into`] counts it).
pub fn wants_reads(handle: u64) -> bool {
    with_mips_read(|m| match m.map_or(Err(UNKNOWN), |m| mip_record_ref(m, handle)) {
        Ok(r) => wants_in(r),
        Err(_) => true,
    })
}

/// [`wants_reads`] of the handle of record `r`.
fn wants_in(r: &Record) -> bool {
    kept_check() || !r.changes.back().is_some_and(|c| !c.issued && c.found)
}

/// The front end made no read of `len` bytes for a change answered from
/// the store (counted).
pub fn not_read(len: u64) {
    add(READS_SAVED, 1);
    add(READ_BYTES_SAVED, len);
}

/// The destination of one read of the handle's open change: real memory of
/// `len` bytes, for the bytes the title's memory held from `offset` (from
/// the value of the memory field) on. The title's read is issued with this
/// address; the bytes that land in it are this module's. Never null: for a
/// handle not known, or with no open change, the bytes are dropped when they
/// have landed (counted, said once).
pub fn read_into(handle: u64, offset: u64, len: u64) -> *mut u8 {
    read_for(handle, offset, len, false)
}

/// [`read_into`] for the last read of the change, which is [`issued`] with it,
/// under one lock of the handles where that took another once the read was put
/// on its queue. Nothing lies between the two: the change waits for this read's
/// bytes either way.
pub fn read_last_into(handle: u64, offset: u64, len: u64) -> *mut u8 {
    read_for(handle, offset, len, true)
}

fn read_for(handle: u64, offset: u64, len: u64, last: bool) -> *mut u8 {
    if len == 0 {
        if last {
            issued(handle);
        }
        return std::ptr::NonNull::<u8>::dangling().as_ptr();
    }
    add(READS, 1);
    add(READ_BYTES, len);
    let start = std::time::Instant::now();
    // With the pool: made before the handles' lock, which other threads
    // wait for. Without: made under it, as before.
    let early = crate::perf_flags::mips_read_pool().then(|| Memory::for_read(len as usize));
    let at = with_mips(|m| {
        let mut check = None;
        let change = match mip_record(m, handle) {
            Err(kind) => {
                premise(kind, || format!("read_into({handle:#x}, {offset:#x}, {len:#x})"));
                None
            }
            Ok(r) => {
                if offset.saturating_add(len) > r.range.size {
                    let size = r.range.size;
                    premise(PLACE, || {
                        format!("a read {offset:#x}+{len:#x} of handle {handle:#x} runs past its range of {size:#x} bytes")
                    });
                }
                let (key, kind, shifted) = (r.key, r.range.kind, r.range.shifted);
                match r.changes.back_mut().filter(|c| !c.issued) {
                    // A change answered from the store: read only for the
                    // check, which the change does not wait for.
                    Some(c) if c.found => {
                        if let (true, Some(name), Some(shape), Some(hosted)) =
                            (kept_check(), c.name, c.shape.clone(), c.hosted.clone())
                        {
                            check = Some(Box::new(Check {
                                name,
                                key,
                                kind,
                                shifted,
                                first: c.first,
                                new: c.new,
                                shape,
                                hosted,
                                expected: c.found_hashes.clone(),
                            }));
                        } else {
                            premise(KEPT_READ, || {
                                format!("read_into({handle:#x}, {offset:#x}, {len:#x}) of a change answered from the store")
                            });
                        }
                        None
                    }
                    Some(c) => {
                        c.open += 1;
                        Some(c.id)
                    }
                    None => {
                        premise(NO_CHANGE, || format!("read_into({handle:#x}, {offset:#x}, {len:#x}) with no change open"));
                        None
                    }
                }
            }
        };
        let memory = early.unwrap_or_else(|| Memory::zeroed(len as usize));
        asks_for(&memory);
        let at = memory.at;
        m.buffers.insert(
            at as usize,
            Buffer {
                handle,
                change,
                offset,
                memory,
                landed: BTreeMap::new(),
                covered: 0,
                failed: false,
                brought: BTreeMap::new(),
                check,
            },
        );
        BUFFERS.fetch_add(1, Relaxed);
        if last {
            issue(m, handle);
        }
        at
    });
    crate::stallcost::add(crate::stallcost::Kind::MipRead, start.elapsed());
    at
}

/// Every read of the handle's open change has been asked for
/// ([`read_into`]): the change is complete when they have all landed, at
/// once if there is none.
pub fn issued(handle: u64) {
    with_mips(|m| issue(m, handle));
}

/// [`issued`], the handles locked.
fn issue(m: &mut Mips, handle: u64) {
    if let Err(kind) = mip_record(m, handle).map(|_| ()) {
        return premise(kind, || format!("issued({handle:#x})"));
    }
    let Ok(r) = record_in(&mut m.slots, handle) else { return };
    match r.changes.iter_mut().rev().find(|c| !c.issued) {
        Some(c) => c.issued = true,
        None => return premise(NO_CHANGE, || format!("issued({handle:#x}) with no change open")),
    }
    advance(&mut m.store, handle, r);
}

/// Whether a read into the handle is still to land (the title's question
/// before it releases or drops: `tex_mip_release_ready_q`,
/// `tex_mip_drop_ready_q` are true when this is false).
pub fn reads_pending(handle: u64) -> bool {
    with_mips_read(|m| match m.map_or(Err(UNKNOWN), |m| mip_record_ref(m, handle)) {
        Ok(r) => r.changes.iter().any(|c| c.open > 0),
        Err(kind) => {
            premise(kind, || format!("reads_pending({handle:#x})"));
            false
        }
    })
}

/// The handle is the title's no longer. Its texture is freed when no
/// submission in flight can read it and no slot shows it.
///
/// With `LEONIDA_MIPS_RELEASE_BESIDE` a thread of its own does it ([`going`]):
/// the title asks for nothing more of the handle, and nothing it does next
/// waits for what the release undoes. Later than the title's call, never
/// earlier: the handle's number is no other's until then, its texture is in
/// the store as a shown one (a change that wants it finds it there), and the
/// slots that show it still are told released a little later, or show
/// another by then.
pub fn release(handle: u64) {
    if !going::beside(handle) {
        release_now(handle);
    }
}

/// The releases made beside the title's thread (`LEONIDA_MIPS_RELEASE_BESIDE`,
/// off by default), in the order asked.
mod going {
    use std::sync::{Condvar, Mutex, OnceLock};

    struct Going {
        handles: Vec<u64>,
        /// The thread waits for the next: it is to be woken.
        idle: bool,
    }

    static GOING: Mutex<Going> = Mutex::new(Going { handles: Vec::new(), idle: false });
    static ASKED: Condvar = Condvar::new();

    /// Whether the thread runs: asked for, and started at the first release.
    fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = leonida_core::switch::on("LEONIDA_MIPS_RELEASE_BESIDE")
                && std::thread::Builder::new().name("leonida-mips-release".into()).spawn(serve).is_ok();
            if on {
                tracing::info!("mip handles: released by a thread beside the title's (LEONIDA_MIPS_RELEASE_BESIDE)");
            }
            on
        })
    }

    /// `handle` left to the thread; false: the caller releases it.
    pub(super) fn beside(handle: u64) -> bool {
        if !on() {
            return false;
        }
        let wake = {
            let mut g = GOING.lock().unwrap_or_else(|e| e.into_inner());
            g.handles.push(handle);
            std::mem::take(&mut g.idle)
        };
        if wake {
            ASKED.notify_one();
        }
        true
    }

    fn serve() {
        let mut batch = Vec::new();
        loop {
            {
                let mut g = GOING.lock().unwrap_or_else(|e| e.into_inner());
                while g.handles.is_empty() {
                    g.idle = true;
                    g = ASKED.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                g.idle = false;
                std::mem::swap(&mut g.handles, &mut batch);
            }
            for handle in batch.drain(..) {
                super::release_now(handle);
            }
        }
    }
}

/// [`release`], now.
fn release_now(handle: u64) {
    let gone = with_mips(|m| {
        let pending = match mip_record(m, handle) {
            Ok(r) => r.changes.iter().any(|c| c.open > 0),
            Err(kind) => {
                premise(kind, || format!("release({handle:#x})"));
                return None;
            }
        };
        if pending {
            premise(UNLANDED, || format!("handle {handle:#x} released with reads still to land (dropped as they land)"));
        }
        add(RELEASED, 1);
        if let Ok(r) = record_in(&mut m.slots, handle) {
            let_go(&mut m.store, r);
        }
        take_out(m, handle)
    });
    // Behind the handles' lock, for which the storage workers wait: the record
    // is out, so no change shows anything at the handle again, and its number,
    // generation and all, is no other handle's.
    if let Some(record) = gone {
        crate::texevents::handle_released(handle);
        drop(record);
    }
}

/// The store's textures `r` uses (its found changes', the one it shows) are
/// let go: those no other user holds are kept ([`Store::release`]).
fn let_go(store: &mut Store, r: &Record) {
    for c in r.changes.iter().filter(|c| c.found) {
        if let (Some(name), Some(hosted)) = (c.name, &c.hosted) {
            store.release(name, hosted);
        }
    }
    if let (Some(name), Some((_, _, hosted))) = (r.shown_name, &r.shown) {
        store.release(name, hosted);
    }
}

/// The title's view write for a texture whose memory field is a handle: the
/// arguments of the console's device method 0x230 as the title's view writer
/// built them (`resource` the texture's description, `desc` the view's, with
/// the handle where the address was: words 10 and 11), and the slot. The
/// slot is made at the next submission after the texture's copies; a handle
/// with no texture yet, or not known, gets a null slot.
///
/// # Safety
/// `resource` and `desc` are readable for the call; `slot` is a descriptor
/// slot the title owns, or 0.
pub unsafe extern "system" fn view(resource: *const [u32; 14], desc: *const [u32; 16], slot: u64) {
    if resource.is_null() || desc.is_null() {
        premise(UNKNOWN, || "a view of a handle with no description".into());
        return;
    }
    // SAFETY: the caller's descriptions.
    let (resource, desc) = unsafe { (resource.read_unaligned(), desc.read_unaligned()) };
    view_of(&resource, &desc, slot, false);
}

/// [`view`], also for device method 0x230 called with a handle
/// (`via_device`: a view writer the front end does not replace; counted).
pub(crate) fn view_of(resource: &[u32; 14], desc: &[u32; 16], slot: u64, via_device: bool) {
    let _zone = leonida_tracy::zone_fine!("mips: a view of a handle");
    let handle = u64::from(desc[10]) | u64::from(desc[11]) << 32;
    add(if via_device { VIEWS_DEVICE } else { VIEWS }, 1);
    let first = crate::resource::first_mip(desc);
    // The premises' check alone: the view is written the same whatever it
    // finds. Not made while another thread has the handles, for which the
    // title's thread would wait, twice a texture it swaps.
    with_mips_free(|m| match m.map_or(Err(UNKNOWN), |m| record_ref(m, handle)) {
        Err(kind) => premise(kind, || format!("a view of {handle:#x} at slot {slot:#x}")),
        Ok(r) => {
            if crate::resource::placed_desc_key(resource) != r.key {
                let (texinfo, class) = (r.range.texinfo, r.range.class);
                premise(OTHER_DESC, || {
                    format!(
                        "a view of handle {handle:#x} (texinfo {texinfo:#x}, class {class:#x}) with description \
                         {resource:x?}, not the handle's {:x?}",
                        r.key
                    )
                });
            }
            // Levels below those shown that a change still on its way
            // brings: the title swapped them in before their reads landed.
            if let Some((shown, ..)) = r.shown
                && first < shown
                && r.changes.iter().any(|c| c.first <= first)
            {
                premise(UNLANDED, || {
                    format!("a view of handle {handle:#x} from level {first}, whose reads have not all landed (shown from {shown})")
                });
            }
        }
    });
    if slot != 0 {
        crate::descriptor::write_mip_view(slot, View::Placed(false, *resource, *desc));
    }
}


/// Where a storage request's destination `[at, at + len)` lies.
pub enum Destination {
    /// In title memory (none of this module's).
    Title,
    /// Inside a transient buffer ([`read_into`]): written there, in the
    /// memory the hold keeps until the request has ended ([`landed`]).
    Buffer(Hold),
    /// At a handle, or partly inside a buffer: no memory to write (counted,
    /// said once).
    Refused,
}

/// Where the storage queue writes a request's bytes, asked when the request
/// is enqueued and kept with it to its end (`leonida_hle` dstorage
/// `enqueue_request`, `into_destination`, [`landed`]): from then on the
/// request names the memory, so a buffer's memory is held from then on.
pub fn destination(at: usize, len: usize) -> Destination {
    if is_handle(at as u64) {
        premise(OUTSIDE, || format!("a read names {at:#x}+{len:#x}: a handle, as its destination"));
        return Destination::Refused;
    }
    if let Some(hold) = asked(at, len) {
        return Destination::Buffer(hold);
    }
    if BUFFERS.load(Relaxed) == 0 {
        return Destination::Title;
    }
    let end = at.saturating_add(len);
    let found = with_mips(|m| {
        let before = m.buffers.range(..=at).next_back().filter(|&(&a, b)| a + b.memory.len > at).map(|(&a, _)| a);
        let after = m.buffers.range(at..end).next().is_some_and(|(&a, _)| a > at);
        match (before, after) {
            (Some(a), false) => {
                let b = m.buffers.get(&a)?;
                if end > a + b.memory.len {
                    return None;
                }
                // A hold of no bytes is not counted: [`landed`] returns
                // at once for it (`hold.len == 0`), on the same test.
                if len > 0 {
                    b.memory.unlanded.fetch_add(1, Relaxed);
                }
                Some(Destination::Buffer(Hold {
                    memory: b.memory.clone(),
                    from: at - a,
                    len,
                    brought: AtomicUsize::new(usize::MAX),
                }))
            }
            (None, false) => Some(Destination::Title),
            _ => None,
        }
    });
    found.unwrap_or_else(|| {
        premise(OUTSIDE, || format!("a read into {at:#x}+{len:#x} runs past a mip handle's buffer"));
        Destination::Refused
    })
}

/// Adds `[from, to)` to `landed` (a buffer's pieces landed: disjoint ranges,
/// start to end), joined with those it meets or touches: the bytes it adds
/// to those covered, and whether it meets bytes already landed.
fn cover(landed: &mut BTreeMap<usize, usize>, from: usize, to: usize) -> (usize, bool) {
    let joined: Vec<(usize, usize)> =
        landed.range(..=to).rev().take_while(|&(_, &end)| end >= from).map(|(&s, &e)| (s, e)).collect();
    let (mut start, mut end, mut before, mut twice) = (from, to, 0, false);
    for (s, e) in joined {
        landed.remove(&s);
        twice |= s < to && e > from;
        before += e - s;
        start = start.min(s);
        end = end.max(e);
    }
    landed.insert(start, end);
    (end - start - before, twice)
}

/// Notes in `brought` (a pooled buffer's [`Buffer::brought`]) the bytes a
/// request into `[from, from + len)` brought: its first `n` (`usize::MAX`:
/// all of them).
fn note_brought(brought: &mut BTreeMap<usize, usize>, from: usize, len: usize, n: usize) {
    let n = n.min(len);
    if n > 0 {
        cover(brought, from, from + n);
    }
}

/// Zeroes the bytes of `memory` outside `brought` (disjoint ranges, start to
/// end): those no request brought, which a zeroed buffer held as zeros. A
/// pooled block is not zeroed when taken, and a request zeroing past what it
/// brought could overwrite what another request that overlaps it brought
/// there; this runs once every request into the buffer has landed
/// ([`Memory::unlanded`] at 0, not only every byte covered), so it zeroes
/// only what none wrote and none writes after.
///
/// # Safety
///
/// No request may still write `memory` (every one into it has landed).
unsafe fn zero_unbrought(memory: &Memory, brought: &BTreeMap<usize, usize>) {
    let mut at = 0;
    for (&start, &end) in brought.range(..memory.len) {
        if start > at {
            // SAFETY: `[at, start)` lies in the bytes; the caller's promise.
            unsafe { std::ptr::write_bytes(memory.at.add(at), 0, start - at) };
        }
        at = at.max(end);
    }
    if at < memory.len {
        // SAFETY: as above.
        unsafe { std::ptr::write_bytes(memory.at.add(at), 0, memory.len - at) };
    }
}

/// A storage request into `into` ended, `ok` or failed (`leonida_hle`
/// dstorage, on the worker, before the status entry after it is written).
/// If that lies in a transient buffer, the bytes it names are landed; the
/// buffer whose every byte has then landed is detiled here and its uploads
/// queued, and the changes this completes are completed here. The request's
/// hold on the buffer's memory goes at the end.
pub fn landed(into: Destination, ok: bool) {
    let Destination::Buffer(hold) = into else { return };
    // (Not counted in its buffer's `unlanded` by `destination` either.)
    if hold.len == 0 {
        return;
    }
    // The buffer, once all its bytes have landed, with what its change
    // needs for the detiling (or, a read for the check, the found texture).
    enum Work {
        Change { id: u64, shape: Arc<Shape>, hosted: Arc<Hosted>, new: (u32, u32), cpu: bool, image: Image, origin: (Kind, bool) },
        Check(Box<Check>, Image),
    }
    type Image = Option<(Option<leonida_formats::texture::Layout>, u32)>;
    let complete = with_mips(|m| {
        // The hold keeps the memory, so no other buffer starts at its
        // address: the entry there, if any, is the hold's buffer. None: every
        // byte of it had landed before, all this request's among them.
        let start = hold.memory.at as usize;
        let (from, len) = (hold.from, hold.len);
        let Some(b) = m.buffers.get_mut(&start) else {
            premise(OUTSIDE, || {
                format!("a request of {len:#x} bytes at {from:#x} of a buffer at {start:#x} landed after all its bytes had")
            });
            return None;
        };
        // (Counted by its hold; the lock orders the landings.)
        let unlanded = b.memory.unlanded.fetch_sub(1, Relaxed).saturating_sub(1);
        let size = b.memory.len;
        if from + len > size {
            // (Not by `destination`, which refuses it: its bytes are not
            // counted.)
            let handle = b.handle;
            premise(OUTSIDE, || {
                format!("a request of {len:#x} bytes at {from:#x} of handle {handle:#x}'s buffer of {size:#x} runs past it")
            });
            return None;
        }
        let (added, twice) = cover(&mut b.landed, from, from + len);
        b.covered += added;
        b.failed |= !ok;
        if b.memory.block != 0 {
            note_brought(&mut b.brought, from, len, hold.brought.load(Relaxed));
        }
        if twice {
            let handle = b.handle;
            premise(OUTSIDE, || {
                format!(
                    "a request of {len:#x} bytes at {from:#x} of handle {handle:#x}'s buffer of {size:#x} brings bytes \
                     that had landed (requests that overlap): counted once"
                )
            });
        }
        if b.covered < size || (b.memory.block != 0 && unlanded > 0) {
            return None;
        }
        let mut b = m.buffers.remove(&start)?;
        BUFFERS.fetch_sub(1, Relaxed);
        let handle = b.handle;
        if b.failed {
            premise(UNLANDED, || format!("a read into handle {handle:#x}'s buffer failed: its levels are not uploaded"));
        }
        // A read for the check alone: compared whether the handle lives or
        // not, with no change to wait for it.
        // (The buffer goes out of the lock with or without work: a pooled
        // one's bytes are zeroed there, its memory given back there.)
        if let Some(check) = b.check.take() {
            if b.failed {
                return Some((b, None));
            }
            let image = (check.shifted && check.first > 0).then(|| (shifted_layout(&check.key, check.first), check.first));
            return Some((b, Some(Work::Check(check, image))));
        }
        let Ok(r) = record_in(&mut m.slots, handle) else { return Some((b, None)) };
        let Some(id) = b.change else { return Some((b, None)) };
        let cpu = r.range.cpu_read;
        let origin = (r.range.kind, r.range.shifted);
        let Some(at) = r.changes.iter().position(|c| c.id == id) else { return Some((b, None)) };
        let c = &r.changes[at];
        if let (Some(shape), Some(hosted), false) = (c.shape.clone(), c.hosted.clone(), b.failed) {
            let image = (r.range.shifted && c.first > 0).then(|| (shifted_layout(&r.key, c.first), c.first));
            let new = if crate::perf_flags::mips_repair() {
                read_levels(r, c, &shape, b.offset, b.memory.len)
            } else {
                c.new
            };
            return Some((b, Some(Work::Change { id, shape, hosted, new, cpu, image, origin })));
        }
        // (Nothing to detile: the change goes on without it.)
        r.changes[at].open -= 1;
        advance(&mut m.store, handle, r);
        Some((b, None))
    });
    let Some((b, work)) = complete else { return };
    if b.memory.block != 0 && !b.failed {
        // SAFETY: every request into it has landed (`unlanded` is 0): the
        // bytes are ours to write until they are read below.
        unsafe { zero_unbrought(&b.memory, &b.brought) };
    }
    let Some(work) = work else { return };
    let handle = b.handle;
    let shifted_image = |image: Image| match image {
        Some((Some(layout), first)) => Some((layout, first)),
        Some((None, first)) => {
            premise(PLACE, || {
                format!(
                    "the layout library knows no console layout of handle {handle:#x}'s description shifted to level \
                     {first}: its read is detiled by the full one"
                )
            });
            None
        }
        None => None,
    };
    // SAFETY: every byte of it has landed.
    let bytes = unsafe { b.memory.bytes() };
    let (id, d, shape, new, origin) = match work {
        Work::Check(check, image) => {
            let image = shifted_image(image);
            let d = detile(&check.shape, &check.hosted, check.new, b.offset, bytes, false, image.as_ref(), DETILED_BYTES, true, true);
            // (Its upload is not queued: the found texture stays as it is.)
            compare(&check, handle, &d.hashes);
            return;
        }
        Work::Change { id, shape, hosted, new, cpu, image, origin } => {
            let image = shifted_image(image);
            let d = detile(&shape, &hosted, new, b.offset, bytes, cpu, image.as_ref(), DETILED_BYTES, kept_check(), true);
            // Its texture, made here on the storage worker with no lock held and before its
            // upload is queued: the submission that copies into it finds it made, where making
            // it held the frame's submissions up. The same texture, made once by whoever comes
            // first (`Hosted::texture`); one the host has no memory for is settled as it would
            // be there. Adapted from a GPL-3.0-or-later port (docs/credits.md).
            if d.upload.is_some() && crate::perf_flags::mips_texture_ahead() {
                let _ = hosted.texture(crate::texevents::Maker::Thread);
            }
            (id, d, shape, new, origin)
        }
    };
    if d.misplaced {
        let (offset, size) = (b.offset, b.memory.len);
        premise(PLACE, || {
            format!(
                "a read {offset:#x}+{size:#x} of handle {handle:#x} does not hold whole the levels {}..{} it brings where \
                 the layout puts them (size {:#x}, slice size {:#x}, {} slices, {:?}, thick {}, {} samples): what it \
                 does not hold whole is not uploaded",
                new.0,
                new.1,
                shape.layout().size,
                shape.layout().slice_size,
                shape.layout().slices,
                shape.layout().desc.dimension,
                shape.layout().thick,
                shape.layout().desc.samples,
            )
        });
    }
    // The buffer goes here, its bytes in upload memory: the map's reference
    // to its memory with it, which the memory outlives while a request still
    // holds it.
    drop(b);
    with_mips(|m| {
        let Ok(r) = record_in(&mut m.slots, handle) else { return };
        // Queued under the handles' lock, before a completion it allows.
        if let Some(upload) = d.upload {
            queue([upload]);
        }
        for (slice, image) in d.cpu {
            r.cpu_slices.insert(slice, image);
        }
        if r.range.cpu_read && r.cpu_image.is_none() {
            r.cpu_image = cpu_image_of(r, &shape);
        }
        let Some(c) = r.changes.iter_mut().find(|c| c.id == id) else { return };
        let slices = c.shape.as_deref().map_or(0, piece_slices);
        note_pieces(c, new, slices, d.done);
        c.hashes.extend(d.hashes.into_iter().map(|(piece, hash)| (piece, (hash, origin.0, origin.1))));
        c.open -= 1;
        advance(&mut m.store, handle, r);
    });
}

/// The slices whose pieces a change of `shape` needs: one for a volume.
fn piece_slices(shape: &Shape) -> u32 {
    let layout = shape.layout();
    if layout.desc.dimension == leonida_formats::texture::Dimension::Tex3d { 1 } else { layout.slices }
}

/// The (level, slice) pieces a change has detiled, as one word of level
/// bits per slice instead of a sorted set of pairs: noting a buffer's pieces
/// and counting those still missing at completion touch one word per slice,
/// and nothing is allocated past the first buffer. Adapted from a GPL-3.0
/// port (see docs/credits.md).
#[derive(Default)]
struct LevelBits(Vec<u32>);

impl LevelBits {
    /// Notes the pieces detiled. Only the first `slices` slices are kept: the
    /// others are none the change asks for (see [`Self::missing`]), and a slice
    /// number past them does not grow the list. A level past the word's bits
    /// is in no layout (16 levels at most) and is not noted.
    fn note(&mut self, pieces: impl IntoIterator<Item = (u32, u32)>, slices: u32) {
        for (level, slice) in pieces {
            let (Some(bit), true) = (1u32.checked_shl(level), slice < slices) else { continue };
            let slice = slice as usize;
            if slice >= self.0.len() {
                self.0.resize(slice + 1, 0);
            }
            self.0[slice] |= bit;
        }
    }

    /// How many pieces of levels `[levels.0, levels.1)` over slices
    /// `0..slices` were not noted.
    fn missing(&self, levels: (u32, u32), slices: u32) -> usize {
        let (first, end) = (levels.0, levels.1.max(levels.0));
        let from = |level: u32| u32::MAX.checked_shl(level).unwrap_or(0);
        let mask = from(first) & !from(end);
        let wanted = (end - first) as usize * slices as usize;
        let noted: usize = self.0.iter().take(slices as usize).map(|bits| (bits & mask).count_ones() as usize).sum();
        wanted - noted
    }
}

#[cfg(test)]
mod level_bits_tests {
    use super::LevelBits;
    use std::collections::BTreeSet;

    /// What the set of pairs it replaces counted.
    fn missing_in_set(done: &BTreeSet<(u32, u32)>, levels: (u32, u32), slices: u32) -> usize {
        (levels.0..levels.1).flat_map(|level| (0..slices).map(move |slice| (level, slice))).filter(|p| !done.contains(p)).count()
    }

    #[test]
    fn counts_the_same_missing_pieces_as_the_set_of_pairs() {
        // A fixed sequence, so that a failure repeats.
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n) as u32
        };
        for _ in 0..2_000 {
            let slices: u32 = [1, 2, 6, 7, 64, 2048][next(6) as usize];
            let mips: u32 = 1 + next(16);
            let mut set = BTreeSet::new();
            let mut bits = LevelBits::default();
            for _ in 0..next(6) {
                // A buffer's pieces, some twice, some of slices past the
                // layout's.
                let pieces: Vec<(u32, u32)> = (0..next(40)).map(|_| (next(u64::from(mips)), next(u64::from(slices) + 3))).collect();
                set.extend(pieces.iter().copied());
                bits.note(pieces, slices);
            }
            let first = next(u64::from(mips) + 1);
            let end = first + next(u64::from(mips + 1 - first));
            assert_eq!(bits.missing((first, end), slices), missing_in_set(&set, (first, end), slices));
        }
    }

    #[test]
    fn edges_of_the_level_range() {
        let mut bits = LevelBits::default();
        assert_eq!(bits.missing((0, 0), 4), 0, "no levels: nothing missing");
        assert_eq!(bits.missing((3, 2), 4), 0, "an empty range is not negative");
        bits.note([(15, 0), (15, 1), (31, 0)], 2);
        assert_eq!(bits.missing((15, 16), 2), 0);
        assert_eq!(bits.missing((0, 32), 1), 30, "levels 15 and 31 of slice 0 noted");
        bits.note([(32, 0), (u32::MAX, 0)], 2);
        assert_eq!(bits.missing((0, 32), 1), 30, "a level past the word is not noted");
    }

    #[test]
    fn a_slice_past_the_layout_does_not_grow_the_list() {
        let mut bits = LevelBits::default();
        bits.note([(0, 5), (0, u32::MAX)], 2);
        assert!(bits.0.is_empty());
        bits.note([(1, 1)], 2);
        assert_eq!(bits.0, [0, 2]);
        assert_eq!(bits.missing((0, 2), 2), 3);
    }
}

/// `D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`.
const PLACEMENT: u64 = 512;

/// What a buffer's detiling made.
struct Detiled {
    upload: Option<Op>,
    /// The upload memory's mapping, from the start of its buffer (the
    /// footprints' offsets are from there): null with no upload.
    base: *const u8,
    /// The pieces detiled, (level, slice).
    done: Vec<(u32, u32)>,
    /// A level the change brings lies partly in the buffer, or none whole.
    misplaced: bool,
    /// Level 0's slices as plain images, for [`cpu_image`].
    cpu: Vec<(u32, Vec<u8>)>,
    /// Asked for ([`kept_check`]): a hash of each piece detiled, (level,
    /// slice).
    hashes: Vec<((u32, u32), u64)>,
}

/// A hash of a piece detiled into upload memory at `data` (its footprint's
/// offset from there): the bytes of its rows, not the rows' padding.
///
/// # Safety
/// `data` holds the footprint.
unsafe fn piece_hash(data: *const u8, f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, rows: u32, row_bytes: u64) -> u64 {
    let mut h = blake3::Hasher::new();
    let (rows, pitch) = (rows as usize, f.Footprint.RowPitch as usize);
    for row in 0..f.Footprint.Depth as usize * rows {
        // SAFETY: the caller's.
        h.update(unsafe { std::slice::from_raw_parts(data.add(f.Offset as usize + row * pitch), row_bytes as usize) });
    }
    let bytes = h.finalize();
    u64::from_le_bytes(bytes.as_bytes()[..8].try_into().expect("eight bytes"))
}

/// The console layout of the description `key` shifted to start at level
/// `first`, as the title shifts it (`desc_rewrite_texture_srv_mip_range`
/// 0x144ECC6C6: the width and the height shifted right by `first`, `first`
/// levels fewer).
fn shifted_layout(key: &[u32; 14], first: u32) -> Option<leonida_formats::texture::Layout> {
    let mut k = *key;
    let width = ((u64::from(k[5]) << 32) | u64::from(k[4])) >> (first & 0x3F);
    k[4] = width as u32;
    k[5] = (width >> 32) as u32;
    k[6] >>= first & 0x1F;
    let levels = ((k[7] >> 16) as u16).wrapping_sub(first as u16);
    k[7] = (k[7] & 0xFFFF) | (u32::from(levels) << 16);
    crate::resource::placed_layout(&k)
}

/// Where the layout puts level `level` of slice `slice` in the range's
/// image: `[start, end)`.
fn place(layout: &leonida_formats::texture::Layout, level: u32, slice: u32) -> (u64, u64) {
    let m = &layout.mips[level as usize];
    let start = u64::from(slice) * layout.slice_size + m.offset;
    let extent = match m.tail {
        Some(_) => layout.alignment,
        None => u64::from(m.pitch) * u64::from(m.rows) * u64::from(layout.desc.element_bytes),
    };
    (start, start + extent)
}

/// The subresource of `hosted` (of `shape`) that holds title level `level`
/// of slice `slice`, if it holds it.
fn subresource(shape: &Shape, hosted: &Hosted, level: u32, slice: u32) -> Option<u32> {
    let (base, held) = shape.levels();
    if level < held.max(base) {
        return None;
    }
    let d = hosted.desc();
    let mips = u32::from(d.MipLevels).max(1);
    let slices = if d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(d.DepthOrArraySize).max(1) };
    (level - base < mips && slice < slices).then_some(slice * mips + level - base)
}

/// The footprint of subresource `sub` of a texture of description `d`, its
/// rows, the bytes of a row with no padding, and its bytes.
fn footprint(d: &D3D12_RESOURCE_DESC, sub: u32) -> Option<(D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32, u64, u64)> {
    let host = crate::host::host()?;
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let (mut rows, mut row_bytes, mut bytes) = (0u32, 0u64, 0u64);
    // SAFETY: outputs for one subresource.
    unsafe {
        host.device.GetCopyableFootprints(
            d,
            sub,
            1,
            0,
            Some(&mut footprint),
            Some(&mut rows),
            Some(&mut row_bytes),
            Some(&mut bytes),
        );
    }
    (bytes != u64::MAX && bytes > 0).then_some((footprint, rows, row_bytes, bytes))
}

/// `layout` with the levels `pieces` names of slice `slice` placed where they
/// lie in a buffer that holds the range's image from `offset`, `len` bytes:
/// one slice of the buffer's size, those levels at their offsets in it (the
/// others at 0, never detiled from it). Its detiling of a level reads the
/// level's bytes where the full layout's would read them in the image.
fn relocated(
    layout: &leonida_formats::texture::Layout,
    slice: u32,
    offset: u64,
    len: u64,
    pieces: &[(u32, u32)],
    shift: u32,
) -> leonida_formats::texture::Layout {
    let mut r = layout.clone();
    r.slices = 1;
    r.slice_size = len;
    r.size = len;
    for (level, m) in r.mips.iter_mut().enumerate() {
        m.offset = if pieces.contains(&(level as u32 + shift, slice)) { place(layout, level as u32, slice).0 - offset } else { 0 };
    }
    r
}

/// Level 0 of `part` (slice `part.slice` of `layout`, read from `tiled`)
/// detiled once into a plain image with tight rows, the one the title's CPU
/// reads, and its rows copied into the part's upload memory `upload` at the
/// footprint's pitch: one detiling where there were two of the same bytes.
/// The bytes between rows are not written, as the detiling into the
/// footprint does not write them. `None`, with nothing written, where the
/// footprint's rows are not the image's (a volume, several samples, another
/// row size or count): the caller detiles both as before. Adapted from a
/// GPL-3.0 port (see docs/credits.md).
fn tight_level_zero(
    layout: &leonida_formats::texture::Layout,
    tiled: &[u8],
    part: &crate::texture::Part,
    row_bytes: u64,
    upload: &mut [u8],
) -> Option<Vec<u8>> {
    let m = layout.mips.first()?;
    let f = part.footprint.Footprint;
    let pitch = f.RowPitch as usize;
    let row = m.width as usize * layout.desc.element_bytes as usize;
    if layout.desc.dimension == leonida_formats::texture::Dimension::Tex3d
        || layout.desc.samples != 1
        || f.Depth != 1
        || part.mip != 0
        || part.rows != m.height
        || m.height == 0
        || row == 0
        || row_bytes != row as u64
        || pitch < row
    {
        return None;
    }
    let rows = m.height as usize;
    // The footprint's bytes need not run past its last row's end.
    let span = (rows - 1).checked_mul(pitch)?.checked_add(row)?;
    let upload = upload.get_mut(..span)?;
    let mut image = vec![0u8; row.checked_mul(rows)?];
    let len = image.len();
    layout.detile(tiled, 0, part.slice, &mut image, row, len).ok()?;
    if pitch == row {
        upload.copy_from_slice(&image);
    } else {
        for (out, src) in upload.chunks_mut(pitch).zip(image.chunks_exact(row)) {
            out[..row].copy_from_slice(src);
        }
    }
    Some(image)
}

#[cfg(test)]
mod tight_level_zero_tests {
    use super::*;
    use leonida_formats::texture::{Desc, Dimension, Layout, Swizzle};

    fn layout(dimension: Dimension, block: u32, element_bytes: u32, swizzle: Swizzle) -> Layout {
        Layout::new(&Desc {
            dimension,
            width: 45,
            height: 23,
            depth: 4,
            mips: 3,
            element_bytes,
            block,
            samples: 1,
            swizzle,
        })
        .expect("a layout")
    }

    fn part(slice: u32, rows: u32, pitch: usize) -> crate::texture::Part {
        let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        footprint.Footprint.RowPitch = pitch as u32;
        footprint.Footprint.Depth = 1;
        crate::texture::Part { mip: 0, slice, footprint, rows }
    }

    /// The same bytes as the two detilings it replaces: the footprint's
    /// rows (and nothing between or after them) and the tight image.
    #[test]
    fn matches_the_two_detilings_it_replaces() {
        for swizzle in [Swizzle::SW_64KB_S, Swizzle::LINEAR] {
            for (block, element_bytes) in [(1, 4), (1, 8), (4, 8), (4, 16)] {
                let layout = layout(Dimension::Tex2d, block, element_bytes, swizzle);
                let m = layout.mips[0];
                let row = (m.width * element_bytes) as usize;
                // Distinct bytes in every slice and level.
                let tiled: Vec<u8> = (0..layout.size as usize).map(|i| (i * 7 % 253) as u8).collect();
                for slice in [0, 3] {
                    for pitch in [row, row.next_multiple_of(256)] {
                        let p = part(slice, m.height, pitch);
                        let n = pitch * m.height as usize;
                        let mut old = vec![0xA5u8; n];
                        assert!(crate::texture::detile_into(&layout, &tiled, old.as_mut_ptr(), std::slice::from_ref(&p)));
                        let mut tight = vec![0u8; row * m.height as usize];
                        let len = tight.len();
                        layout.detile(&tiled, 0, slice, &mut tight, row, len).expect("detiled");
                        let mut new = vec![0xA5u8; n];
                        let image = tight_level_zero(&layout, &tiled, &p, row as u64, &mut new).expect("tight rows");
                        assert_eq!(image, tight, "{swizzle:?} {block} {element_bytes} slice {slice} pitch {pitch}");
                        assert_eq!(new, old, "{swizzle:?} {block} {element_bytes} slice {slice} pitch {pitch}");
                    }
                }
            }
        }
    }

    /// A relocated layout (a buffer holding one slice's level 0) gives the
    /// slice's bytes as the full one does.
    #[test]
    fn a_relocated_slice_gives_the_same_image() {
        let layout = layout(Dimension::Tex2d, 4, 16, Swizzle::SW_64KB_S);
        let m = layout.mips[0];
        let row = (m.width * 16) as usize;
        let tiled: Vec<u8> = (0..layout.size as usize).map(|i| (i * 13 % 251) as u8).collect();
        let (start, end) = place(&layout, 0, 2);
        let moved = relocated(&layout, 2, start, end - start, &[(0, 2)], 0);
        let mut whole = vec![0u8; row * m.height as usize];
        let mut cut = whole.clone();
        let full = tight_level_zero(&layout, &tiled, &part(2, m.height, row), row as u64, &mut whole).expect("whole");
        let one = tight_level_zero(&moved, &tiled[start as usize..end as usize], &part(0, m.height, row), row as u64, &mut cut)
            .expect("relocated");
        assert_eq!(full, one);
        assert_eq!(whole, cut);
    }

    /// Where the footprint's rows are not the image's, nothing is written
    /// and the caller detiles as before.
    #[test]
    fn other_rows_are_left_to_the_caller() {
        let flat = layout(Dimension::Tex2d, 1, 4, Swizzle::SW_64KB_S);
        let volume = layout(Dimension::Tex3d, 1, 4, Swizzle::SW_64KB_S);
        let tiled = vec![1u8; flat.size.max(volume.size) as usize];
        let (row, rows) = (45 * 4, 23);
        let pitch = 256;
        let mut upload = vec![0xA5u8; pitch * rows as usize];
        let short = pitch * (rows as usize - 1) + row - 1;
        let mut deep = part(0, rows, pitch);
        deep.footprint.Footprint.Depth = 2;
        let mut level_one = part(0, rows, pitch);
        level_one.mip = 1;
        for (l, tiled, p, row_bytes, len) in [
            (&volume, &tiled[..], part(0, rows, pitch), row as u64, upload.len()),
            (&flat, &tiled[..], deep, row as u64, upload.len()),
            (&flat, &tiled[..], level_one, row as u64, upload.len()),
            (&flat, &tiled[..], part(0, rows - 1, pitch), row as u64, upload.len()),
            (&flat, &tiled[..], part(0, rows, row - 4), row as u64, upload.len()),
            (&flat, &tiled[..], part(0, rows, pitch), row as u64 + 4, upload.len()),
            (&flat, &tiled[..], part(0, rows, pitch), row as u64, short),
            (&flat, &[][..], part(0, rows, pitch), row as u64, upload.len()),
        ] {
            assert!(tight_level_zero(l, tiled, &p, row_bytes, &mut upload[..len]).is_none());
        }
        assert!(upload.iter().all(|&b| b == 0xA5), "nothing written");
    }
}

/// Detiles the levels of `new` whose bytes lie whole in a buffer holding the
/// range's image from `offset` (`bytes`) into upload memory, as uploads into
/// `hosted`, of `shape`. A buffer that holds the whole image is detiled by
/// the layout as it is, whatever its kind (a volume's one level set, read
/// whole). A buffer that holds a part of it is cut by the levels' places,
/// for which the layout's slices must be the title's: one after the other,
/// every level of a slice in it (not 3D, thick or several samples).
///
/// `image`: the layout the range's bytes are in and the title level its
/// level 0 is, where that is not the texture's own ([`Range::shifted`]).
/// The bytes detiled are counted in `count`. With `hashes`, each piece
/// detiled is hashed ([`Detiled::hashes`]). `wait`: the caller is a
/// streaming thread (a dstorage thread's read, [`landed`]), which may wait
/// for an upload arena another thread is making
/// (`crate::texevents::upload_memory`); a loaded handle handed out
/// ([`hand_out_loaded`], the title's thread) does not.
#[allow(clippy::too_many_arguments)]
fn detile(
    shape: &Shape,
    hosted: &Arc<Hosted>,
    new: (u32, u32),
    offset: u64,
    bytes: &[u8],
    cpu: bool,
    image: Option<&(leonida_formats::texture::Layout, u32)>,
    count: usize,
    hashes: bool,
    wait: bool,
) -> Detiled {
    let _zone = leonida_tracy::zone!("mips: detile a read");
    let mut d = Detiled {
        upload: None,
        base: std::ptr::null(),
        done: Vec::new(),
        misplaced: false,
        cpu: Vec::new(),
        hashes: Vec::new(),
    };
    let (layout, shift) = match image {
        Some((layout, shift)) => (layout, *shift),
        None => (shape.layout(), 0),
    };
    let three_d = layout.desc.dimension == leonida_formats::texture::Dimension::Tex3d;
    let len = bytes.len() as u64;
    let end = offset + len;
    let whole = offset == 0 && len >= layout.size;
    if !whole && (layout.thick || three_d || layout.desc.samples != 1) {
        d.misplaced = true;
        return d;
    }
    let slices = if three_d { 1 } else { layout.slices };
    let mut pieces = Vec::new();
    for level in new.0.max(shift)..new.1.min(layout.desc.mips + shift) {
        for slice in 0..slices {
            if whole {
                pieces.push((level, slice));
                continue;
            }
            let (a, b) = place(layout, level - shift, slice);
            if a >= offset && b <= end {
                pieces.push((level, slice));
            } else if a < end && b > offset {
                d.misplaced = true;
            }
        }
    }
    if pieces.is_empty() {
        d.misplaced = true;
        return d;
    }
    // Each piece's footprint in the upload memory, from its start.
    let mut parts = Vec::with_capacity(pieces.len());
    let mut total = 0u64;
    for &(level, slice) in &pieces {
        let Some(sub) = subresource(shape, hosted, level, slice) else {
            d.misplaced = true;
            continue;
        };
        let Some((mut f, rows, row_bytes, n)) = footprint(hosted.desc(), sub) else {
            d.misplaced = true;
            continue;
        };
        total = total.next_multiple_of(PLACEMENT);
        f.Offset = total;
        total += n;
        parts.push((level, slice, sub, f, rows, row_bytes, n));
    }
    if parts.is_empty() {
        return d;
    }
    let Some((buffer, at, data)) = crate::texevents::upload_memory(total, wait) else {
        add(NO_UPLOAD, 1);
        return d;
    };
    let mut copies = Vec::with_capacity(parts.len());
    let slices: BTreeSet<u32> = parts.iter().map(|p| p.1).collect();
    for slice in slices {
        // (The title's slice in the layout as it is; the one slice of a
        // relocated one.)
        // Whole reads already use the full layout. Borrow it instead of
        // cloning its mip metadata once per array/cube slice.
        let relocated_layout;
        let (r, in_layout) = if whole {
            (layout, slice)
        } else {
            relocated_layout = relocated(layout, slice, offset, len, &pieces, shift);
            (&relocated_layout, 0)
        };
        let these: Vec<&(u32, u32, u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32, u64, u64)> =
            parts.iter().filter(|p| p.1 == slice).collect();
        // The title's CPU reads level 0 ([`tight_level_zero`]): detiled once,
        // into its plain image, and its upload copied from there. It is kept
        // only once every other level of the slice is detiled too.
        let mut cpu_image = None;
        let mut detile_parts = Vec::with_capacity(these.len());
        for &&(level, _, _, footprint, rows, row_bytes, n) in &these {
            let part = crate::texture::Part { mip: level - shift, slice: in_layout, footprint, rows };
            if cpu && level == 0 && shift == 0 && cpu_image.is_none() {
                // SAFETY: the upload memory holds `n` bytes at the part's
                // offset, which no other part's footprint meets.
                let upload = unsafe { std::slice::from_raw_parts_mut(data.add(footprint.Offset as usize), n as usize) };
                cpu_image = tight_level_zero(r, bytes, &part, row_bytes, upload);
                if cpu_image.is_some() {
                    continue;
                }
            }
            detile_parts.push(part);
        }
        if !detile_parts.is_empty() && !crate::texture::detile_into(r, bytes, data, &detile_parts) {
            add(NOT_DETILED, 1);
            continue;
        }
        for &&(level, slice, sub, f, rows, row_bytes, _) in &these {
            d.done.push((level, slice));
            if hashes {
                // SAFETY: the upload memory holds the footprint, written by
                // the detiling just now.
                d.hashes.push(((level, slice), unsafe { piece_hash(data, &f, rows, row_bytes) }));
            }
            add(count, u64::from(f.Footprint.RowPitch) * u64::from(rows) * u64::from(f.Footprint.Depth));
            let mut f = f;
            f.Offset += at;
            copies.push((sub, f));
        }
        // The title's CPU reads level 0: a plain image of it, tight rows
        // (detiled on its own where its upload's rows could not be copied
        // from it).
        if let Some(image) = cpu_image {
            d.cpu.push((slice, image));
        } else if cpu && these.iter().any(|p| p.0 == 0) {
            let m = &layout.mips[0];
            let row_bytes = m.width as usize * layout.desc.element_bytes as usize;
            let mut image = vec![0u8; row_bytes * m.height as usize];
            let slice_bytes = image.len();
            if r.detile(bytes, 0, in_layout, &mut image, row_bytes, slice_bytes).is_ok() {
                d.cpu.push((slice, image));
            }
        }
    }
    if !copies.is_empty() {
        d.upload = Some(Op::Upload { into: hosted.clone(), buffer, copies });
        d.base = data.wrapping_sub(at as usize).cast_const();
    }
    d
}

/// The plain image of level 0 of `r` (of `shape`'s layout), once each of its
/// slices was detiled.
fn cpu_image_of(r: &mut Record, shape: &Shape) -> Option<CpuImage> {
    let layout = shape.layout();
    if (r.cpu_slices.len() as u32) < layout.slices {
        return None;
    }
    let m = layout.mips.first()?;
    let slices = std::mem::take(&mut r.cpu_slices);
    let bytes: Vec<u8> = slices.into_values().flatten().collect();
    Some(CpuImage {
        bytes: bytes.into(),
        width: layout.desc.width,
        height: layout.desc.height,
        depth: layout.slices,
        row_bytes: m.width * layout.desc.element_bytes,
        rows: m.height,
    })
}

/// Completes `r`'s changes that are complete, oldest first: each only once
/// the one before it is.
fn advance(store: &mut Store, handle: u64, r: &mut Record) {
    while r.changes.front().is_some_and(|c| c.issued && c.open == 0) {
        let Some(c) = r.changes.pop_front() else { break };
        complete(store, handle, r, c);
    }
}

/// The change `c` of `handle` is complete: the levels it keeps are copied on
/// the card from the texture the handle shows into its own, which the
/// handle shows from now on, and the drain makes the slots showing the
/// handle again after those copies. Its texture enters the store if it
/// holds every piece of its levels; the texture shown before is let go
/// ([`Store::release`]). A change found in the store shows its texture with
/// no copy (module comment, "Kept textures": the order).
fn complete(store: &mut Store, handle: u64, r: &mut Record, c: Change) {
    let (Some(shape), Some(hosted)) = (c.shape, c.hosted) else { return };
    let finer = r.shown.as_ref().is_some_and(|(shown, ..)| c.first < *shown);
    if c.found {
        let Some(name) = c.name else { return };
        // The texture it shows already: the change's hold is let go.
        if r.shown.as_ref().is_some_and(|(_, _, h)| Arc::ptr_eq(h, &hosted)) {
            store.release(name, &hosted);
            return;
        }
        exchange(handle, r, c.first, shape.clone(), hosted.clone(), Vec::new(), finer);
        if let (Some(old_name), Some((_, _, old))) = (r.shown_name, &r.shown) {
            store.release(old_name, old);
        }
        r.shown = Some((c.first, shape, hosted));
        (r.shown_name, r.shown_whole, r.shown_hashes) = (Some(name), true, c.found_hashes);
        return;
    }
    let layout = shape.layout();
    let slices = piece_slices(&shape);
    let missing = c.done.missing((c.new.0, c.new.1.min(layout.desc.mips)), slices);
    if missing > 0 {
        premise(PLACE, || {
            format!(
                "handle {handle:#x}: {missing} of the (level, slice) pieces of levels {}..{} it brings were in no read \
                 whole: not uploaded",
                c.new.0, c.new.1
            )
        });
    }
    // The levels it holds already, with nothing brought: no change.
    if c.new.0 == c.new.1 && r.shown.as_ref().is_some_and(|(first, ..)| *first == c.first) {
        return;
    }
    // Whether it will hold every piece of its levels, and their hashes.
    let mut whole = missing == 0;
    let mut hashes = c.hashes;
    let mut ops = Vec::new();
    let kept: Vec<u32> = (c.first..layout.desc.mips).filter(|l| !(c.new.0..c.new.1).contains(l)).collect();
    if !kept.is_empty() {
        match &r.shown {
            Some((_, old_shape, old)) => {
                whole &= r.shown_whole;
                let mut subresources = Vec::new();
                let mut lacking = 0;
                let mut bytes = 0;
                for &level in &kept {
                    for slice in 0..slices {
                        match (subresource(old_shape, old, level, slice), subresource(&shape, &hosted, level, slice)) {
                            (Some(from), Some(to)) => {
                                subresources.push((from, to));
                                // (The device's answer, asked for the count alone: not where
                                // nothing counts, and the handles' lock is held here.)
                                if cfg!(feature = "diagnostics") {
                                    bytes += footprint(hosted.desc(), to).map_or(0, |f| f.3);
                                }
                                if let Some(&h) = r.shown_hashes.as_ref().and_then(|h| h.get(&(level, slice))) {
                                    hashes.insert((level, slice), h);
                                }
                            }
                            _ => lacking += 1,
                        }
                    }
                }
                if lacking > 0 {
                    whole = false;
                    premise(PLACE, || format!("handle {handle:#x}: {lacking} pieces of the levels it keeps are not in its texture"));
                }
                add(CARD_COPIES, subresources.len() as u64);
                add(CARD_BYTES, bytes);
                if !subresources.is_empty() {
                    ops.push(Op::Copy { from: old.clone(), into: hosted.clone(), subresources });
                }
            }
            None => {
                whole = false;
                premise(PLACE, || {
                    format!("handle {handle:#x} keeps levels {kept:?} it never held (its first change brought none): not uploaded")
                });
            }
        }
    }
    let keep = crate::perf_flags::mips_keep_complete();
    let drop_change;
    (drop_change, whole) = keeps_shown(keep, r.shown.is_some() && r.shown_whole, whole, hosted.unmade());
    if drop_change {
        // The complete texture stays shown, and the source of the levels the next change keeps;
        // this one's texture goes with the change.
        let n = KEPT_COMPLETE.fetch_add(1, Relaxed) + 1;
        if crate::perf_flags::worth_saying(n) {
            tracing::info!(
                handle = format_args!("{handle:#x}"),
                first = c.first,
                missing,
                unmade = hosted.unmade(),
                kept_complete = n,
                "mip handles: an incomplete change of levels did not replace a complete texture; it stays shown \
                 (LEONIDA_MIPS_KEEP_COMPLETE)"
            );
        }
        return;
    }
    exchange(handle, r, c.first, shape.clone(), hosted.clone(), ops, finer);
    let hashes = kept_check().then(|| Arc::new(hashes));
    let indexed = match c.name {
        Some(name) if whole => store.enter(name, r.key, &hosted, hashes.clone()).then_some(name),
        _ => None,
    };
    if let (Some(old_name), Some((_, _, old))) = (r.shown_name, &r.shown) {
        store.release(old_name, old);
    }
    r.shown = Some((c.first, shape, hosted));
    (r.shown_name, r.shown_whole, r.shown_hashes) = (indexed, whole, hashes);
}

/// Whether a completed change of levels is dropped and the texture shown
/// before stays: the one shown holds every piece of its levels
/// (`shown_whole`) and the change's would not (`whole`: a slice not read, a
/// kept level not in the texture before, a texture the host had no memory
/// for). The levels it brought are shown when a later change brings them
/// whole. With the rule (`keep`, `LEONIDA_MIPS_KEEP_COMPLETE`) a texture the
/// host had no memory for (`unmade`) counts as not whole. Gives whether the
/// change is dropped and its `whole` from now on; without the rule, `false`
/// and `whole` untouched: the path before 2.0.5 exactly. Adapted from
/// skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
fn keeps_shown(keep: bool, shown_whole: bool, whole: bool, unmade: bool) -> (bool, bool) {
    if !keep {
        return (false, whole);
    }
    let whole = whole && !unmade;
    (shown_whole && !whole, whole)
}

/// Changes of levels dropped by [`keeps_shown`]: since the start.
static KEPT_COMPLETE: AtomicU64 = AtomicU64::new(0);

#[test]
fn an_incomplete_change_never_replaces_a_complete_texture() {
    // A complete texture shown: only a complete change replaces it.
    assert_eq!(keeps_shown(true, true, false, false), (true, false));
    assert_eq!(keeps_shown(true, true, true, false), (false, true));
    // A texture the host had no memory for is not whole.
    assert_eq!(keeps_shown(true, true, true, true), (true, false));
    // An incomplete one shown (or none yet): the change is shown, whole or not, as before.
    assert_eq!(keeps_shown(true, false, false, false), (false, false));
    assert_eq!(keeps_shown(true, false, true, false), (false, true));
    assert_eq!(keeps_shown(true, false, true, true), (false, false));
}

#[test]
fn without_the_rule_a_change_is_shown_as_before_2_0_5() {
    // `LEONIDA_MIPS_KEEP_COMPLETE=0`: never dropped, and `whole` as the path before computed it
    // (an unmade texture not taken into account), for every case.
    for shown_whole in [false, true] {
        for whole in [false, true] {
            for unmade in [false, true] {
                assert_eq!(keeps_shown(false, shown_whole, whole, unmade), (false, whole));
            }
        }
    }
}

/// `hosted` (of `shape`, from title level `first`) is `handle`'s texture
/// from now on, after `ops`: the registry's entry and the ops under the
/// queue's lock, so a drain takes both or neither (its making of the
/// handle's slots finds the new entry). A texture no drain has sent waits
/// behind the handle's entry until the drain that takes these ops has
/// sent them (`crate::texevents::handle_shows`, `handle_sent`): that drain
/// finds it waiting, as the registry has it before the ops are queued.
/// `finer`: the change only brings finer levels, and may be left for a later
/// drain ([`pace`]) if its texture waits so.
fn exchange(handle: u64, r: &Record, first: u32, shape: Arc<Shape>, hosted: Arc<Hosted>, mut ops: Vec<Op>, finer: bool) {
    ops.push(Op::Shows { handle, hosted: hosted.clone() });
    add(EXCHANGED, 1);
    let mut queued = OPS.lock().unwrap_or_else(|e| e.into_inner());
    let waits = crate::texevents::handle_shows(handle, r.key, first, shape, hosted);
    queued.extend(ops);
    if !(waits && finer) {
        queued.last_goes_now();
    }
}

/// A plain image of a texture's level ([`cpu_image`]: level 0;
/// [`level_image`]: the level asked for): tight rows (of blocks for a
/// block-compressed format), slices in order.
#[derive(Clone, Debug)]
pub struct CpuImage {
    pub bytes: std::sync::Arc<[u8]>,
    /// The level's width and height in texels, and its depth (a volume's)
    /// or slices.
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// The bytes of one row (of blocks) in `bytes`, and the rows of a slice.
    pub row_bytes: u32,
    pub rows: u32,
}

/// The plain image of level 0 kept for a handle handed out with
/// [`Range::cpu_read`]; none while level 0 has not been detiled for it.
pub fn cpu_image(handle: u64) -> Option<CpuImage> {
    with_mips_read(|m| match m.map_or(Err(UNKNOWN), |m| mip_record_ref(m, handle)) {
        Ok(r) => r.cpu_image.clone(),
        Err(kind) => {
            premise(kind, || format!("cpu_image({handle:#x})"));
            None
        }
    })
}

// ---------------------------------------------------------------------------
// Kept textures (module comment).

/// Frames after a drop when its bytes are taken to be free space of the
/// heaps by the allocator's own count: the slots that showed the texture keep it for up to
/// `crate::texevents`' two frames of linger, and its memory goes when the
/// submissions running at the drop have finished (`crate::host::retire`).
const GOING_FRAMES: u64 = 3;

/// A texture of the store.
struct Stored {
    hosted: Arc<Hosted>,
    /// The description it is of: a name found with another is not taken.
    key: [u32; 14],
    /// The handles that show it and the open changes that took it; none:
    /// kept, at `since` in [`Store::kept`], of `bytes`.
    users: u32,
    since: u64,
    bytes: u64,
    /// With [`kept_check`]: its pieces' hashes.
    hashes: Option<Arc<Hashes>>,
    /// With `LEONIDA_VRAM_AGE_TRIM` (`crate::agetrim`): when it was kept,
    /// in milliseconds since the start and the frame; made again after a
    /// drop of that trim's.
    kept_ms: u64,
    kept_frame: u64,
    back: bool,
}

/// Every complete mip texture on the card by its name (module comment,
/// "Kept textures"). Under the handles' lock.
#[derive(Default)]
struct Store {
    by_name: crate::host::FastMap<Name, Stored>,
    /// The kept side, least recently kept first: by when, the name.
    kept: BTreeMap<u64, Name>,
    tick: u64,
    kept_bytes: u64,
    /// Bytes dropped that the system may count still: submissions started
    /// and the frame at the drop, the bytes.
    going: VecDeque<(u64, u64, u64)>,
    /// The frame of the last look at the card's memory ([`Store::trim`]).
    looked: Option<u64>,
    /// The kept-side ceiling at that look (zero without a budget).
    limit: u64,
    /// With `LEONIDA_VRAM_AGE_TRIM`: the textures `crate::agetrim` dropped,
    /// with when; those asked for again since, until made.
    age_dropped: HashMap<Name, u64>,
    age_remade: HashSet<Name>,
}

impl Store {
    /// The texture of `name` for a change of a handle of description `key`
    /// (texinfo `texinfo`, for the premise), now one of its users, with its
    /// hashes; none: not on the card (counted).
    fn find(&mut self, name: Name, key: &[u32; 14], texinfo: usize) -> Option<(Arc<Hosted>, Option<Arc<Hashes>>)> {
        let Some(s) = self.by_name.get_mut(&name) else {
            add(NOT_FOUND, 1);
            if crate::agetrim::on()
                && let Some(at) = self.age_dropped.remove(&name)
            {
                crate::agetrim::remade(crate::agetrim::now_ms().saturating_sub(at));
                if self.age_remade.len() >= crate::agetrim::REMEMBERED {
                    self.age_remade.clear();
                }
                self.age_remade.insert(name);
            }
            return None;
        };
        if s.key != *key {
            let other = s.key;
            premise(KEPT_OTHER_DESC, || {
                format!("{name:?} (texinfo {texinfo:#x}) asked for with description {key:x?}; the store's is of {other:x?}")
            });
            add(NOT_FOUND, 1);
            return None;
        }
        if s.hosted.unmade() {
            add(NOT_FOUND, 1);
            return None;
        }
        if s.users == 0 {
            self.kept.remove(&s.since);
            self.kept_bytes = self.kept_bytes.saturating_sub(s.bytes);
            add(FROM_KEPT, 1);
        } else {
            add(FROM_SHOWN, 1);
        }
        s.users += 1;
        Some((s.hosted.clone(), s.hashes.clone()))
    }

    /// `hosted`, a complete texture of `name` that a handle shows from now
    /// on, made by a change that was not found: the store's, with that
    /// handle its user, unless a texture of the name has users already (it
    /// was read again while another was on its way: shown, not indexed). A
    /// kept one of the name is dropped for it.
    fn enter(&mut self, name: Name, key: [u32; 14], hosted: &Arc<Hosted>, hashes: Option<Arc<Hashes>>) -> bool {
        if let Some(s) = self.by_name.get(&name) {
            if s.users > 0 {
                add(NOT_INDEXED, 1);
                return false;
            }
            self.kept.remove(&s.since);
            self.kept_bytes = self.kept_bytes.saturating_sub(s.bytes);
            add(SUPERSEDED, 1);
        }
        let back = crate::agetrim::on() && self.age_remade.remove(&name);
        self.by_name.insert(
            name,
            Stored { hosted: hosted.clone(), key, users: 1, since: 0, bytes: 0, hashes, kept_ms: 0, kept_frame: 0, back },
        );
        true
    }

    /// One user of `name`'s texture `hosted` lets it go (a handle released,
    /// another texture shown in its place, a found change discarded). With
    /// none left it is kept, if the host made it; else it leaves the store.
    fn release(&mut self, name: Name, hosted: &Arc<Hosted>) {
        let Some(s) = self.by_name.get_mut(&name).filter(|s| Arc::ptr_eq(&s.hosted, hosted)) else { return };
        s.users = s.users.saturating_sub(1);
        if s.users > 0 {
            return;
        }
        let Some(bytes) = s.hosted.bytes() else {
            self.by_name.remove(&name);
            return;
        };
        self.tick += 1;
        (s.since, s.bytes) = (self.tick, bytes);
        if crate::agetrim::on() {
            (s.kept_ms, s.kept_frame) = (crate::agetrim::now_ms(), crate::frame::current());
        }
        self.kept.insert(self.tick, name);
        self.kept_bytes += bytes;
        add(KEPT_ENTERED, 1);
        self.trim();
    }

    /// Drops kept textures, least recently kept first, until the host
    /// textures' heaps have the free space the card's budget asks for
    /// (module comment, "The limit"; the bytes dropped whose textures may
    /// not have gone yet count as free). With no budget reported, nothing
    /// is kept. The card is queried once a frame. The ceiling is enforced
    /// at every keep because a frame can release tens of textures.
    fn trim(&mut self) {
        if self.kept.is_empty() {
            return;
        }
        let frame = crate::frame::current();
        if self.looked == Some(frame) {
            self.trim_to_limit(frame);
            return;
        }
        self.looked = Some(frame);
        let finished = crate::host::finished();
        self.going.retain(|&(started, at, _)| finished < started || frame < at + GOING_FRAMES);
        let Some(f) = crate::cardmem::figures() else {
            premise(KEPT_NO_BUDGET, || {
                "the system reports no budget for the card's memory: nothing is kept, or up to LEONIDA_KEPT_MIPS_MB if set"
                    .into()
            });
            self.limit = kept_limit(None, kept_cap());
            self.trim_to_limit(frame);
            return;
        };
        self.limit = kept_limit(Some(f.target()), kept_cap());
        self.trim_to_limit(frame);
        let going: u64 = self.going.iter().map(|g| g.2).sum();
        let asked = f.used.saturating_add(f.reserve()).saturating_sub(f.target());
        if asked == 0 {
            return;
        }
        let Some([heaps, taken]) = crate::texheap::bytes() else { return };
        let mut short = holes::to_drop([f.used, f.reserve(), f.target()], heaps.saturating_sub(taken), going);
        while short > 0 {
            let Some(bytes) = self.drop_oldest(frame) else { break };
            short = short.saturating_sub(bytes);
        }
    }

    fn trim_to_limit(&mut self, frame: u64) {
        while self.limit == 0 || self.kept_bytes > self.limit {
            if self.drop_oldest(frame).is_none() {
                break;
            }
        }
    }

    /// The least recently kept texture leaves the store (counted): its
    /// bytes, none with nothing kept.
    fn drop_oldest(&mut self, frame: u64) -> Option<u64> {
        let (_, name) = self.kept.pop_first()?;
        self.drop_named(frame, name)
    }

    /// The kept textures `which` picks leave the store (counted as
    /// [`Store::drop_oldest`]'s): how many.
    fn drop_kept_where(&mut self, frame: u64, which: impl Fn(&Stored) -> bool) -> u64 {
        let picked: Vec<u64> = self
            .kept
            .iter()
            .filter(|(_, name)| self.by_name.get(name).is_some_and(|s| s.users == 0 && which(s)))
            .map(|(&since, _)| since)
            .collect();
        let mut dropped = 0;
        for since in picked {
            if let Some(name) = self.kept.remove(&since) {
                dropped += u64::from(self.drop_named(frame, name).is_some());
            }
        }
        dropped
    }

    /// Kept texture `name`, out of [`Store::kept`] already, leaves the store
    /// (counted): its bytes.
    fn drop_named(&mut self, frame: u64, name: Name) -> Option<u64> {
        self.take_named(frame, name).map(|s| s.bytes)
    }

    /// [`Store::drop_named`], the texture handed back for its caller to let
    /// go (out of the handles' lock).
    fn take_named(&mut self, frame: u64, name: Name) -> Option<Stored> {
        let s = self.by_name.remove(&name)?;
        self.kept_bytes = self.kept_bytes.saturating_sub(s.bytes);
        self.going.push_back((crate::host::started(), frame, s.bytes));
        add(DROPPED, 1);
        add(DROPPED_BYTES, s.bytes);
        crate::cardmem::add(crate::cardmem::KEPT_DROPPED, 1);
        crate::cardmem::add(crate::cardmem::KEPT_DROPPED_BYTES, s.bytes);
        Some(s)
    }

    /// The kept textures untouched for `ms` and `frames` at `now`, offered
    /// to `crate::agetrim`; one another holder has (a slot that showed it)
    /// or whose copies have not been sent is offered held.
    fn age_offer(&self, now: (u64, u64), ms: u64, frames: u64, out: &mut Vec<crate::agetrim::Candidate>) {
        for (&since, name) in &self.kept {
            let Some(s) = self.by_name.get(name) else { continue };
            let c = crate::agetrim::Candidate {
                key: since,
                ms: s.kept_ms,
                frame: s.kept_frame,
                bytes: s.bytes,
                held: Arc::strong_count(&s.hosted) > 1 || !s.hosted.filled(),
                back: s.back,
            };
            if s.users == 0 && crate::agetrim::idle(now, &c, ms, frames) {
                out.push(c);
            }
        }
    }

    /// Those of `chosen` still kept as they were offered, with no user and
    /// no other holder ([`crate::agetrim::still_cold`]), leave the store,
    /// counted as every dropped kept texture: they are handed back with
    /// their bytes, for the caller to let go out of the lock.
    fn age_drop(&mut self, chosen: &[crate::agetrim::Candidate]) -> Vec<(Arc<Hosted>, u64)> {
        let frame = crate::frame::current();
        let now = crate::agetrim::now_ms();
        let mut gone = Vec::new();
        for c in chosen {
            let Some(&name) = self.kept.get(&c.key) else { continue };
            let cold = self.by_name.get(&name).is_some_and(|s| {
                crate::agetrim::still_cold(s.users, s.kept_ms, c, Arc::strong_count(&s.hosted) > 1 || !s.hosted.filled())
            });
            if !cold {
                continue;
            }
            self.kept.remove(&c.key);
            if let Some(s) = self.take_named(frame, name) {
                if self.age_dropped.len() >= crate::agetrim::REMEMBERED {
                    self.age_dropped.clear();
                }
                self.age_dropped.insert(name, now);
                gone.push((s.hosted, s.bytes));
            }
        }
        gone
    }
}

/// An explicit launch limit takes precedence over the target-based ceiling,
/// with a budget for the card's memory (`target`) or without one (then
/// nothing is kept unless the limit asks for it).
fn kept_limit(target: Option<u64>, cap: Option<u64>) -> u64 {
    match (cap, target) {
        (Some(cap), _) => cap,
        (None, Some(target)) => (target / 24).clamp(128 << 20, 512 << 20),
        (None, None) => 0,
    }
}

/// `LEONIDA_KEPT_MIPS_MB=<n>`: an optional override of [`kept_limit`], in MiB.
fn kept_cap() -> Option<u64> {
    static CAP: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let cap = parse_kept_cap(std::env::var("LEONIDA_KEPT_MIPS_MB").ok().as_deref());
        if let Some(bytes) = cap {
            tracing::info!(mb = bytes >> 20, "kept mip levels: no more than this kept (LEONIDA_KEPT_MIPS_MB)");
        }
        cap
    })
}

fn parse_kept_cap(value: Option<&str>) -> Option<u64> {
    let mb: u64 = value?.trim().parse().ok()?;
    Some(mb.min(1 << 20) << 20)
}

#[cfg(test)]
mod kept_cap_tests {
    use super::{kept_limit, parse_kept_cap};

    #[test]
    fn the_mip_ceiling_scales_with_the_target_and_honours_explicit_limits() {
        assert_eq!(kept_limit(Some(0), None), 128 << 20);
        assert_eq!(kept_limit(Some(7680 << 20), None), 320 << 20);
        assert_eq!(kept_limit(Some(u64::MAX), None), 512 << 20);
        assert_eq!(kept_limit(Some(7680 << 20), Some(0)), 0);
        assert_eq!(kept_limit(Some(7680 << 20), Some(1024 << 20)), 1024 << 20);
    }

    #[test]
    fn with_no_card_budget_only_an_explicit_limit_keeps_anything() {
        assert_eq!(kept_limit(None, None), 0);
        // LEONIDA_KEPT_MIPS_MB still takes precedence (#2470 item 7).
        assert_eq!(kept_limit(None, Some(256 << 20)), 256 << 20);
        assert_eq!(kept_limit(None, Some(0)), 0);
    }

    #[test]
    fn the_cap_is_megabytes_and_unset_or_unreadable_is_no_cap() {
        assert_eq!(parse_kept_cap(None), None);
        assert_eq!(parse_kept_cap(Some("")), None);
        assert_eq!(parse_kept_cap(Some("lots")), None);
        assert_eq!(parse_kept_cap(Some("-1")), None);
        assert_eq!(parse_kept_cap(Some(" 512 ")), Some(512 << 20));
        assert_eq!(parse_kept_cap(Some("0")), Some(0));
        // Never overflows.
        assert_eq!(parse_kept_cap(Some("18446744073709551615")), Some(1 << 40));
    }
}
/// The bytes of the kept textures (`crate::hostmem`'s line), under the
/// handles' lock; from its copy, with no lock, with
/// `LEONIDA_MIPS_SHARED_READ`.
pub(crate) fn kept_bytes() -> u64 {
    if shared_read() {
        return KEPT_BYTES.load(Relaxed);
    }
    with_mips(|m| m.store.kept_bytes)
}

/// `crate::agetrim`'s offer: the kept textures idle for `ms` and `frames`
/// at `now`; nothing when the handles' lock is held (never waited for).
pub(crate) fn age_trim_offer(now: (u64, u64), ms: u64, frames: u64, out: &mut Vec<crate::agetrim::Candidate>) {
    let Ok(g) = MIPS.try_read() else {
        crate::agetrim::skipped();
        return;
    };
    if let Some(m) = g.as_ref() {
        m.store.age_offer(now, ms, frames, out);
    }
}

/// `crate::agetrim`'s drop of `chosen` (`Store::age_drop`): the textures
/// that left, to be let go by the caller out of the lock; none when the
/// handles' lock is held (never waited for).
pub(crate) fn age_trim_drop(chosen: &[crate::agetrim::Candidate]) -> Vec<(Arc<Hosted>, u64)> {
    let Some(mut g) = whole_if_free() else {
        crate::agetrim::skipped();
        return Vec::new();
    };
    let Some(m) = g.as_mut() else { return Vec::new() };
    let gone = m.store.age_drop(chosen);
    sync_kept_bytes(m);
    gone
}

/// The latest title frame checked by a submission, plus one. Zero means
/// no submission has checked the store yet.
static SUBMISSION_TRIMMED: AtomicU64 = AtomicU64::new(0);

/// Check the store at the first submission of each title frame. New kept
/// textures enforce the same limit in `Store::release`. The caller holds
/// the host submission lock, so repeated submissions take the fast path.
pub(crate) fn submission() {
    crate::agetrim::start();
    crate::texreuse::submission();
    if SUBMISSION_TRIMMED.load(Relaxed) <= crate::frame::current() {
        let wait = !crate::perf_flags::mips_trim_try();
        if !trim_store_for_submission(&MIPS, &SUBMISSION_TRIMMED, wait, crate::frame::current, Store::trim) {
            let n = TRIM_PASSED.fetch_add(1, Relaxed) + 1;
            if crate::perf_flags::worth_saying(n) {
                tracing::info!(
                    passed = n,
                    "mip handles: the store's lock was held, the submission did not wait to trim it; a later one \
                     does (LEONIDA_MIPS_TRIM_TRY)"
                );
            }
        }
    }
    compaction();
}

// Compaction (`LEONIDA_TEX_COMPACT`).
//
// A heap of `crate::texheap`'s goes back to the system only when it is
// empty, and the title's streamed textures come and go a few at a time: a
// drive at 4K output with DLSS on a card of 8 GB held 21 heaps of 64 MB
// with 440 to 500 MB of textures in them, 700 to 900 MB of the card's
// memory free in those heaps while the card was 600 to 700 MB past its
// target (`run-logs/rtA/20261212-051816`, the budget's line). Dropping kept
// textures (`Store::trim`) makes more free space in the heaps, not less
// use.
//
// So, while the card's use with the heaps' reserve is past the target (as
// the trim's ask), the textures shown by mip handles in the heaps that hold
// at most half their size (`crate::texheap::sparse`, the emptiest first)
// are moved into the free space of fuller heaps: a texture like it is
// placed there (`crate::texheap::relocate`, never a new heap), every
// subresource copied on the card into it, and the handles that show it
// exchanged to it as a change's completion exchanges them ([`exchange`]:
// the copy goes ahead of the submission whose drain has it, and the slots
// showing the handles are made again after it). A pass moves only within
// the free space the fuller heaps have (the listing's `room`): none, no
// pass. The kept textures of a heap a texture was moved out of in the pass
// are dropped then (nothing shows them); those of a heap nothing could
// leave stay kept. A heap left empty goes back to the system (D3D12 Memory
// Allocator frees an empty heap while the process is past its budget, or
// when another is empty).
//
// The copy is of the same texture, byte for byte, and what a slot shows
// changes only after it: the picture is the same. What moves: a texture
// whose handles have no change open, that a drain has had, of no loaded
// handle (a title object may hold that one), shown by every user the store
// counts for it under one name. A pass moves at most [`COMPACT_BYTES`] and
// [`COMPACT_TEXTURES`], once a frame, and looks at [`COMPACT_SLOTS`] of the
// handles' slots, going on from there at the next pass.
//
// A pass is in three steps, so that the allocator's and the device's calls
// are not made under the handles' lock: the textures are chosen under it
// ([`choose`]); their new places are made out of it, within the pass's
// bounds, stopping once past [`COMPACT_TIME`] ([`place_moves`]); then, under the lock again and
// never waiting for it, each move is shown only if its texture may still
// move, its handles showing it as when it was chosen with no change opened
// since ([`still_movable`]), and let go otherwise ([`publish_ready`]). A
// pass whose placements find the lock held leaves them for the next
// submission, and no new pass is made until they are published, or let go
// after [`READY_FRAMES`].
// The caller still holds the host's submission lock through the three.
//
// Guarded (`LEONIDA_TEX_COMPACT_GUARDED`, on by default, [`GUARDED_DEFAULT`];
// it turns the compaction on as `LEONIDA_TEX_COMPACT=1` does where that is
// unset, never where it is set to `0`): past the same pressure, a pass runs
// only while the pools' heaps hold at least [`GUARD_FREE_BYTES`] of free
// space (192 MB, whatever the heaps' size), and, while the card's use alone is not past its
// target, a quarter of their bytes free, an eighth on a small card
// ([`guard_lets_from`], `LEONIDA_TEX_COMPACT_FREE_PART`); a pass then moves
// at most [`COMPACT_BYTES`] (a texture that would take it past is passed
// over, its piece's real size checked again once placed),
// [`GUARDED_TEXTURES`], and ends after [`GUARDED_REFUSED`] refusals. Without
// the guard a card of 8 GB that stays past its target may run a pass at
// every frame (a hypothesis, to be measured with the line below).
// With any compaction on, a line every 5 s says what the passes moved and
// what they cost ([`Window`]).

/// The most a pass moves, in bytes and textures, and the refusals (no room
/// in a fuller heap) after which it ends. 8 refusals is the unguarded
/// compaction's bound as it was measured (2.0.4, `LEONIDA_TEX_COMPACT=1`),
/// kept so that its numbers stay comparable; the guarded pass ends after
/// [`GUARDED_REFUSED`].
const COMPACT_BYTES: u64 = 32 << 20;
const COMPACT_TEXTURES: usize = 64;
const COMPACT_REFUSED: u32 = 8;
/// The guarded compaction's most textures a pass, its refusals before it
/// ends, and the free space of the pools' heaps under which no pass runs
/// ([`guard_lets`]). A refusal costs an allocator search that
/// failed, and a texture refused waits [`REFUSED_WAIT_FRAMES`] before it is
/// tried again, so 4 a pass is enough to go past the few that never fit.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), its
/// `COMPACT_MOST_TEXTURES`, `COMPACT_MOST_REFUSED` and `COMPACT_SLACK_BLOCKS`.
const GUARDED_TEXTURES: usize = 48;
const GUARDED_REFUSED: u32 = 4;
/// The free space is in bytes: three heaps of 64 MB, as measured in 2.0.5,
/// whatever `LEONIDA_TEXHEAP_BLOCK_MB` (32 MB by default on a small card,
/// `crate::cardmem::heap_defaults`) makes the heaps; counted in heaps, 32 MB
/// ones would let a pass run with half the room, nearer the unguarded
/// compaction that cost an RTX 4060 its fps.
#[cfg(test)]
const GUARD_FREE_BYTES: u64 = GUARD_FREE_HEAPS * GUARD_HEAP;
/// The heaps of [`GUARD_FREE_BYTES`], and their size. Where
/// `LEONIDA_TEXHEAP_COMPACT_SLACK` says another number of heaps, the guard
/// waits for that many instead ([`guard_free_bytes`]).
const GUARD_FREE_HEAPS: u64 = 3;
/// On a small card ([`crate::cardmem::small_host_card`]), whose target an eighth of
/// the textures' heaps left empty is a good part of the room under: two heaps, and one
/// part in eight. In a drive on an 8 GB card at 1440p the heaps stood at 190 to 300 MB
/// empty of 1,000, held there by the quarter. In the model of `holes`, 27 to 72 MB
/// less for 7 to 14 MB more moved a second, and no texture read again more.
const GUARD_FREE_HEAPS_SMALL: u64 = 2;
const GUARD_PART: u64 = 4;
const GUARD_PART_SMALL: u64 = 8;
const GUARD_HEAP: u64 = 64 << 20;
/// The most heaps `LEONIDA_TEXHEAP_COMPACT_SLACK` takes (1 GB free).
const GUARD_FREE_HEAPS_MOST: u64 = 16;
/// The time after which a pass stops making its textures' new places
/// ([`place_moves`]), on the submitting thread: no new place is begun once
/// it is past (the one being made then finishes), and what was placed is
/// published.
const COMPACT_TIME: std::time::Duration = std::time::Duration::from_millis(1);
/// Whether the guarded compaction runs where `LEONIDA_TEX_COMPACT_GUARDED`
/// is unset. On since 2.0.5: on an RTX 4070 Laptop (8 GB) at 4K output,
/// DLSS Performance, ray tracing, 13.1/13.5 fps off and 18.3/18.6 on (ABBA),
/// the card's use under its budget, the picture the same; at 1440p DLSS
/// Quality 22.0 off and 21.9 on, the card 340 MB lower. Turning it off is
/// `LEONIDA_TEX_COMPACT_GUARDED=0`, and
/// `LEONIDA_TEX_COMPACT=0` keeps every compaction off ([`with_guard`]).
const GUARDED_DEFAULT: bool = true;
/// The most sparse heaps a pass looks at.
const COMPACT_HEAPS: usize = 64;
/// The most handles' slots a pass looks at, under the handles' lock: the
/// next pass goes on from where it stopped ([`slot_window`]).
const COMPACT_SLOTS: usize = 4096;
/// Where the next pass's slots start (under the handles' lock).
static COMPACT_CURSOR: AtomicUsize = AtomicUsize::new(0);

/// The slots a pass looks at of `len`: where they start (`cursor` modulo
/// `len`, so slots that went since are no harm), how many (`n` at most,
/// around the end), and where the next pass starts. A table no longer than
/// a window is looked at whole. Otherwise the next window starts
/// [`window_step`] further on: a step with no common divisor with `len`,
/// so the windows' starts go through every slot over the rounds and two
/// slots less than `n` apart are in one window now and then (with a step
/// of `n`, a `len` that is a multiple of it fixes the windows' bounds, and
/// two handles on either side of one are never looked at together).
fn slot_window(len: usize, cursor: usize, n: usize) -> (usize, usize, usize) {
    if len == 0 {
        return (0, 0, 0);
    }
    let start = cursor % len;
    if n >= len {
        return (start, len, start);
    }
    (start, n, (start + window_step(len, n)) % len)
}

/// The largest step of at most `n` with no common divisor with `len` (1
/// at worst): the windows overlap by `n` less it, a few slots as a rule.
fn window_step(len: usize, n: usize) -> usize {
    fn gcd(mut a: usize, mut b: usize) -> usize {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    }
    (1..=n.max(1)).rev().find(|&s| gcd(s, len) == 1).unwrap_or(1)
}

/// When the compaction runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compact {
    /// Never (the default).
    Off,
    /// While the card's use with the heaps' reserve is past the target.
    Near,
    /// At every frame (to test it on a card with room).
    Always,
}

/// `LEONIDA_TEX_COMPACT`: `1`/`on` (while near the target), `always`, or
/// off (unset, `0`, `off`, any other word); read once.
/// The guarded compaction turns it on as `1` does where it is unset, never
/// where it is set to an off word or one it does not take ([`with_guard`]).
fn compact_mode() -> Compact {
    static MODE: std::sync::OnceLock<Compact> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let raw = std::env::var_os("LEONIDA_TEX_COMPACT");
        // Said for the warning on a word it does not take.
        let _ = leonida_core::switch::word_in(
            "LEONIDA_TEX_COMPACT",
            raw.as_deref(),
            &["0", "off", "false", "no", "1", "on", "true", "yes", "always"],
        );
        let asked = parse_compact(raw.as_deref().map(|v| v.to_string_lossy()).as_deref());
        let mode = with_guard(asked, guarded());
        // The guard's free space read now, so its line (if set) is at the start.
        if mode != Compact::Off && guarded() {
            guard_free_bytes();
        }
        if mode != Compact::Off {
            tracing::info!(
                ?mode,
                guarded = guarded(),
                "streamed textures: the mip handles' textures are moved out of heaps at most half full, so that \
                 those heaps empty and go back (LEONIDA_TEX_COMPACT, LEONIDA_TEX_COMPACT_GUARDED)"
            );
        }
        mode
    })
}

/// `LEONIDA_TEX_COMPACT_GUARDED`: the compaction with the guard and the
/// guarded bound a pass (comment above); [`GUARDED_DEFAULT`] where unset or
/// empty, otherwise as `leonida_core::switch::on` reads a switch (a word
/// of neither kind is on, with its warning); read once.
fn guarded() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let raw = std::env::var_os("LEONIDA_TEX_COMPACT_GUARDED");
        match parse_guarded(raw.as_deref().map(|v| v.to_string_lossy()).as_deref()) {
            // Set: `switch::on`'s reading, and its warning on another word.
            Some(_) => leonida_core::switch::on("LEONIDA_TEX_COMPACT_GUARDED"),
            None => GUARDED_DEFAULT,
        }
    })
}

/// The guarded switch's value: `None` where unset or empty (then
/// [`GUARDED_DEFAULT`]); an off word off; an on word, or any other word, on,
/// as `leonida_core::switch::on` reads it.
fn parse_guarded(value: Option<&str>) -> Option<bool> {
    let said = value.map(str::trim).filter(|w| !w.is_empty())?;
    Some(!matches!(said.to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// The mode `LEONIDA_TEX_COMPACT` asks for (`None`: unset), with the
/// guarded switch: that switch turns an unset compaction on (while near the
/// target); a mode asked stays as asked, an off word too, so that
/// `LEONIDA_TEX_COMPACT=0` turns every compaction off whatever the guarded
/// switch or its default.
fn with_guard(asked: Option<Compact>, guarded: bool) -> Compact {
    match asked {
        Some(mode) => mode,
        None if guarded => Compact::Near,
        None => Compact::Off,
    }
}

/// Whether the compaction is asked for (`LEONIDA_TEX_COMPACT` or
/// `LEONIDA_TEX_COMPACT_GUARDED`): with it off, nothing of it runs nor is
/// counted (the heaps' account included, `crate::texheap`).
pub(crate) fn compaction_on() -> bool {
    compact_mode() != Compact::Off
}

/// The guard of the guarded compaction: whether the pools' heaps, of
/// `pooled` bytes with `taken` of them in pieces, hold free space enough
/// for a pass to be worth it. At least `least` ([`guard_free_bytes`]:
/// [`GUARD_FREE_BYTES`] unless set), whatever the heaps' size, and one
/// part in `part` of the heaps' bytes ([`guard_part`]: a quarter, an eighth on
/// a small card), that not waited for while the card's use is past its target
/// (`card_over`): the streaming thins the textures then.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), its
/// `compaction_wanted`.
fn guard_lets_from(pooled: u64, taken: u64, card_over: bool, least: u64, part: u64) -> bool {
    let free = pooled.saturating_sub(taken);
    free >= least && (card_over || free.saturating_mul(part) >= pooled)
}

/// [`guard_lets_from`] at the defaults of a card that is not small.
#[cfg(test)]
fn guard_lets(pooled: u64, taken: u64, card_over: bool) -> bool {
    guard_lets_from(pooled, taken, card_over, GUARD_FREE_BYTES, GUARD_PART)
}

/// The part of the heaps' bytes the guard waits for: one in this many
/// (`LEONIDA_TEX_COMPACT_FREE_PART`), else [`GUARD_PART_SMALL`] on a small card and
/// [`GUARD_PART`] on others. Read once.
fn guard_part() -> u64 {
    static PART: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *PART.get_or_init(|| {
        let asked = parse_part(std::env::var("LEONIDA_TEX_COMPACT_FREE_PART").ok().as_deref());
        let small = crate::cardmem::small_host_card();
        let part = asked.unwrap_or(if small { GUARD_PART_SMALL } else { GUARD_PART });
        tracing::info!(
            part,
            asked = asked.is_some(),
            small,
            "streamed textures: the guarded compaction runs with one part in this many of their heaps empty \
             (LEONIDA_TEX_COMPACT_FREE_PART)"
        );
        part
    })
}

/// `LEONIDA_TEX_COMPACT_FREE_PART`: a whole number from 2 to 32; `None` for anything else.
fn parse_part(value: Option<&str>) -> Option<u64> {
    value.and_then(|v| v.trim().parse::<u64>().ok()).filter(|n| (2..=32).contains(n))
}

/// The free space under which the guard lets no pass run: the heaps of
/// 64 MB that `LEONIDA_TEXHEAP_COMPACT_SLACK` says ([`parse_slack`]), else
/// [`GUARD_FREE_HEAPS_SMALL`] on a small card and [`GUARD_FREE_BYTES`] on others. Read once; an INFO line says a number
/// other than the default, a WARN line a value it does not take (the
/// default is kept).
fn guard_free_bytes() -> u64 {
    static BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| {
        let raw = std::env::var_os("LEONIDA_TEXHEAP_COMPACT_SLACK");
        let said = raw.as_deref().map(|v| v.to_string_lossy());
        let heaps = parse_slack(said.as_deref());
        let default_heaps = if crate::cardmem::small_host_card() { GUARD_FREE_HEAPS_SMALL } else { GUARD_FREE_HEAPS };
        match heaps {
            Some(n) if n != default_heaps => tracing::info!(
                heaps = n,
                mb = n * (GUARD_HEAP >> 20),
                default_heaps,
                "streamed textures: the guarded compaction waits for this many free heaps of 64 MB \
                 (LEONIDA_TEXHEAP_COMPACT_SLACK)"
            ),
            None if said.as_deref().is_some_and(|v| !v.trim().is_empty()) => tracing::warn!(
                value = %said.as_deref().unwrap_or_default(),
                default_heaps,
                "LEONIDA_TEXHEAP_COMPACT_SLACK takes a whole number of heaps from 1 to {GUARD_FREE_HEAPS_MOST}; \
                 the default is kept"
            ),
            _ => {}
        }
        heaps.unwrap_or(default_heaps) * GUARD_HEAP
    })
}

/// `LEONIDA_TEXHEAP_COMPACT_SLACK`'s heaps: a whole number from 1 to
/// [`GUARD_FREE_HEAPS_MOST`], spaces around it left out; `None` where
/// unset, empty or anything else.
fn parse_slack(value: Option<&str>) -> Option<u64> {
    value
        .map(str::trim)
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|n| (1..=GUARD_FREE_HEAPS_MOST).contains(n))
}

/// Whether the card's use alone is past its target, of its figures
/// `(used, reserve, target)` (none: not past it).
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), its
/// `compaction_pressure`.
fn card_over(figures: Option<(u64, u64, u64)>) -> bool {
    figures.is_some_and(|(used, _, target)| used > target)
}

/// `LEONIDA_TEX_COMPACT`'s value: `None` where unset or empty; an on word
/// `Near`, `always` `Always`; an off word or any other word `Off`, as before
/// the guarded switch (a word it does not take never lets that switch turn
/// the compaction on).
fn parse_compact(value: Option<&str>) -> Option<Compact> {
    let said = value.map(str::trim).filter(|w| !w.is_empty())?;
    Some(match said.to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Compact::Near,
        "always" => Compact::Always,
        _ => Compact::Off,
    })
}

/// Whether a pass runs with the card's figures `(used, reserve, target)`
/// (none: the system reports none).
fn compact_pressed(mode: Compact, figures: Option<(u64, u64, u64)>) -> bool {
    match (mode, figures) {
        (Compact::Off, _) => false,
        (Compact::Always, _) => true,
        (Compact::Near, Some((used, reserve, target))) => used.saturating_add(reserve) > target,
        (Compact::Near, None) => false,
    }
}

/// The frame of the last pass, plus one.
static COMPACT_FRAME: AtomicU64 = AtomicU64::new(0);
/// Since the start: passes, textures moved, their bytes, kept textures
/// dropped from sparse heaps, moves refused for room, passes not made for
/// no free space in fuller heaps, passes the guard held back, placements
/// let go (their texture no longer movable when published, or their piece
/// past the pass's bounds).
static COMPACTED: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// A pass of the compaction, at most once a frame, where its switch and the
/// card's figures ask for one, and the 5 s line ([`Window`]). Never waits
/// for the handles' lock.
fn compaction() {
    let mode = compact_mode();
    if mode == Compact::Off {
        return;
    }
    let start = std::time::Instant::now();
    if crate::perf_flags::tex_compact_thread() {
        // (Where the thread could not be made, no pass is.)
        if publish_ready() && new_frame() {
            compact_soon();
        }
    } else {
        compaction_pass(mode);
    }
    window_tick(mode, start.elapsed());
}

/// Whether no pass was asked for this frame yet; one is now.
fn new_frame() -> bool {
    let next = crate::frame::current() + 1;
    COMPACT_FRAME.swap(next, Relaxed) != next
}

// With `LEONIDA_TEX_COMPACT_THREAD` (on by default) the pass's first two steps, the choice
// and the new places (up to [`COMPACT_TIME`] of allocator and device calls),
// are a thread's of ours, outside the submission lock; a submission asks for
// a pass once a frame and publishes what the last one placed. Nothing of the
// two steps rests on that lock: the choice is made under the handles' lock,
// the placements show nothing, and the publication checks each texture again
// ([`still_movable`]), as it does for placements a held lock left waiting.
// One pass at a time: the thread makes no new one while placements wait.

static COMPACT_DUE: Mutex<bool> = Mutex::new(false);
static COMPACT_TOLD: std::sync::Condvar = std::sync::Condvar::new();

fn compact_soon() {
    static THREAD: std::sync::Once = std::sync::Once::new();
    THREAD.call_once(|| {
        let worker = || {
            crate::host::frame_thread();
            loop {
                let mut due = COMPACT_DUE.lock().unwrap_or_else(|e| e.into_inner());
                while !*due {
                    due = COMPACT_TOLD.wait(due).unwrap_or_else(|e| e.into_inner());
                }
                *due = false;
                drop(due);
                if READY.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
                    compaction_places(compact_mode());
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("leonida-tex-compact".into()).spawn(worker) {
            tracing::warn!(error = %e, "streamed textures: no thread for the compaction, none is made (LEONIDA_TEX_COMPACT_THREAD)");
        }
    });
    *COMPACT_DUE.lock().unwrap_or_else(|e| e.into_inner()) = true;
    COMPACT_TOLD.notify_one();
}

fn compaction_pass(mode: Compact) {
    // A pass's placements that found the handles' lock held go first; while
    // they wait, no new pass places more.
    if !publish_ready() || !new_frame() {
        return;
    }
    if compaction_places(mode) {
        publish_ready();
    }
}

/// A pass's choice and its textures' new places, left in [`READY`] for
/// [`publish_ready`]: whether there are any.
fn compaction_places(mode: Compact) -> bool {
    let figures = crate::cardmem::figures().map(|f| (f.used, f.reserve(), f.target()));
    if !compact_pressed(mode, figures) {
        return false;
    }
    let guarded = guarded();
    if guarded {
        let Some([_, pooled, taken]) = crate::texheap::pools_held() else { return false };
        // (Room asked for something larger, `crate::roomfirst::ask`: down to one heap.)
        let (least, over) = match crate::cardmem::aims_lower() {
            true => (GUARD_HEAP, true),
            false => (guard_free_bytes(), card_over(figures)),
        };
        if !guard_lets_from(pooled, taken, over, least, guard_part()) {
            COMPACTED[6].fetch_add(1, Relaxed);
            return false;
        }
    }
    let (sparse, room) = match read_listing(crate::texheap::sparse(COMPACT_HEAPS)) {
        Listing::NoSparse => return false,
        Listing::NoRoom => {
            COMPACTED[5].fetch_add(1, Relaxed);
            return false;
        }
        Listing::Pass(sparse, room) => (sparse, room),
    };

    let Some(host) = crate::host::host() else { return false };
    let Some(order) = choose(&sparse) else { return false };
    let budget = if guarded { PassBudget::guarded(room) } else { PassBudget::new(room) };
    let placed = place_moves(host, order, budget.within(COMPACT_TIME));
    if placed.is_empty() {
        return false;
    }
    // (Before they are there: a submission that finds them asks their age.)
    READY_FRAME.store(crate::frame::current(), Relaxed);
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    // Only a pass that found it empty ([`publish_ready`] above) gets here.
    debug_assert!(ready.is_empty());
    *ready = placed;
    true
}

/// What the 5 s line of the compaction says, since its last line: the
/// counts of [`COMPACTED`] then, the pools' heaps then (`crate::texheap`
/// `pools_held`), and the time [`compaction`] took on the submitting thread.
struct Window {
    since: std::time::Instant,
    counts: [u64; 8],
    /// `crate::texheap::refused`.
    refused: [u64; 3],
    pools: Option<[u64; 3]>,
    spent: std::time::Duration,
}

impl Window {
    fn now() -> Window {
        Window {
            since: std::time::Instant::now(),
            counts: std::array::from_fn(|i| COMPACTED[i].load(Relaxed)),
            refused: crate::texheap::refused(),
            pools: crate::texheap::pools_held(),
            spent: std::time::Duration::ZERO,
        }
    }
}

/// How often the compaction's line is said, at most.
const WINDOW: std::time::Duration = std::time::Duration::from_secs(5);
static WINDOW_NOW: Mutex<Option<Window>> = Mutex::new(None);

/// Counts `spent` in the window and, past [`WINDOW`], says its line where a
/// texture moved, a kept one was dropped or a placement was let go in it,
/// and starts the next.
fn window_tick(mode: Compact, spent: std::time::Duration) {
    let Ok(mut guard) = WINDOW_NOW.try_lock() else { return };
    let w = guard.get_or_insert_with(Window::now);
    w.spent += spent;
    if w.since.elapsed() < WINDOW {
        return;
    }
    let next = Window::now();
    let delta: [u64; 8] = std::array::from_fn(|i| next.counts[i].saturating_sub(w.counts[i]));
    if delta[1] != 0 || delta[3] != 0 || delta[7] != 0 {
        let why = std::array::from_fn(|i| next.refused[i].saturating_sub(w.refused[i]));
        tracing::info!("{}", window_text(mode, guarded(), w.since.elapsed(), &delta, why, [w.pools, next.pools], w.spent));
    }
    *w = next;
}

/// The text of the compaction's 5 s line: the window's passes and what
/// they moved (`delta`, as [`COMPACTED`]), why moves were refused (`why`,
/// `crate::texheap::refused`), the pools' heaps and their free space at its start
/// and end (`[count, bytes, taken]`), and the time spent.
fn window_text(
    mode: Compact,
    guarded: bool,
    over: std::time::Duration,
    delta: &[u64; 8],
    [no_hole, no_fuller, _]: [u64; 3],
    [before, after]: [Option<[u64; 3]>; 2],
    spent: std::time::Duration,
) -> String {
    let mb = |b: u64| b >> 20;
    let heaps = |p: Option<[u64; 3]>| p.map_or(0, |p| p[0]);
    let free = |p: Option<[u64; 3]>| p.map_or(0, |p| mb(p[1].saturating_sub(p[2])));
    let given = heaps(before).saturating_sub(heaps(after));
    format!(
        "streamed textures: the compaction ({mode:?}{}) over {:.1} s: {} passes, {} textures moved ({} MB), {} kept \
         textures dropped, {} moves refused ({no_hole} with no hole for it in any heap, {no_fuller} with the first in a heap \
         no fuller), {} placements let go, {} passes held by the guard; the pools' heaps {} to {} ({given} given back), {} MB free in them to {} MB; {:.2} ms spent per 5 s",
        if guarded { ", guarded" } else { "" },
        over.as_secs_f64(),
        delta[0],
        delta[1],
        mb(delta[2]),
        delta[3],
        delta[4],
        delta[7],
        delta[6],
        heaps(before),
        heaps(after),
        free(before),
        free(after),
        spent.as_secs_f64() * 1000.0 * WINDOW.as_secs_f64() / over.as_secs_f64().max(WINDOW.as_secs_f64()),
    )
}

/// What the heaps' listing (`crate::texheap::sparse`: the sparse heaps, the
/// free bytes of the fuller ones) leaves a pass to do.
#[derive(Debug, PartialEq, Eq)]
enum Listing {
    /// No sparse heap (or no listing): nothing to empty.
    NoSparse,
    /// Sparse heaps, but no free space in a fuller heap to move into: no
    /// pass (and nothing dropped).
    NoRoom,
    /// A pass over those heaps, with that room.
    Pass(Vec<u64>, u64),
}

fn read_listing(listing: Option<(Vec<u64>, u64)>) -> Listing {
    match listing {
        None => Listing::NoSparse,
        Some((sparse, _)) if sparse.is_empty() => Listing::NoSparse,
        Some((_, 0)) => Listing::NoRoom,
        Some((sparse, room)) => Listing::Pass(sparse, room),
    }
}

/// The slots this pass looks at of `len` ([`slot_window`] from `cursor`):
/// where they start and how many; `cursor` is left where the next pass
/// starts.
fn take_window(cursor: &AtomicUsize, len: usize, n: usize) -> (usize, usize) {
    let (start, count, next) = slot_window(len, cursor.load(Relaxed), n);
    cursor.store(next, Relaxed);
    (start, count)
}

/// How a move of a texture went ([`run_moves`]).
#[derive(Debug, PartialEq, Eq)]
enum Move<P> {
    /// Not tried (not made, a format of several planes, refused lately).
    Skipped,
    /// No place for it in a fuller heap.
    Refused,
    /// Placed, in a piece of these bytes: `P`, its placement.
    Placed(u64, P),
}

/// The moves of a pass, in `order`, within `room` and the caps
/// ([`PassBudget`]): a candidate of no known bytes or larger than what the
/// pass has left is passed over (not tried); `try_move` places one. A
/// piece placed is checked again by its real size and let go (counted in
/// the budget) where it is past what the pass had left. Gives the budget at
/// the end, the candidates placed, with their pieces' bytes and their
/// placements, in order, and the candidates whose piece was let go.
fn run_moves<C, P>(
    order: Vec<C>,
    mut budget: PassBudget,
    bytes_of: impl Fn(&C) -> Option<u64>,
    mut try_move: impl FnMut(&C) -> Move<P>,
) -> (PassBudget, Vec<(C, u64, P)>, Vec<C>) {
    let mut placed = Vec::new();
    let mut let_go = Vec::new();
    for c in order {
        if budget.done() {
            break;
        }
        if !bytes_of(&c).is_some_and(|b| budget.fits(b)) {
            continue;
        }
        match try_move(&c) {
            Move::Skipped => {}
            Move::Refused => budget.refused(),
            Move::Placed(size, _) if !budget.fits(size) => {
                budget.let_go += 1;
                let_go.push(c);
            }
            Move::Placed(size, p) => {
                budget.moved(size);
                placed.push((c, size, p));
            }
        }
    }
    (budget, placed, let_go)
}

/// What a pass may still move: the free bytes of the fuller heaps (the
/// listing's `room`), and the pass's caps ([`COMPACT_BYTES`],
/// [`COMPACT_TEXTURES`], [`COMPACT_REFUSED`]; guarded, [`GUARDED_TEXTURES`],
/// [`GUARDED_REFUSED`] and [`COMPACT_BYTES`] never passed), and the time it
/// has left ([`PassBudget::within`]).
#[derive(Debug)]
struct PassBudget {
    room: u64,
    bytes: u64,
    moved: usize,
    refused: u32,
    most: usize,
    most_refused: u32,
    /// Whether a texture that would take the pass past [`COMPACT_BYTES`] is
    /// passed over (guarded); otherwise the pass ends once past it.
    within_bytes: bool,
    /// When the pass stops trying (none: no bound).
    until: Option<std::time::Instant>,
    /// Pieces placed and let go: past what the pass had left by their real
    /// size.
    let_go: u64,
}

impl PassBudget {
    fn new(room: u64) -> PassBudget {
        PassBudget {
            room,
            bytes: 0,
            moved: 0,
            refused: 0,
            most: COMPACT_TEXTURES,
            most_refused: COMPACT_REFUSED,
            within_bytes: false,
            until: None,
            let_go: 0,
        }
    }

    /// The guarded compaction's pass: at most [`COMPACT_BYTES`] or
    /// [`GUARDED_TEXTURES`], [`GUARDED_REFUSED`] refusals.
    /// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), its `place`.
    fn guarded(room: u64) -> PassBudget {
        PassBudget { most: GUARDED_TEXTURES, most_refused: GUARDED_REFUSED, within_bytes: true, ..PassBudget::new(room) }
    }

    /// The same, with `time` from now to try in.
    fn within(self, time: std::time::Duration) -> PassBudget {
        PassBudget { until: Some(std::time::Instant::now() + time), ..self }
    }

    /// Nothing more to move: no room left, a cap reached, or no time left.
    fn done(&self) -> bool {
        self.room == 0
            || self.moved >= self.most
            || self.bytes >= COMPACT_BYTES
            || self.refused >= self.most_refused
            || self.until.is_some_and(|until| std::time::Instant::now() >= until)
    }

    /// Whether a texture of `bytes` fits in the room left, and, guarded, in
    /// the pass's bytes left (a smaller one after it may still).
    fn fits(&self, bytes: u64) -> bool {
        bytes <= self.room && (!self.within_bytes || bytes <= COMPACT_BYTES.saturating_sub(self.bytes))
    }

    /// A texture of `bytes` moved into a fuller heap.
    fn moved(&mut self, bytes: u64) {
        self.room = self.room.saturating_sub(bytes);
        self.bytes += bytes;
        self.moved += 1;
    }

    /// A move the allocator refused (no place for it in a fuller heap).
    fn refused(&mut self) {
        self.refused += 1;
    }
}

/// Whether a pass drops the kept textures of `heap`: only where a texture
/// was moved out of it in the pass (`moved_from`), so a heap nothing could
/// leave keeps them.
fn drops_kept_of(moved_from: &std::collections::HashSet<u64>, heap: u64) -> bool {
    heap != 0 && moved_from.contains(&heap)
}

/// The subresources of a texture of `desc` with one plane; none for a
/// format of several (depth with stencil, video). `desc` is the texture's
/// as made (`GetDesc`): a description asked with no level count
/// (`MipLevels` 0) has its whole chain there.
fn single_plane_subresources(desc: &D3D12_RESOURCE_DESC) -> Option<u32> {
    use windows::Win32::Graphics::Dxgi::Common::*;
    const PLANES: [DXGI_FORMAT; 13] = [
        DXGI_FORMAT_R32G8X24_TYPELESS,
        DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
        DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        DXGI_FORMAT_X32_TYPELESS_G8X24_UINT,
        DXGI_FORMAT_R24G8_TYPELESS,
        DXGI_FORMAT_D24_UNORM_S8_UINT,
        DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        DXGI_FORMAT_X24_TYPELESS_G8_UINT,
        DXGI_FORMAT_NV12,
        DXGI_FORMAT_P010,
        DXGI_FORMAT_P016,
        DXGI_FORMAT_420_OPAQUE,
        DXGI_FORMAT_NV11,
    ];
    if PLANES.contains(&desc.Format) || desc.SampleDesc.Count != 1 {
        return None;
    }
    let slices = if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(desc.DepthOrArraySize) };
    Some(u32::from(desc.MipLevels.max(1)) * slices)
}

/// A shown texture in a sparse heap and the handles that show it, as a
/// pass chose it ([`choose`]).
struct Moving {
    rank: usize,
    hosted: Arc<Hosted>,
    name: Option<Name>,
    members: Vec<Member>,
}

/// A handle that shows a [`Moving`]'s texture, and its change count then:
/// a change opened since, complete or not, even one that found the same
/// texture again, makes the move stale ([`still_movable`]).
struct Member {
    handle: u64,
    next_change: u64,
}

/// A texture's new place, made out of the handles' lock and not shown yet
/// ([`place_moves`], [`publish_ready`]): the texture it copies and its handles,
/// the new texture, its subresources and its piece's bytes.
struct Placement {
    source: Moving,
    into: Arc<Hosted>,
    count: u32,
    bytes: u64,
}

/// A pass's placements not published yet: the handles' lock was held when
/// they would have been. At most one pass's.
static READY: Mutex<Vec<Placement>> = Mutex::new(Vec::new());
/// The frame [`READY`] was filled at.
static READY_FRAME: AtomicU64 = AtomicU64::new(0);
/// The frames after which placements still waiting are let go
/// ([`ready_expired`]): their new places are free space of fuller heaps
/// held for nothing meanwhile.
const READY_FRAMES: u64 = 120;
/// Since the start: submissions whose publication found the handles' lock
/// held with placements waiting, and placements let go after
/// [`READY_FRAMES`] (counted in [`COMPACTED`]'s placements let go too).
static READY_BUSY: AtomicU64 = AtomicU64::new(0);
static READY_EXPIRED: AtomicU64 = AtomicU64::new(0);

/// Whether placements waiting since frame `since` are let go at `now`.
fn ready_expired(now: u64, since: u64) -> bool {
    now.saturating_sub(since) > READY_FRAMES
}

/// The textures a pass may move, those of the emptiest `sparse` heap
/// first, chosen under the handles' lock (never waited for: none where it
/// is held). A texture is left where a handle of the window that shows it
/// has an open change, is a loaded one (a title object may hold it), has
/// not had a drain yet, or shows it under another name than the others
/// (the store's count of its users would not be its handles'), and where
/// the store counts a user out of the window ([`movable`]).
///
/// [`Hosted::filled`] is enough, not a wait for its copies to have finished
/// on the card: the move's copy goes on the drains' queue ([`OPS`]) after
/// whatever the texture's drains put there, and the host's one queue runs
/// them in that order, so the copy reads the texture as they left it.
/// `filled` never goes back to false once set ([`Hosted::drained`],
/// [`Hosted::set_sent`] only set it), so what was checked here still holds
/// at the publication.
/// Adapted from skuza-oss/vodka v0.7.1, GPL-3.0-or-later.
fn choose(sparse: &[u64]) -> Option<Vec<Moving>> {
    let mut guard = whole_if_free()?;
    let m = guard.as_mut()?;
    COMPACTED[0].fetch_add(1, Relaxed);
    let rank = |heap: u64| if heap == 0 { None } else { sparse.iter().position(|&h| h == heap) };
    let mut moving: HashMap<*const Hosted, Moving> = HashMap::new();
    let mut blocked: std::collections::HashSet<*const Hosted> = std::collections::HashSet::new();
    // A window of the slots, not all of them: the work under the lock is
    // bounded, and the passes after go round. A texture whose other users
    // are out of the window is not movable in this pass (`movable`).
    let (start, count) = take_window(&COMPACT_CURSOR, m.slots.len(), COMPACT_SLOTS);
    for index in (0..count).map(|i| (start + i) % m.slots.len()) {
        let slot = &m.slots[index];
        let Some(r) = slot.record.as_ref() else { continue };
        let Some((_, _, hosted)) = r.shown.as_ref() else { continue };
        let Some(at) = rank(hosted.heap()) else { continue };
        let key = Arc::as_ptr(hosted);
        if !r.changes.is_empty() || r.loaded.is_some() || !hosted.filled() {
            blocked.insert(key);
            continue;
        }
        let g = moving
            .entry(key)
            .or_insert_with(|| Moving { rank: at, hosted: hosted.clone(), name: r.shown_name, members: Vec::new() });
        if g.name != r.shown_name {
            blocked.insert(key);
        }
        g.members.push(Member { handle: handle_of(index as u32, slot.generation), next_change: r.next_change });
    }
    let mut order: Vec<Moving> = moving
        .into_iter()
        .filter(|(key, g)| !blocked.contains(key) && movable(&m.store, g))
        .map(|(_, g)| g)
        .collect();
    drop(guard);
    order.sort_by_key(|g| g.rank);
    Some(order)
}

/// The new places of a pass's textures, in `order`, within `budget`
/// ([`run_moves`]), made out of the handles' lock: each in the free space
/// of a fuller heap of its pool (`crate::texheap::relocate`, never a new
/// heap), a texture refused lately passed over ([`Refusals`]).
/// Adapted from skuza-oss/vodka v0.7.1, GPL-3.0-or-later.
fn place_moves(host: &crate::host::Host, order: Vec<Moving>, budget: PassBudget) -> Vec<Placement> {
    let frame = crate::frame::current();
    let mut refusals = REFUSALS.lock().unwrap_or_else(|e| e.into_inner());
    refusals.expire(frame);
    let (budget, placed, let_go) = run_moves(order, budget, |g| g.hosted.bytes(), |g| {
        let Some(old) = g.hosted.made() else { return Move::Skipped };
        // SAFETY: a plain query on a live resource.
        let made = unsafe { old.GetDesc() };
        let Some(count) = single_plane_subresources(&made) else { return Move::Skipped };
        let key = Arc::as_ptr(&g.hosted) as usize;
        if refusals.waits(key, frame) {
            REFUSED_SKIPS.fetch_add(1, Relaxed);
            return Move::Skipped;
        }
        let Some((texture, size)) = crate::texheap::relocate(host, old) else {
            COMPACTED[4].fetch_add(1, Relaxed);
            refusals.refused(key, frame);
            return Move::Refused;
        };
        Move::Placed(size, (g.hosted.moved(texture, size), count))
    });
    // A piece past the pass's bounds by its real size: the texture waits as
    // a refused one does, so the passes after do not place it again at once.
    for g in &let_go {
        refusals.refused(Arc::as_ptr(&g.hosted) as usize, frame);
    }
    drop(refusals);
    COMPACTED[7].fetch_add(budget.let_go, Relaxed);
    placed.into_iter().map(|(source, bytes, (into, count))| Placement { source, into, count, bytes }).collect()
}

/// Publishes the placements waiting ([`READY`]) under the handles' lock,
/// never waited for: each whose texture may still move ([`still_movable`])
/// is copied into its new place and shown there ([`publish`]), the others
/// are let go, out of the lock (their textures retire, never shown). The
/// kept textures of the heaps a texture left are dropped then. `false`:
/// the lock was held, and the placements wait for the next submission, at
/// most [`READY_FRAMES`]: past that they are let go and a new pass may
/// run (`true`).
/// Adapted from skuza-oss/vodka v0.7.1, GPL-3.0-or-later.
fn publish_ready() -> bool {
    let Ok(mut ready) = READY.try_lock() else { return false };
    if ready.is_empty() {
        return true;
    }
    let Some(mut guard) = whole_if_free() else {
        READY_BUSY.fetch_add(1, Relaxed);
        if !ready_expired(crate::frame::current(), READY_FRAME.load(Relaxed)) {
            return false;
        }
        let expired = std::mem::take(&mut *ready);
        drop(ready);
        READY_EXPIRED.fetch_add(expired.len() as u64, Relaxed);
        COMPACTED[7].fetch_add(expired.len() as u64, Relaxed);
        drop(expired);
        return true;
    };
    let placed = std::mem::take(&mut *ready);
    drop(ready);
    let Some(m) = guard.as_mut() else {
        drop(guard);
        drop(placed);
        return true;
    };
    let frame = crate::frame::current();
    let mut moved_from = std::collections::HashSet::new();
    let (mut moved, mut bytes) = (0u64, 0u64);
    let stale = publish_each(m, placed, |m, p| still_movable(m, &p.source), |m, p| {
        moved += 1;
        bytes += p.bytes;
        moved_from.insert(p.source.hosted.heap());
        p.source.hosted.not_again();
        publish(m, p);
    });
    if !moved_from.is_empty() {
        let dropped = m.store.drop_kept_where(frame, |s| {
            let drops = drops_kept_of(&moved_from, s.hosted.heap());
            if drops {
                s.hosted.not_again();
            }
            drops
        });
        COMPACTED[3].fetch_add(dropped, Relaxed);
    }
    drop(guard);
    COMPACTED[1].fetch_add(moved, Relaxed);
    COMPACTED[2].fetch_add(bytes, Relaxed);
    COMPACTED[7].fetch_add(stale.len() as u64, Relaxed);
    drop(stale);
    true
}

/// Each of `placed` that `still` passes, in order, given to `publish`; the
/// others back, to be let go by the caller.
fn publish_each<S, P>(
    state: &mut S,
    placed: Vec<P>,
    still: impl Fn(&mut S, &P) -> bool,
    mut publish: impl FnMut(&mut S, P),
) -> Vec<P> {
    let mut stale = Vec::new();
    for p in placed {
        if still(state, &p) {
            publish(state, p);
        } else {
            stale.push(p);
        }
    }
    stale
}

/// What the publication finds of a member handle ([`member_still`]).
struct Seen {
    next_change: u64,
    /// It has an open change, or is a loaded one.
    busy: bool,
    name: Option<Name>,
    /// It shows the chosen texture.
    shows: bool,
}

/// Whether a member handle chosen at change count `next_change` for a
/// texture shown under `name` may still have it moved, as found now
/// (`None`: released): no change opened since, none open, not loaded, the
/// same texture under the same name.
fn member_still(next_change: u64, name: Option<Name>, seen: Option<Seen>) -> bool {
    seen.is_some_and(|s| s.next_change == next_change && !s.busy && s.name == name && s.shows)
}

/// Whether `g`'s texture may still move, under the handles' lock: every
/// member as when it was chosen ([`member_still`]) and the store's count of
/// its users still its members' ([`movable`]).
fn still_movable(m: &mut Mips, g: &Moving) -> bool {
    movable(&m.store, g)
        && g.members.iter().all(|member| {
            let seen = record_in(&mut m.slots, member.handle).ok().map(|r| Seen {
                next_change: r.next_change,
                busy: !r.changes.is_empty() || r.loaded.is_some(),
                name: r.shown_name,
                shows: r.shown.as_ref().is_some_and(|(_, _, h)| Arc::ptr_eq(h, &g.hosted)),
            });
            member_still(member.next_change, g.name, seen)
        })
}

/// Shows `p`'s texture in place of its source, under the handles' lock,
/// checked by [`still_movable`]: one copy of every subresource, queued with
/// the first member's exchange, the others following it on the same queue
/// ([`exchange`]), and the store's entry.
fn publish(m: &mut Mips, p: Placement) {
    let Placement { source: g, into, count, .. } = p;
    let mut ops = vec![Op::Copy { from: g.hosted.clone(), into: into.clone(), subresources: (0..count).map(|i| (i, i)).collect() }];
    for member in &g.members {
        let Ok(r) = record_in(&mut m.slots, member.handle) else { continue };
        let Some((first, shape, _)) = r.shown.clone() else { continue };
        exchange(member.handle, r, first, shape.clone(), into.clone(), std::mem::take(&mut ops), false);
        r.shown = Some((first, shape, into.clone()));
    }
    if let Some(s) = g.name.and_then(|name| m.store.by_name.get_mut(&name))
        && Arc::ptr_eq(&s.hosted, &g.hosted)
    {
        s.hosted = into;
    }
}

/// How many frames a texture whose move was refused (no place in a fuller
/// heap of its pool) is passed over by the passes after
/// (`LEONIDA_TEX_COMPACT_SKIP_REFUSED`, on with the compaction; `0` tries it
/// again at every pass, as before).
const REFUSED_WAIT_FRAMES: u64 = 16;

/// The textures refused lately, by their `Hosted`'s address, and the frame
/// from which they are tried again. A pass ends after [`COMPACT_REFUSED`]
/// refusals ([`GUARDED_REFUSED`] guarded): without this, the same few
/// textures that never fit, first in the order (the emptiest heaps), would
/// end every pass before the others are tried. Read and written by a pass's
/// placing only ([`place_moves`], under its own lock); at most
/// [`COMPACT_REFUSED`] added a frame, each gone after
/// [`REFUSED_WAIT_FRAMES`]. An address taken again by another texture
/// meanwhile only waits out the rest of the wait.
/// Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.
#[derive(Default)]
struct Refusals {
    until: HashMap<usize, u64>,
}

impl Refusals {
    /// Forgets the waits that are over at `frame`.
    fn expire(&mut self, frame: u64) {
        self.until.retain(|_, &mut until| until > frame);
    }

    /// Whether the texture `key` still waits at `frame`.
    fn waits(&self, key: usize, frame: u64) -> bool {
        skip_refused() && self.until.get(&key).is_some_and(|&until| until > frame)
    }

    /// The move of `key` refused at `frame`.
    fn refused(&mut self, key: usize, frame: u64) {
        if skip_refused() {
            self.until.insert(key, frame.saturating_add(REFUSED_WAIT_FRAMES));
        }
    }
}

static REFUSALS: std::sync::LazyLock<Mutex<Refusals>> = std::sync::LazyLock::new(Default::default);
/// Since the start: textures passed over as refused lately.
static REFUSED_SKIPS: AtomicU64 = AtomicU64::new(0);

/// `LEONIDA_TEX_COMPACT_SKIP_REFUSED`: on where unset (with the compaction
/// on), `0` turns it off; read once.
fn skip_refused() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let word = leonida_core::switch::word(
            "LEONIDA_TEX_COMPACT_SKIP_REFUSED",
            &["0", "off", "false", "no", "1", "on", "true", "yes"],
        );
        !matches!(word, Some("0" | "off" | "false" | "no"))
    })
}

/// Whether `g`'s texture may move: every user the store counts for it shows
/// it (no open change took it); one the store does not have is shown by one
/// handle.
fn movable(store: &Store, g: &Moving) -> bool {
    match g.name {
        Some(name) => store
            .by_name
            .get(&name)
            .is_some_and(|s| Arc::ptr_eq(&s.hosted, &g.hosted) && s.users as usize == g.members.len()),
        None => g.members.len() == 1,
    }
}

/// The budget's line's part on the registry's textures (how much of them
/// a compaction can move) and on the compaction since the start; empty
/// with it off (the line as before it).
pub(crate) fn compaction_line() -> String {
    let mode = compact_mode();
    if mode == Compact::Off {
        return String::new();
    }
    let mb = |b: u64| b >> 20;
    let [all, all_bytes, handles, handle_bytes] = crate::texevents::alive();
    let c: [u64; 8] = std::array::from_fn(|i| COMPACTED[i].load(Relaxed));
    let mut compaction = format!(
        "the compaction ({mode:?}) since the start: {} passes, {} textures moved ({} MB), {} kept textures \
         dropped from sparse heaps, {} moves refused for room, {} passes not made for no room in fuller heaps, {} \
         placements let go",
        c[0],
        c[1],
        mb(c[2]),
        c[3],
        c[4],
        c[5],
        c[7]
    );
    if guarded() {
        compaction += &format!(", {} passes held by the guard", c[6]);
    }
    format!(
        "; the registry's textures alive {all} ({} MB), of them the mip handles' {handles} ({} MB); {compaction}, {} \
         submissions found the handles' lock held with placements waiting, {} placements let go after {READY_FRAMES} \
         frames waiting, {} textures passed over as refused lately (LEONIDA_TEX_COMPACT_SKIP_REFUSED {})",
        mb(all_bytes),
        mb(handle_bytes),
        READY_BUSY.load(Relaxed),
        READY_EXPIRED.load(Relaxed),
        REFUSED_SKIPS.load(Relaxed),
        if skip_refused() { "on" } else { "off" }
    )
}

#[cfg(test)]
mod refused_tests {
    use super::{REFUSED_WAIT_FRAMES, Refusals, skip_refused};

    /// A texture refused is passed over for [`REFUSED_WAIT_FRAMES`], then
    /// tried again; the others are not held up by it.
    #[test]
    fn a_refused_texture_waits_a_while_and_only_it() {
        if !skip_refused() {
            return; // LEONIDA_TEX_COMPACT_SKIP_REFUSED=0 in the test's environment.
        }
        let mut r = Refusals::default();
        r.refused(1, 100);
        assert!(r.waits(1, 100));
        assert!(r.waits(1, 100 + REFUSED_WAIT_FRAMES - 1));
        assert!(!r.waits(1, 100 + REFUSED_WAIT_FRAMES));
        assert!(!r.waits(2, 100), "another texture is tried");
        r.expire(100 + REFUSED_WAIT_FRAMES - 1);
        assert_eq!(r.until.len(), 1);
        r.expire(100 + REFUSED_WAIT_FRAMES);
        assert!(r.until.is_empty(), "a wait over is forgotten");
        // Refused again: waits again from then.
        r.refused(1, 200);
        assert!(r.waits(1, 200 + REFUSED_WAIT_FRAMES - 1));
    }
}

#[cfg(test)]
mod compact_tests {
    use super::{
        COMPACT_BYTES, COMPACT_REFUSED, COMPACT_TEXTURES, Compact, GUARD_FREE_BYTES, GUARD_FREE_HEAPS_MOST, GUARD_FREE_HEAPS_SMALL, GUARD_HEAP, GUARD_PART_SMALL, GUARDED_DEFAULT, GUARDED_REFUSED,
        GUARDED_TEXTURES, Listing, Move, Name, PassBudget, READY_FRAMES, Seen, card_over, compact_pressed, drops_kept_of, guard_lets, guard_lets_from,
        member_still, parse_compact, parse_guarded, parse_part, parse_slack, publish_each, read_listing, ready_expired, run_moves,
        single_plane_subresources, slot_window, take_window, window_step, window_text, with_guard,
    };
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    #[test]
    fn the_compaction_is_off_unless_asked() {
        assert_eq!(parse_compact(None), None, "unset is not an off word");
        assert_eq!(parse_compact(Some("0")), Some(Compact::Off));
        assert_eq!(parse_compact(Some("off")), Some(Compact::Off));
        assert_eq!(parse_compact(Some("1")), Some(Compact::Near));
        assert_eq!(parse_compact(Some("ON")), Some(Compact::Near));
        assert_eq!(parse_compact(Some("always")), Some(Compact::Always));
        assert_eq!(with_guard(parse_compact(None), false), Compact::Off, "off by default");
        assert_eq!(parse_compact(Some("")), None, "empty is unset");
        assert_eq!(parse_compact(Some(" 1 ")), Some(Compact::Near), "cmd keeps the space");
        // A word it does not take is off, as before the guarded switch,
        // and that switch does not turn it on.
        assert_eq!(parse_compact(Some("maybe")), Some(Compact::Off));
        assert_eq!(with_guard(parse_compact(Some("maybe")), true), Compact::Off);
    }

    #[test]
    fn a_pass_runs_only_past_the_target_with_the_reserve() {
        let mb = |n: u64| n << 20;
        // The 4070 Laptop's line: use 7420, reserve 445, target 6684.
        assert!(compact_pressed(Compact::Near, Some((mb(7420), mb(445), mb(6684)))));
        // Room: use 5000.
        assert!(!compact_pressed(Compact::Near, Some((mb(5000), mb(445), mb(6684)))));
        assert!(!compact_pressed(Compact::Near, None));
        assert!(!compact_pressed(Compact::Off, Some((mb(7420), mb(445), mb(6684)))));
        assert!(compact_pressed(Compact::Always, None));
    }

    #[test]
    fn every_subresource_of_a_one_plane_texture_is_copied() {
        let mut d = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 1024,
            Height: 1024,
            DepthOrArraySize: 6,
            MipLevels: 11,
            Format: DXGI_FORMAT_BC7_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        assert_eq!(single_plane_subresources(&d), Some(66));
        d.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        d.DepthOrArraySize = 32;
        assert_eq!(single_plane_subresources(&d), Some(11));
        d.Format = DXGI_FORMAT_R24G8_TYPELESS;
        assert_eq!(single_plane_subresources(&d), None);
    }

    /// With no free space in the fuller heaps a pass moves nothing; a
    /// texture larger than the room left is passed over for a smaller one,
    /// and each move takes its bytes from the room.
    #[test]
    fn a_pass_moves_only_within_the_room_of_the_fuller_heaps() {
        assert!(PassBudget::new(0).done(), "no room: no pass");
        let mut b = PassBudget::new(3 << 20);
        assert!(!b.done());
        assert!(!b.fits(4 << 20), "larger than the room");
        assert!(b.fits(2 << 20));
        b.moved(2 << 20);
        assert!(!b.fits(2 << 20), "the room left is 1 MB");
        assert!(b.fits(1 << 20));
        b.moved(1 << 20);
        assert!(b.done(), "the room is used up");
        // The caps.
        let mut b = PassBudget::new(u64::MAX);
        b.moved(COMPACT_BYTES);
        assert!(b.done());
        let mut b = PassBudget::new(u64::MAX);
        (0..COMPACT_TEXTURES).for_each(|_| b.moved(1));
        assert!(b.done());
        let mut b = PassBudget::new(u64::MAX);
        (0..COMPACT_REFUSED).for_each(|_| b.refused());
        assert!(b.done());
    }

    /// The kept textures of a sparse heap are dropped only where a texture
    /// was moved out of it in the pass: with no move (no room, or every move
    /// refused), none is.
    #[test]
    fn kept_textures_go_only_from_a_heap_a_texture_left() {
        let none = std::collections::HashSet::new();
        assert!(!drops_kept_of(&none, 0x1000));
        let moved: std::collections::HashSet<u64> = [0x1000].into();
        assert!(drops_kept_of(&moved, 0x1000));
        assert!(!drops_kept_of(&moved, 0x2000), "a sparse heap nothing left");
        assert!(!drops_kept_of(&moved, 0), "a texture of no pool's heap");
    }

    /// A pass looks at a bounded window of the slots, and the passes after
    /// go on from where it stopped: every slot is looked at once per round,
    /// none twice in a pass, and a shorter table (slots gone) is no harm.
    #[test]
    fn the_passes_go_round_the_slots_a_window_at_a_time() {
        assert_eq!(slot_window(0, 7, 4), (0, 0, 0));
        assert_eq!(slot_window(3, 0, 4), (0, 3, 0), "fewer slots than a window: each once");
        assert_eq!(slot_window(4, 1, 4), (1, 4, 1), "as many slots as a window: each once");
        // 10 and 4 share 2: the step is 3.
        assert_eq!(slot_window(10, 12, 4), (2, 4, 5), "a cursor past a shorter table");
        let (len, n) = (10_000usize, 4096usize);
        let step = window_step(len, n);
        assert!(step > n - 8 && step <= n, "a few slots of overlap: {step}");
        let mut seen = vec![0u32; len];
        let mut cursor = 0;
        for _ in 0..3 {
            let (start, count, next) = slot_window(len, cursor, n);
            assert_eq!(count, n, "bounded");
            assert_eq!(next, (start + step) % len, "the next pass goes on from there");
            for i in 0..count {
                seen[(start + i) % len] += 1;
            }
            cursor = next;
        }
        assert!(seen.iter().all(|&c| c >= 1), "every slot looked at in a round");
    }

    /// Two slots less than a window apart are in one window now and then,
    /// whatever the table's length: with a step of a whole window, a length
    /// that is a multiple of it (8192 slots, windows of 4096) fixes the
    /// windows at 0..4096 and 4096..8192, and slots 4095 and 4096 are never
    /// looked at together.
    #[test]
    fn no_two_near_slots_are_kept_apart_for_good() {
        let n = 4096usize;
        for len in [8192usize, 3 * 4096, 2 * 4095, 4096 * 4 + 2, 10_007] {
            assert_eq!(
                (1..len).filter(|&d| len % d == 0 && window_step(len, n) % d == 0).count(),
                1,
                "len {len}: the step shares no divisor with it"
            );
            // Pairs across where windows of a whole step would end, and a
            // pair around the table's end.
            let pairs: Vec<(usize, usize)> =
                (1..len.div_ceil(n)).map(|k| (k * n - 1, k * n)).chain([(len - 2, 1)]).collect();
            for (a, b) in pairs {
                let together = |start: usize, count: usize| {
                    let at = |slot: usize| (slot + len - start) % len < count;
                    at(a) && at(b)
                };
                let mut cursor = 0;
                let mut met = false;
                for _ in 0..len {
                    let (start, count, next) = slot_window(len, cursor, n);
                    if together(start, count) {
                        met = true;
                        break;
                    }
                    cursor = next;
                }
                assert!(met, "len {len}: slots {a} and {b} never in one window");
            }
        }
    }

    /// The heaps' listing: no sparse heap, no pass; sparse heaps with no
    /// room in a fuller one, no pass either (counted apart); otherwise a
    /// pass with that room.
    #[test]
    fn a_pass_is_made_only_with_sparse_heaps_and_room() {
        assert_eq!(read_listing(None), Listing::NoSparse);
        assert_eq!(read_listing(Some((vec![], 1 << 20))), Listing::NoSparse);
        assert_eq!(read_listing(Some((vec![0x1000], 0))), Listing::NoRoom);
        assert_eq!(read_listing(Some((vec![0x1000, 0x2000], 5 << 20))), Listing::Pass(vec![0x1000, 0x2000], 5 << 20));
    }

    /// Each pass takes its window from the cursor and leaves the cursor
    /// where the next one starts: two passes look at two windows.
    #[test]
    fn each_pass_leaves_the_cursor_for_the_next() {
        let cursor = std::sync::atomic::AtomicUsize::new(0);
        let (len, n) = (10_000usize, 4096usize);
        let step = window_step(len, n);
        assert_eq!(take_window(&cursor, len, n), (0, n));
        assert_eq!(take_window(&cursor, len, n), (step, n), "the second pass goes on from the first");
        assert_eq!(cursor.load(std::sync::atomic::Ordering::Relaxed), 2 * step % len);
    }

    /// A candidate of a pass ([`run_moves`]): its bytes (none: not made),
    /// its heap, and how its move goes.
    struct Candidate {
        name: &'static str,
        bytes: Option<u64>,
        heap: u64,
        outcome: fn(u64) -> Move<()>,
    }

    /// A move placed in a piece of `bytes`.
    fn moved(bytes: u64) -> Move<()> {
        Move::Placed(bytes, ())
    }

    fn pass(order: Vec<Candidate>, room: u64) -> (Vec<&'static str>, super::PassBudget, Vec<u64>) {
        pass_with(order, PassBudget::new(room))
    }

    fn pass_with(order: Vec<Candidate>, budget: PassBudget) -> (Vec<&'static str>, super::PassBudget, Vec<u64>) {
        let mut tried = Vec::new();
        let (budget, placed, _) = run_moves(order, budget, |c| c.bytes, |c| {
            tried.push(c.name);
            (c.outcome)(c.bytes.unwrap_or(0))
        });
        let mut from: Vec<u64> = placed.iter().map(|(c, _, _)| c.heap).collect();
        from.sort_unstable();
        from.dedup();
        (tried, budget, from)
    }

    /// The moves of a pass: a texture larger than the room left is not
    /// tried and a smaller one after it is; a texture not made is not
    /// tried; the heaps a texture moved out of are the ones whose kept
    /// textures go (a refused or skipped move counts none); the room and the
    /// refusals end the pass.
    #[test]
    fn a_pass_tries_what_fits_and_names_the_heaps_left() {
        let mb = |n: u64| n << 20;
        let order = vec![
            Candidate { name: "too large", bytes: Some(mb(4)), heap: 0x1000, outcome: moved },
            Candidate { name: "not made", bytes: None, heap: 0x1000, outcome: moved },
            Candidate { name: "moved", bytes: Some(mb(2)), heap: 0x2000, outcome: moved },
            Candidate { name: "refused", bytes: Some(mb(1)), heap: 0x3000, outcome: |_| Move::Refused },
            Candidate { name: "skipped", bytes: Some(mb(1)), heap: 0x4000, outcome: |_| Move::Skipped },
            Candidate { name: "last", bytes: Some(mb(1)), heap: 0x5000, outcome: moved },
        ];
        let (tried, budget, from) = pass(order, mb(3));
        assert_eq!(tried, ["moved", "refused", "skipped", "last"]);
        assert_eq!(from, [0x2000, 0x5000], "the heaps a texture left");
        assert_eq!((budget.moved, budget.bytes, budget.refused), (2, mb(3), 1));
        // The room used up: nothing after is tried.
        let order = vec![
            Candidate { name: "first", bytes: Some(mb(3)), heap: 0x1000, outcome: moved },
            Candidate { name: "after", bytes: Some(mb(1)), heap: 0x2000, outcome: moved },
        ];
        assert_eq!(pass(order, mb(3)).0, ["first"]);
        // No room: nothing tried, no heap left.
        let order = vec![Candidate { name: "any", bytes: Some(1), heap: 0x1000, outcome: moved }];
        let (tried, _, from) = pass(order, 0);
        assert!(tried.is_empty() && from.is_empty());
        // Refusals end the pass.
        let order = (0..2 * super::COMPACT_REFUSED)
            .map(|_| Candidate { name: "refused", bytes: Some(1), heap: 0x1000, outcome: |_| Move::Refused })
            .collect();
        assert_eq!(pass(order, mb(64)).0.len(), super::COMPACT_REFUSED as usize);
    }

    /// The guarded switch turns an unset or off compaction on, near the
    /// target; a mode asked stays; without it nothing changes.
    #[test]
    fn the_guarded_switch_turns_the_compaction_on_near_the_target() {
        assert_eq!(with_guard(None, false), Compact::Off);
        assert_eq!(with_guard(None, true), Compact::Near);
        assert_eq!(with_guard(Some(Compact::Near), true), Compact::Near);
        assert_eq!(with_guard(Some(Compact::Always), true), Compact::Always);
        assert_eq!(with_guard(Some(Compact::Near), false), Compact::Near);
    }

    /// `LEONIDA_TEX_COMPACT=0` turns every compaction off, the guarded one
    /// too, whether the guarded switch is said or comes from its default,
    /// and would still were that default on.
    #[test]
    fn an_off_word_turns_every_compaction_off() {
        let guarded_of = |v: Option<&str>| parse_guarded(v).unwrap_or(GUARDED_DEFAULT);
        for off in ["0", "off", "false", "no"] {
            for guarded in [false, true, guarded_of(None), guarded_of(Some("1"))] {
                assert_eq!(with_guard(parse_compact(Some(off)), guarded), Compact::Off, "{off} {guarded}");
            }
        }
        // The guarded switch: as `switch::on` reads it where set, its
        // default where unset or empty.
        assert_eq!(parse_guarded(None), None);
        assert_eq!(parse_guarded(Some(" ")), None);
        assert_eq!(guarded_of(None), GUARDED_DEFAULT);
        for on in ["1", "on", "true", "yes", "ON", "maybe"] {
            assert_eq!(parse_guarded(Some(on)), Some(true), "{on}");
        }
        for off in ["0", "off", "false", "no", "Off "] {
            assert_eq!(parse_guarded(Some(off)), Some(false), "{off}");
        }
        // Unset compaction and the guarded switch on (said, or one day its
        // default): the guarded compaction, near the target.
        assert_eq!(with_guard(parse_compact(None), guarded_of(Some("1"))), Compact::Near);
        assert_eq!(with_guard(parse_compact(None), guarded_of(None)), if GUARDED_DEFAULT { Compact::Near } else { Compact::Off });
    }

    /// The guard: no pass while the pools' heaps hold less than three heaps'
    /// worth of free space, whatever the card; past it, a quarter of their
    /// bytes free is asked for until the card's use alone is past its
    /// target.
    #[test]
    fn the_guard_holds_a_pass_under_three_free_heaps() {
        let b = 64u64 << 20;
        // Under three heaps free: never, card over its target or not.
        for over in [false, true] {
            assert!(!guard_lets(21 * b, 19 * b, over), "2 heaps free");
            assert!(!guard_lets(21 * b, 18 * b + 1, over), "a byte short of 3");
            assert!(!guard_lets(3 * b - 1, 0, over), "a byte short of 3, all free");
        }
        // Three heaps free of 21 (a seventh): only with the card over.
        assert!(!guard_lets(21 * b, 18 * b, false));
        assert!(guard_lets(21 * b, 18 * b, true));
        // A quarter free: with or without.
        assert!(guard_lets(20 * b, 15 * b, false));
        assert!(guard_lets(20 * b, 15 * b, true));
        // The 4K drive on 8 GB: 1344 MB of heaps, 476 MB taken.
        assert!(guard_lets(1344 << 20, 476 << 20, false));
        // No heaps.
        assert!(!guard_lets(0, 0, true));
    }

    /// `LEONIDA_TEXHEAP_COMPACT_SLACK`: a whole number of 64 MB heaps from 1
    /// to 16, anything else the default (192 MB); with 2, a pass may run
    /// where 2 heaps are free and not under them.
    #[test]
    fn the_guards_free_heaps_can_be_set() {
        assert_eq!(parse_slack(None), None);
        assert_eq!(parse_slack(Some("")), None);
        assert_eq!(parse_slack(Some("  ")), None);
        assert_eq!(parse_slack(Some("2")), Some(2));
        assert_eq!(parse_slack(Some(" 3 ")), Some(3));
        assert_eq!(parse_slack(Some("16")), Some(GUARD_FREE_HEAPS_MOST));
        for bad in ["0", "17", "-1", "2.5", "two", "1e2"] {
            assert_eq!(parse_slack(Some(bad)), None, "{bad}");
        }
        assert_eq!(GUARD_HEAP, 64 << 20);
        let b = GUARD_HEAP;
        let two = 2 * GUARD_HEAP;
        for over in [false, true] {
            assert!(guard_lets_from(8 * b, 6 * b, over, two, 4), "2 heaps free of 8, a quarter");
            assert!(!guard_lets_from(8 * b, 6 * b + 1, over, two, 4), "a byte short of 2");
            assert!(!guard_lets(8 * b, 6 * b, over), "the default waits for 3");
        }
        assert!(!guard_lets_from(21 * b, 19 * b, false, two, 4), "2 of 21: the quarter still asked");
        assert!(guard_lets_from(21 * b, 19 * b, true, two, 4), "2 of 21 with the card over");
        // A small card's defaults: two heaps, an eighth.
        let small = |pooled: u64, taken: u64| guard_lets_from(pooled, taken, false, GUARD_FREE_HEAPS_SMALL * b, GUARD_PART_SMALL);
        assert!(small(16 * b, 14 * b) && !small(17 * b, 15 * b) && small(8 * b, 6 * b) && !small(8 * b, 6 * b + 1));
        let parts = [None, Some("8"), Some(" 4 "), Some("1"), Some("33"), Some("x")].map(parse_part);
        assert_eq!(parts, [None, Some(8), Some(4), None, None, None]);
        // The default is the same rule as before.
        for (pooled, taken, over) in [(21 * b, 18 * b, true), (21 * b, 18 * b, false), (20 * b, 15 * b, false), (0, 0, true)] {
            assert_eq!(guard_lets_from(pooled, taken, over, GUARD_FREE_BYTES, 4), guard_lets(pooled, taken, over));
        }
    }

    /// The guard is 192 MB free whatever the heaps' size: with heaps of
    /// 32 MB (a small card's default) it asks six of them, not three.
    #[test]
    fn the_guard_is_192_mb_free_whatever_the_heaps() {
        assert_eq!(GUARD_FREE_BYTES, 192 << 20);
        let b = 32u64 << 20;
        for over in [false, true] {
            assert!(!guard_lets(12 * b, 9 * b, over), "3 heaps of 32 MB, 96 MB free");
            assert!(!guard_lets(12 * b, 6 * b + 1, over), "a byte short of 192 MB");
        }
        assert!(guard_lets(12 * b, 6 * b, true), "6 heaps of 32 MB, 192 MB free");
        assert!(guard_lets(24 * b, 18 * b, false), "192 MB free, a quarter");
        assert!(!guard_lets(42 * b, 36 * b, false), "192 MB free, not a quarter");
    }

    /// The pressure: a pass is looked at past the target with the reserve
    /// (as without the guard); the guard waives the quarter only while the
    /// use alone is past the target.
    #[test]
    fn the_guard_waives_the_quarter_only_past_the_target() {
        let mb = |n: u64| n << 20;
        // The 4070 Laptop's line: use 7420, reserve 445, target 6684.
        let over = Some((mb(7420), mb(445), mb(6684)));
        assert!(compact_pressed(Compact::Near, over) && card_over(over));
        // Past the target with the reserve, not alone: looked at, the
        // quarter asked for.
        let near = Some((mb(6500), mb(445), mb(6684)));
        assert!(compact_pressed(Compact::Near, near) && !card_over(near));
        let b = mb(64);
        assert!(!guard_lets(21 * b, 17 * b, card_over(near)), "4 of 21 heaps free, not a quarter");
        assert!(guard_lets(21 * b, 17 * b, card_over(over)));
        // Room: no pass looked at.
        let room = Some((mb(5000), mb(445), mb(6684)));
        assert!(!compact_pressed(Compact::Near, room) && !card_over(room));
        assert!(!card_over(None));
        assert!(!card_over(Some((mb(6684), 0, mb(6684)))), "at the target is not past it");
    }

    /// The guarded pass: at most 48 textures and 32 MB, a texture that would
    /// take it past 32 MB passed over for a smaller one; the bytes never pass
    /// 32 MB. Without the guard the caps stay 64 textures, and the pass ends
    /// once past 32 MB.
    #[test]
    fn a_guarded_pass_moves_at_most_32_mb_or_48_textures() {
        let mb = |n: u64| n << 20;
        let many = |n: usize, bytes: u64| -> Vec<Candidate> {
            (0..n).map(|_| Candidate { name: "t", bytes: Some(bytes), heap: 0x1000, outcome: moved }).collect()
        };
        // Small textures: 48, not 64.
        let (tried, budget, _) = pass_with(many(100, 64 << 10), PassBudget::guarded(u64::MAX));
        assert_eq!((tried.len(), budget.moved), (GUARDED_TEXTURES, 48));
        let (_, budget, _) = pass_with(many(100, 64 << 10), PassBudget::new(u64::MAX));
        assert_eq!(budget.moved, COMPACT_TEXTURES);
        // 1 MB textures: 32 of them, 32 MB.
        let (_, budget, _) = pass_with(many(100, mb(1)), PassBudget::guarded(u64::MAX));
        assert_eq!((budget.moved, budget.bytes), (32, COMPACT_BYTES));
        // 10 MB then 30 MB then 2 MB: the 30 MB is passed over (40 > 32).
        let order = vec![
            Candidate { name: "10", bytes: Some(mb(10)), heap: 0x1000, outcome: moved },
            Candidate { name: "30", bytes: Some(mb(30)), heap: 0x1000, outcome: moved },
            Candidate { name: "2", bytes: Some(mb(2)), heap: 0x1000, outcome: moved },
            Candidate { name: "21", bytes: Some(mb(21)), heap: 0x1000, outcome: moved },
        ];
        let (tried, budget, _) = pass_with(order, PassBudget::guarded(u64::MAX));
        assert_eq!(tried, ["10", "2"], "never past 32 MB");
        assert!(budget.bytes <= COMPACT_BYTES);
        // Without the guard the 30 MB goes, and the pass ends past 32 MB.
        let order = vec![
            Candidate { name: "10", bytes: Some(mb(10)), heap: 0x1000, outcome: moved },
            Candidate { name: "30", bytes: Some(mb(30)), heap: 0x1000, outcome: moved },
            Candidate { name: "2", bytes: Some(mb(2)), heap: 0x1000, outcome: moved },
        ];
        assert_eq!(pass(order, u64::MAX).0, ["10", "30"]);
        // The room of the fuller heaps still bounds a guarded pass.
        let (tried, _, _) = pass_with(many(10, mb(1)), PassBudget::guarded(mb(3)));
        assert_eq!(tried.len(), 3);
    }

    /// A piece placed is checked again by its real size: one past the
    /// pass's bytes left (guarded) or the room left is let go and counted,
    /// and a smaller one after it still goes.
    #[test]
    fn a_placed_piece_past_the_bounds_by_its_real_size_is_let_go() {
        let mb = |n: u64| n << 20;
        let order = vec![
            Candidate { name: "30", bytes: Some(mb(30)), heap: 0x1000, outcome: moved },
            // Asked as 1 MB, placed in 3 MB: past the 2 MB the pass has left.
            Candidate { name: "grew", bytes: Some(mb(1)), heap: 0x2000, outcome: |b| Move::Placed(b + (2 << 20), ()) },
            Candidate { name: "1", bytes: Some(mb(1)), heap: 0x3000, outcome: moved },
        ];
        let (tried, budget, from) = pass_with(order, PassBudget::guarded(u64::MAX));
        assert_eq!(tried, ["30", "grew", "1"]);
        assert_eq!((budget.moved, budget.bytes, budget.let_go), (2, mb(31), 1));
        assert_eq!(from, [0x1000, 0x3000], "the piece let go moved nothing");
        // Without the guard, the room of the fuller heaps bounds it.
        let order = vec![Candidate { name: "grew", bytes: Some(mb(1)), heap: 0x2000, outcome: |b| Move::Placed(b + 1, ()) }];
        let (_, budget, from) = pass_with(order, PassBudget::new(mb(1)));
        assert_eq!((budget.moved, budget.let_go), (0, 1));
        assert!(from.is_empty());
    }

    /// A guarded pass ends after 4 refusals, an unguarded one after 8.
    #[test]
    fn a_guarded_pass_ends_after_4_refusals() {
        let refused = |n: u32| -> Vec<Candidate> {
            (0..n).map(|_| Candidate { name: "r", bytes: Some(1), heap: 0x1000, outcome: |_| Move::Refused }).collect()
        };
        assert_eq!(pass_with(refused(20), PassBudget::guarded(u64::MAX)).0.len(), GUARDED_REFUSED as usize);
        assert_eq!(pass_with(refused(20), PassBudget::new(u64::MAX)).0.len(), COMPACT_REFUSED as usize);
    }

    /// The time a pass has to place in: none left, nothing tried; a pass
    /// whose placing takes longer stops once past it.
    #[test]
    fn a_pass_stops_placing_past_its_time() {
        let many = |n: usize, outcome: fn(u64) -> Move<()>| -> Vec<Candidate> {
            (0..n).map(|_| Candidate { name: "t", bytes: Some(1), heap: 0x1000, outcome }).collect()
        };
        let none = PassBudget::new(u64::MAX).within(std::time::Duration::ZERO);
        assert!(none.done());
        assert!(pass_with(many(10, moved), none).0.is_empty());
        // Each placing longer than the whole time: at most the first is
        // tried (none where the thread was held past the time before it).
        let slow = |b| {
            std::thread::sleep(std::time::Duration::from_millis(60));
            moved(b)
        };
        let (tried, budget, _) = pass_with(many(3, slow), PassBudget::new(u64::MAX).within(std::time::Duration::from_millis(50)));
        assert!(tried.len() <= 1, "past its time, a pass places no more: {}", tried.len());
        assert_eq!(budget.moved, tried.len());
        // No bound: every one.
        assert_eq!(pass_with(many(10, moved), PassBudget::new(u64::MAX)).0.len(), 10);
    }

    /// Placements waiting for the handles' lock are let go only past
    /// [`READY_FRAMES`] frames.
    #[test]
    fn waiting_placements_are_let_go_after_120_frames() {
        assert!(!ready_expired(1000, 1000));
        assert!(!ready_expired(1000 + READY_FRAMES, 1000));
        assert!(ready_expired(1001 + READY_FRAMES, 1000));
        assert!(!ready_expired(5, 10), "a frame count behind is no wait");
    }

    /// The publication's check of a member handle: as when it was chosen
    /// (same change count, no change open, not loaded, the same texture
    /// under the same name), else the move is let go.
    #[test]
    fn a_move_is_published_only_if_its_handles_are_as_chosen() {
        let name = Some(Name { path: 1, index: 2, first: 0 });
        let seen = |next_change: u64, busy: bool, name: Option<Name>, shows: bool| Some(Seen { next_change, busy, name, shows });
        assert!(member_still(5, name, seen(5, false, name, true)));
        assert!(!member_still(5, name, None), "released");
        assert!(!member_still(5, name, seen(6, false, name, true)), "a change opened and closed since");
        assert!(!member_still(5, name, seen(5, true, name, true)), "a change open");
        assert!(!member_still(5, name, seen(5, false, Some(Name { path: 1, index: 2, first: 1 }), true)), "another name");
        assert!(!member_still(5, name, seen(5, false, None, true)), "no longer the store's");
        assert!(!member_still(5, name, seen(5, false, name, false)), "shows another texture");
        assert!(member_still(0, None, seen(0, false, None, true)), "a texture of no name");
    }

    /// The placements are published in order where still movable; the
    /// others come back, to be let go, and are never published.
    #[test]
    fn a_stale_placement_is_let_go_not_published() {
        let mut published = Vec::new();
        let stale = publish_each(&mut published, vec![1, 2, 3, 4, 5], |_, &p| p % 2 == 1, |out, p| out.push(p));
        assert_eq!(published, [1, 3, 5]);
        assert_eq!(stale, [2, 4]);
        // What a check says may depend on what was published before it.
        let mut shown: Vec<u32> = Vec::new();
        let stale = publish_each(&mut shown, vec![7, 7, 8], |s, p| !s.contains(p), |s, p| s.push(p));
        assert_eq!((shown, stale), (vec![7, 8], vec![7]));
    }

    /// The 5 s line names the window's passes, what moved, the heaps given
    /// back, the free space before and after and the time per 5 s.
    #[test]
    fn the_window_line_says_what_moved_and_what_it_cost() {
        let mb = |n: u64| n << 20;
        let delta = [40, 412, mb(118), 96, 3, 0, 210, 5];
        let text = window_text(
            Compact::Near,
            true,
            std::time::Duration::from_secs(10),
            &delta,
            [1, 2, 0],
            [Some([21, mb(1344), mb(476)]), Some([17, mb(1088), mb(476)])],
            std::time::Duration::from_millis(8),
        );
        assert!(text.contains("(Near, guarded) over 10.0 s"), "{text}");
        let moved = "40 passes, 412 textures moved (118 MB), 96 kept textures dropped, 3 moves refused (1 with no hole \
                     for it in any heap, 2 with the first in a heap no fuller), 5 placements let go";
        assert!(text.contains(moved), "{text}");
        assert!(text.contains("210 passes held by the guard"), "{text}");
        assert!(text.contains("the pools' heaps 21 to 17 (4 given back), 868 MB free in them to 612 MB"), "{text}");
        assert!(text.contains("4.00 ms spent per 5 s"), "{text}");
        let five = std::time::Duration::from_secs(5);
        let none = window_text(Compact::Near, false, five, &delta, [0; 3], [None, None], Default::default());
        assert!(none.contains("(Near) over 5.0 s") && none.contains("0 given back"), "{none}");
    }
}

/// Submissions that passed their turn to trim the store, its lock held
/// ([`trim_store_for_submission`]): since the start.
static TRIM_PASSED: AtomicU64 = AtomicU64::new(0);

/// Trims the store once per title frame. With `wait` false the submission
/// does not wait for the store's lock (a storage worker may hold it for a
/// whole read): it passes its turn (`false`) and the frame stays unchecked,
/// for the next submission. The limit still holds at every entry
/// (`Store::release`), and the ops the submission takes do not need this
/// lock. Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), after its
/// #947.
fn trim_store_for_submission(
    lock: &RwLock<Option<Mips>>,
    trimmed: &AtomicU64,
    wait: bool,
    frame: impl FnOnce() -> u64,
    trim: impl FnOnce(&mut Store),
) -> bool {
    let mut mips = if wait {
        Lock::MipHandles.write(lock)
    } else {
        let guard = match lock.try_write() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return false,
        };
        Lock::MipHandles.taken();
        guard
    };
    // The frame may have advanced while we waited for the store.
    let checked = frame() + 1;
    if trimmed.load(Relaxed) < checked {
        let m = mips.get_or_insert_with(Mips::default);
        trim(&mut m.store);
        if std::ptr::eq(lock, &MIPS) {
            sync_kept_bytes(m);
        }
        trimmed.store(checked, Relaxed);
    }
    true
}

#[test]
fn mip_submissions_in_the_same_title_frame_skip_rechecking_the_store() {
    let mips = RwLock::new(None);
    let trimmed = AtomicU64::new(0);
    let mut checks = 0;
    for frame in [0, 0, 0, 1, 1, 3, 2, 3] {
        trim_store_for_submission(&mips, &trimmed, true, || frame, |_| checks += 1);
    }
    assert_eq!(checks, 3);
}

#[test]
fn concurrent_mip_submissions_recheck_under_the_store_lock() {
    let mips = RwLock::new(None);
    let trimmed = AtomicU64::new(0);
    let frame = AtomicU64::new(0);
    let checks = AtomicU64::new(0);
    let ready = std::sync::Barrier::new(3);
    let wait = std::sync::Barrier::new(3);

    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                // Both callers miss the fast path in frame zero.
                assert!(trimmed.load(Relaxed) <= frame.load(Relaxed));
                ready.wait();
                wait.wait();
                trim_store_for_submission(&mips, &trimmed, true, || frame.load(Relaxed), |_| {
                    checks.fetch_add(1, Relaxed);
                });
            });
        }
        ready.wait();
        frame.store(1, Relaxed);
        wait.wait();
    });

    assert_eq!(checks.load(Relaxed), 1);
    assert_eq!(trimmed.load(Relaxed), 2);
}

// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
#[test]
fn a_submission_passes_its_turn_to_trim_while_the_store_is_held() {
    let mips = RwLock::new(None);
    let trimmed = AtomicU64::new(0);
    let mut checks = 0;
    {
        let _worker = mips.write().unwrap();
        // Held by a storage worker: no wait, no trim, and the frame stays unchecked.
        assert!(!trim_store_for_submission(&mips, &trimmed, false, || 11, |_| checks += 1));
        assert_eq!(trimmed.load(Relaxed), 0);
    }
    assert_eq!(checks, 0);
    // Let go: the next submission of the frame trims, the one after has nothing to do.
    assert!(trim_store_for_submission(&mips, &trimmed, false, || 11, |_| checks += 1));
    assert!(trim_store_for_submission(&mips, &trimmed, false, || 11, |_| checks += 1));
    assert_eq!(checks, 1);
    assert!(trim_store_for_submission(&mips, &trimmed, false, || 12, |_| checks += 1));
    assert_eq!(checks, 2);
    assert_eq!(trimmed.load(Relaxed), 13);
}

/// Diagnostics builds with `LEONIDA_KEPT_CHECK=1` (read once): a change
/// answered from the store is still read and detiled as before, and the
/// hash of each piece it detiles is compared with the hash of what filled
/// the found texture there ([`Stored::hashes`], made at its fill and
/// carried through the card copies of the levels a change keeps). The
/// found texture is the one shown all the same.
fn kept_check() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("LEONIDA_KEPT_CHECK").is_some_and(|v| v == "1"))
    }
    #[cfg(not(feature = "diagnostics"))]
    false
}

/// How many differences [`compare`] says, each with its piece.
const DIFFERENCES_SAID: u64 = 8;
static DIFFERENCES: AtomicU64 = AtomicU64::new(0);

/// The pieces a read for the check detiled (`hashes`) against what filled
/// the found texture: counted compared and different, the first few said.
fn compare(check: &Check, handle: u64, hashes: &[((u32, u32), u64)]) {
    for &((level, slice), hash) in hashes {
        let Some(&(expected, kind, shifted)) = check.expected.as_ref().and_then(|e| e.get(&(level, slice))) else {
            add(CHECK_UNCOMPARED, 1);
            continue;
        };
        add(CHECK_COMPARED, 1);
        if expected == hash {
            continue;
        }
        add(CHECK_DIFFERENT, 1);
        let what = || {
            format!(
                "{:?}: level {level} slice {slice} read by handle {handle:#x} ({:?}, shifted {}) differs from what filled \
                 the found texture there (read by a handle {kind:?}, shifted {shifted})",
                check.name, check.kind, check.shifted
            )
        };
        if DIFFERENCES.fetch_add(1, Relaxed) < DIFFERENCES_SAID {
            tracing::debug!("kept mip textures: the check: {}", what());
        }
        premise(KEPT_DIFFERENT, what);
    }
}

// ---------------------------------------------------------------------------
// Loaded handles.

/// A loaded texture at its place (`tex_init_loaded_q`, replaced whole in
/// the front end): what [`hand_out_loaded`] takes.
#[derive(Clone, Copy, Debug)]
pub struct Loaded {
    /// The title's texture object (its address: a name for the
    /// diagnostics).
    pub texture: usize,
    /// The console description as it stands when the title creates the
    /// texture's resource (the level count cut to what its bytes hold).
    pub desc: [u32; 14],
    /// The texture's bytes in title memory, whole there (a resource's
    /// chunks are read before its place), and their size.
    pub memory: usize,
    pub size: u64,
    /// Maximum prefix the title's CPU row reader can address for this width.
    pub row_prefix_len: usize,
}

/// A loaded handle's own part of its record.
struct Loading {
    /// The texture's memory field names the handle ([`field_names`]), and
    /// whether the front end has said so once (before that the handle lives
    /// whatever names it: the title is creating its resource).
    field: bool,
    told: bool,
    /// The layer's resource objects at the handle that live
    /// (`crate::resource` `at_handle`).
    objects: u32,
    /// Original bytes, including tile padding that no GPU readback can supply.
    /// Discarded when a resource object can start changing the texture.
    row_prefix: Option<Arc<[u8]>>,
    /// Its upload while the drain has not sent it ([`sent`]): where
    /// [`level_image`] reads its levels; and whether the drain has sent its
    /// upload and exchange (its texture is in its resting state from then).
    unsent: Option<Unsent>,
    sent: bool,
}

/// A loaded handle's upload memory, kept until its upload is on the queue.
struct Unsent {
    /// Keeps the memory mapped.
    _buffer: ID3D12Resource,
    /// The mapping's start: the footprints' offsets are from there.
    base: *const u8,
    copies: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
}
// SAFETY: the mapping of a live upload buffer the card only reads; it is
// read under the handles' lock. Its bytes do not change once detiled, and
// it goes only under the lock taken whole, so a shared look
// (`LEONIDA_MIPS_SHARED_READ`) never sees it go.
unsafe impl Send for Unsent {}
unsafe impl Sync for Unsent {}

thread_local! {
    /// The loaded textures handed out on this thread since its last place
    /// ended ([`placed_pages`]): handle, memory, bytes.
    static NOTES: std::cell::RefCell<Vec<(u64, usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A handle for loaded texture `l`, its texture complete at once: the bytes
/// at `l.memory` are detiled here, on the calling thread, into upload
/// memory by the full layout of `l.desc` (the levels and places the texture
/// events take for the description, `crate::texevents::handle_shape`), and
/// their upload is queued for the next submission's drain; the handle shows
/// that texture from now on, and its level set never changes. The texture
/// rests in the shader-read and copy-source states
/// (`crate::texevents::Hosted::for_loaded`). Its range is noted for this
/// thread's place ([`placed_pages`]). Never 0.
pub fn hand_out_loaded(l: &Loaded) -> u64 {
    let _zone = leonida_tracy::zone!("mips: a loaded texture handed out");
    add(LOADED_HANDED, 1);
    let key = crate::resource::placed_desc_key(&l.desc);
    let shape = crate::texevents::handle_shape(&key, 0);
    let hosted = shape.as_deref().and_then(Hosted::for_loaded);
    let texture = l.texture;
    let bytes: &[u8] = if l.memory == 0 || l.size == 0 {
        &[]
    } else {
        // SAFETY: the title's storage read filled this range before placement.
        unsafe { std::slice::from_raw_parts(l.memory as *const u8, l.size as usize) }
    };
    let prefix_len = l.row_prefix_len.min(bytes.len());
    let row_prefix = (prefix_len != 0).then(|| Arc::from(&bytes[..prefix_len]));
    let range = Range {
        kind: Kind::Whole,
        texinfo: l.texture,
        class: 0,
        desc: l.desc,
        first: 0,
        size: l.size,
        cpu_read: false,
        shifted: false,
        content: None,
    };
    let mut record = Record {
        range,
        key,
        shown: None,
        shown_name: None,
        shown_whole: false,
        shown_hashes: None,
        target: 0,
        changes: VecDeque::new(),
        next_change: 0,
        cpu_slices: BTreeMap::new(),
        cpu_image: None,
        loaded: Some(Box::new(Loading { field: false, told: false, objects: 0, row_prefix, unsent: None, sent: false })),
    };
    let mut ops = Vec::new();
    match (&shape, &hosted) {
        (Some(shape), Some(hosted)) if !bytes.is_empty() => {
            let mips = shape.layout().desc.mips;
            let d = detile(shape, hosted, (0, mips), 0, bytes, false, None, LOADED_BYTES, false, false);
            let layout = shape.layout();
            let slices = if layout.desc.dimension == leonida_formats::texture::Dimension::Tex3d { 1 } else { layout.slices };
            let missing = (mips * slices) as usize - d.done.len().min((mips * slices) as usize);
            if d.misplaced || missing > 0 {
                premise(PLACE, || {
                    format!(
                        "loaded texture {texture:#x}: {missing} of its (level, slice) pieces are not in its {:#x} bytes \
                         where the layout puts them (size {:#x}): not uploaded",
                        l.size, layout.size
                    )
                });
            }
            if let Some(Op::Upload { buffer, copies, .. }) = &d.upload
                && let Some(loading) = record.loaded.as_mut()
            {
                loading.unsent = Some(Unsent { _buffer: buffer.clone(), base: d.base, copies: copies.clone() });
            }
            ops.extend(d.upload);
            ops.push(Op::Shows { handle: 0, hosted: hosted.clone() });
            record.shown = Some((0, shape.clone(), hosted.clone()));
        }
        _ => premise(PLACE, || {
            format!(
                "the layout library knows no console layout of loaded texture {texture:#x}'s description, or it has \
                 no bytes: it is not uploaded"
            )
        }),
    }
    let handle = with_mips(|m| {
        let handle = insert(m, record);
        if handle == HANDLE {
            return handle;
        }
        // The entry and the ops under the queue's lock, as at a change's
        // completion: a drain takes both or neither.
        if let (Some(shape), Some(hosted)) = (&shape, &hosted)
            && let Some(Op::Shows { handle: h, .. }) = ops.last_mut()
        {
            *h = handle;
            let mut queued = OPS.lock().unwrap_or_else(|e| e.into_inner());
            crate::texevents::handle_shows(handle, key, 0, shape.clone(), hosted.clone());
            queued.extend(ops);
            queued.last_goes_now();
        }
        handle
    });
    if handle != HANDLE {
        NOTES.with(|n| n.borrow_mut().push((handle, l.memory, l.size as usize)));
    }
    handle
}

/// Whether `handle` is a loaded handle that lives.
pub fn is_loaded(handle: u64) -> bool {
    with_mips_read(|m| m.is_some_and(|m| record_ref(m, handle).is_ok_and(|r| r.loaded.is_some())))
}

/// Whether the texture's memory field names loaded handle `handle`: true
/// when `tex_create_d3d_resource` has returned and kept it there, false
/// when it has not (it kept 0, or took a committed way) and from the
/// replaced `tex_release`. The handle is released when neither the field
/// nor an object of the layer's names it any more; one that nothing names
/// when the front end first says is counted. Idempotent; a handle of the
/// other kind, or one not known, is left alone.
pub fn field_names(handle: u64, names: bool) {
    with_mips(|m| {
        let Ok(r) = record(m, handle) else { return };
        let Some(l) = r.loaded.as_mut() else { return };
        let first = !l.told;
        l.told = true;
        l.field = names;
        if l.field || l.objects > 0 {
            return;
        }
        if first {
            add(UNNAMED, 1);
        }
        add(LOADED_RELEASED, 1);
        free(m, handle);
    });
}

/// The answer to an object asked for at a handle (`crate::resource`
/// `create_at_address`, device method 0x428).
pub(crate) enum AtHandle {
    /// A mip handle, or one not known: success with no object, as before.
    Mip,
    /// A loaded handle: an object whose texture is this one, in this
    /// resting state (a host resource state).
    Loaded(ID3D12Resource, u32),
    /// Refused (said).
    Refused,
}

/// An object of description `words` in initial layout `layout` (the title's
/// barrier layout) asked for at `handle`. At a loaded handle the object
/// names the handle from here until [`object_gone`] (also when its texture
/// cannot be made: then it is gone here).
pub(crate) fn object_asked(handle: u64, words: &[u32; 14], layout: u32) -> AtHandle {
    let hosted = with_mips(|m| {
        let r = match record(m, handle) {
            Ok(r) => r,
            Err(kind) => {
                add(OBJECTS_ASKED, 1);
                premise(kind, || format!("a resource object asked for at {handle:#x}"));
                return Err(AtHandle::Mip);
            }
        };
        if r.loaded.is_none() {
            add(OBJECTS_ASKED, 1);
            return Err(AtHandle::Mip);
        }
        let texinfo = r.range.texinfo;
        // The description's layout word (11) names how the memory at the
        // address is tiled. The title leaves it 0 where the place named
        // one, in the place's own tracked path (`tex_create_d3d_resource`,
        // its description made with no swizzle allowed, 0x14193E066) and in
        // the promotion of a placed texture
        // (`tex_ensure_d3d_resource_at_address` 0x1456F7FC0): the object is
        // of the same texels, which the handle's texture holds detiled, so
        // a 0 there is the handle's own.
        let mut asked = crate::resource::placed_desc_key(words);
        if asked[11] == 0 {
            asked[11] = r.key[11];
        }
        if asked != r.key {
            premise(OTHER_DESC, || {
                format!(
                    "a resource object asked for at loaded handle {handle:#x} (texture {texinfo:#x}) with description \
                     {words:x?}, not the handle's {:x?}: refused",
                    r.key
                )
            });
            return Err(AtHandle::Refused);
        }
        // The layouts that write: render target, unordered access, depth
        // write, copy and resolve destination, and the queue-specific
        // unordered access and copy destination ones.
        const WRITES: [u32; 9] = [2, 3, 4, 8, 10, 20, 23, 26, 29];
        if WRITES.contains(&layout) {
            premise(LAYOUT, || {
                format!(
                    "a resource object asked for at loaded handle {handle:#x} (texture {texinfo:#x}) in layout {layout}, \
                     which writes"
                )
            });
        }
        let Some((_, _, hosted)) = r.shown.clone() else {
            premise(PLACE, || format!("a resource object asked for at loaded handle {handle:#x}, which has no texture: refused"));
            return Err(AtHandle::Refused);
        };
        if let Some(l) = r.loaded.as_mut() {
            l.objects += 1;
        }
        Ok(hosted)
    });
    let hosted = match hosted {
        Ok(hosted) => hosted,
        Err(answer) => return answer,
    };
    // Made outside the handles' lock (the object names the handle already,
    // so it lives meanwhile).
    match hosted.texture(crate::texevents::Maker::Slot) {
        Some(texture) => {
            // The reference acquired above pins the record. Invalidate before
            // publishing the object, even if it starts in a read-only layout.
            with_mips(|m| {
                if let Ok(r) = record(m, handle)
                    && let Some(l) = r.loaded.as_mut()
                {
                    l.row_prefix = None;
                }
            });
            add(OBJECTS_MADE, 1);
            AtHandle::Loaded(texture.clone(), hosted.rest().0 as u32)
        }
        None => {
            premise(PLACE, || format!("a resource object asked for at loaded handle {handle:#x}, whose texture the host did not make: refused"));
            object_gone(handle);
            AtHandle::Refused
        }
    }
}

/// The layer's object at loaded handle `handle` is gone (the title's last
/// Release landed, or the object was refused): it names the handle no
/// more.
pub(crate) fn object_gone(handle: u64) {
    with_mips(|m| {
        let Ok(r) = record(m, handle) else { return };
        let Some(l) = r.loaded.as_mut() else { return };
        l.objects = l.objects.saturating_sub(1);
        if !l.told || l.field || l.objects > 0 {
            return;
        }
        add(LOADED_RELEASED, 1);
        free(m, handle);
    });
}

/// The title mapped the layer's object at loaded handle `handle`: it is
/// given the handle, which faults where it is used as an address.
pub(crate) fn object_mapped(handle: u64) {
    premise(MAPPED, || format!("the resource object at loaded handle {handle:#x} was mapped: given the handle"));
}

/// A texture view (`view`) or object of the title's, of description `desc`,
/// at `address` in the streaming arena. A resource's texture there is a
/// loaded texture, at its handle; the title's kind-3 external allocations
/// are in the arena too and hold textures of their own at their address
/// (the video planes, the composed sets, the render targets made in them),
/// which no place
/// covers. So the premise is broken by a texture in a resource's physical
/// chunk: one already placed (a streamed final range,
/// `crate::streamed::placed`), or one this thread's place is making, which
/// is known only at its end ([`placed_arena_textures`]): the texture is
/// noted for this thread until then.
pub(crate) fn arena_texture(address: u64, view: bool, desc: &[u32; 14]) {
    if crate::finals::in_class(crate::finals::Class::Streamed, address as usize) {
        in_chunk(address, view, desc);
        return;
    }
    ARENA_NOTES.with(|n| {
        let mut n = n.borrow_mut();
        if n.len() == ARENA_NOTED {
            n.pop_front();
        }
        n.push_back((address, view, *desc));
    });
}

/// At the end of a place on this thread (`crate::streamed::placed`, with
/// the place's physical chunks): the arena textures noted on this thread
/// since its last place that lie in one of them break the premise; the
/// notes go, whatever they were.
pub(crate) fn placed_arena_textures(chunks: &[(usize, usize)]) {
    let notes = ARENA_NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    for (address, view, desc) in notes {
        let at = address as usize;
        if chunks.iter().any(|&(c, n)| at >= c && at - c < n) {
            in_chunk(address, view, &desc);
        }
    }
}

/// A texture of the title's in a resource's chunk ([`arena_texture`]).
/// Beside the premise's count, each kind and description is said the first
/// time it is seen, so a run names what the title makes there (the first
/// [`ARENA_SAID`] of them).
fn in_chunk(address: u64, view: bool, desc: &[u32; 14]) {
    let kind = if view { "view" } else { "object" };
    premise(ARENA, || format!("a texture {kind} at {address:#x}, in a resource's chunk, of description {desc:x?}"));
    let mut seen = ARENA_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() < ARENA_SAID && seen.insert((view, *desc)) {
        tracing::debug!(
            "mip handles: a texture {kind} in a resource's chunk of a description not seen there before \
             (number {} of at most {ARENA_SAID} said): at {address:#x}, description {desc:x?}",
            seen.len()
        );
    }
}

/// How many distinct textures in a resource's chunk [`in_chunk`] says.
const ARENA_SAID: usize = 64;
static ARENA_SEEN: Mutex<BTreeSet<(bool, [u32; 14])>> = Mutex::new(BTreeSet::new());

/// The arena textures a thread notes at most until its next place ends:
/// the oldest go first (a thread that never places, a view writer, holds
/// no more).
const ARENA_NOTED: usize = 256;

thread_local! {
    /// The arena textures not in a placed chunk made on this thread since
    /// its last place ended ([`arena_texture`]): address, view, description.
    static ARENA_NOTES: std::cell::RefCell<VecDeque<(u64, bool, [u32; 14])>> =
        const { std::cell::RefCell::new(VecDeque::new()) };
}

/// The drain sent the uploads queued ahead of the exchanges of `handles`
/// (`Host::mips_send`, after its list is on the graphics queue, `Ahead`):
/// a loaded handle's levels are read on the card from here on
/// ([`level_image`]), and its upload memory goes. The handles' lock is
/// taken once for them all.
pub(crate) fn all_sent(handles: impl Iterator<Item = u64>) {
    with_mips(|m| handles.for_each(|handle| sent_in(m, handle)));
}

fn sent_in(m: &mut Mips, handle: u64) {
    if let Ok(r) = record(m, handle)
        && let Some(l) = r.loaded.as_mut()
    {
        l.unsent = None;
        l.sent = true;
    }
}

/// A reader's plain image of title level `level` of loaded handle
/// `handle`'s texture: tight rows (of blocks), slices in order. From its
/// upload memory while the drain has not sent its upload; else copied on
/// the card into a read-back buffer by a list of the layer's own on the
/// graphics queue, behind the upload, with a fence of its own, which this
/// thread waits for (`Host::read_now`). The texture is in its resting
/// state, which a copy reads, as no list moves a texture with no object.
/// None, with the premise said: not a live loaded handle, a texture with a
/// resource object (its state is the title's lists'), a level not held.
pub fn level_image(handle: u64, level: u32) -> Option<CpuImage> {
    let _zone = leonida_tracy::zone!("mips: a loaded level's image");
    enum Got {
        Image(CpuImage),
        Card(Arc<Hosted>, Plan),
    }
    let got = with_mips(|m| {
        let r = match record(m, handle) {
            Ok(r) => r,
            Err(kind) => {
                premise(kind, || format!("level_image({handle:#x}, {level})"));
                return None;
            }
        };
        let texinfo = r.range.texinfo;
        let Some(l) = r.loaded.as_ref() else {
            premise(OTHER_KIND, || format!("level_image({handle:#x}, {level}) of a mip handle"));
            return None;
        };
        if l.objects > 0 {
            premise(READ_OBJECT, || {
                format!("level {level} of loaded texture {texinfo:#x} (handle {handle:#x}) asked for: it has a resource object")
            });
            return None;
        }
        let Some((_, shape, hosted)) = r.shown.clone() else {
            premise(NOT_READ, || format!("level {level} of loaded handle {handle:#x} asked for: it has no texture"));
            return None;
        };
        let Some(plan) = plan(&shape, &hosted, level) else {
            premise(NOT_READ, || format!("level {level} of loaded handle {handle:#x} asked for: it does not hold it"));
            return None;
        };
        match &l.unsent {
            Some(u) => {
                // Each piece where the detiling put it.
                let mut at = Vec::with_capacity(plan.parts.len());
                for &(sub, _) in &plan.parts {
                    let Some(&(_, f)) = u.copies.iter().find(|c| c.0 == sub) else {
                        premise(NOT_READ, || {
                            format!("level {level} of loaded handle {handle:#x} asked for: subresource {sub} was not detiled")
                        });
                        return None;
                    };
                    at.push((sub, f));
                }
                // SAFETY: the upload memory's mapping holds each footprint
                // (the buffer is kept under the lock held here).
                let bytes = unsafe { tight(u.base, &at, plan.rows, plan.row_bytes) };
                add(IMAGES_UPLOAD, 1);
                Some(Got::Image(plan.image(bytes)))
            }
            None if l.sent => Some(Got::Card(hosted, plan)),
            None => {
                premise(NOT_READ, || format!("level {level} of loaded handle {handle:#x} asked for: it had no upload memory"));
                None
            }
        }
    })?;
    let (hosted, plan) = match got {
        Got::Image(image) => return Some(image),
        Got::Card(hosted, plan) => (hosted, plan),
    };
    let began = std::time::Instant::now();
    let read = crate::host::host()
        .zip(hosted.made())
        .and_then(|(host, texture)| host.read_now(texture, &plan.parts, plan.total));
    add(WAIT_US, began.elapsed().as_micros() as u64);
    let Some(bytes) = read else {
        premise(NOT_READ, || format!("level {level} of loaded handle {handle:#x} could not be read back from the card"));
        return None;
    };
    add(IMAGES_CARD, 1);
    // SAFETY: the read-back buffer's bytes hold each footprint.
    let bytes = unsafe { tight(bytes.as_ptr(), &plan.parts, plan.rows, plan.row_bytes) };
    Some(plan.image(bytes))
}

/// Share the original row prefix if it covers the request (or the entire
/// placement, for a short texture). A resource object permanently invalidates
/// this snapshot even after its last Release. Readers keep their own reference.
pub fn placed_row_prefix(handle: u64, len: usize) -> Option<Arc<[u8]>> {
    with_mips(|m| {
        let r = record(m, handle).ok()?;
        let bytes = r.loaded.as_ref()?.row_prefix.as_ref()?;
        (bytes.len() >= len.min(r.range.size as usize)).then(|| bytes.clone())
    })
}

/// The first `len` bytes of loaded handle `handle`'s memory as the title
/// placed them (fewer where the texture is smaller), for title code that
/// reads a texture's memory itself, with no layout object (`apps/leonida`
/// `mips.rs` `rows_from_memory`): the plain images ([`level_image`]) of the
/// levels that begin there, each put back by the layout the bytes came in
/// (`leonida_formats::texture::Layout::tile`). What the layout leaves
/// between levels is zero. None, with the premise said: not a live loaded
/// handle, a level's image not to be had, a layout with no address for an
/// element.
pub fn memory_start(handle: u64, len: usize) -> Option<Vec<u8>> {
    let _zone = leonida_tracy::zone!("mips: a loaded texture's memory rebuilt");
    let layout = with_mips(|m| match record(m, handle) {
        Ok(r) if r.loaded.is_some() => r.shown.as_ref().map(|(_, shape, _)| shape.layout().clone()),
        _ => None,
    });
    let Some(layout) = layout else {
        premise(NOT_READ, || format!("the memory of loaded handle {handle:#x} asked for: it has no texture"));
        return None;
    };
    let len = len.min(layout.size as usize);
    let three_d = layout.desc.dimension == leonida_formats::texture::Dimension::Tex3d;
    let slices = if three_d { 1 } else { layout.slices };
    let mut tiled = vec![0u8; layout.size as usize];
    for level in 0..layout.desc.mips.min(layout.mips.len() as u32) {
        let mut image = None;
        for slice in 0..slices {
            if place(&layout, level, slice).0 >= len as u64 {
                continue;
            }
            if image.is_none() {
                image = Some(level_image(handle, level)?);
            }
            let i = image.as_ref()?;
            let slice_bytes = i.row_bytes as usize * i.rows as usize;
            let rows = if three_d { i.bytes.get(..) } else { i.bytes.get(slice as usize * slice_bytes..) };
            let put = rows.map(|rows| layout.tile(&mut tiled, level, slice, rows, i.row_bytes as usize, slice_bytes));
            if !matches!(put, Some(Ok(()))) {
                premise(NOT_READ, || {
                    format!("the memory of loaded handle {handle:#x} asked for: level {level} of slice {slice} is not put back by its layout ({put:?})")
                });
                return None;
            }
        }
    }
    tiled.truncate(len);
    Some(tiled)
}

/// A level's subresources, one per slice, and their footprints packed in a
/// read-back buffer of `total` bytes; the rows of each depth slice of a
/// subresource and the bytes of a row with no padding; the level's size.
struct Plan {
    parts: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
    total: u64,
    rows: u32,
    row_bytes: u32,
    width: u32,
    height: u32,
    depth: u32,
}

impl Plan {
    fn image(&self, bytes: Vec<u8>) -> CpuImage {
        CpuImage {
            bytes: bytes.into(),
            width: self.width,
            height: self.height,
            depth: self.depth,
            row_bytes: self.row_bytes,
            rows: self.rows,
        }
    }
}

/// The [`Plan`] of title level `level` of `hosted` (of `shape`).
fn plan(shape: &Shape, hosted: &Hosted, level: u32) -> Option<Plan> {
    let host = crate::host::host()?;
    let d = hosted.desc();
    let three_d = d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    let slices = if three_d { 1 } else { u32::from(d.DepthOrArraySize).max(1) };
    let (base, _) = shape.levels();
    let mut parts = Vec::with_capacity(slices as usize);
    let (mut total, mut rows, mut row_bytes) = (0u64, 0u32, 0u64);
    for slice in 0..slices {
        let sub = subresource(shape, hosted, level, slice)?;
        let mut f = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut bytes = 0u64;
        total = total.next_multiple_of(PLACEMENT);
        // SAFETY: outputs for one subresource.
        unsafe {
            host.device.GetCopyableFootprints(d, sub, 1, total, Some(&mut f), Some(&mut rows), Some(&mut row_bytes), Some(&mut bytes));
        }
        if bytes == u64::MAX || bytes == 0 {
            return None;
        }
        total += bytes;
        parts.push((sub, f));
    }
    let host_level = level.checked_sub(base)?;
    let depth = if three_d { (u32::from(d.DepthOrArraySize) >> host_level).max(1) } else { slices };
    Some(Plan {
        parts,
        total,
        rows,
        row_bytes: u32::try_from(row_bytes).ok()?,
        width: u32::try_from((d.Width >> host_level).max(1)).ok()?,
        height: (d.Height >> host_level).max(1),
        depth,
    })
}

/// The pieces `parts` (footprints from `base`) as one plain image: per
/// piece, per depth slice, `rows` rows of `row_bytes`.
///
/// # Safety
/// `base` holds every footprint.
unsafe fn tight(base: *const u8, parts: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)], rows: u32, row_bytes: u32) -> Vec<u8> {
    let (rows, row_bytes) = (rows as usize, row_bytes as usize);
    let mut out = Vec::with_capacity(parts.iter().map(|(_, f)| f.Footprint.Depth as usize * rows * row_bytes).sum());
    for (_, f) in parts {
        let pitch = f.Footprint.RowPitch as usize;
        for row in 0..f.Footprint.Depth as usize * rows {
            // SAFETY: the caller's.
            let from = unsafe { std::slice::from_raw_parts(base.add(f.Offset as usize + row * pitch), row_bytes) };
            out.extend_from_slice(from);
        }
    }
    out
}

/// At the end of a place on this thread (`crate::streamed::placed`, with
/// the place's chunks, title addresses and bytes): the 4 KiB pages of the
/// streaming arena that lie wholly inside the ranges of the loaded
/// textures handed out on this thread since its last place, ranges that
/// touch taken as one, sorted and apart. A range is taken only while its
/// handle lives and when it lies inside one of the chunks and the arena;
/// the thread's notes go here whatever they were.
pub(crate) fn placed_pages(chunks: &[(usize, usize)]) -> Vec<(usize, usize)> {
    const SMALL: usize = 4096;
    let notes = NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    if notes.is_empty() {
        return Vec::new();
    }
    let live: Vec<bool> = with_mips_read(|m| {
        notes.iter().map(|&(h, ..)| m.is_some_and(|m| record_ref(m, h).is_ok_and(|r| r.loaded.is_some()))).collect()
    });
    let mut ranges = Vec::with_capacity(notes.len());
    for (&(_, at, len), live) in notes.iter().zip(live) {
        if !crate::pager::in_arena(at, len.max(1)) {
            add(OUTSIDE_ARENA, 1);
            add(OUTSIDE_BYTES, len as u64);
            continue;
        }
        if !live || !chunks.iter().any(|&(c, n)| at >= c && at + len <= c + n) {
            add(NOTES_UNUSED, 1);
            continue;
        }
        ranges.push((at, at + len));
    }
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    let noted: usize = merged.iter().map(|&(a, b)| b - a).sum();
    let pages: Vec<(usize, usize)> = merged
        .into_iter()
        .filter_map(|(a, b)| {
            let (a, b) = (a.next_multiple_of(SMALL), b / SMALL * SMALL);
            (a < b).then_some((a, b))
        })
        .collect();
    let given: usize = pages.iter().map(|&(a, b)| b - a).sum();
    add(SHARED_BYTES, (noted - given) as u64);
    pages
}

/// Bytes of loaded textures' pages given up since the start ([`given_up`]),
/// in every build.
static GIVEN_UP: AtomicU64 = AtomicU64::new(0);

/// The pages [`placed_pages`] gave were given up to the system: `discarded`
/// bytes by `DiscardVirtualMemory`, `reset` by `MEM_RESET`, `refused` by
/// neither (said once).
pub(crate) fn given_up(discarded: u64, reset: u64, refused: u64) {
    GIVEN_UP.fetch_add(discarded + reset, Relaxed);
    add(DISCARDED_BYTES, discarded);
    add(RESET_BYTES, reset);
    if refused > 0 {
        premise(NOT_GIVEN, || format!("{refused:#x} bytes of loaded textures' pages the system would not take back"));
    }
}

/// [`GIVEN_UP`].
pub(crate) fn given_up_bytes() -> u64 {
    GIVEN_UP.load(Relaxed)
}

/// The premises ([`premise`]): a handle not known (not of a handle's
/// shape, or never handed out); used after its release; a view or object
/// of another description than the handle's; bytes landing past a
/// buffer, at a handle, or twice in a buffer (requests that overlap); a
/// buffer never completed; a level's place in the layout disagreeing with a read
/// or a loaded texture's bytes; a read or issue with no change open; a
/// handle of one kind used as the other; an object at a loaded handle in a
/// layout that writes; a loaded handle's object mapped; a texture view or
/// object in the streaming arena; a CPU reader's texture with an object; a
/// level not read back; pages the system would not take back; of the kept
/// textures (module comment): a mip texture with no name; a name found
/// with another description; a read of a change answered from the store; a
/// piece detiled again that differs from what filled the found texture; no
/// budget reported for the card.
const UNKNOWN: usize = 0;
const STALE: usize = 1;
const OTHER_DESC: usize = 2;
const OUTSIDE: usize = 3;
const UNLANDED: usize = 4;
const PLACE: usize = 5;
const NO_CHANGE: usize = 6;
const OTHER_KIND: usize = 7;
const LAYOUT: usize = 8;
const MAPPED: usize = 9;
const ARENA: usize = 10;
const READ_OBJECT: usize = 11;
const NOT_READ: usize = 12;
const NOT_GIVEN: usize = 13;
const KEPT_UNNAMED: usize = 14;
const KEPT_OTHER_DESC: usize = 15;
const KEPT_READ: usize = 16;
const KEPT_DIFFERENT: usize = 17;
const KEPT_NO_BUDGET: usize = 18;
const PREMISES: usize = 19;
const PREMISE_NAMES: [&str; PREMISES] = [
    "a handle not known",
    "a handle used after its release",
    "a view or an object of another description than the handle's",
    "bytes landing past a transient buffer, at a handle, or twice in a buffer",
    "a buffer never completed (a view of levels whose reads have not landed, a release with reads to land, a failed read)",
    "a level's place in the layout disagreeing with a read's or a loaded texture's bytes or size",
    "a read or an issue with no change open",
    "a handle of one kind used as the other (a mip handle's call with a loaded handle, or the reverse)",
    "a resource object at a loaded handle asked for in a layout that writes",
    "a loaded handle's resource object mapped",
    "a texture view or object in a resource's chunk of the streaming arena (must be none: loaded textures are at their handles)",
    "a CPU reader's loaded texture with a resource object (its state is the title's lists')",
    "a loaded texture's level not read back",
    "loaded textures' pages the system would not take back",
    "a mip texture with no name (no file record for its texinfo, or the texinfo before its file's table): never kept",
    "a name found in the store with another description than the change's (the name does not name one texture)",
    "a read made for a change answered from the store",
    "a piece of a found texture detiled again differs from what filled it (LEONIDA_KEPT_CHECK; expected 0)",
    "no budget reported for the card's memory (nothing is kept)",
];
/// Since the start, in every build.
static WRONG: [AtomicU64; PREMISES] = [const { AtomicU64::new(0) }; PREMISES];

/// A premise of the design found wrong: counted, said once per kind (with
/// `what`), in every build.
fn premise(kind: usize, what: impl FnOnce() -> String) {
    if WRONG[kind].fetch_add(1, Relaxed) == 0 {
        tracing::warn!(
            "mip handles: a premise is wrong: {}: {} (said once; counted in the line \"mip handles: premises\")",
            PREMISE_NAMES[kind],
            what()
        );
    }
}

// Per-frame counts (diagnostics builds).
const HANDED_WHOLE: usize = 0;
const HANDED_IN_PLACE: usize = 1;
const GROWN: usize = 2;
const SHRUNK: usize = 3;
const RELEASED: usize = 4;
const READS: usize = 5;
const READ_BYTES: usize = 6;
const DETILED_BYTES: usize = 7;
const CARD_COPIES: usize = 8;
const CARD_BYTES: usize = 9;
const VIEWS: usize = 10;
const VIEWS_DEVICE: usize = 11;
const EXCHANGED: usize = 12;
const SLOTS_REMADE: usize = 13;
const OBJECTS_ASKED: usize = 14;
const NO_UPLOAD: usize = 15;
const NOT_DETILED: usize = 16;
const LOADED_HANDED: usize = 17;
const LOADED_RELEASED: usize = 18;
const LOADED_BYTES: usize = 19;
const UNNAMED: usize = 20;
const OBJECTS_MADE: usize = 21;
const IMAGES_UPLOAD: usize = 22;
const IMAGES_CARD: usize = 23;
const WAIT_US: usize = 24;
const DISCARDED_BYTES: usize = 25;
const RESET_BYTES: usize = 26;
const SHARED_BYTES: usize = 27;
const OUTSIDE_ARENA: usize = 28;
const OUTSIDE_BYTES: usize = 29;
const NOTES_UNUSED: usize = 30;
const FROM_SHOWN: usize = 31;
const FROM_KEPT: usize = 32;
const NOT_FOUND: usize = 33;
const READS_SAVED: usize = 34;
const READ_BYTES_SAVED: usize = 35;
const KEPT_ENTERED: usize = 36;
const DROPPED: usize = 37;
const DROPPED_BYTES: usize = 38;
const SUPERSEDED: usize = 39;
const NOT_INDEXED: usize = 40;
const CHECK_COMPARED: usize = 41;
const CHECK_DIFFERENT: usize = 42;
const CHECK_UNCOMPARED: usize = 43;
const COUNTS: usize = 44;

static FRAME: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

#[inline]
fn add(i: usize, n: u64) {
    #[cfg(feature = "diagnostics")]
    FRAME[i].fetch_add(n, Relaxed);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (i, n, &FRAME);
}

/// The drain made `n` slots showing a handle again (`Host::texture_send`).
pub(crate) fn remade(n: u64) {
    add(SLOTS_REMADE, n);
}

/// The periodic line, beside the allocator's (`crate::host`): in a
/// diagnostics build the handles' counts per frame; in every build the
/// premises found wrong since the start, when one of the counts moved since
/// the line last said them.
pub(crate) fn line(frames: f64) {
    #[cfg(feature = "diagnostics")]
    {
        let c: [f64; COUNTS] = std::array::from_fn(|i| FRAME[i].swap(0, Relaxed) as f64 / frames);
        let mb = |i: usize| c[i] / 1e6;
        if c.iter().any(|&n| n > 0.0) {
            let (live, buffers) = with_mips_read(|m| {
                m.map_or((0, 0), |m| (m.slots.iter().filter(|s| s.record.is_some()).count(), m.buffers.len()))
            });
            tracing::debug!(
                "mip handles per frame: handed out {:.2} whole, {:.2} in place; level sets grown {:.2}, shrunk {:.2}; \
                 released {:.2}; reads into transient buffers {:.2}, {:.2} MB; detiled {:.2} MB (reads with no upload \
                 memory {:.2}, slices not detiled {:.2}); card copies {:.1} subresources, {:.2} MB; views of handles \
                 {:.1}, through device 0x230 {:.2}; textures exchanged {:.2}, slots made again {:.1}; resource \
                 objects asked for at a handle {:.2}; now {live} handles, {buffers} buffers waiting for bytes",
                c[HANDED_WHOLE],
                c[HANDED_IN_PLACE],
                c[GROWN],
                c[SHRUNK],
                c[RELEASED],
                c[READS],
                mb(READ_BYTES),
                mb(DETILED_BYTES),
                c[NO_UPLOAD],
                c[NOT_DETILED],
                c[CARD_COPIES],
                mb(CARD_BYTES),
                c[VIEWS],
                c[VIEWS_DEVICE],
                c[EXCHANGED],
                c[SLOTS_REMADE],
                c[OBJECTS_ASKED],
            );
            let images = c[IMAGES_CARD].max(f64::MIN_POSITIVE);
            tracing::debug!(
                "loaded handles per frame: handed out {:.2}, released {:.2} ({:.2} named by nothing when made); detiled at the place {:.2} MB; resource objects made at a handle {:.2}; level images from upload memory {:.2}, read back from the card {:.2} (waited {:.3} ms each); pages given up {:.3} MB (discarded {:.3}, reset {:.3}); texture bytes on shared pages {:.3} MB; textures outside the arena {:.2} ({:.3} MB); noted textures not taken (released, or outside the place's chunks) {:.2}",
                c[LOADED_HANDED],
                c[LOADED_RELEASED],
                c[UNNAMED],
                mb(LOADED_BYTES),
                c[OBJECTS_MADE],
                c[IMAGES_UPLOAD],
                c[IMAGES_CARD],
                c[WAIT_US] / 1e3 / images,
                mb(DISCARDED_BYTES) + mb(RESET_BYTES),
                mb(DISCARDED_BYTES),
                mb(RESET_BYTES),
                mb(SHARED_BYTES),
                c[OUTSIDE_ARENA],
                mb(OUTSIDE_BYTES),
                c[NOTES_UNUSED],
            );
        }
        let (kept, kept_bytes, stored) = with_mips_read(|m| {
            m.map_or((0, 0, 0), |m| (m.store.kept.len(), m.store.kept_bytes, m.store.by_name.len()))
        });
        let found = [FROM_SHOWN, FROM_KEPT, NOT_FOUND, KEPT_ENTERED, DROPPED, CHECK_COMPARED, CHECK_UNCOMPARED];
        if kept > 0 || found.iter().any(|&i| c[i] > 0.0) {
            let card = crate::cardmem::figures().map_or("not reported".to_owned(), |f| {
                let heaps = crate::texheap::bytes().map_or(String::new(), |[heaps, taken]| {
                    format!(
                        "; the host textures' heaps: {} MB, {} MB of them free ({} MB asked free by the budget now)",
                        heaps >> 20,
                        heaps.saturating_sub(taken) >> 20,
                        (f.used + f.reserve()).saturating_sub(f.target()) >> 20
                    )
                });
                // The budget the layer plans with: on a small card the
                // system's less its margin (`crate::cardmem`), which the
                // account's line says beside the system's.
                format!(
                    "{} MB in use against a target of {} MB (a planned budget of {} MB, the reserve {} MB){heaps}",
                    f.used >> 20,
                    f.target() >> 20,
                    f.budget >> 20,
                    f.reserve() >> 20
                )
            });
            tracing::debug!(
                "kept mip textures per frame: changes answered from a shown texture {:.2}, from a kept one {:.2}, not \
                 found {:.2}; reads not made {:.2}, {:.2} MB; textures kept {:.2}, dropped for the limit {:.2} ({:.2} \
                 MB), kept ones replaced by a new texture of their name {:.2}, new textures of a name shown elsewhere \
                 (not indexed) {:.2}; the check: pieces compared {:.1}, different {:.2} (expected 0), with nothing to \
                 compare {:.1}; now {kept} kept textures, {:.1} MB, {} shown; the card: {card}",
                c[FROM_SHOWN],
                c[FROM_KEPT],
                c[NOT_FOUND],
                c[READS_SAVED],
                mb(READ_BYTES_SAVED),
                c[KEPT_ENTERED],
                c[DROPPED],
                mb(DROPPED_BYTES),
                c[SUPERSEDED],
                c[NOT_INDEXED],
                c[CHECK_COMPARED],
                c[CHECK_DIFFERENT],
                c[CHECK_UNCOMPARED],
                kept_bytes as f64 / 1e6,
                stored - kept,
            );
        }
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = frames;
    // Said when a count moved since the line last said them: the counts
    // only rise, so their sum tells.
    static SAID: AtomicU64 = AtomicU64::new(0);
    let wrong: [u64; PREMISES] = std::array::from_fn(|i| WRONG[i].load(Relaxed));
    let sum: u64 = wrong.iter().sum();
    if sum != SAID.swap(sum, Relaxed) {
        let all: Vec<String> =
            wrong.iter().zip(PREMISE_NAMES).filter(|(n, _)| **n > 0).map(|(n, name)| format!("{name} {n}")).collect();
        tracing::warn!("mip handles: premises found wrong since the start (each said once): {}", all.join("; "));
    }
}

#[cfg(test)]
mod read_pool_tests {
    use super::{Memory, ReadPool, note_brought, zero_unbrought};
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::sync::atomic::Ordering::Relaxed;

    /// A pooled buffer read by two requests that overlap: the bytes either
    /// brought stay whichever landed last, and only the bytes neither
    /// brought are zeroed, whatever the reused block held there. (Zeroing
    /// past what each brought at its landing overwrote, with the larger
    /// request landing last, the bytes the other had brought.)
    #[test]
    fn only_the_bytes_no_request_brought_are_zeroed() {
        let mut bytes = vec![0xEEu8; 32];
        let memory = Memory { at: bytes.as_mut_ptr(), len: bytes.len(), block: 0, unlanded: Default::default() };
        let mut brought = BTreeMap::new();
        // Request B: [8, 16) of the buffer, brought whole.
        // SAFETY: our own bytes.
        unsafe { std::ptr::write_bytes(memory.at.add(8), 0xBB, 8) };
        note_brought(&mut brought, 8, 8, 8);
        // Request A: [0, 24), lands after B, brought its first 4 bytes.
        unsafe { std::ptr::write_bytes(memory.at, 0xAA, 4) };
        note_brought(&mut brought, 0, 24, 4);
        // Request C: [26, 30), said nothing (all of it brought).
        unsafe { std::ptr::write_bytes(memory.at.add(26), 0xCC, 4) };
        note_brought(&mut brought, 26, 4, usize::MAX);
        // SAFETY: no request writes the bytes any more.
        unsafe { zero_unbrought(&memory, &brought) };
        std::mem::forget(memory);
        assert_eq!(bytes[..4], [0xAA; 4]);
        assert_eq!(bytes[4..8], [0; 4]);
        assert_eq!(bytes[8..16], [0xBB; 8], "the bytes B brought stay though A, which covers them, landed after");
        assert_eq!(bytes[16..26], [0; 10]);
        assert_eq!(bytes[26..30], [0xCC; 4]);
        assert_eq!(bytes[30..], [0; 2]);
        // A request that brought nothing notes nothing; none at all: all zeroed.
        let mut none = BTreeMap::new();
        note_brought(&mut none, 0, 16, 0);
        assert!(none.is_empty());
        let mut stale = vec![0x77u8; 8];
        let memory = Memory { at: stale.as_mut_ptr(), len: stale.len(), block: 0, unlanded: Default::default() };
        // SAFETY: as above.
        unsafe { zero_unbrought(&memory, &none) };
        std::mem::forget(memory);
        assert_eq!(stale, [0; 8]);
    }

    /// A read takes the smallest power-of-two class from 4 KiB that holds
    /// it; past 2 GiB it is not pooled.
    #[test]
    fn a_read_takes_the_smallest_class_that_holds_it() {
        assert_eq!(ReadPool::class_of(1), Some((0, 4096)));
        assert_eq!(ReadPool::class_of(4096), Some((0, 4096)));
        assert_eq!(ReadPool::class_of(4097), Some((1, 8192)));
        assert_eq!(ReadPool::class_of(3 << 20), Some((10, 4 << 20)));
        let largest = 1usize << (ReadPool::MIN_SHIFT as usize + ReadPool::CLASSES - 1);
        assert_eq!(ReadPool::class_of(largest), Some((ReadPool::CLASSES - 1, largest)));
        assert_eq!(ReadPool::class_of(largest + 1), None);
    }

    /// Blocks given back are taken again by their class only, last in
    /// first out, and the pool keeps no more than its cap.
    #[test]
    fn blocks_come_back_by_class_up_to_the_cap() {
        let mut pool = ReadPool::new();
        assert_eq!(pool.take(3, 32 << 10), None);
        assert!(pool.give(3, 32 << 10, 0x1000));
        assert!(pool.give(3, 32 << 10, 0x2000));
        assert_eq!(pool.bytes, 64 << 10);
        assert_eq!(pool.take(4, 64 << 10), None);
        assert_eq!(pool.take(3, 32 << 10), Some(0x2000));
        assert_eq!(pool.take(3, 32 << 10), Some(0x1000));
        assert_eq!(pool.bytes, 0);
        let half = ReadPool::CAP / 2;
        assert!(pool.give(15, half, 0x10_0000));
        assert!(pool.give(15, half, 0x20_0000));
        assert!(!pool.give(0, 4096, 0x3000), "past the cap the caller frees it");
        assert_eq!(pool.bytes, ReadPool::CAP);
    }

    /// While the PC is short of memory: only what no read took for a whole
    /// window goes, from the bottom, never a block taken or given back since.
    #[test]
    fn only_blocks_nobody_took_for_a_window_are_let_go() {
        let mut pool = ReadPool::new();
        let (class, block) = ReadPool::class_of(8192).unwrap();
        for at in 1..=4 {
            assert!(pool.give(class, block, at));
        }
        assert!(pool.idle().is_empty(), "the window begins");
        assert_eq!(pool.take(class, block), Some(4));
        assert_eq!(pool.take(class, block), Some(3));
        assert!(pool.give(class, block, 3));
        assert!(pool.give(class, block, 5));
        for _ in 1..ReadPool::WINDOW {
            assert!(pool.idle().is_empty(), "too soon");
        }
        assert_eq!(pool.idle(), [(1, block), (2, block)]);
        assert_eq!(pool.bytes, 2 * block);
        assert_eq!(pool.take(class, block), Some(5));
        assert_eq!(pool.take(class, block), Some(3));
        assert_eq!(pool.bytes, 0);
    }

    #[test]
    fn a_burst_that_comes_back_keeps_its_blocks_and_a_window_gives_back_so_much() {
        let mut pool = ReadPool::new();
        assert!(pool.give(0, 4096, 1));
        for look in 1..=12 {
            if look % 3 == 0 {
                assert_eq!(pool.take(0, 4096), Some(1));
                assert!(pool.give(0, 4096, 1));
            }
            assert!(pool.idle().is_empty(), "look {look}");
        }
        let mut pool = ReadPool::new();
        let mib = |n: usize| (ReadPool::class_of(n << 20).unwrap().0, n << 20);
        for (at, (class, block)) in [mib(64), mib(32), mib(16), mib(8), mib(4)].into_iter().enumerate() {
            assert!(pool.give(class, block, at));
        }
        let mut window = || (0..=ReadPool::WINDOW).flat_map(|_| pool.idle()).map(|(at, _)| at).collect::<Vec<_>>();
        assert_eq!(window(), [0], "the largest first, 64 MiB at once");
        assert_eq!(window(), [1, 2, 3, 4]);
        assert_eq!(window(), [0; 0]);
        assert_eq!(pool.bytes, 0);
    }

    /// One at a time for the tests that give blocks to the process's pool.
    fn pool_tests() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A pooled buffer's bytes stay while a request holds them and go back
    /// to the pool with the last reference (not freed), to be taken again
    /// as they were; a buffer made without the pool is zeroed.
    #[test]
    fn a_block_goes_back_with_its_last_reference() {
        let _one = pool_tests();
        let plain = Memory::zeroed(5000);
        // SAFETY: freshly made bytes, ours.
        assert!(unsafe { plain.bytes() }.iter().all(|&b| b == 0));
        drop(plain);
        // A class no other test gives to the process's pool.
        let (class, block) = ReadPool::class_of(10_000).unwrap();
        assert_eq!(block, 16 << 10);
        let layout = ReadPool::layout(block);
        // SAFETY: a layout of non-zero size.
        let at = unsafe { std::alloc::alloc_zeroed(layout) };
        let memory = std::sync::Arc::new(Memory { at, len: 10_000, block, unlanded: Default::default() });
        let held = memory.clone();
        drop(memory);
        // SAFETY: the held reference keeps the block; ours to write.
        unsafe { std::ptr::write_bytes(held.at, 0x5A, held.len) };
        let freed = super::READ_POOL_FREED.load(Relaxed);
        drop(held);
        assert_eq!(super::READ_POOL_FREED.load(Relaxed), freed, "kept, not freed");
        let taken = super::READ_POOL.lock().unwrap().take(class, block);
        assert_eq!(taken, Some(at as usize), "the block is back in its class");
        // SAFETY: the block given back above, of `block` bytes, ours again.
        assert_eq!(unsafe { *at }, 0x5A, "taken again as it was, not zeroed");
        unsafe { std::alloc::dealloc(at, layout) };
    }

    /// The requests of a read, asked for on the thread that made its buffer,
    /// name the buffer's bytes with no look at the handles' map, each byte
    /// once: what is asked again, or lies past the buffer, or is another
    /// thread's question, is looked up. The buffer completes at the last
    /// landing, and nothing keeps its memory after it.
    #[test]
    fn the_requests_of_a_read_are_counted_on_its_memory() {
        let _one = pool_tests();
        let size = 5 * 4096usize;
        let at = super::read_into(super::HANDLE | 0xFF_FFFF, 0, size as u64) as usize;
        let registered = || super::with_mips(|m| m.buffers.contains_key(&at));
        let on_memory = || super::with_mips(|m| m.buffers[&at].memory.unlanded.load(Relaxed));
        assert!(super::asked(at + size - 8, 16).is_none(), "past the buffer");
        assert!(super::asked(at - 8, 16).is_none(), "before it");
        assert!(super::asked(at, 0).is_none(), "nothing asked");
        // Under the handles' lock: the question takes it not.
        let first = super::with_mips(|_| super::destination(at, 4096));
        assert_eq!(on_memory(), 1);
        // Another thread's question is looked up, and counted beside it.
        let second = std::thread::spawn(move || super::destination(at + 4096, 4096)).join().unwrap();
        assert_eq!(on_memory(), 2);
        let rest = super::with_mips(|_| super::destination(at + 2 * 4096, 3 * 4096));
        assert_eq!(on_memory(), 3);
        for hold in [&first, &second, &rest] {
            let super::Destination::Buffer(h) = hold else { panic!("a buffer destination") };
            assert_eq!(h.memory.at as usize, at);
        }
        super::landed(rest, true);
        super::landed(first, true);
        assert!(registered(), "bytes left to land");
        let super::Destination::Buffer(held) = &second else { unreachable!() };
        let memory = held.memory.clone();
        super::landed(second, true);
        assert!(!registered());
        // (The thread's own count goes with the bytes left to ask for: 4096,
        // which the other thread asked for, until its next buffer.)
        assert_eq!(super::ASKED.get().left, 4096);
        let next = super::read_into(super::HANDLE | 0xFF_FFFF, 0, 64) as usize;
        assert_eq!(Arc::strong_count(&memory), 1, "no hold left on the memory");
        let whole = super::with_mips(|_| super::destination(next, 64));
        assert_eq!(super::ASKED.get().left, 0);
        assert!(super::asked(next, 64).is_none(), "asked for once");
        super::landed(whole, true);
        assert!(matches!(super::destination(next, 64), super::Destination::Title), "landed whole");
    }

    /// A request of no bytes beside a whole one: it holds no byte the
    /// buffer waits for, so once the whole one has landed the pooled buffer
    /// is complete (its bytes no request brought zeroed) and its memory let
    /// go, whether the empty one landed before or not at all yet.
    #[test]
    fn an_empty_request_does_not_keep_a_pooled_buffer_from_completing() {
        let _one = pool_tests();
        for empty_lands_first in [true, false] {
            let (_, block) = ReadPool::class_of(64).unwrap();
            let layout = ReadPool::layout(block);
            // SAFETY: a layout of non-zero size.
            let at = unsafe { std::alloc::alloc(layout) };
            // SAFETY: the block's bytes, ours; stale bytes of an earlier read.
            unsafe { std::ptr::write_bytes(at, 0xEE, 64) };
            let memory = Arc::new(Memory { at, len: 64, block, unlanded: Default::default() });
            super::with_mips(|m| {
                m.buffers.insert(
                    at as usize,
                    super::Buffer {
                        handle: 0,
                        change: None,
                        offset: 0,
                        memory: memory.clone(),
                        landed: BTreeMap::new(),
                        covered: 0,
                        failed: false,
                        brought: BTreeMap::new(),
                        check: None,
                    },
                )
            });
            super::BUFFERS.fetch_add(1, Relaxed);
            let empty = super::destination(at as usize + 8, 0);
            let whole = super::destination(at as usize, 64);
            let super::Destination::Buffer(w) = &whole else { panic!("a buffer destination") };
            // SAFETY: the buffer's bytes, held by the request.
            unsafe { std::ptr::write_bytes(at, 0xAA, 4) };
            w.brought(4);
            let empty = if empty_lands_first {
                super::landed(empty, true);
                None
            } else {
                Some(empty)
            };
            super::landed(whole, true);
            assert!(
                super::with_mips(|m| !m.buffers.contains_key(&(at as usize))),
                "complete once the whole request has landed (empty one landed first: {empty_lands_first})"
            );
            // SAFETY: the test's reference keeps the bytes.
            let bytes = unsafe { std::slice::from_raw_parts(at, 64) }.to_vec();
            assert_eq!(bytes[..4], [0xAA; 4]);
            assert_eq!(bytes[4..], [0; 60], "the bytes no request brought zeroed");
            if let Some(empty) = empty {
                super::landed(empty, true);
            }
            assert_eq!(Arc::strong_count(&memory), 1, "no hold left on the memory");
            drop(memory);
        }
    }

    /// Through [`destination`] and [`landed`], a pooled buffer of two
    /// requests that overlap: the larger lands first, covering every byte,
    /// while the other still writes; the buffer is not complete until that
    /// one has landed too, and then only the bytes neither brought are
    /// zeroed (the other's, written after the first landed, stay).
    #[test]
    fn a_pooled_buffer_is_zeroed_where_nothing_landed_once_every_request_has() {
        let _one = pool_tests();
        let (_, block) = ReadPool::class_of(64).unwrap();
        let layout = ReadPool::layout(block);
        // SAFETY: a layout of non-zero size.
        let at = unsafe { std::alloc::alloc(layout) };
        // SAFETY: the block's bytes, ours; stale bytes of an earlier read.
        unsafe { std::ptr::write_bytes(at, 0xEE, 64) };
        let memory = Arc::new(Memory { at, len: 64, block, unlanded: Default::default() });
        super::with_mips(|m| {
            m.buffers.insert(
                at as usize,
                super::Buffer {
                    // No handle: its bytes are zeroed and dropped, nothing detiled.
                    handle: 0,
                    change: None,
                    offset: 0,
                    memory: memory.clone(),
                    landed: BTreeMap::new(),
                    covered: 0,
                    failed: false,
                    brought: BTreeMap::new(),
                    check: None,
                },
            )
        });
        super::BUFFERS.fetch_add(1, Relaxed);
        let whole = super::destination(at as usize, 64);
        let part = super::destination(at as usize + 8, 8);
        let (super::Destination::Buffer(a), super::Destination::Buffer(b)) = (&whole, &part) else {
            panic!("two buffer destinations")
        };
        // SAFETY: the buffer's bytes, held by both requests.
        let bytes = || unsafe { std::slice::from_raw_parts(at, 64) }.to_vec();
        // Whether the buffer is still registered: a probe request that
        // brought nothing, landed at once (every hold ends in `landed`).
        let registered = || {
            let probe = super::destination(at as usize, 1);
            let is = matches!(&probe, super::Destination::Buffer(_));
            if let super::Destination::Buffer(hold) = &probe {
                hold.brought(0);
            }
            super::landed(probe, true);
            is
        };
        unsafe { std::ptr::write_bytes(at, 0xAA, 4) };
        a.brought(4);
        super::landed(whole, true);
        assert!(registered(), "every byte covered, but a request still writes: not complete");
        assert_eq!(bytes()[4..8], [0xEE; 4], "nothing zeroed while a request still writes");
        unsafe { std::ptr::write_bytes(at.add(8), 0xBB, 8) };
        b.brought(8);
        super::landed(part, true);
        assert!(!registered(), "complete once the last request has landed");
        let after = bytes();
        assert_eq!(after[..4], [0xAA; 4]);
        assert_eq!(after[4..8], [0; 4]);
        assert_eq!(after[8..16], [0xBB; 8]);
        assert_eq!(after[16..], [0; 48]);
        drop(memory);
    }
}

#[cfg(test)]
mod first_seen_tests {
    use super::first_seen;
    use crate::host::FastMap;

    /// A texture of the simulated send: its key and the state it is in.
    #[derive(Clone, Debug, PartialEq)]
    struct Entry {
        key: usize,
        state: u32,
    }

    enum Op {
        Upload(usize),
        Copy(usize, usize),
        Shows(usize),
    }

    /// The find `Host::mips_send` had before: a look through every entry.
    fn linear(list: &mut Vec<Entry>, key: usize, make: impl FnOnce() -> Option<Entry>) -> Option<usize> {
        if let Some(i) = list.iter().position(|e| e.key == key) {
            return Some(i);
        }
        list.push(make()?);
        Some(list.len() - 1)
    }

    /// A small fixed generator, so a failure is the same every run.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: u64) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) % n) as usize
        }
    }

    /// `Host::mips_send`'s walk over `ops` with `find`: every barrier (key,
    /// from, to), copy and show in the order recorded, then each texture to
    /// its resting state in first-seen order; and the entries at the end.
    /// A key in `absent` has no texture its first `absent[key]` asks (the
    /// host had no memory for it then), and is skipped like the send does.
    type Make<'a> = &'a mut dyn FnMut() -> Option<Entry>;
    type Find<'a> = &'a mut dyn FnMut(&mut Vec<Entry>, usize, Make<'_>) -> Option<usize>;

    fn walk(
        ops: &[Op],
        absent: &[u32],
        mut find: impl FnMut(&mut Vec<Entry>, usize, Make<'_>) -> Option<usize>,
    ) -> (Vec<String>, Vec<Entry>) {
        let mut asks = vec![0u32; absent.len()];
        let mut seen: Vec<Entry> = Vec::new();
        let mut trace = Vec::new();
        let mut get = |seen: &mut Vec<Entry>, key: usize, find: Find<'_>| {
            let mut make = || {
                asks[key] += 1;
                (asks[key] > absent[key]).then(|| Entry { key, state: (key % 3) as u32 })
            };
            find(seen, key, &mut make)
        };
        fn move_to(seen: &mut [Entry], i: usize, state: u32, trace: &mut Vec<String>) {
            if seen[i].state != state {
                trace.push(format!("barrier {} {}->{}", seen[i].key, seen[i].state, state));
                seen[i].state = state;
            }
        }
        for op in ops {
            match *op {
                Op::Upload(into) => {
                    let Some(i) = get(&mut seen, into, &mut find) else { continue };
                    move_to(&mut seen, i, 10, &mut trace);
                    trace.push(format!("upload {into} at {i}"));
                }
                Op::Copy(from, into) => {
                    let f = get(&mut seen, from, &mut find);
                    let i = get(&mut seen, into, &mut find);
                    let (Some(f), Some(i)) = (f, i) else { continue };
                    move_to(&mut seen, f, 11, &mut trace);
                    move_to(&mut seen, i, 10, &mut trace);
                    trace.push(format!("copy {from}->{into} at {f}->{i}"));
                }
                Op::Shows(key) => {
                    let _ = get(&mut seen, key, &mut find);
                    trace.push(format!("shows {key}"));
                }
            }
        }
        for i in 0..seen.len() {
            let rest = 20 + (seen[i].key % 2) as u32;
            move_to(&mut seen, i, rest, &mut trace);
        }
        (trace, seen)
    }

    /// The map finds what the look through found, in the same order, over
    /// generated sends: keys repeated, copies between them, keys with no
    /// texture at first (asked again later, and then recorded), empty sends.
    #[test]
    fn the_map_finds_what_the_look_through_found() {
        let mut rng = Lcg(0x5EED);
        for round in 0..400 {
            let keys = 1 + rng.next(if round % 4 == 0 { 3 } else { 60 });
            let len = rng.next(300);
            let absent: Vec<u32> = (0..keys).map(|_| if rng.next(5) == 0 { 1 + rng.next(3) as u32 } else { 0 }).collect();
            let ops: Vec<Op> = (0..len)
                .map(|_| match rng.next(4) {
                    0 | 1 => Op::Upload(rng.next(keys as u64)),
                    2 => Op::Copy(rng.next(keys as u64), rng.next(keys as u64)),
                    _ => Op::Shows(rng.next(keys as u64)),
                })
                .collect();
            let old = walk(&ops, &absent, |seen, key, make| linear(seen, key, make));
            let mut at = FastMap::default();
            let new = walk(&ops, &absent, |seen, key, make| first_seen(seen, &mut at, key, make));
            assert_eq!(old, new, "round {round}: {keys} keys, {len} ops");
            assert_eq!(at.len(), new.1.len(), "round {round}: one place per entry");
        }
    }

    /// A key with no texture is not recorded: asked again at its next op,
    /// it lands after the keys found in between.
    #[test]
    fn a_key_with_nothing_is_asked_again() {
        let mut list = Vec::new();
        let mut at = FastMap::default();
        assert_eq!(first_seen(&mut list, &mut at, 7, || None::<u32>), None);
        assert_eq!(first_seen(&mut list, &mut at, 3, || Some(3)), Some(0));
        assert_eq!(first_seen(&mut list, &mut at, 7, || Some(7)), Some(1));
        assert_eq!(first_seen(&mut list, &mut at, 3, || panic!("already there")), Some(0));
        assert_eq!(list, [3, 7]);
    }
}
