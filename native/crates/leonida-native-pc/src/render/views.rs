//! Every view the game's programs can ask for, by the number they ask with (`docs/PC_RENDER.md`, "Views").
//!
//! The engine keeps its persistent views in one heap and names a view by its place there; the finished programs index the card's heap
//! with the same number. So slot `n` here is record `n` there, written when the engine writes the record ([`Views::record`], from the one
//! function every creator ends in). Behind the title's slots lie ours: the arena as one raw view, the four views every signature has
//! (tables, shifts, a null, strides), and a ring for the views of one draw ([`Blocks`]).
//!
//! Several heaps hold the same slots: those programs see, of which each list has one ([`heaps`]), and a plain one that is written first and that views are
//! copied from (reading a seen one is slow).
//!
//! A program gets its views by a table of **words**, one for each entry: the slot's number, for a raw view with its shift, or the short
//! address of constants. The engine's ready tables are runs of its persistent records, so the words of all of those, in their order, are
//! those tables' words already ([`Views::table`]): nothing is copied for them, and a record written anew is right in every table.
//!
//! What the engine puts into a ready table is as a rule a copy of another persistent record, once a frame each. The place in the table has
//! no view of its own then: its words name the other's ([`Views::entry`], [`Places`]). A persistent view itself is always in the slot with its
//! place's number, for programs that find that number in the game's data.
//!
//! A texture of the game's files can take milliseconds to be there: its slot holds nothing until it is. All of them are ours ([`Files`], which
//! tells the slots when something has come, [`Shows`]): those the engine streams, those it loads with a resource, and those it writes itself into
//! memory of its own. A texture the game draws or computes is made when it first does ([`Textures::of`]): its slots hold nothing until then
//! ([`Views::born`]).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::AcqRel, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::brought::Reader;
use super::cvv;
use super::decode::{self, BufferView, Form, Why};
use super::fast::Map;
use super::files::{self, FileTexture, Files, For, Seen, Shows};
use super::files_card::small::{Small, Taken};
use super::fresh::{Behind, Of};
use super::ours::{self, Kind};
use super::places::Places;
use super::records::{self, SHAPES, Says, Shapes, Words};
use super::resources::{self, Hears, Name, What};
use super::samplers::{self, Samplers};
use super::slots::{self, Slot};
use super::slow::{self, On};
use super::space::{Space, Wants};
use super::textures::{Shape, Tex, Textures, as_desc};
use crate::d3d::err;
use crate::system::pieces;
use crate::title::get;

pub(super) mod heaps;
pub(super) use heaps::{Bound, Visible};
use heaps::{Heaps, To};

/// Slots of the title's records (`view_heap_layout.hlsli`: the numbers are built into the programs).
pub(crate) const TITLE: u32 = 606_782;
/// A view of nothing.
pub(crate) const NULL: u32 = 606_782;
/// The first 2 GiB of the title's space as one raw view: the arena, whose pieces are named by their address in the table's word.
pub(crate) const ARENA: u32 = 606_783;
/// t252..t255 of every root signature.
pub(crate) const SYSTEM: u32 = 606_784;
const RING: u32 = SYSTEM + 4;
pub(crate) const SLOTS: u32 = 1_000_000;
/// Views a recorder takes at a time.
pub(crate) const BLOCK: u32 = 256;
/// How many of these there are.
const BLOCKS: u64 = ((SLOTS - 1 - RING) / BLOCK) as u64;
/// The last of them are no list's: a recorder that gets no block writes there what nobody is to read ([`Views::spare`]). (One for each recorder; there are fewer.)
const SPARES: u64 = 32;
/// Bytes the arena's view shows.
pub(crate) const ARENA_BYTES: u64 = 0x7fff_0000;
/// Entries of the shift and stride lists.
const LISTED: u32 = 1 << 21;
/// Samplers of the title's heap.
pub(crate) const SAMPLERS: u32 = 128;
/// Samplers of ours: programs name them by number too, some with a number of up to eleven bits.
const SAMPLER_SLOTS: u32 = 2048;

/// What a place for a sampler has before the engine writes one there: linear, and repeating. Past the engine's own, where nobody ever writes, it ends at the
/// texture's edge: a program that works out such a number (those of marks on the ground do) would mix in the opposite edge.
fn unwritten(slot: u32) -> [u32; 13] {
    let past = if slot < SAMPLERS { D3D12_TEXTURE_ADDRESS_MODE_WRAP } else { D3D12_TEXTURE_ADDRESS_MODE_CLAMP }.0 as u32;
    [D3D12_FILTER_MIN_MAG_MIP_LINEAR.0 as u32, past, past, past, 0, 1, 0, 0, 0, 0, 0, 0, f32::MAX.to_bits()]
}

/// Frames after which no list reads a view that was written over, or a place that was given back.
pub(super) const FRAMES: u64 = 6;
/// The same for a block of the ring: as many frames as [`super::ends::BEHIND`] waits for the card, so a block is given back only
/// after the card is known to be through every list that could name it. (Keeping one frame more made the ring overflow on heavy
/// frames: four frames of ~370 blocks did not fit in its 1,535 blocks.)
const RING_FRAMES: usize = super::ends::BEHIND;
/// How long after a buffer's views the engine has said that it made the buffer.
const ANNOUNCED: Duration = Duration::from_micros(200);
/// Frames in which every persistent slot is looked at once ([`Views::look_through`]).
const ROUND: u32 = 32;
/// The bytes of the persistent records' words at the beginning of the tables' buffer: once plain, once with the shifts of raw views.
pub(crate) const WORDS: u64 = (2 * 4 * TITLE as u64).next_multiple_of(65536);
/// A word with this bit names bytes: the rest is a short address divided by 16.
pub(crate) const BYTES: u32 = 1 << 31;

/// The word that names constants or raw bytes at a short address.
#[inline]
pub(crate) fn short_word(short: u64) -> u32 {
    BYTES | (short / 16) as u32
}

/// The unsigned format with the layout of a 16-bit float or signed one.
fn unsigned_twin(format: u32) -> Option<u32> {
    match format {
        10 | 14 => Some(12),
        34 | 38 => Some(36),
        54 | 59 => Some(57),
        _ => None,
    }
}

/// A buffer of ours the processor writes in place.
pub(crate) struct Mapped {
    pub(crate) resource: ID3D12Resource,
    pub(crate) va: u64,
    pub(crate) cpu: usize,
    pub(crate) bytes: u64,
    /// Its address in the title's space, below [`super::space::SHORT`] (0: it has none).
    pub(crate) short: u64,
}

#[cfg(test)]
thread_local! {
    /// What lies in memory as a test's thread is given it, over and over: nobody promises that new memory is nought.
    pub(crate) static OLD: std::cell::Cell<Option<[u32; 4]>> = const { std::cell::Cell::new(None) };
}

impl Mapped {
    pub(crate) fn new(device: &ID3D12Device, bytes: u64) -> Result<Mapped, String> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut r: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_DESC {
            SizeInBytes: bytes.next_multiple_of(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT.into()),
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
            Alignment: D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT.into(),
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
        };
        // (`cvv::heap` notes its own.)
        let _call = cvv::by_windows(device).then(|| super::asked::begins(super::asked::What::Heap, "a mapped buffer", bytes));
        // SAFETY: a plain creation, mapped for good.
        unsafe {
            if cvv::by_windows(device) {
                device.CreateCommittedResource(&heap.Properties, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r)
            } else {
                // (The buffer keeps its heap.)
                device.CreatePlacedResource(&cvv::heap(device, &heap, Kind::Tables)?, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r)
            }
            .map_err(err("a mapped buffer"))?;
            let resource = r.ok_or("no buffer")?;
            // (`cvv::heap` counts its own.)
            if cvv::by_windows(device) {
                ours::counted(Kind::Tables, &resource, bytes);
            } else {
                ours::lies(cvv::counts_as(device, Kind::Tables), &resource, bytes);
            }
            let mut cpu = std::ptr::null_mut();
            resource.Map(0, None, Some(&mut cpu)).map_err(err("its mapping"))?;
            #[cfg(test)]
            if let Some(old) = OLD.get() {
                (0..bytes as usize / 4).for_each(|n| cpu.cast::<u32>().add(n).write(old[n % 4]));
            }
            Ok(Mapped { va: resource.GetGPUVirtualAddress(), cpu: cpu as usize, resource, bytes, short: 0 })
        }
    }

    #[inline]
    pub(crate) fn put(&self, entry: u32, word: u32) {
        debug_assert!(u64::from(entry) * 4 < self.bytes);
        // SAFETY: inside the mapping, which lives as long as we do.
        unsafe { (self.cpu as *mut u32).add(entry as usize).write_volatile(word) }
    }
}

// SAFETY: the resource is free-threaded, the rest numbers.
unsafe impl Send for Mapped {}
// SAFETY: as above.
unsafe impl Sync for Mapped {}

/// `LEONIDA_NATIVE_RENDER_NOTHING_BY_KIND=0`: views of nothing that programs write to are views of a texture or a buffer to read, as they were.
fn by_kind() -> bool {
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| std::env::var("LEONIDA_NATIVE_RENDER_NOTHING_BY_KIND").map_or(true, |v| v.trim() != "0"))
}

fn empty_uav_words(dimension: u32, texture_format: Option<u32>) -> [u32; 10] {
    let mut w = [0u32; 10];
    (w[0], w[1]) = (texture_format.unwrap_or(28), dimension);
    match dimension {
        decode::BUFFER => (w[0], w[4], w[8]) = (39, 1, 1),
        3 | 5 | 8 => w[4] = 1,
        2 | 4 => {}
        6 if texture_format.is_some() => {}
        7 if texture_format.is_some() => w[3] = 1,
        _ => w[1] = 4,
    }
    w
}

/// A heap by its numbers.
struct Heap {
    heap: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: usize,
}

impl Heap {
    fn new(device: &ID3D12Device, kind: D3D12_DESCRIPTOR_HEAP_TYPE, count: u32, seen: bool) -> Result<Heap, String> {
        let flags = if seen { D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE } else { D3D12_DESCRIPTOR_HEAP_FLAG_NONE };
        // SAFETY: plain creations and queries.
        unsafe {
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: count, Flags: flags, NodeMask: 0 })
                .map_err(err("a descriptor heap"))?;
            ours::views(device, &heap);
            let gpu = if seen { heap.GetGPUDescriptorHandleForHeapStart().ptr } else { 0 };
            Ok(Heap { cpu: heap.GetCPUDescriptorHandleForHeapStart().ptr, gpu, step: device.GetDescriptorHandleIncrementSize(kind) as usize, heap })
        }
    }
    #[inline]
    fn at(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.cpu + slot as usize * self.step }
    }
    #[inline]
    fn card(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.gpu + u64::from(slot) * self.step as u64 }
    }
}

// SAFETY: descriptor heaps are free-threaded; writes to one slot at a time are the caller's to order.
unsafe impl Send for Heap {}
// SAFETY: as above.
unsafe impl Sync for Heap {}

/// So long is a block waited for that lists may still read ([`Blocks::free`]). The card is at the oldest frame then, and a third of one at 60 a second is enough for its end as
/// a rule. If not, a list stays open or the card is stuck, and a longer wait would only be one more picture that comes late.
const ROOM: Duration = Duration::from_millis(5);

/// Blocks of something used round and round, each for some frames.
pub(crate) struct Blocks {
    count: u64,
    next: AtomicU64,
    /// Blocks before this one are free again.
    done: AtomicU64,
    /// Where each of the last frames ended, and when.
    ends: Mutex<VecDeque<(u64, Instant)>>,
    /// Blocks handed out though a list may still read them ([`Self::take`]), or not handed out for that ([`Self::free`]).
    pub(crate) over: AtomicU64,
    pub(crate) most: AtomicU64,
    /// Those that were waited for and came; and what `done` was, and one more, when one did not.
    waited: AtomicU64,
    in_vain: AtomicU64,
}

impl Blocks {
    pub(crate) fn new(count: u64) -> Blocks {
        Blocks {
            count,
            next: AtomicU64::new(0),
            done: AtomicU64::new(0),
            ends: Mutex::new(VecDeque::new()),
            over: AtomicU64::new(0),
            most: AtomicU64::new(0),
            waited: AtomicU64::new(0),
            in_vain: AtomicU64::new(0),
        }
    }
    pub(crate) fn take(&self) -> u64 {
        let n = self.next.fetch_add(1, Relaxed);
        if n - self.done.load(Relaxed) >= self.count {
            self.over.fetch_add(1, Relaxed);
        }
        n % self.count
    }

    /// One that no list reads. If lists may read them all as far as frames say, the card is asked how far it is, and waited for, [`ROOM`] at the most. `through`: whether it
    /// is through with every list that was begun before a time. `None`: that was in vain.
    pub(crate) fn free(&self, through: &dyn Fn(Instant) -> bool) -> Option<u64> {
        self.next_free().or_else(|| self.made_free(through))
    }

    fn next_free(&self) -> Option<u64> {
        let room = |n: u64| (n.saturating_sub(self.done.load(Acquire)) < self.count).then_some(n + 1);
        self.next.fetch_update(Relaxed, Relaxed, room).ok().map(|n| n % self.count)
    }

    #[cold]
    fn made_free(&self, through: &dyn Fn(Instant) -> bool) -> Option<u64> {
        let began = Instant::now();
        let block = loop {
            self.look_back(through);
            if let Some(block) = self.next_free() {
                self.waited.fetch_add(1, Relaxed);
                break Some(block);
            }
            // (Who comes after one that waited in vain does not wait as well: a frame has thousands of draws.)
            let here = self.done.load(Acquire) + 1;
            if self.in_vain.load(Relaxed) == here || began.elapsed() >= ROOM {
                self.in_vain.store(here, Relaxed);
                self.over.fetch_add(1, Relaxed);
                break None;
            }
            std::thread::sleep(Duration::from_micros(200));
        };
        super::slow::spent(super::slow::On::Lists, began);
        block
    }

    /// Frames the card is through with give their blocks back, before so many others have ended. (It has to be through with the lists of the frame behind it, too: a recorder
    /// may have taken its block just before a frame ended here, and begin another list with it until it hears of that.)
    fn look_back(&self, through: &dyn Fn(Instant) -> bool) {
        let mut ends = self.ends.lock().unwrap_or_else(|e| e.into_inner());
        while let (Some(&(end, _)), Some(&(_, later))) = (ends.front(), ends.get(1))
            && through(later)
        {
            ends.pop_front();
            self.done.store(end, Release);
        }
    }

    pub(crate) fn frame(&self) {
        let mut ends = self.ends.lock().unwrap_or_else(|e| e.into_inner());
        let next = self.next.load(Relaxed);
        self.most.fetch_max(next - ends.back().map_or(0, |e| e.0), Relaxed);
        ends.push_back((next, Instant::now()));
        if ends.len() > RING_FRAMES {
            self.done.store(ends.pop_front().map_or(0, |e| e.0), Release);
        }
    }

    /// As of now, for the report on a card that is lost. (No lock: whoever has it may be the one that is lost with it.)
    pub(super) fn says(&self) -> String {
        let used = self.next.load(Relaxed).saturating_sub(self.done.load(Relaxed));
        format!("{used} of {} in use, at most {} in a frame, {} too many", self.count, self.most.load(Relaxed), self.over.load(Relaxed))
    }
}

/// Copies of constants that lie where the programs cannot name them, each as long as a slot shows it.
struct Copies {
    memory: Mapped,
    /// Places that are free, by size (256 bytes and its doubles), and where nothing was ever put.
    free: [Vec<u64>; 9],
    next: u64,
    /// The copy a slot shows: its size and its place.
    of: HashMap<u32, (usize, u64)>,
    /// Copies no slot shows any more, and since when.
    old: VecDeque<(u64, usize, u64)>,
    /// Some of the frame's: where they are from and a sum of what was there, to see whether the engine still writes there.
    look: Vec<(u64, u32, u64)>,
}

/// Bytes for all of them. (Of the title's own memory constants are hardly ever shown: in 25 minutes of play not once.)
const COPIES: u64 = 8 << 20;
/// Copies of a frame that are looked at again.
const LOOKS: usize = 64;

impl Copies {
    /// A place for `size` bytes that `slot` shows from now on.
    fn place(&mut self, slot: u32, size: u32, frame: u64) -> Option<u64> {
        let class = (size.next_power_of_two().max(256) / 256).trailing_zeros() as usize;
        let at = match self.free.get_mut(class)?.pop() {
            Some(at) => at,
            None if self.next + (256 << class) <= self.memory.bytes => {
                self.next += 256 << class;
                self.next - (256 << class)
            }
            None => return None,
        };
        if let Some((class, at)) = self.of.insert(slot, (class, at)) {
            self.old.push_back((frame, class, at));
        }
        Some(at)
    }

    fn frame(&mut self, now: u64) {
        while self.old.front().is_some_and(|(since, ..)| since + FRAMES <= now) {
            let (_, class, at) = self.old.pop_front().expect("just seen");
            self.free[class].push(at);
        }
    }
}

/// A sum over the title's bytes.
///
/// # Safety
/// They are readable.
unsafe fn sum(address: u64, size: u32) -> u64 {
    // SAFETY: the caller's.
    let bytes = unsafe { std::slice::from_raw_parts(address as *const u8, size as usize) };
    bytes.chunks(8).fold(0xcbf2_9ce4_8422_2325, |sum, c| {
        let mut w = [0; 8];
        w[..c.len()].copy_from_slice(c);
        (sum ^ u64::from_le_bytes(w)).wrapping_mul(0x100_0000_01b3).rotate_left(23)
    })
}

/// What a slot's view shows, alive as long as the slot says so.
#[derive(Clone)]
enum Keep {
    Ours(Arc<Tex>),
    File(FileTexture),
    /// What a list took along ([`Views::took_along`]): no lasting slot shows it.
    Along(Taken),
}

/// Beside a texture's address in [`Views::stands_in`] (an interface lies on 8 bytes at least): the slot was seen to keep that very texture. Whoever writes
/// the slot's view writes the address without it, and whoever changes what the slot keeps takes it away under the lock it is set under.
/// (Origin: `native/NOTICE.md`.)
const SEEN_KEPT: usize = 1;
/// `0`: every slot that shows a texture is looked at in each round.
const LOOK_ONCE: &str = "LEONIDA_NATIVE_RENDER_LOOK_ONCE";

/// Whether a slot where this stands has to be looked at: it shows a texture, and its view or what it keeps has changed since it was found right.
#[inline]
fn unsure(stands: usize) -> bool {
    // (Not two branches: slots with a texture and without lie side by side in no order.)
    (stands != 0) & (stands & SEEN_KEPT == 0)
}

/// How long work that is done only once waits for a texture whose bytes are on their way ([`Views::bring`]).
const BRING: Duration = Duration::from_millis(if cfg!(test) { 2_000 } else { 50 });
/// And how long for one the title writes again and again (a film's picture, its own small map of depths): the slot shows the one before, which
/// is a frame old, and the next frame has it.
const BRING_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 8 });

/// What a slot waits for ([`Slot::waits`]): a texture of the files is on its way to it, that is worth waiting for (nobody has in vain), and it is one
/// the title writes itself, or has written [`COUNTED`] times since the slot shows it. Above these the slot counts what came to it.
const COMING: u8 = 1;
const WORTH: u8 = 2;
const WRITTEN: u8 = 4;
const OFTEN: u8 = 8;
const CAME: u8 = 16;
const COUNTED: u8 = u8::MAX / CAME + 1;

/// A slot that shows a texture of the files' kind.
/// A view of a texture of ours nothing was done with yet: the slot shows nothing, in its turn `turn`.
#[derive(Clone)]
struct Unborn {
    slot: u32,
    turn: u32,
    /// What the view was asked for with ([`Views::own`]).
    shape: [u32; 14],
    words: Option<[u32; 10]>,
    unordered: bool,
}

/// A view that is not shown yet ([`Views::late`]).
struct Late {
    /// Calls up to this one were sent before its memory was there.
    since: u64,
    of: Of,
    /// The next lists that are sent have to have it. (Else the place shows what it did a little longer, a texture of the files with fewer levels.)
    needed: bool,
    /// Written in this frame.
    frame: u64,
    /// The heaps it is to go into ([`Views::put`]).
    owed: u8,
}

struct Shown {
    /// Its object, or its address where the view has no object.
    what: u64,
    says: Says,
    turn: u32,
}

#[derive(Default)]
pub(crate) struct Counts {
    /// Slots with a texture that were emptied because their place borrows another's, and those found showing one they did not keep.
    vacated: AtomicU64,
    empty_uavs_kept: AtomicU64,
    stale: AtomicU64,
    /// Of `files_shown`: how many slots had a view written for that, and how many of those showed a texture until then.
    files_wrote: AtomicU64,
    files_over: AtomicU64,
    /// Arrivals that brought what was there already: nothing was written.
    files_same: AtomicU64,
    /// Lasting slots that showed a texture of the files when the engine had another put there, or nothing, at once.
    replaced: AtomicU64,
    pub(crate) records: AtomicU64,
    buffers: AtomicU64,
    constants: AtomicU64,
    ours: AtomicU64,
    files: AtomicU64,
    files_shown: AtomicU64,
    /// Views of textures of the files that have no memory yet. (The engine writes them anew when they do.)
    empty: AtomicU64,
    /// Waited for, for work that may be done only once ([`Views::bring`]): came, did not, microseconds in all, the longest.
    brought: AtomicU64,
    without: AtomicU64,
    bringing: AtomicU64,
    bringing_most: AtomicU64,
    samplers: AtomicU64,
    /// Records past the title's slots, and the highest number seen.
    beyond: AtomicU64,
    highest: AtomicU64,
    /// Typed views that begin between two texels of the buffer they lie in.
    between: AtomicU64,
    /// Views of one draw, and those of memory nobody had said a buffer lies in.
    transient: AtomicU64,
    loose: AtomicU64,
    /// Views written again because their buffer got other memory ([`Views::moved`]).
    moved: AtomicU64,
    /// Constants without a short address: programs that take them for raw bytes read nothing.
    long: AtomicU64,
    /// Constants that begin between two multiples of 256 bytes.
    off: AtomicU64,
    /// Places of ready tables the engine wrote, and those of them that hold a copy of another place's record.
    entries: AtomicU64,
    same: AtomicU64,
    /// Places that borrowed a view and got their own because the other place was written anew.
    given: AtomicU64,
    /// Textures of ours nobody held any more but a place that was given back, and their bytes.
    ended: AtomicU64,
    ended_bytes: AtomicU64,
    /// Records the emulation wrote because ours have no room for what the title said.
    no_room: AtomicU64,
    /// Constants copied to where programs can name them, their bytes, and of those looked at again the ones that had changed.
    copied: AtomicU64,
    copied_bytes: AtomicU64,
    changed: AtomicU64,
}

/// The decoded outcome of [`Views::raw_view`]: a draw's own buffer view, or one the old path describes.
pub(crate) enum RawView {
    Buffer(BufferView),
    /// Definitely no raw bytes.
    None,
    /// Needs the legacy translation in [`Views::raw_bytes`].
    Other,
}

/// Places that borrow another's slot while their own shows a texture that lists may read yet.
#[derive(Default)]
struct Vacant {
    /// By the frame since which they borrow. One that had a view of its own again meanwhile stands here twice.
    queue: VecDeque<(u64, u32)>,
    /// The frame that counts for each of them.
    since: HashMap<u32, u64>,
}

impl Vacant {
    /// `place` borrows from frame `now` on; `had_its_own`: until then lists were given its own slot.
    fn add(&mut self, place: u32, now: u64, had_its_own: bool) {
        // (One that goes from lender to lender is not read since the first of them.)
        if had_its_own || !self.since.contains_key(&place) {
            self.since.insert(place, now);
            self.queue.push_back((now, place));
        }
    }

    /// Those whose own slot no list reads any more in frame `now`.
    fn done(&mut self, now: u64) -> Vec<u32> {
        let mut done = Vec::new();
        while let Some(&(since, place)) = self.queue.front().filter(|(since, _)| since + FRAMES <= now) {
            self.queue.pop_front();
            if self.since.get(&place) == Some(&since) {
                self.since.remove(&place);
                done.push(place);
            }
        }
        done
    }
}

/// Views of memory that may be another soon ([`Views::may_move`]), by address and slot: how many bytes, the slot's turn, and what it shows.
#[derive(Default)]
struct Loose {
    at: BTreeMap<(u64, u32), (u64, u32, Says)>,
    /// None shows more bytes.
    longest: u64,
}

/// See the module.
pub(crate) struct Views {
    device: ID3D12Device,
    /// Those programs see.
    heaps: Heaps,
    plain: Heap,
    samplers: Heap,
    /// Formats the card reads buffers in, and those shaders write them in: a bit for each. (A view in another takes the card down.)
    texels: [u128; 2],
    shifts: Mapped,
    strides: Mapped,
    /// The draws' tables (t252), the persistent records' words first.
    pub(crate) tables: Arc<Mapped>,
    /// What each slot is asked for with every view of every draw.
    slots: Arc<[Slot]>,
    /// The texture whose view stands in a persistent slot, by its interface's address (0: none), whether the slot keeps it or not ([`SEEN_KEPT`]).
    stands_in: Box<[AtomicUsize]>,
    /// A slot found to keep what it shows is not looked at again until one of the two changes.
    look_once: bool,
    /// The format (upper 16 bits) and dimension (lower 16 bits) of each persistent texture UAV.
    /// Allocated only for the empty UAV experiment.
    texture_uavs: Box<[AtomicU32]>,
    /// Places that borrow another's slot, whose own shows a texture yet, and since which frame.
    vacant: Mutex<Vacant>,
    /// When the last two seconds began, and what [`Self::shown_so_far`] said then.
    seconds: Mutex<VecDeque<(Instant, [u64; 2])>>,
    /// What [`Self::shown_so_far`] said at the last line of the log, and the most slots since then that had shown a texture and got another view within one second.
    at_last_line: Mutex<[u64; 2]>,
    most_over: AtomicU64,
    places: Places,
    shapes: Shapes,
    described: Samplers,
    /// The slots that show textures of the files' kind. Such a texture is ours as soon as something is copied into it.
    shows: Box<[Mutex<Map<u32, Shown>>]>,
    /// Views of textures of ours nothing was done with so far, by the object: their slots show nothing.
    unborn: Mutex<Map<usize, Vec<Unborn>>>,
    /// The views of the textures of ours that are there, by the object: some are to look again when what they show came or went
    /// ([`Textures::to_be_written`], [`Textures::rests`]).
    seen_in: Mutex<Map<usize, Vec<Unborn>>>,
    /// What stands for textures whose memory went because nothing was in it, by the object.
    empty: Mutex<Map<usize, Arc<Tex>>>,
    /// Counts each slot's writes: what a thread brings for an older one is let go.
    turns: Box<[AtomicU32]>,
    /// On a Mac: places whose view is of memory that lists on their way do not know ([`Self::before_sending`]). Until then it stands in `plain` alone, and in heaps no such list has.
    late: Mutex<HashMap<u32, Late>>,
    any_late: AtomicUsize,
    /// Calls the card is through with, as far as that is known. All of them where it does not matter.
    known: AtomicU64,
    /// What each slot keeps open of the title's own memory ([`Space::pin`]; 0: nothing). None where that is open as a whole ([`pieces::later`]).
    pins: Box<[AtomicU64]>,
    keeps: Box<[Mutex<Map<u32, Keep>>]>,
    /// What was written over, until no list reads it: since which frame, and from which heap on it is not shown ([`Heaps::gone_from`]).
    old: Mutex<VecDeque<(u64, u64, Keep)>>,
    frame: AtomicU64,
    /// [`Views::let_go_of`].
    went: AtomicU64,
    /// [`Views::turned`].
    turned: AtomicU64,
    pub(crate) blocks: Blocks,
    /// Recorders that were given one of the [`SPARES`].
    spares: AtomicU64,
    copies: Mutex<Copies>,
    /// The card's address of their memory, and the short one.
    copies_at: (u64, u64),
    pub(crate) space: Arc<Space>,
    pub(crate) textures: Arc<Textures>,
    /// Who has the textures of the game's files.
    pub(crate) files: Arc<Files>,
    /// Buffer views of memory nothing stood behind when they were written: the slot, its turn, and what the record says.
    bare: Mutex<Vec<(Instant, u32, u32, Says)>>,
    any_bare: AtomicBool,
    /// Views of the title's own memory where that may be another soon ([`Space::may_go`]): the bytes, the slot, its turn, and what the record says.
    loose: Mutex<Loose>,
    pub(crate) counts: Counts,
    nulls: Mutex<HashMap<String, u64>>,
}

const SHARDS: usize = 64;

impl Views {
    /// `tables`: the buffer the draws' tables are written to (t252), longer than [`WORDS`].
    pub(crate) fn new(
        device: &ID3D12Device,
        space: Arc<Space>,
        textures: Arc<Textures>,
        tables: Arc<Mapped>,
        files: Arc<Files>,
    ) -> Result<Arc<Views>, String> {
        let keep_empty_uav = std::env::var("LEONIDA_NATIVE_RENDER_KEEP_EMPTY_UAV")
            .is_ok_and(|value| value.trim() == "1");
        if keep_empty_uav {
            tracing::info!("PC renderer: LEONIDA_NATIVE_RENDER_KEEP_EMPTY_UAV=1");
        }
        Self::new_with(device, space, textures, tables, files, keep_empty_uav, Heaps::new(device)?)
    }

    fn new_with(
        device: &ID3D12Device,
        space: Arc<Space>,
        textures: Arc<Textures>,
        tables: Arc<Mapped>,
        files: Arc<Files>,
        keep_empty_uav: bool,
        heaps: Heaps,
    ) -> Result<Arc<Views>, String> {
        let copies = space.near(COPIES)?;
        let slots = slots::slots(SLOTS);
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let tracked_uavs = if keep_empty_uav { TITLE } else { 0 };
        let v = Arc::new(Views {
            device: device.clone(),
            heaps,
            plain: Heap::new(device, kind, SLOTS, false)?,
            samplers: Heap::new(device, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, SAMPLER_SLOTS, true)?,
            texels: texels(device),
            shifts: Mapped::new(device, u64::from(LISTED) * 4)?,
            strides: Mapped::new(device, u64::from(LISTED) * 4)?,
            tables,
            places: Places::new(TITLE, slots.clone()),
            slots,
            stands_in: (0..TITLE).map(|_| AtomicUsize::new(0)).collect(),
            look_once: !std::env::var(LOOK_ONCE).is_ok_and(|v| v.trim() == "0"),
            texture_uavs: (0..tracked_uavs).map(|_| AtomicU32::new(0)).collect(),
            vacant: Mutex::default(),
            seconds: Mutex::default(),
            at_last_line: Mutex::default(),
            most_over: AtomicU64::new(0),
            shapes: Shapes::new(SHAPES),
            described: Samplers::new(),
            shows: (0..SHARDS).map(|_| Mutex::new(Map::default())).collect(),
            unborn: Mutex::default(),
            seen_in: Mutex::default(),
            empty: Mutex::default(),
            turns: (0..TITLE).map(|_| AtomicU32::new(0)).collect(),
            pins: (0..if pieces::later() { TITLE } else { 0 }).map(|_| AtomicU64::new(0)).collect(),
            keeps: (0..SHARDS).map(|_| Mutex::new(Map::default())).collect(),
            old: Mutex::new(VecDeque::new()),
            frame: AtomicU64::new(0),
            went: AtomicU64::new(0),
            turned: AtomicU64::new(0),
            blocks: Blocks::new(BLOCKS - SPARES),
            spares: AtomicU64::new(0),
            copies_at: (copies.va, copies.short),
            copies: Mutex::new(Copies {
                memory: copies,
                free: Default::default(),
                next: 0,
                of: HashMap::new(),
                old: VecDeque::new(),
                look: Vec::new(),
            }),
            space,
            textures,
            files,
            bare: Mutex::new(Vec::new()),
            any_bare: AtomicBool::new(false),
            loose: Mutex::default(),
            counts: Counts::default(),
            nulls: Mutex::new(HashMap::new()),
            late: Mutex::default(),
            any_late: AtomicUsize::new(0),
            known: AtomicU64::new(u64::MAX),
        });
        let me: Weak<Self> = Arc::downgrade(&v);
        v.files.shown_by(me);
        // Every slot shows nothing, the ring's too: programs do read some by a wrong number. (Made once and copied, twice as many each time.)
        // SAFETY: a view of nothing in our own heap.
        unsafe { device.CreateShaderResourceView(None, Some(&null_view(4)), v.plain.at(0)) };
        let mut made = 1;
        while made < SLOTS {
            let more = made.min(SLOTS - made);
            v.copy_into(&v.plain, made, 0, more);
            made += more;
        }
        (0..SLOTS).for_each(|slot| v.says(slot, 0, 0, 0, 0));
        for s in 0..SAMPLER_SLOTS {
            v.sampler(s, &unwritten(s));
        }
        let (window, at) = v.space.place_of_any(0).ok_or("the space has no first window")?;
        debug_assert_eq!(at, 0);
        v.raw(ARENA, window, 0, (ARENA_BYTES / 4) as u32);
        for (n, m) in [(0, &*v.tables), (1, &v.shifts), (3, &v.strides)] {
            v.raw(SYSTEM + n, &m.resource, 0, (m.bytes / 4) as u32);
        }
        v.says(ARENA, 0, 0, 0, 1);
        // (Nobody has any of them yet.)
        v.heaps.all().for_each(|h| v.copy_into(&h.heap, 0, 0, SLOTS));
        Ok(v)
    }

    /// From now on views of new memory go into heaps that lists have by [`Self::before_sending`] alone. Without it they are there at once, as on a PC.
    pub(crate) fn hold_new_memory_back(&self) {
        self.known.store(0, Release);
    }

    /// Lists are about to be sent, which may read any place: shows what is needed of the views of new memory, once lists that do not know it are through, and what
    /// else can be shown by now ([`super::fresh`]).
    pub(super) fn before_sending(&self, behind: &Behind) {
        if self.any_late.load(Acquire) == 0 {
            return;
        }
        // (What a place showed before is kept for [`FRAMES`]: it is no longer shown well before that.)
        let now = self.frame.load(Relaxed);
        let (needed, last) = {
            let late = self.late.lock().unwrap_or_else(|e| e.into_inner());
            let needed = late.values().filter(|l| l.needed || l.frame + FRAMES / 2 <= now).max_by_key(|l| l.since).map(|l| (l.since, l.of));
            (needed, late.values().map(|l| l.since).max().unwrap_or(0))
        };
        if let Some((since, of)) = needed {
            behind.wait(since, of);
        }
        behind.look(last);
        let known = behind.through();
        self.known.fetch_max(known, AcqRel);
        let ripe: Vec<u32> = self.late.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|(_, l)| l.since <= known).map(|(&slot, _)| slot).collect();
        for slot in ripe {
            let _making = self.places.making(slot);
            // (It waits until here: whoever writes the place anew is to see that it does.)
            let l = {
                let mut late = self.late.lock().unwrap_or_else(|e| e.into_inner());
                // (Written anew meanwhile, with a view that is later still: that one's turn comes.)
                if late.get(&slot).is_none_or(|l| l.since > known) {
                    continue;
                }
                let l = late.remove(&slot);
                self.any_late.store(late.len(), Release);
                l
            };
            self.pay(slot, l.map_or(0, |l| l.owed));
        }
    }

    /// Whether the slot has a view that waits for [`Self::before_sending`].
    fn is_late(&self, slot: u32) -> bool {
        self.any_late.load(Acquire) != 0 && self.late.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&slot)
    }

    /// The whole texture of the files that the title has a handle of, for a list that is recorded now.
    pub(crate) fn whole_file(&self, handle: u64) -> Option<FileTexture> {
        let t = self.files.now(handle, None, BRING)?;
        self.past(Keep::File(t.clone()), To::Now);
        Some(t)
    }

    /// The same of a texture the title fills itself, by its memory. `known`: only one that was asked for before.
    pub(crate) fn whole_in_memory(&self, address: u64, shape: &[u32; 14], known: bool) -> Option<FileTexture> {
        self.whole_file(if known { self.files.known(address, shape) } else { self.files.plain(address, shape) }?)
    }

    /// Keeps something until no list reads it. `to`: how what showed it was written over. (Said behind that: another heap may become the present one in between.)
    fn past(&self, k: Keep, to: To) {
        let gone = self.heaps.gone_from(to);
        self.old.lock().unwrap_or_else(|e| e.into_inner()).push_back((self.frame.load(Relaxed), gone, k));
    }

    /// The heap the next list would get, for one who only looks at it.
    pub(super) fn present(&self) -> Arc<Visible> {
        self.heaps.present_one()
    }
    #[inline]
    pub(crate) fn sampler_card(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        self.samplers.card(slot)
    }
    /// Where an address the card could not read lies beside the heaps, on a card whose places are addresses (AMD's): a program that opens a
    /// place outside a heap reads there.
    pub(crate) fn beside(&self, va: u64) -> Option<String> {
        let of = |heap: &Heap, count: u32, what: &str| {
            let (from, step) = (heap.gpu, heap.step as u64);
            // (The heaps lie in one stretch of 4 GiB, and so does whatever a place of 32 bits comes to.)
            if from == 0 || from >> 32 == 0 || from >> 32 != va >> 32 || step == 0 {
                return None;
            }
            Some(match va.checked_sub(from) {
                None => format!("{:#x} bytes before the heap of {what}", from - va),
                Some(at) if at / step < count.into() => format!("in the heap of {what}, place {}", at / step),
                Some(at) => format!("behind the end of the heap of {what}, as place {} of {count}", at / step),
            })
        };
        let views = self.heaps.all().enumerate().map(|(n, h)| (&h.heap, SLOTS, format!("views {}", n + 1)));
        let all: Vec<_> = views.chain([(&self.samplers, SAMPLER_SLOTS, "samplers".to_owned())]).filter_map(|(heap, count, what)| of(heap, count, &what)).collect();
        (!all.is_empty()).then(|| all.join("; "))
    }
    /// A slot of the ring's block.
    #[inline]
    pub(crate) fn ring_slot(block: u64, n: u32) -> u32 {
        RING + block as u32 * BLOCK + n
    }

    /// A slot that shows nothing, for programs that read it as a view of this kind, or write to it. The kind has to be right: what a
    /// program finds in a view of another is not said in Direct3D.
    fn nothing(&self, slot: u32, unordered: bool, dimension: u32, to: To) {
        if !unordered || !by_kind() {
            return self.null_to(slot, dimension.clamp(1, 10), to);
        }
        self.empty_uav(slot, dimension, None, to);
    }

    fn nothing_described(&self, slot: u32, unordered: bool, words: Option<&[u32; 10]>, dimension: u32) {
        if unordered && !self.texture_uavs.is_empty()
            && let Some(w) = words.filter(|w| matches!(w[1], 2..=8))
            && let Some(format) = self.empty_texture_uav_format(w[0])
        {
            self.empty_uav(slot, w[1], Some(format), To::Now);
        } else {
            self.nothing(slot, unordered, dimension, To::Now);
        }
    }

    fn empty_texture_uav_format(&self, asked: u32) -> Option<u32> {
        let format = if asked == 0 { DXGI_FORMAT_R8G8B8A8_UNORM } else { DXGI_FORMAT(decode::pc_format(asked) as i32) };
        let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
        // SAFETY: the query writes to our structure, of the size passed.
        unsafe { self.device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32) }.ok()?;
        (support.Support1.contains(D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW)
            && support.Support2.contains(D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE)).then_some(format.0 as u32)
    }

    fn empty_uav(&self, slot: u32, dimension: u32, texture_format: Option<u32>, to: To) {
        self.says(slot, 0, 0, 0, 0);
        let w = empty_uav_words(dimension, texture_format);
        let desc = as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&w);
        // SAFETY: a view of nothing in our own heap.
        self.put(slot, to, |at| unsafe { self.device.CreateUnorderedAccessView(None, None, Some(&desc), at) });
        if texture_format.is_some() {
            self.counts.empty_uavs_kept.fetch_add(1, Relaxed);
            self.remember_texture_uav(slot, &w);
        }
    }

    /// The same for programs that only read it.
    fn null(&self, slot: u32, dimension: u32) {
        self.null_to(slot, dimension, To::Now);
    }

    fn null_to(&self, slot: u32, dimension: u32, to: To) {
        self.says(slot, 0, 0, 0, 0);
        let desc = null_view(dimension);
        // SAFETY: a view of nothing in our own heap.
        self.put(slot, to, |at| unsafe { self.device.CreateShaderResourceView(None, Some(&desc), at) });
    }

    /// Writes one of the views that are the same in all heaps, before there is anything in any but the plain one.
    fn raw(&self, slot: u32, buffer: &ID3D12Resource, first: u64, dwords: u32) {
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV { FirstElement: first, NumElements: dwords, StructureByteStride: 0, Flags: D3D12_BUFFER_SRV_FLAG_RAW },
            },
        };
        // SAFETY: a view of a live buffer in our own heap.
        unsafe { self.device.CreateShaderResourceView(buffer, Some(&desc), self.plain.at(slot)) };
    }

    /// What programs and the recorder are told of the slot beside its view: the card's address of its bytes, the word with their short
    /// address, and its entries in the shift and stride lists.
    fn says(&self, slot: u32, va: u64, short: u32, shift: u32, stride: u32) {
        if let Some(stands) = self.stands_in.get(slot as usize) {
            stands.store(0, Release);
        }
        if let Some(view) = self.texture_uavs.get(slot as usize) {
            view.store(0, Relaxed);
        }
        let s = &self.slots[slot as usize];
        // (The lists are memory of the card's, written a word here and a word there. Nearly always they have these two already.)
        if s.stride.load(Relaxed) != stride || 4 * u32::from(s.shift.load(Relaxed)) != shift || stride == slots::UNSAID {
            self.shifts.put(slot, shift);
            self.strides.put(slot, stride);
            s.stride.store(stride, Relaxed);
        }
        s.va.store(va, Relaxed);
        s.short.store(short, Relaxed);
        s.shift.store((shift / 4) as u8, Release);
        if slot < TITLE {
            self.tell(slot);
        }
    }

    /// Writes the words with which tables name the view of persistent place `place`. (Whoever does so has [`Places::making`] of it.)
    fn tell(&self, place: u32) {
        let of = self.of(place);
        let (plain, packed) = (self.word(of, false), self.word(of, true));
        let both = u64::from(plain) | u64::from(packed) << 32;
        if self.slots[place as usize].told.swap(both, Relaxed) != both {
            self.tables.put(place, plain);
            self.tables.put(place + TITLE, packed);
        }
    }

    /// The slot with the view of persistent place `place`: its own, or that of the record it holds a copy of.
    #[inline]
    pub(crate) fn of(&self, place: u32) -> u32 {
        self.places.of(place)
    }

    /// Whether persistent place `place` names its own slot, and goes on doing so until [`Self::turned`] is another number: only entries of ready tables
    /// borrow slots ([`Self::entry`]).
    #[inline]
    pub(crate) fn stays(&self, place: u32) -> bool {
        let s = &self.slots[place as usize];
        s.ready.load(Acquire) == 0 && s.of.load(Acquire) == 0
    }

    /// A number that changes when a place that had a view of its own becomes an entry of a ready table. (It does so before the place names another slot, and
    /// behind the mark [`Self::stays`] looks at: who asks for the number first and for that then takes no slot for lasting that is about to be another.)
    #[inline]
    pub(crate) fn turned(&self) -> u64 {
        self.turned.load(Acquire)
    }

    /// Slot `slot` has been written: whoever borrows it has the same words for it.
    fn tell_borrowers(&self, slot: u32) {
        for place in self.places.borrowers(slot) {
            let _making = self.places.making(place);
            self.tell(place);
        }
    }

    /// How many dwords behind a multiple of 16 bytes the bytes of a slot's raw view begin.
    #[inline]
    pub(crate) fn shift(&self, slot: u32) -> u32 {
        u32::from(self.slots[slot as usize].shift.load(Acquire))
    }

    /// The word that names the slot itself; `packed`: the program takes a raw view's shift from it.
    #[inline]
    pub(crate) fn slot_word(&self, slot: u32, packed: bool) -> u32 {
        if packed { slot | u32::from(self.slots[slot as usize].shift.load(Acquire)) << 28 } else { slot }
    }
    /// The word a table has for the slot: a short address where its constants have one.
    #[inline]
    pub(crate) fn word(&self, slot: u32, packed: bool) -> u32 {
        match self.slots[slot as usize].short.load(Relaxed) {
            0 => self.slot_word(slot, packed),
            short => short,
        }
    }
    /// The word a table has for persistent place `place`: what [`Self::word`] says of its slot ([`Self::of`]), as ready tables have it.
    #[inline]
    pub(crate) fn place_word(&self, place: u32, packed: bool) -> u32 {
        match self.slots[place as usize].told.load(Acquire) {
            // (Nobody has written it: its own number, as a rule.)
            0 => self.word(self.of(place), packed),
            both => (both >> if packed { 32 } else { 0 }) as u32,
        }
    }
    /// What the slot is asked for is wanted soon.
    #[inline]
    pub(crate) fn soon(&self, slot: u32) {
        slots::soon(self.slots.as_ptr().wrapping_add(slot as usize) as usize);
    }
    /// Whether the slot's constants are named by a short address in tables.
    #[inline]
    pub(crate) fn is_short(&self, slot: u32) -> bool {
        self.slots[slot as usize].short.load(Relaxed) != 0
    }
    /// The card's address of the first byte the title's view shows (0: it is no view of bytes).
    #[inline]
    pub(crate) fn va(&self, slot: u32) -> u64 {
        self.slots[slot as usize].va.load(Relaxed)
    }
    /// Where the words of a ready table of the engine's that begins at a persistent record lie in the tables' buffer, in bytes.
    #[inline]
    pub(crate) fn table(first: u32, packed: bool) -> u64 {
        4 * (u64::from(first) + if packed { u64::from(TITLE) } else { 0 })
    }

    /// Writes a buffer view into a slot of either region. `false`: the card has no such view, the slot holds none.
    pub(crate) fn buffer(&self, slot: u32, v: &BufferView) -> bool {
        self.buffer_to(slot, v, To::Now)
    }

    fn buffer_to(&self, slot: u32, v: &BufferView, to: To) -> bool {
        let Some((mut window, mut at)) = self.space.place_of_any(v.address) else {
            self.why_of("a buffer outside the title's space", || format!("slot {slot}: {v:?}"));
            self.nothing(slot, v.unordered, decode::BUFFER, to);
            return false;
        };
        let (format, element, raw) = match v.form {
            Form::Raw => (DXGI_FORMAT_R32_TYPELESS, 4, true),
            Form::Typed { format, texel } => (DXGI_FORMAT(format as i32), u64::from(texel), false),
        };
        let mut room = self.space.room(v.address);
        if element == 12
            && at % 12 != 0
            && let Some(other) = self.space.on_twelve(v.address, 12 * u64::from(v.count))
        {
            (window, at, room) = other;
        }
        if at % element != 0 {
            self.counts.between.fetch_add(1, Relaxed);
            self.why(&format!("a view of format {} that begins {} bytes behind a texel of its window", format.0, at % element));
            self.nothing(slot, v.unordered, decode::BUFFER, to);
            return false;
        }
        if !raw && self.texels[usize::from(v.unordered)] >> format.0 & 1 == 0 {
            self.why_of("a buffer in a format the card does not have for them", || format!("slot {slot}: {v:?}"));
            self.nothing(slot, v.unordered, decode::BUFFER, to);
            return false;
        }
        let count = u64::from(v.count).min(room / element) as u32;
        if v.unordered {
            self.space.card_writes(v.address, u64::from(count) * element);
        }
        self.put(slot, to, |here| {
            // SAFETY: a view inside a live window, in our own heap.
            unsafe {
                if v.unordered {
                    let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_UAV {
                                FirstElement: at / element,
                                NumElements: count,
                                Flags: if raw { D3D12_BUFFER_UAV_FLAG_RAW } else { D3D12_BUFFER_UAV_FLAG_NONE },
                                ..Default::default()
                            },
                        },
                    };
                    self.device.CreateUnorderedAccessView(window, None, Some(&desc), here);
                } else {
                    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_SRV {
                                FirstElement: at / element,
                                NumElements: count,
                                StructureByteStride: 0,
                                Flags: if raw { D3D12_BUFFER_SRV_FLAG_RAW } else { D3D12_BUFFER_SRV_FLAG_NONE },
                            },
                        },
                    };
                    self.device.CreateShaderResourceView(window, Some(&desc), here);
                }
            }
        });
        self.says(slot, self.space.va(v.address) + u64::from(v.shift), 0, v.shift, v.stride);
        true
    }

    fn constants(&self, slot: u32, address: u64, size: u32, says: &Says, last: bool) {
        let (mut va, mut short) = (0, 0);
        let mut desc = D3D12_CONSTANT_BUFFER_VIEW_DESC::default();
        // (The engine empties records of its pools with constants of nothing.)
        if address == 0 || size == 0 {
        } else if address % 16 == 0 && self.space.place_of_any(address).is_some() {
            self.stands(slot, address, u64::from(size), says, last);
            va = self.space.va(address);
            short = self.space.short(address, u64::from(size)).map_or(0, short_word);
            if short == 0 && self.space.backed(address, u64::from(size)) {
                match self.copy_constants(slot, address, size) {
                    Some(at) => (va, short) = (self.copies_at.0 + at, short_word(self.copies_at.1 + at)),
                    None => {
                        self.counts.long.fetch_add(1, Relaxed);
                        self.why("constants the programs cannot name");
                    }
                }
            }
            // A card of a PC takes constants from multiples of 256 bytes only. For those between them (in the game's files they begin on 16) the
            // recorder makes copies, where a program wants more than their short address.
            if va % 256 == 0 {
                if va == self.space.va(address) {
                    self.lasts(slot, address, u64::from(size));
                }
                desc = D3D12_CONSTANT_BUFFER_VIEW_DESC { BufferLocation: va, SizeInBytes: size.min(65536).next_multiple_of(256) };
            } else {
                self.counts.off.fetch_add(1, Relaxed);
            }
        } else {
            self.why_of("constants where none can be", || format!("slot {slot}: {size} bytes at {address:#x}"));
        }
        // SAFETY: a view inside a live window (or of nothing), in our own heap.
        self.put(slot, To::Now, |at| unsafe { self.device.CreateConstantBufferView(Some(&desc), at) });
        self.says(slot, va, short, 0, 0);
    }

    /// Copies constants out of the title's own memory, for as long as `slot` shows them: where the copy lies.
    fn copy_constants(&self, slot: u32, address: u64, size: u32) -> Option<u64> {
        let size = size.min(65536);
        let mut c = self.copies.lock().unwrap_or_else(|e| e.into_inner());
        let at = c.place(slot, size, self.frame.load(Relaxed))?;
        // SAFETY: a place of its own for this many bytes; the title's bytes are there, as their record says.
        unsafe {
            if !self.space.read(address, (c.memory.cpu + at as usize) as *mut u8, u64::from(size)) {
                return None;
            }
            if c.look.len() < LOOKS && self.space.pointer(address) == Some(address as *mut u8) {
                c.look.push((address, size, sum(address, size)));
            }
        }
        self.counts.copied.fetch_add(1, Relaxed);
        self.counts.copied_bytes.fetch_add(u64::from(size), Relaxed);
        Some(at)
    }

    /// Shows constants of ours in a slot of the ring.
    pub(crate) fn copied(&self, slot: u32, va: u64, size: u32) {
        let desc = D3D12_CONSTANT_BUFFER_VIEW_DESC { BufferLocation: va, SizeInBytes: size.min(65536).next_multiple_of(256) };
        // SAFETY: a view of a buffer of ours that stays, in our own heap.
        self.put(slot, To::Seen, |at| unsafe { self.device.CreateConstantBufferView(Some(&desc), at) });
    }

    /// A slot shows bytes that may be other memory soon, at another address of the card's ([`Space::may_go`]): then it is written again ([`Self::moved`]).
    fn may_move(&self, slot: u32, address: u64, len: u64, says: &Says) {
        /// When there are so many, those that were written over since go.
        const MANY: usize = 1024;
        if !self.space.may_go(address) {
            return;
        }
        let turn = |slot: u32| self.turns[slot as usize].load(Relaxed);
        let mut loose = self.loose.lock().unwrap_or_else(|e| e.into_inner());
        if loose.at.len() >= MANY && loose.at.len().is_power_of_two() {
            loose.at.retain(|(_, slot), (_, was, _)| turn(*slot) == *was);
        }
        loose.longest = loose.longest.max(len);
        loose.at.insert((address, slot), (len, turn(slot), says.clone()));
    }

    /// Sees to it that memory stands behind bytes a slot shows: the title's own where nobody says that a buffer lies there.
    fn stands(&self, slot: u32, address: u64, len: u64, says: &Says, last: bool) {
        let ring = Self::of_ring(slot);
        if last && !ring && !self.space.backed(address, len) && pieces::around(address as usize).is_none() {
            // (The buffer may come yet, and its page be read where it lies some time after that.)
            self.may_move(slot, address, len, says);
            // Not streamed memory: whoever puts a buffer there says so, if late, and the view shows its place already. (To be shown now, the page would
            // have to be opened by its address, while others write into it. See [`pieces`].)
            self.why_of("a view of streamed memory nobody has said anything about yet", || format!("slot {slot}: {len} bytes at {address:#x}"));
            return;
        }
        if !self.space.backed(address, len) && (ring || last) {
            // (What a draw names has no buffer, or nobody will say so any more.)
            let wants = if ring { Wants::Always("a draw's view") } else { Wants::Perhaps };
            if let Err(why) = self.space.show(address, len, wants) {
                self.why(&format!("memory that cannot be shown: {}", why.split(" at ").next().unwrap_or(&why)));
                if !ring && pieces::later() {
                    // (It may only be that it could not be opened just now: the view is looked at again.)
                    self.waits_bare(slot, says);
                }
                return;
            }
        }
        if self.space.backed(address, len) {
            if !ring {
                self.may_move(slot, address, len, says);
            }
        } else if !ring && !last {
            // (The engine writes a buffer's views before it says that it made it.)
            self.waits_bare(slot, says);
        }
    }

    /// Nothing stands behind what a persistent slot shows yet: [`Self::settle`] looks again.
    fn waits_bare(&self, slot: u32, says: &Says) {
        let turn = self.turns[slot as usize].load(Relaxed);
        self.bare.lock().unwrap_or_else(|e| e.into_inner()).push((Instant::now(), slot, turn, says.clone()));
        self.any_bare.store(true, Relaxed);
    }

    /// The slot shows these bytes: what of them is the title's own memory is open for as long as it does. (A draw's: for as long as its list lives.)
    fn lasts(&self, slot: u32, address: u64, len: u64) {
        if !pieces::later() {
            return;
        }
        if Self::of_ring(slot) {
            self.space.also(address, len);
        } else if let Some(pin) = self.pins.get(slot as usize) {
            let before = pin.swap(self.space.pin(address, len), AcqRel);
            if before != 0 {
                self.space.unpin(before);
            }
        }
    }

    fn unpin(&self, slot: u32) {
        if let Some(pin) = self.pins.get(slot as usize)
            && pin.load(Relaxed) != 0
        {
            let before = pin.swap(0, AcqRel);
            if before != 0 {
                self.space.unpin(before);
            }
        }
    }

    /// `memory`: calls up to that one were sent before the texture's memory was there, whose it is, and whether the next lists have to have it. Where such lists may have a heap this
    /// goes into at once, it stands aside first ([`Self::before_sending`]). One for the next heap has nothing to wait for: lists that get that one are sent later.
    fn texture(&self, slot: u32, resource: &ID3D12Resource, words: Option<&[u32; 10]>, unordered: bool, to: To, memory: (u64, Of, bool)) {
        let (since, of, needed) = memory;
        // (Lists that read a draw's own view are sent after this.)
        let new = !Self::of_ring(slot) && since > self.known.load(Acquire);
        // (What comes for a place that waits already is what that gets when its turn comes: so its turn goes by the newer memory.)
        let late = new && (to == To::Now || self.heaps.are_at_once() || self.is_late(slot));
        let owed = self.put(slot, if late { To::Late } else { to }, |at| {
            // SAFETY: a view of a live texture (the slot keeps it), in our own heap.
            unsafe {
                if unordered {
                    let d = words.map(as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>);
                    self.device.CreateUnorderedAccessView(resource, None, d.as_ref().map(std::ptr::from_ref), at);
                } else {
                    let d = words.map(as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>);
                    self.device.CreateShaderResourceView(resource, d.as_ref().map(std::ptr::from_ref), at);
                }
            }
        });
        if late {
            let mut all = self.late.lock().unwrap_or_else(|e| e.into_inner());
            let frame = self.frame.load(Relaxed);
            let before = all.insert(slot, Late { since, of, needed, frame, owed });
            if let (Some(before), Some(l)) = (before, all.get_mut(&slot)) {
                (l.needed, l.frame, l.owed) = (needed || before.needed, before.frame, owed | before.owed);
            }
            self.any_late.store(all.len(), Release);
        }
        self.says(slot, 0, 0, 0, 0);
        if unordered && let Some(words) = words {
            self.remember_texture_uav(slot, words);
        }
        if let Some(stands) = self.stands_in.get(slot as usize) {
            stands.store(resource.as_raw() as usize, Release);
        }
    }

    fn remember_texture_uav(&self, slot: u32, words: &[u32; 10]) {
        if let Some(view) = self.texture_uavs.get(slot as usize) {
            view.store((words[0] << 16) | words[1], Relaxed);
        }
    }

    /// Writes the title's sampler into its slot.
    fn sampler(&self, slot: u32, words: &[u32; 13]) {
        if slot < SAMPLER_SLOTS {
            // SAFETY: a sampler in our own heap.
            unsafe { self.device.CreateSampler(&as_desc::<D3D12_SAMPLER_DESC, 13>(words), self.samplers.at(slot)) };
        }
    }

    /// The slot shows something else from now on: what it showed goes when no list reads it. Its turn.
    fn turn(&self, slot: u32, keep: Option<Keep>) -> u32 {
        self.turn_as(slot, keep, To::Now)
    }

    /// The same, and how the view is written over.
    fn turn_as(&self, slot: u32, keep: Option<Keep>, to: To) -> u32 {
        // (A draw's view is gone before any texture it can show.)
        if Self::of_ring(slot) {
            return 0;
        }
        self.unpin(slot);
        let mut shard = self.keeps[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        let turn = self.turns.get(slot as usize).map_or(0, |t| t.fetch_add(1, Relaxed) + 1);
        self.slots[slot as usize].waits.store(0, Release);
        // (It is set under this lock only.)
        if let Some(stands) = self.stands_in.get(slot as usize)
            && stands.load(Relaxed) & SEEN_KEPT != 0
        {
            stands.fetch_and(!SEEN_KEPT, Release);
        }
        let before = match keep {
            Some(k) => shard.insert(slot, k),
            None => shard.remove(&slot),
        };
        drop(shard);
        if let Some(k) = before {
            self.past(k, to);
        }
        turn
    }

    /// What the record at `record` says; `None`: nothing (one that was never written).
    ///
    /// # Safety
    /// `record` is a view record of the engine's, readable for 32 bytes, that nobody writes meanwhile.
    pub(crate) unsafe fn read(&self, record: u64) -> Option<Says> {
        // SAFETY: the caller's.
        records::read(&self.shapes, &unsafe { get::<Words>(record as usize) })
    }

    /// The address and size of the constants the record at `record` is of, if it is of constants.
    ///
    /// # Safety
    /// As [`Self::read`].
    #[inline]
    pub(crate) unsafe fn constants_at(record: u64) -> Option<(u64, u32)> {
        // SAFETY: the caller's.
        records::constants_of(&unsafe { get::<Words>(record as usize) })
    }

    /// The engine put a record into one of its ready tables: at `record`, which is its persistent place `place`.
    ///
    /// # Safety
    /// As [`Self::read`].
    pub(crate) unsafe fn entry(&self, place: u32, record: u64) {
        self.counts.entries.fetch_add(1, Relaxed);
        if let Some(s) = self.slots.get(place as usize)
            && s.ready.load(Relaxed) == 0
        {
            s.ready.store(1, Release);
            self.turned.fetch_add(1, Release);
        }
        // SAFETY: the caller's.
        let w = unsafe { get::<Words>(record as usize) };
        if place < TITLE
            && let Some(lender) = records::origin(&w)
        {
            let making = self.places.making(place);
            let had_its_own = self.of(place) == place;
            if let Some(anew) = self.places.borrow(place, lender, records::sum(&w)) {
                self.counts.same.fetch_add(1, Relaxed);
                if anew {
                    self.tell(place);
                    // (As long as nobody else makes the place a view: that one's texture would be let go here. Its own slot stays as it is until
                    // then, for lists that read it still: what it showed is kept for them.)
                    // (Its lender may have been written meanwhile, and the place have a view of its own again: that stays, and what it shows.)
                    if self.of(place) != place {
                        if self.keeps[place as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner()).contains_key(&place) {
                            // Programs find the slot by its number too. So it keeps its texture until it is emptied, when no list reads it ([`Self::vacate`]).
                            self.vacant.lock().unwrap_or_else(|e| e.into_inner()).add(place, self.frame.load(Relaxed), had_its_own);
                        } else {
                            self.turn(place, None);
                        }
                    }
                    drop(making);
                    // (It shows nothing new any more: neither to those that borrowed that.)
                    // SAFETY: the caller's.
                    unsafe { self.give_views(place, 0, record) };
                }
                return;
            }
        }
        // SAFETY: the caller's.
        unsafe { self.write(place, record, false) };
    }

    /// The own slots of places that have borrowed another's for [`FRAMES`] show nothing from now on, and their textures go.
    fn vacate(&self, now: u64) {
        let done = self.vacant.lock().unwrap_or_else(|e| e.into_inner()).done(now);
        done.into_iter().for_each(|place| self.empty(place));
    }

    /// The own slot of `place`, whose time has come ([`Vacant::done`]), shows nothing any more.
    fn empty(&self, place: u32) {
        let _making = self.places.making(place);
        // (Until this had it, the engine may have given the place a view of its own, which lists read, and had it borrow again: it has a new time then.)
        let anew = self.vacant.lock().unwrap_or_else(|e| e.into_inner()).since.contains_key(&place);
        if self.of(place) != place && !anew {
            self.clear_kept_view(place, To::Behind);
            self.counts.vacated.fetch_add(1, Relaxed);
        }
    }

    /// Releases the resource and preserves the type of a writable texture view when the experiment is on.
    /// The caller holds the lock for the slot.
    fn clear_kept_view(&self, slot: u32, to: To) {
        let view = self.texture_uavs.get(slot as usize).map_or(0, |view| view.load(Relaxed));
        if view == 0 {
            self.null_to(slot, 4, to);
        } else {
            self.empty_uav(slot, view & 0xffff, Some(view >> 16), to);
        }
        // (Behind that: only then is it known which heaps show it still.)
        self.turn_as(slot, None, to);
    }

    /// Whether the slot shows a texture that it does not keep alive.
    fn is_stale(&self, slot: u32) -> bool {
        self.stands_in[slot as usize].load(Acquire) != 0 && !self.keeps_shown(slot, &self.keeps[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether `kept`, which is the slot's shard, has what the slot shows.
    fn keeps_shown(&self, slot: u32, kept: &Map<u32, Keep>) -> bool {
        let is = |r: &ID3D12Resource| r.as_raw() as usize == self.stands_in[slot as usize].load(Acquire) & !SEEN_KEPT;
        match kept.get(&slot) {
            Some(Keep::Ours(t)) => is(&t.resource) || t.twins().is_some_and(|t| t.of.iter().flatten().any(is)),
            Some(Keep::File(t)) => is(t.resource()),
            Some(Keep::Along(t)) => is(t.resource()),
            None => false,
        }
    }

    /// Whether what was found right is not looked at again ([`LOOK_ONCE`]).
    fn looks_once(&self) -> bool {
        if super::ab::runs() { super::ab::ab_on!("LEONIDA_NATIVE_RENDER_LOOK_ONCE", self.look_once) } else { self.look_once }
    }

    /// The same, and if what the slot shows is the texture it keeps itself, that is noted beside the address ([`SEEN_KEPT`]). (What is beside a texture,
    /// its twins, comes and goes while the slot keeps the texture: that is looked at every time.)
    fn found_kept(&self, slot: u32, kept: &Map<u32, Keep>) -> bool {
        let stands = &self.stands_in[slot as usize];
        let stood = stands.load(Acquire);
        let itself = match kept.get(&slot) {
            Some(Keep::Ours(t)) => t.resource.as_raw() as usize,
            Some(Keep::File(t)) => t.resource().as_raw() as usize,
            Some(Keep::Along(t)) => t.resource().as_raw() as usize,
            None => 0,
        };
        if stood == 0 || itself != stood & !SEEN_KEPT {
            return stood == 0 || self.keeps_shown(slot, kept);
        }
        if self.looks_once() {
            // (Not if somebody has just written another view: that one is looked at in the next round.)
            let _ = stands.compare_exchange(stood, stood | SEEN_KEPT, Release, Relaxed);
        }
        true
    }

    /// Those of `slots` that show a texture they do not keep alive, by shards: each is locked once for all of its slots, not once for every slot.
    /// (Origin: `native/NOTICE.md`.)
    fn stale_of(&self, slots: std::ops::Range<u32>) -> Vec<u32> {
        let (mut stale, once) = (Vec::new(), self.looks_once());
        // (Without a mark nothing else is asked. In a run that turns the switch there may be marks of the turn before.)
        let looks = |stands: usize| if once { unsure(stands) } else { stands != 0 };
        for first in slots.start..slots.end.min(slots.start + SHARDS as u32) {
            let mut kept = None;
            for slot in (first..slots.end).step_by(SHARDS).filter(|&slot| looks(self.stands_in[slot as usize].load(Acquire))) {
                let kept = kept.get_or_insert_with(|| self.keeps[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner()));
                if !self.found_kept(slot, kept) {
                    stale.push(slot);
                }
            }
        }
        stale
    }

    /// Looks through some of the slots in each frame, through all in [`ROUND`]: one that shows a texture it does not keep would have the card read
    /// memory that is gone, and lose the device. It shows nothing instead, and the log hears of it.
    fn look_through(&self, now: u64) {
        let each = TITLE.div_ceil(ROUND);
        let first = (now % u64::from(ROUND)) as u32 * each;
        for slot in self.stale_of(first..(first + each).min(TITLE)) {
            // (Whoever writes it has this, and may have been between the two.)
            let _making = self.places.making(slot);
            if self.is_stale(slot) {
                if self.counts.stale.fetch_add(1, Relaxed) < 32 {
                    tracing::warn!("PC renderer: slot {slot} (of {}) showed a texture that it did not keep: {:?}", self.of(slot), self.shown(slot));
                }
                // (At once: what it shows may be gone.)
                self.clear_kept_view(slot, To::Now);
            }
        }
    }

    /// The engine wrote its persistent record `place`, at `record`.
    ///
    /// # Safety
    /// As [`Self::read`].
    pub(crate) unsafe fn record(&self, place: u32, record: u64) {
        // SAFETY: the caller's.
        unsafe { self.write(place, record, true) };
        // (It names its own slot by now.)
        if let Some(s) = self.slots.get(place as usize)
            && s.ready.load(Relaxed) != 0
        {
            s.ready.store(0, Release);
        }
    }

    /// The place gets a view of its own, from the record at `record`. `single`: it is one of a view alone, not a ready table's ([`Self::describe_with`]).
    ///
    /// # Safety
    /// As [`Self::read`].
    unsafe fn write(&self, place: u32, record: u64, single: bool) {
        self.counts.records.fetch_add(1, Relaxed);
        // (Every record of every thread comes by here, and hardly one is the highest so far.)
        if u64::from(place) > self.counts.highest.load(Relaxed) {
            self.counts.highest.fetch_max(u64::from(place), Relaxed);
        }
        if place >= TITLE {
            self.counts.beyond.fetch_add(1, Relaxed);
            return;
        }
        // SAFETY: the caller's.
        unsafe {
            self.give_views(place, records::sum(&get::<Words>(record as usize)), record);
            self.own_view(place, record, single);
        }
    }

    /// The own view of `place`, at `record`, is made from words with this sum from now on: places that hold others and borrowed it get their own.
    ///
    /// # Safety
    /// As [`Self::read`], for every record of the heap.
    unsafe fn give_views(&self, place: u32, sum: u64, record: u64) {
        for borrower in self.places.written(place, sum) {
            self.counts.given.fetch_add(1, Relaxed);
            let ready = &self.slots[borrower as usize].ready;
            _ = ready.compare_exchange(1, heaps::GIVEN, AcqRel, Relaxed);
            // SAFETY: the caller's. (If the engine writes it just now, it says so afterwards, and the view is made again.)
            unsafe { self.own_view(borrower, record - 32 * u64::from(place) + 32 * u64::from(borrower), false) };
            _ = ready.compare_exchange(heaps::GIVEN, 1, AcqRel, Relaxed);
        }
    }

    /// The engine gave back `place`, with its record at `record`, and no list reads it any more: what it showed is kept alive for it no longer.
    ///
    /// # Safety
    /// As [`Self::read`], for every record of the heap.
    pub(crate) unsafe fn given_back(&self, place: u32, record: u64) {
        // (Most show buffers, or a file's texture that is gone already.)
        let pinned = self.pins.get(place as usize).is_some_and(|pin| pin.load(Relaxed) != 0);
        match self.keeps[place as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner()).get(&place) {
            None if !pinned => return,
            // (A buffer in the title's own memory, which stays open for it.)
            None => {}
            Some(Keep::Ours(t)) if Arc::strong_count(t) == 1 => {
                self.counts.ended.fetch_add(1, Relaxed);
                self.counts.ended_bytes.fetch_add(t.bytes, Relaxed);
            }
            Some(_) => {}
        }
        // (A ready table with a copy of the record goes on showing what that says.)
        // SAFETY: the caller's.
        unsafe { self.give_views(place, 0, record) };
        let _making = self.places.making(place);
        // (At once: the engine puts another view there next, and until that one has come nobody is to find this.)
        self.clear_kept_view(place, To::Now);
    }

    /// These textures of ours (by their numbers) go now: what still shows one, a place whose record speaks of an object that is gone, shows nothing.
    /// (No list is begun that the card is not through with, and none begins until this returns.)
    pub(crate) fn let_go_of(&self, these: &HashSet<u32>) {
        // Copies of views that were made for a draw may show them too.
        self.went.fetch_add(1, Relaxed);
        // (So may a place whose next view is not shown yet.)
        self.late.lock().unwrap_or_else(|e| e.into_inner()).values_mut().for_each(|l| l.needed = true);
        let is = |k: &Keep| matches!(k, Keep::Ours(t) if these.contains(&t.id));
        let shard = |slot: u32| self.keeps[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        let slots: Vec<u32> = (0..SHARDS as u32).flat_map(|n| shard(n).iter().filter(|(_, k)| is(k)).map(|(&slot, _)| slot).collect::<Vec<_>>()).collect();
        for slot in slots {
            let _making = self.places.making(slot);
            // (Somebody may have written another view there meanwhile.)
            if shard(slot).get(&slot).is_some_and(is) {
                self.clear_kept_view(slot, To::Now);
            }
        }
        // (The heap the next list gets may show one yet, where something came since.)
        if !self.bring_up_to_date() {
            return self.why("textures that are to go while a list has a heap of views");
        }
        let gone: VecDeque<_> = {
            let mut old = self.old.lock().unwrap_or_else(|e| e.into_inner());
            let (gone, others) = old.drain(..).partition(|(.., k)| is(k));
            *old = others;
            gone
        };
        // (Released outside the lock.)
        drop(gone);
    }

    /// Writes the view the record of `place` speaks of, at `record`, into the place's own slot. `single`: [`Self::write`].
    ///
    /// # Safety
    /// As [`Self::read`].
    unsafe fn own_view(&self, place: u32, record: u64, single: bool) {
        {
            let _making = self.places.making(place);
            self.places.own(place);
            // SAFETY: the caller's.
            match unsafe { self.read(record) } {
                Some(r) => self.describe_with(place, &r, false, single),
                None => self.clear_kept_view(place, To::Now),
            }
        }
        self.tell_borrowers(place);
    }

    /// Writes what `r` describes into the slot (a file texture later).
    pub(crate) fn describe(&self, slot: u32, r: &Says) {
        self.describe_with(slot, r, false, false);
    }

    /// `last`: as for [`Self::stands`]. `single`: the engine wrote the record of a lasting view by itself. It does so in place whenever it has more or fewer levels
    /// of a texture it streams, while lists that read the view before are on their way. So that one waits for the next heap where a texture of the files is shown.
    fn describe_with(&self, slot: u32, r: &Says, last: bool, single: bool) {
        self.describe_or_give(slot, r, last, single, None);
    }

    /// `along`: where a small picture goes that somebody may take along ([`Self::transient_or_along`]).
    fn describe_or_give(&self, slot: u32, r: &Says, last: bool, single: bool, along: Option<&mut Option<(Arc<Small>, [u32; 10])>>) {
        match r {
            Says::Constant { address, size } => {
                self.counts.constants.fetch_add(1, Relaxed);
                self.turn(slot, None);
                self.constants(slot, self.space.title_address(*address), *size, r, last);
            }
            Says::Shader { resource, desc } | Says::Unordered { resource, desc } => {
                let unordered = matches!(r, Says::Unordered { .. });
                match resource.what() {
                    Some(What::Buffer { address, bytes }) => {
                        self.turn(slot, None);
                        // (No description: the whole buffer, raw.)
                        let words = desc.unwrap_or_else(|| whole_buffer(bytes, unordered));
                        self.described_buffer(slot, &words, unordered, address, r, last);
                    }
                    Some(What::Texture { desc: shape, .. }) if Shape::of(&shape).drawn() || unordered => {
                        self.own(slot, resource.object, &shape, desc.as_ref(), unordered);
                    }
                    Some(What::Texture { desc: shape, address }) => {
                        // (Said first: whoever makes the texture ours looks for it after that.)
                        self.note(slot, resource.object as u64, r);
                        if self.textures.get(resource.object).is_some() {
                            self.own(slot, resource.object, &shape, desc.as_ref(), false);
                        } else if files::is_handle(address) {
                            self.streamed(slot, address, desc.as_ref(), single);
                        } else {
                            self.in_memory(slot, address, &shape, desc.as_ref(), single, along);
                        }
                    }
                    None => {
                        self.turn(slot, None);
                        // (Without an object it is one of the engine's views of nothing.)
                        if resource.object != 0 {
                            self.why_of("a view of an object that is gone", || format!("slot {slot}: {:#x} as {desc:?}", resource.object));
                        }
                        self.nothing_described(slot, unordered, desc.as_ref(), desc.map_or(4, |d| d[1]));
                    }
                }
            }
            Says::Placed { unordered, resource, desc } => {
                let address = self.space.title_address(u64::from(desc[10]) | u64::from(desc[11]) << 32);
                let words: [u32; 10] = desc[..10].try_into().expect("ten");
                if resource[0] == D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 {
                    self.turn(slot, None);
                    self.described_buffer(slot, &words, *unordered, address, r, last);
                } else if let Some(object) = self.textures.target_at(address)
                    && let Some(What::Texture { desc: shape, .. }) = resources::what(object)
                {
                    self.own(slot, object, &shape, Some(&words), *unordered);
                } else if *unordered {
                    self.turn(slot, None);
                    self.why("a texture shaders write in memory without an object");
                    self.nothing_described(slot, true, Some(&words), words[1]);
                } else if address == 0 {
                    self.turn(slot, None);
                    self.counts.empty.fetch_add(1, Relaxed);
                    self.null(slot, words[1].clamp(2, 10));
                } else {
                    self.note(slot, address, r);
                    match self.textures.copied_at(address).map(|o| (o, resources::what(o))) {
                        Some((object, Some(What::Texture { desc: shape, .. }))) => self.own(slot, object, &shape, Some(&words), false),
                        _ if files::is_handle(address) => self.streamed(slot, address, Some(&words), single),
                        _ => self.in_memory(slot, address, resource, Some(&words), single, along),
                    }
                }
            }
        }
    }

    /// The slot's next turn shows `what`, a texture of the files' kind.
    fn note(&self, slot: u32, what: u64, says: &Says) {
        if !Self::of_ring(slot) {
            let turn = self.turns[slot as usize].load(Relaxed) + 1;
            let shown = Shown { what, says: says.clone(), turn };
            self.shows[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner()).insert(slot, shown);
        }
    }

    /// A texture of the files' kind is ours from now on: the slots that show it are written anew. How many there were.
    pub(crate) fn became_ours(&self, object: usize, address: u64) -> usize {
        let mut n = 0;
        for shard in &self.shows {
            let slots: Vec<(u32, u32, Says)> = {
                let mut shard = shard.lock().unwrap_or_else(|e| e.into_inner());
                // (Slots that show something else by now are forgotten on the way.)
                shard.retain(|&slot, s| s.turn.wrapping_sub(self.turns[slot as usize].load(Relaxed)) < 1 << 31);
                shard.iter().filter(|(_, s)| s.what != 0 && (s.what == object as u64 || s.what == address)).map(|(&slot, s)| (slot, s.turn, s.says.clone())).collect()
            };
            for (slot, turn, r) in &slots {
                {
                    let _making = self.places.making(*slot);
                    // (The engine may have written another view into it since: that one stays.)
                    if !self.there(*slot, *turn) {
                        continue;
                    }
                    self.describe(*slot, r);
                    n += 1;
                }
                self.tell_borrowers(*slot);
            }
        }
        n
    }

    /// Something is done with the texture of an object for the first time: the slots that were to show it do from now on.
    pub(crate) fn born(&self, object: usize) {
        self.no_stand_in(object);
        let Some(all) = self.unborn().remove(&object) else { return };
        for v in all {
            {
                let _making = self.places.making(v.slot);
                if self.turns[v.slot as usize].load(Relaxed) != v.turn {
                    continue;
                }
                self.own(v.slot, object, &v.shape, v.words.as_ref(), v.unordered);
            }
            self.tell_borrowers(v.slot);
        }
    }

    fn unborn(&self) -> MutexGuard<'_, Map<usize, Vec<Unborn>>> {
        self.unborn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn seen_in(&self) -> MutexGuard<'_, Map<usize, Vec<Unborn>>> {
        self.seen_in.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn empty_ones(&self) -> MutexGuard<'_, Map<usize, Arc<Tex>>> {
        self.empty.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What stands for an object's texture that had nothing in it, for whoever copies out of it.
    pub(crate) fn stand_in_for(&self, object: usize) -> Option<Arc<Tex>> {
        self.empty_ones().get(&object).cloned()
    }

    /// Nothing stands for the object's texture any more. (Views made for a draw may show it until their lists are through.)
    fn no_stand_in(&self, object: usize) {
        let stood = self.empty_ones().remove(&object);
        if let Some(t) = stood {
            self.past(Keep::Ours(t), To::Now);
        }
    }

    /// The memory of an object's texture went, as nothing was in it: whoever reads it sees `stand_in`, which has none, until somebody writes it.
    pub(crate) fn rests(&self, object: usize, stand_in: Arc<Tex>) {
        self.empty_ones().insert(object, stand_in);
        let all = self.seen_in().remove(&object).unwrap_or_default();
        self.look_again(object, all);
    }

    /// These views of the object's are written anew, but for those whose slots show something else by now.
    fn look_again(&self, object: usize, all: Vec<Unborn>) {
        for v in all {
            {
                let _making = self.places.making(v.slot);
                if self.turns[v.slot as usize].load(Relaxed) != v.turn {
                    continue;
                }
                self.own(v.slot, object, &v.shape, v.words.as_ref(), v.unordered);
            }
            self.tell_borrowers(v.slot);
        }
        self.went.fetch_add(1, Relaxed);
    }

    /// The object has another's texture from here on ([`Textures::share`]): its views show that.
    pub(crate) fn shares(&self, object: usize) {
        let all = self.seen_in().remove(&object).unwrap_or_default();
        self.look_again(object, all);
    }

    /// Notes a view in the books, which forget those that were written over on the way.
    fn note_in(&self, books: &mut Map<usize, Vec<Unborn>>, object: usize, v: Unborn) {
        let its = books.entry(object).or_default();
        if its.len() > 64 {
            its.retain(|v| self.turns[v.slot as usize].load(Relaxed) == v.turn);
        }
        its.push(v);
    }

    /// The twins of an object's depth texture came or went: the slots shaders write it through show what there is now, and so do copies of them made for
    /// a draw from here on.
    pub(crate) fn twins_changed(&self, object: usize) {
        let all = self.seen_in().get(&object).cloned().unwrap_or_default();
        for v in all.iter().filter(|v| v.unordered) {
            {
                let _making = self.places.making(v.slot);
                if self.turns[v.slot as usize].load(Relaxed) != v.turn {
                    continue;
                }
                let Some(tex) = self.textures.get(object).filter(|t| t.fits(&Shape::of(&v.shape))) else { continue };
                self.shows_own(v.slot, &tex, v.words.as_ref(), true);
            }
            self.tell_borrowers(v.slot);
        }
        self.went.fetch_add(1, Relaxed);
    }

    /// The slot shows the texture of ours, through a view it has. A depth texture without twins has nothing for shaders to write.
    fn shows_own(&self, slot: u32, tex: &Tex, words: Option<&[u32; 10]>, unordered: bool) {
        let Some((view, part)) = tex.view(words, unordered) else { return };
        match tex.viewed(unordered, part.plane) {
            Some(resource) => self.texture(slot, &resource, Some(&view), unordered, To::Now, (tex.since_of(unordered), Of::Ours, true)),
            None if unordered && !self.texture_uavs.is_empty() => self.empty_uav(slot, view[1], Some(view[0]), To::Now),
            None => self.nothing_described(slot, unordered, words, words.map_or(4, |w| w[1].clamp(2, 10))),
        }
    }

    /// The engine wrote a view for one draw at `record`: into `slot` of the ring. `false`: the slot shows nothing.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn transient(&self, slot: u32, record: u64) -> bool {
        self.counts.transient.fetch_add(1, Relaxed);
        // SAFETY: the caller's.
        match unsafe { self.read(record) } {
            Some(r) => {
                self.describe(slot, &r);
                true
            }
            None => {
                self.null(slot, 4);
                false
            }
        }
    }

    /// The same, but a small picture that is on its way to the card because the title wrote it is given to the caller, with the view's words: his list may take it along
    /// ([`Self::took_along`]). Then nothing is written into the slot. `None`: what there is to see is in it.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(super) unsafe fn transient_or_along(&self, slot: u32, record: u64) -> Option<(Arc<Small>, [u32; 10])> {
        self.counts.transient.fetch_add(1, Relaxed);
        let mut along = None;
        // SAFETY: the caller's.
        match unsafe { self.read(record) } {
            Some(r) => self.describe_or_give(slot, &r, false, false, Some(&mut along)),
            None => self.null(slot, 4),
        }
        along
    }

    /// The bytes a view made for one draw shows, if it is one of raw bytes for shaders to read: their address and number.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn raw_bytes(&self, record: u64) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        let (words, memory) = match unsafe { self.read(record) }? {
            Says::Shader { resource, desc } => match resource.what()? {
                What::Buffer { address, bytes } => (desc.unwrap_or_else(|| whole_buffer(bytes, false)), address),
                What::Texture { .. } => return None,
            },
            Says::Placed { unordered: false, resource, desc } if resource[0] == D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 => {
                (desc[..10].try_into().expect("ten"), u64::from(desc[10]) | u64::from(desc[11]) << 32)
            }
            _ => return None,
        };
        let v = decode::buffer(&words, false, self.space.title_address(memory)).ok()?;
        (v.form == Form::Raw).then(|| (v.address + u64::from(v.shift), v.bytes() - u64::from(v.shift)))
    }

    /// What a record at `record` is, for a draw's own buffer view to be decoded once for both its short address and its
    /// descriptor.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn raw_view(&self, record: u64) -> RawView {
        // SAFETY: the caller's.
        let words = unsafe { get::<Words>(record as usize) };
        self.raw_view_of(&words)
    }

    /// The same from the record's words, read once.
    pub(crate) fn raw_view_of(&self, record: &Words) -> RawView {
        let Some(says) = records::read(&self.shapes, record) else { return RawView::None };
        let (words, memory, unordered) = match says {
            Says::Shader { resource, desc } => match resource.what() {
                Some(What::Buffer { address, bytes }) => (desc.unwrap_or_else(|| whole_buffer(bytes, false)), address, false),
                _ => return RawView::None,
            },
            Says::Unordered { resource, desc } => match resource.what() {
                Some(What::Buffer { address, bytes }) => (desc.unwrap_or_else(|| whole_buffer(bytes, true)), address, true),
                _ => return RawView::None,
            },
            Says::Placed { unordered, resource, desc } if resource[0] == D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 => {
                let address = self.space.title_address(u64::from(desc[10]) | u64::from(desc[11]) << 32);
                (desc[..10].try_into().expect("ten"), address, unordered)
            }
            _ => return RawView::None,
        };
        // (The old path translated Shader memory once more in `raw_bytes`: leave those to it.)
        if self.space.title_address(memory) != memory {
            return RawView::Other;
        }
        match decode::buffer(&words, unordered, memory) {
            Ok(v) => RawView::Buffer(v),
            Err(_) => RawView::None,
        }
    }

    /// Writes a decoded buffer view into a slot of the ring with the backing check a transient view needs. (Whoever does it counts it: every
    /// thread that records comes here.) `plainly`: also where views are copied from; else [`Self::buffer_plain`] has to be called before it is.
    /// Whether the slot shows memory now: then the same view would be written again until [`Space::gone`] is another number.
    pub(crate) fn buffer_ring(&self, slot: u32, v: &BufferView, plainly: bool) -> bool {
        let len = v.own_bytes();
        let mut stands = self.space.backed(v.address, len);
        if !stands {
            if let Err(why) = self.space.show(v.address, len, Wants::Always("a draw's view")) {
                self.why(&format!("memory that cannot be shown: {}", why.split(" at ").next().unwrap_or(&why)));
            }
            stands = self.space.backed(v.address, len);
        }
        self.lasts(slot, v.address, v.bytes());
        self.buffer_to(slot, v, if plainly { To::Now } else { To::Seen }) && stands
    }

    /// A view [`Self::buffer_ring`] wrote where programs see it alone is to be copied after all.
    pub(crate) fn buffer_plain(&self, slot: u32, v: &BufferView) {
        self.buffer_to(slot, v, To::Plain);
    }

    /// `n` views of buffers were made for draws ([`Self::buffer_ring`]).
    pub(crate) fn count_buffers(&self, n: u64) {
        self.counts.buffers.fetch_add(n, Relaxed);
    }

    /// The bytes a view shows, whatever its kind and format: their address, where the view itself begins, and their number. None of a texture.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn bytes_shown(&self, record: u64) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        self.bytes_of(unsafe { self.read(record) }?)
    }

    /// The same of what a record says.
    pub(crate) fn bytes_of(&self, says: Says) -> Option<(u64, u64)> {
        // (A raw view is bound from the multiple of 16 below it on; the program adds the rest.)
        let shown = |v: &decode::BufferView| (v.address + u64::from(v.shift), v.own_bytes() - u64::from(v.shift));
        let (words, memory, unordered) = match says {
            Says::Constant { address, size } => return Some((self.space.title_address(address), size.into())),
            Says::Shader { resource, desc } => (desc, resource, false),
            Says::Unordered { resource, desc } => (desc, resource, true),
            Says::Placed { unordered, resource, desc } if resource[0] == D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 => {
                let memory = self.space.title_address(u64::from(desc[10]) | u64::from(desc[11]) << 32);
                let v = decode::buffer(&desc[..10].try_into().expect("ten"), unordered, memory).ok()?;
                return Some(shown(&v));
            }
            _ => return None,
        };
        let What::Buffer { address, bytes } = memory.what()? else { return None };
        let v = decode::buffer(&words.unwrap_or_else(|| whole_buffer(bytes, unordered)), unordered, self.space.title_address(address)).ok()?;
        Some(shown(&v))
    }

    /// The texture a persistent slot shows as programs read it: the view's words, and the texture if it is one of ours. `None`: it shows none, or one
    /// it does not keep.
    pub(super) fn texture_shown(&self, slot: u32) -> Option<([u32; 10], Option<Arc<Tex>>)> {
        if Self::of_ring(slot) || self.is_stale(slot) {
            return None;
        }
        let shard = self.keeps[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        match shard.get(&slot)? {
            Keep::Ours(t) => Some((t.view(None, false)?.0, Some(t.clone()))),
            Keep::File(t) => Some((t.words, None)),
            Keep::Along(_) => None,
        }
    }

    /// Whether a persistent slot shows a texture that it keeps.
    pub(super) fn shows_texture(&self, slot: u32) -> bool {
        self.stands_in[slot as usize].load(Acquire) != 0 && !self.is_stale(slot)
    }

    /// Another number each time a persistent slot shows something else, also when a texture of the files came or went.
    pub(super) fn turn_of(&self, slot: u32) -> u64 {
        u64::from(self.turns[slot as usize].load(Acquire)) | u64::from(self.slots[slot as usize].waits.load(Acquire)) << 32
    }

    /// Nobody else makes a view of `place` until this is dropped.
    pub(super) fn making(&self, place: u32) -> std::sync::MutexGuard<'_, ()> {
        self.places.making(place)
    }

    /// What the words of a record say.
    pub(super) fn said_by(&self, words: &Words) -> Option<Says> {
        records::read(&self.shapes, words)
    }

    /// Where a view for a slot of the ring is written, in the heap of its block ([`Self::block`]).
    pub(super) fn at(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        self.ring_heap(slot).at(slot)
    }

    /// Where a slot's view lies in the heap the card does not see, which has all of them.
    #[cfg(test)]
    pub(super) fn beside_all(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        self.plain.at(slot)
    }

    /// The texture a slot's view really shows, for people. (A slot of the ring does not say.)
    pub(crate) fn shown(&self, slot: u32) -> Option<String> {
        if Self::of_ring(slot) {
            return None;
        }
        let shard = self.keeps[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner());
        shard.get(&slot).map(|k| match k {
            Keep::Ours(t) => format!("tex{}", t.id),
            Keep::File(t) => super::listing::file(t),
            Keep::Along(_) => "a list's own".into(),
        })
    }

    /// The view at `record` as a program that moves 16-bit halves of it is shown it: a buffer view in a 16-bit float or signed format in
    /// the unsigned one of the same layout, in `slot` of the ring. `false`: it is no such view, its own slot serves.
    ///
    /// # Safety
    /// As [`Self::record`].
    pub(crate) unsafe fn twin(&self, slot: u32, record: u64) -> bool {
        // SAFETY: the caller's.
        let Some(mut r) = (unsafe { self.read(record) }) else { return false };
        let words = match &mut r {
            Says::Shader { desc: Some(d), .. } | Says::Unordered { desc: Some(d), .. } => &mut d[..],
            Says::Placed { desc, .. } => &mut desc[..],
            _ => return false,
        };
        let Some(unsigned) = unsigned_twin(words[0]).filter(|_| words[1] == decode::BUFFER) else { return false };
        words[0] = unsigned;
        self.describe(slot, &r);
        true
    }

    /// Whether the slot is one of the ring's.
    #[inline]
    fn of_ring(slot: u32) -> bool {
        slot >= TITLE
    }

    /// Changes whenever textures went from under the views, or lasting views got other memory ([`Self::moved`]).
    pub(crate) fn went(&self) -> u64 {
        self.went.load(Relaxed)
    }

    /// The number of the frame.
    pub(crate) fn now(&self) -> u64 {
        self.frame.load(Relaxed)
    }

    /// Buffer views whose memory nobody has said anything about since they were written show the title's own memory from now on.
    pub(crate) fn settle(&self) {
        if !self.any_bare.swap(false, Relaxed) {
            return;
        }
        let bare = {
            let mut bare = self.bare.lock().unwrap_or_else(|e| e.into_inner());
            // (The buffer of the newest ones may be about to be announced.)
            let (old, new): (Vec<_>, Vec<_>) = bare.drain(..).partition(|b| b.0.elapsed() >= ANNOUNCED);
            if !new.is_empty() {
                self.any_bare.store(true, Relaxed);
            }
            *bare = new;
            old
        };
        for (_, slot, turn, says) in bare {
            {
                let _making = self.places.making(slot);
                if self.turns[slot as usize].load(Relaxed) != turn {
                    continue;
                }
                self.counts.loose.fetch_add(1, Relaxed);
                self.describe_with(slot, &says, true, false);
            }
            self.tell_borrowers(slot);
        }
    }

    /// A buffer has got memory of the card's where the title's own was shown ([`Space::hold`]): its views, which were written before the engine said
    /// that it made it, are written again.
    pub(crate) fn moved(&self, address: u64, len: u64) {
        let of: Vec<_> = {
            let mut loose = self.loose.lock().unwrap_or_else(|e| e.into_inner());
            let from = address.saturating_sub(loose.longest);
            loose.at.extract_if((from, 0)..(address + len, 0), |(at, _), (bytes, ..)| address < *at + (*bytes).max(1)).collect()
        };
        let any = !of.is_empty();
        for ((_, slot), (_, turn, says)) in of {
            {
                let _making = self.places.making(slot);
                if self.turns[slot as usize].load(Relaxed) != turn {
                    continue;
                }
                self.counts.moved.fetch_add(1, Relaxed);
                self.describe_with(slot, &says, false, false);
            }
            self.tell_borrowers(slot);
        }
        // (Copies of them show the memory they had.)
        if any {
            self.went.fetch_add(1, Release);
        }
    }

    fn described_buffer(&self, slot: u32, words: &[u32; 10], unordered: bool, memory: u64, says: &Says, last: bool) {
        self.counts.buffers.fetch_add(1, Relaxed);
        match decode::buffer(words, unordered, memory) {
            Ok(v) => {
                self.stands(slot, v.address, v.own_bytes(), says, last);
                self.lasts(slot, v.address, v.bytes());
                self.buffer(slot, &v);
            }
            Err(why) => {
                if why != Why::Empty {
                    self.why(&format!("a buffer view: {why:?}, format {}", words[0]));
                }
                self.nothing(slot, unordered, decode::BUFFER, To::Now);
            }
        }
    }

    /// A view of a texture the game draws into.
    pub(super) fn own(&self, slot: u32, object: usize, shape: &[u32; 14], words: Option<&[u32; 10]>, unordered: bool) {
        self.counts.ours.fetch_add(1, Relaxed);
        let mut tex = self.textures.fitting(object, shape);
        if tex.is_none() {
            // (Nothing was done with it yet; or nothing was in it, and it reads as before.)
            let empty = self.empty_ones().get(&object).filter(|t| !unordered && t.fits(&Shape::of(shape)) && t.view(words, false).is_some()).cloned();
            let nothing = || match &empty {
                Some(t) => self.shows_own(slot, t, words, false),
                None => self.nothing_described(slot, unordered, words, words.map_or(4, |w| w[1].clamp(2, 10))),
            };
            if !Self::of_ring(slot) {
                let turn = self.turn(slot, empty.clone().map(Keep::Ours));
                nothing();
                let mut unborn = self.unborn();
                // (Whoever makes it now puts it into the books first and looks here after that.)
                tex = self.textures.fitting(object, shape);
                if tex.is_none() {
                    self.note_in(&mut unborn, object, Unborn { slot, turn, shape: *shape, words: words.copied(), unordered });
                    return;
                }
            } else if unordered {
                // (The draw this view is for writes it.)
                tex = self.textures.of(object, shape);
            } else {
                return nothing();
            }
        }
        match tex.as_ref().filter(|t| t.view(words, unordered).is_some()) {
            Some(tex) => {
                let turn = self.turn(slot, Some(Keep::Ours(tex.clone())));
                if !Self::of_ring(slot) {
                    // (Whoever makes twins now makes them first and looks here after that.)
                    self.note_in(&mut self.seen_in(), object, Unborn { slot, turn, shape: *shape, words: words.copied(), unordered });
                } else if unordered {
                    // (The draw this view is for writes it.)
                    self.textures.to_be_written(object, tex);
                }
                self.shows_own(slot, tex, words, unordered);
            }
            None => {
                self.turn(slot, None);
                self.why(&format!(
                    "a view the texture does not have: unordered {unordered}, words {:?} of {:?}",
                    words.map(|w| &w[..6]),
                    tex.map(|t| (t.title, t.format))
                ));
                self.nothing_described(slot, unordered, words, words.map_or(4, |w| w[1].clamp(2, 10)));
            }
        }
    }

    /// A view of a texture the title streams or loads, by its handle: what there is of it now, and what comes. (Whoever writes a persistent slot has
    /// [`Places::making`] of it, and whoever brings a texture waits for that.)
    fn streamed(&self, slot: u32, handle: u64, words: Option<&[u32; 10]>, single: bool) {
        self.counts.files.fetch_add(1, Relaxed);
        let no_view = || self.why_of("a view the file's texture does not have", || format!("slot {slot}: {words:?} of {handle:#x}"));
        let dimension = words.map_or(4, |w| w[1].clamp(2, 10));
        if Self::of_ring(slot) {
            match self.files.now(handle, words, BRING) {
                Some(t) => {
                    self.texture(slot, t.resource(), Some(&t.words), false, To::Now, (t.since(), Of::Files, true));
                    self.past(Keep::File(t), To::Now);
                }
                None => {
                    no_view();
                    self.null(slot, dimension);
                }
            }
            return;
        }
        let turn = self.turns[slot as usize].fetch_add(1, Relaxed) + 1;
        // (What came is counted anew: another texture, as a rule.)
        self.slots[slot as usize].waits.fetch_and(COMING | WORTH, Release);
        let now = self.files.view(handle, slot, turn, words);
        if matches!(now, Seen::Here { what: None, .. }) {
            no_view();
        }
        let had_one = matches!(self.kept_by(slot).get(&slot), Some(Keep::File(_)));
        let to = if single && had_one { To::Behind } else { To::Now };
        match now {
            Seen::Here { what, coming } => _ = self.show(slot, what, coming, dimension, to),
            // (Until then it shows what it did, if that is a texture of the files: as a rule the same one with fewer levels.)
            Seen::Coming if had_one => self.waits_for(slot, true),
            // (What else stood there is of another kind, or nobody's any more.)
            Seen::Coming => _ = self.show(slot, None, true, dimension, To::Now),
            Seen::Nothing => _ = self.show(slot, None, false, dimension, to),
        }
    }

    /// Who keeps what the slot shows, with others.
    fn kept_by(&self, slot: u32) -> MutexGuard<'_, Map<u32, Keep>> {
        self.keeps[slot as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Something came to the slot: whether it waits for more.
    fn waits_for(&self, slot: u32, coming: bool) {
        let waits = &self.slots[slot as usize].waits;
        let w = waits.load(Relaxed);
        let came = (w / CAME + 1) % COUNTED * CAME;
        let often = if came == 0 && w & WRITTEN != 0 { OFTEN } else { w & OFTEN };
        waits.store(came | often | if coming { COMING | WORTH | w & WRITTEN } else { 0 }, Release);
    }

    /// A view of a texture the title fills itself, in memory of its own.
    fn in_memory(&self, slot: u32, address: u64, shape: &[u32; 14], words: Option<&[u32; 10]>, single: bool, along: Option<&mut Option<(Arc<Small>, [u32; 10])>>) {
        match self.files.plain_or_along(address, shape) {
            Some((handle, small)) => {
                if let Some(along) = along {
                    *along = small.and_then(|small| small.view(words).map(|words| (small, words)));
                    if along.is_some() {
                        self.counts.files.fetch_add(1, Relaxed);
                        return;
                    }
                }
                self.streamed(slot, handle, words, single);
            }
            None => {
                self.turn(slot, None);
                self.why_of("a texture in the title's memory that nobody can lay out", || format!("slot {slot}: {address:#x}, {shape:x?}"));
                self.null(slot, words.map_or(4, |w| w[1].clamp(2, 10)));
            }
        }
    }

    /// A slot shows this texture of the files from now on (`None`: nothing, as a view of this `dimension`). `coming`: one it waits for is on its way. `false`: it did
    /// so already, and nothing was written.
    fn show(&self, slot: u32, what: Option<FileTexture>, coming: bool, dimension: u32, to: To) -> bool {
        let (same, finer) = match (&what, self.kept_by(slot).get(&slot)) {
            (Some(t), Some(Keep::File(before))) => (before.same_view(t), before.of == t.of),
            _ => (false, false),
        };
        let same = same && self.stands_in[slot as usize].load(Acquire) != 0 && (to == To::Behind || !self.present().is_behind(slot));
        if same {
            self.waits_for(slot, coming);
            return false;
        }
        self.unpin(slot);
        match &what {
            // (A place that shows nothing may be read by work that is done only once, and one that shows another texture is read for this one: where new memory has to wait, both have it
            // with the next lists all the same.)
            Some(t) => self.texture(slot, t.resource(), Some(&t.words), false, to, (t.since(), Of::Files, !finer)),
            None => self.null_to(slot, dimension, to),
        }
        let before = {
            let mut kept = self.kept_by(slot);
            match what {
                Some(t) => kept.insert(slot, Keep::File(t)),
                None => kept.remove(&slot),
            }
        };
        self.waits_for(slot, coming);
        if let Some(k) = before {
            self.counts.replaced.fetch_add((to == To::Now && matches!(k, Keep::File(_))).into(), Relaxed);
            self.past(k, to);
        }
        true
    }

    /// Whether a texture of the files is on its way to the slot, be it worth waiting for or not.
    #[inline]
    pub(super) fn is_on_its_way(&self, slot: u32) -> bool {
        self.slots[slot as usize].waits.load(Acquire) & COMING != 0
    }

    /// A small picture of the title's that is on its way to the slot, for a list to take along ([`files_card::small`](super::files_card::small)): the slot's turn, the picture,
    /// and the view's words.
    pub(super) fn to_take_along(&self, slot: u32) -> Option<(u32, Arc<Small>, [u32; 10])> {
        // (Who knows the slot's picture is asked, and not whether the title wrote it since the view was: the view may be younger.)
        if !self.is_on_its_way(slot) {
            return None;
        }
        let turn = self.turns[slot as usize].load(Acquire);
        let (small, words) = self.files.small_in(slot, turn)?;
        Some((turn, small, words))
    }

    /// Slot `to` of the ring shows what the open list took along. (Whoever records keeps that as long as the list is open.)
    pub(super) fn took_along(&self, to: u32, taken: &Taken, words: &[u32; 10]) {
        // (A draw's own view: only lists that are sent after this read it, so nobody waits for its memory on a Mac.)
        self.texture(to, taken.resource(), Some(words), false, To::Now, (0, Of::Files, false));
    }

    /// The list that took this along has ended: it is kept until the card is through with that.
    pub(super) fn keeps_along(&self, taken: Taken) {
        self.past(Keep::Along(taken), To::Now);
    }

    /// How often somebody waited for a texture ([`Self::bring`]), and how often in vain.
    #[cfg(test)]
    pub(super) fn waited_so_far(&self) -> [u64; 2] {
        [&self.counts.brought, &self.counts.without].map(|n| n.load(Relaxed))
    }

    /// The textures lists took along that are kept for them.
    #[cfg(test)]
    pub(super) fn kept_along(&self) -> Vec<usize> {
        let old = self.old.lock().unwrap_or_else(|e| e.into_inner());
        old.iter().filter_map(|(.., k)| if let Keep::Along(t) = k { Some(t.resource().as_raw() as usize) } else { None }).collect()
    }

    /// Whether the slot is still in this turn.
    pub(super) fn is_in_turn(&self, slot: u32, turn: u32) -> bool {
        self.turns[slot as usize].load(Acquire) == turn
    }

    /// Whether the slot waits for a texture of the files that is worth waiting for ([`Self::bring`]).
    #[inline]
    pub(crate) fn is_coming(&self, slot: u32) -> bool {
        self.slots[slot as usize].waits.load(Acquire) & WORTH != 0
    }

    /// The view in `slot` is about to be read by work the engine may do only once: it copies a tile of a map out of a texture it has just loaded, and
    /// lets go of that one. (On the console the bytes are there by then; here they go to the card first.) So a texture whose bytes are on their way
    /// is waited for, up to [`BRING`] and by one alone; one that is not there at all is not. One the title keeps writing is no such work: it is waited
    /// for no longer than [`BRING_AGAIN`].
    /// `by`: the program that reads it, for the log.
    pub(crate) fn bring(&self, slot: u32, by: Option<Reader>) {
        let began = Instant::now();
        let waits = &self.slots[slot as usize].waits;
        let now = waits.load(Acquire);
        let (first, limit) = (now / CAME, if now & OFTEN != 0 { BRING_AGAIN } else { BRING });
        // (One the title writes itself may be written faster than it is brought. The next to come may have been read before the last write, the one
        // behind it was not: nobody waits for a third.)
        let there = |w: u8| w & COMING == 0 || w & WRITTEN != 0 && (w / CAME + COUNTED - first) % COUNTED >= 2;
        let came = self.files.wait(limit, &For::Slot(slot, by), || there(waits.load(Acquire)));
        let took = began.elapsed().as_micros() as u64;
        let c = &self.counts;
        let n = if came { &c.brought } else { &c.without }.fetch_add(1, Relaxed);
        c.bringing.fetch_add(took, Relaxed);
        c.bringing_most.fetch_max(took, Relaxed);
        slow::spent(On::Textures, began);
        if !came {
            let w = waits.fetch_and(!WORTH, Release);
            if n < 12 {
                tracing::info!("PC renderer: slot {slot} ({w:#x}) was waited for in vain: {}", self.files.said_of(slot));
            }
        }
    }

    /// The engine wrote sampler `slot`.
    ///
    /// # Safety
    /// `record` is a sampler record of the engine's heap, readable for 16 bytes.
    pub(crate) unsafe fn sampler_record(&self, slot: u32, record: u64) {
        self.counts.samplers.fetch_add(1, Relaxed);
        // SAFETY: the caller's.
        let record = unsafe { get::<samplers::Record>(record as usize) };
        match self.described.read(&record) {
            Some(words) if slot < SAMPLERS => {
                self.sampler(slot, words);
                self.sampler(slot + samplers::TWINS, self.described.twin(&record).unwrap_or(words));
            }
            _ => self.why("a sampler record that is none"),
        }
    }

    /// Copies the views at `from` into a run of the ring beginning at `to`, in the heap of its block.
    pub(crate) fn copy_run(&self, to: u32, from: &[u32]) {
        let then = self.coming_now();
        self.copy_all(to, from);
        if self.came_meanwhile(then) {
            // One of them may have been written just then, and half of it was copied. Who writes one has the slot to himself.
            for (to, &from) in (to..).zip(from) {
                let _making = (from < TITLE).then(|| self.places.making(from));
                self.copy_into(self.ring_heap(to), to, from, 1);
            }
        }
    }

    /// The same, batching fragmented source ranges. (A call for each view of a run is as fast as one for them all: `how_long_runs_of_views_take`.)
    fn copy_all(&self, to: u32, from: &[u32]) {
        if from.is_empty() {
            return;
        }
        let seen = self.ring_heap(to);
        if from.len() == 1 || from.windows(2).all(|w| w[1] == w[0] + 1) {
            self.copy_into(seen, to, from[0], from.len() as u32);
            return;
        }
        let mut at = 0;
        while at < from.len() {
            let mut dst = [D3D12_CPU_DESCRIPTOR_HANDLE { ptr: 0 }; 16];
            let mut src = [D3D12_CPU_DESCRIPTOR_HANDLE { ptr: 0 }; 16];
            let mut sizes = [0u32; 16];
            let mut n = 0;
            while at < from.len() && n < 16 {
                let same = (1..from.len() - at).take_while(|&k| from[at + k] == from[at] + k as u32).count() + 1;
                dst[n] = seen.at(to + at as u32);
                src[n] = self.plain.at(from[at]);
                sizes[n] = same as u32;
                n += 1;
                at += same;
            }
            // SAFETY: slots of our own heaps, the source the plain one; the arrays live for the call.
            unsafe {
                self.device.CopyDescriptors(
                    n as u32,
                    dst.as_ptr(),
                    Some(sizes.as_ptr()),
                    n as u32,
                    src.as_ptr(),
                    Some(sizes.as_ptr()),
                    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                );
            }
        }
    }

    pub(crate) fn frame(&self) {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        self.places.frame();
        self.vacate(now);
        self.look_through(now);
        {
            let mut seconds = self.seconds.lock().unwrap_or_else(|e| e.into_inner());
            if seconds.back().is_none_or(|(began, _)| began.elapsed() >= Duration::from_secs(1)) {
                let now = self.shown_so_far();
                self.most_over.fetch_max(now[1] - seconds.back().map_or([0; 2], |(_, then)| *then)[1], Relaxed);
                seconds.push_back((Instant::now(), now));
                if seconds.len() > 2 {
                    seconds.pop_front();
                }
            }
        }
        self.blocks.frame();
        {
            let mut c = self.copies.lock().unwrap_or_else(|e| e.into_inner());
            c.frame(now);
            // SAFETY: bytes that were there when they were copied in this frame; the title keeps its frames' heaps for good.
            let changed = c.look.drain(..).filter(|&(address, size, was)| unsafe { sum(address, size) } != was).count();
            self.counts.changed.fetch_add(changed as u64, Relaxed);
        }
        let mut done = Vec::new();
        {
            // (Lists that read it in a heap where it was written over at once are through after so many frames. Those that have a heap where it was not say so themselves.)
            let oldest = self.heaps.oldest();
            let mut old = self.old.lock().unwrap_or_else(|e| e.into_inner());
            while old.front().is_some_and(|(since, gone, _)| since + FRAMES <= now && *gone <= oldest) {
                done.extend(old.pop_front());
            }
        }
        // (Released outside the lock: the last holder of a texture frees it.)
        drop(done);
        self.files.frame();
    }

    /// Counts why something shows nothing, and says the first few whole.
    fn why_of(&self, why: &'static str, what: impl FnOnce() -> String) {
        let first = self.nulls.lock().unwrap_or_else(|e| e.into_inner()).get(why).is_none_or(|n| *n < 4);
        if first {
            tracing::info!(what = what(), why, "PC renderer: a view that shows nothing (counted from here on)");
        }
        self.why(why);
    }

    /// Counts why something shows nothing.
    pub(crate) fn why(&self, why: &str) {
        let mut n = self.nulls.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = n.get_mut(why) {
            *c += 1;
        } else if n.len() < 200 {
            n.insert(why.to_owned(), 1);
        }
    }

    #[cfg(test)]
    pub(crate) fn transient_count(&self) -> u64 {
        self.counts.transient.load(Relaxed)
    }

    /// How many slots got another view because a texture of the files had come or lay elsewhere, and how many of those showed one before.
    /// The totals [`super::unusual`] looks at: slots that got another view for a texture of the files, those of them that showed one until then, and blocks of the ring. (No lock.)
    pub(super) fn so_far(&self) -> [u64; 3] {
        let [wrote, over] = self.shown_so_far();
        [wrote, over, self.blocks.next.load(Relaxed)]
    }

    fn shown_so_far(&self) -> [u64; 2] {
        [&self.counts.files_wrote, &self.counts.files_over].map(|n| n.load(Relaxed))
    }

    /// The same for the log: how many since its last line, and the most of the second kind within one second, to compare a lost card's report with.
    fn shown_since_the_last_line(&self) -> String {
        let now = self.shown_so_far();
        let then = std::mem::replace(&mut *self.at_last_line.lock().unwrap_or_else(|e| e.into_inner()), now);
        format!(
            "; since the last line {} slots got another view because a texture of the files had come or moved, and {} of them showed a texture until then, at most {} within one second",
            now[0] - then[0],
            now[1] - then[1],
            self.most_over.swap(0, Relaxed)
        )
    }

    /// For the report on a card that is lost: what was done to slots that lists on their way may read, since the last second or the one before began. Nothing is written over for
    /// a texture of the files in a heap that a list has ([`heaps`]), unless that is switched off. What the engine writes itself goes into the present heap at once; how often that
    /// was in place of such a texture is said since the start.
    pub(super) fn written_over(&self) -> String {
        let Some((since, then)) = super::stood::soon(&self.seconds).and_then(|seconds| seconds.front().copied()) else { return String::new() };
        let ([all, over], since) = ([0, 1].map(|n| self.shown_so_far()[n] - then[n]), since.elapsed().as_secs_f32());
        if self.heaps.are_at_once() {
            return format!("; in the {since:.1} s before this {all} slots of the table got another view because a texture of the files had come or moved, without waiting for lists on their way; {over} of them showed a texture until then");
        }
        format!(
            "; for textures of the files that had come or moved no slot of the table was written over in a heap that a list had: in the {since:.1} s before this {all} of them got another view for the next heap, and {over} of those showed a texture until then (the engine's own writes put something else in place of such a texture at once {} times since the start)",
            self.counts.replaced.load(Relaxed)
        )
    }

    /// How many slots name something by a short address now, and how many granules of the second addresses they do name: with those that are given
    /// out ([`Space::line`]) it says how many could be taken back.
    fn named(&self) -> (usize, usize) {
        let (mut slots, mut granules) = (0, vec![false; 1 << 15]);
        for slot in &self.slots[..] {
            let word = slot.short.load(Relaxed);
            if word & BYTES != 0 {
                slots += 1;
                if let Some(there) = self.space.second_at(u64::from(word & !BYTES) * 16).and_then(|n| granules.get_mut(n)) {
                    *there = true;
                }
            }
        }
        (slots, granules.iter().filter(|&&there| there).count())
    }

    pub(crate) fn line(&self) -> String {
        let (naming, named) = self.named();
        let c = &self.counts;
        let mut n: Vec<(String, u64)> = self.nulls.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, v)| (k.clone(), *v)).collect();
        n.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        n.truncate(12);
        let (unborn, its, written) = self.unborn().values().fold((0, 0, 0), |(n, all, uav), v| (n + 1, all + v.len(), uav + usize::from(v.iter().any(|v| v.unordered))));
        let kept = if self.texture_uavs.is_empty() {
            String::new()
        } else {
            format!("; {} typed empty texture UAVs written", c.empty_uavs_kept.load(Relaxed))
        };
        format!(
            "views: {} own slots of borrowers emptied, {} slots found with a texture they did not keep; {} textures ({} MiB) ended with a place that was given back; {unborn} textures nothing was done with yet have {its} ({written} have some for shaders to write); {} records written (highest number {}, {} past the title's slots; {} by the emulation, for want of room; {} kinds of placed textures), {} places of ready tables ({} of them another record's, {} given views of their own when that one changed): {} of buffers, {} of constants ({} off 256 bytes; {} copied, {} KiB, {} of some looked at again had changed), {} of our textures, {} of file textures without memory, {} of others ({} shown; {} waited for by the work that reads them, {} of them in vain, {:.1} ms in all, the longest {:.1}), {} samplers, {} for one draw, {} of memory without a buffer, {} constants without a short address; ring: at most {} of {} blocks in a frame, {} too many (not handed out: what wanted them was left out), {} waited for; showing nothing: {n:?}; {naming} slots name something by a short address, in {named} granules of the second ones{kept}{} ({} times since the start what came was there already, {} times the engine's own writes put something else in place of a texture of the files at once){}{}",
            c.vacated.load(Relaxed),
            c.stale.load(Relaxed),
            c.ended.load(Relaxed),
            c.ended_bytes.load(Relaxed) >> 20,
            c.records.load(Relaxed),
            c.highest.load(Relaxed),
            c.beyond.load(Relaxed),
            c.no_room.load(Relaxed),
            self.shapes.len(),
            c.entries.load(Relaxed),
            c.same.load(Relaxed),
            c.given.load(Relaxed),
            c.buffers.load(Relaxed),
            c.constants.load(Relaxed),
            c.off.load(Relaxed),
            c.copied.load(Relaxed),
            c.copied_bytes.load(Relaxed) >> 10,
            c.changed.load(Relaxed),
            c.ours.load(Relaxed),
            c.empty.load(Relaxed),
            c.files.load(Relaxed),
            c.files_shown.load(Relaxed),
            c.brought.load(Relaxed) + c.without.load(Relaxed),
            c.without.load(Relaxed),
            c.bringing.load(Relaxed) as f64 / 1000.0,
            c.bringing_most.load(Relaxed) as f64 / 1000.0,
            c.samplers.load(Relaxed),
            c.transient.load(Relaxed),
            c.loose.load(Relaxed),
            c.long.load(Relaxed),
            self.blocks.most.load(Relaxed),
            self.blocks.count,
            self.blocks.over.load(Relaxed),
            self.blocks.waited.load(Relaxed),
            self.shown_since_the_last_line(),
            c.files_same.load(Relaxed),
            c.replaced.load(Relaxed),
            self.heaps.line(),
            self.files.small_line(),
        )
    }
}

impl Shows for Views {
    fn there(&self, slot: u32, turn: u32) -> bool {
        self.turns[slot as usize].load(Relaxed) == turn
    }

    fn arrived(&self, slot: u32, turn: u32, now: &dyn Fn() -> Seen) {
        {
            let _making = self.places.making(slot);
            if !self.there(slot, turn) {
                return;
            }
            let now = now();
            if matches!(now, Seen::Here { what: None, .. }) {
                self.why("a view the file's texture does not have, now that it is there");
            }
            let showed = self.stands_in[slot as usize].load(Acquire) != 0;
            match now {
                Seen::Here { what, coming } => {
                    let wrote = self.show(slot, what, coming, 4, To::Behind);
                    if wrote { &self.counts.files_wrote } else { &self.counts.files_same }.fetch_add(1, Relaxed);
                    self.counts.files_over.fetch_add((wrote && showed).into(), Relaxed);
                }
                // (Of one that is still to come nothing is written.)
                Seen::Coming => self.waits_for(slot, true),
                Seen::Nothing => _ = self.show(slot, None, false, 4, To::Behind),
            }
        }
        self.counts.files_shown.fetch_add(1, Relaxed);
        self.tell_borrowers(slot);
    }

    fn left(&self, slot: u32, turn: u32) {
        {
            let _making = self.places.making(slot);
            if !self.there(slot, turn) {
                return;
            }
            self.clear_kept_view(slot, To::Behind);
        }
        self.tell_borrowers(slot);
    }

    fn awaited(&self, slot: u32, turn: u32, now: &dyn Fn() -> bool) {
        let _making = self.places.making(slot);
        if self.there(slot, turn) && now() {
            self.slots[slot as usize].waits.fetch_or(COMING | WORTH | WRITTEN, Release);
        }
    }
}

/// What the engine does with its textures is told to the books of ours.
impl Hears for Views {
    fn made(&self, object: usize, address: u64, drawn: bool) {
        if drawn {
            self.textures.make_room();
            self.textures.made_at(address, object);
            super::rows_asked::forget(object);
        }
        if !files::is_handle(address) {
            self.files.memory_written(address);
        }
    }

    fn written(&self, object: usize, address: u64) {
        if self.textures.get(object).is_some() {
            self.why_of("a texture of ours that the title writes itself", || format!("{object:#x}: {:?}", resources::what(object)));
        }
        self.files.memory_written(address);
    }

    fn gone(&self, object: usize, address: u64, _: bool) {
        self.unborn().remove(&object);
        self.seen_in().remove(&object);
        self.no_stand_in(object);
        super::rows_asked::forget(object);
        self.textures.let_go(object, address);
        if files::is_handle(address) {
            self.files.object_gone(address);
        } else {
            self.files.memory_left(address);
        }
    }
}

/// Writes the engine's records of views and samplers for its device ([`super::device`]).
pub(crate) struct Writer {
    views: Arc<Views>,
    /// Where the engine keeps the address of its first persistent record.
    first: usize,
}

impl Writer {
    pub(crate) fn new(views: Arc<Views>, first: usize) -> Writer {
        Writer { views, first }
    }

    /// `record`: the 32 bytes the engine has for the view (0: none).
    fn write(&self, record: u64, words: impl FnOnce(u32) -> Option<Words>) {
        if record == 0 {
            return;
        }
        // SAFETY: a variable of the engine's.
        let first = unsafe { get::<u64>(self.first) };
        let place = record.wrapping_sub(first) / 32;
        let origin = if first != 0 && place < u64::from(TITLE) { place as u32 } else { records::NOWHERE };
        // (There is no room for what it says: then it says nothing, and not what stood there before.)
        let words = words(origin).unwrap_or_else(|| {
            self.views.counts.no_room.fetch_add(1, Relaxed);
            [0; 8]
        });
        // SAFETY: as said above.
        unsafe { (record as *mut Words).write_unaligned(words) };
    }

    pub(super) fn constants(&self, record: u64, address: u64, size: u32) {
        self.write(record, |origin| Some(records::constants(address, size, origin)));
    }

    /// A view of the object at `resource` (0: of nothing).
    pub(super) fn of_object(&self, record: u64, unordered: bool, resource: usize, desc: Option<&[u32; 10]>) {
        self.write(record, |origin| records::of_object(unordered, Name::of(resource), desc, origin));
    }

    /// A view of memory without an object: `resource` describes what lies there, its address stands behind the ten words of `desc`.
    pub(super) fn placed(&self, record: u64, unordered: bool, resource: &[u32; 14], desc: &[u32; 16]) {
        self.write(record, |origin| records::placed(&self.views.shapes, unordered, resource, desc, origin));
    }

    /// A sampler, for which the engine has 16 bytes.
    pub(super) fn sampler(&self, record: u64, desc: &[u32; 27]) {
        if record == 0 {
            return;
        }
        let words = self.views.described.record(desc).unwrap_or_else(|| {
            self.views.why("a sampler for which there is no room");
            [0; 4]
        });
        // SAFETY: the engine's place for it.
        unsafe { (record as *mut samplers::Record).write_unaligned(words) };
    }

    pub(super) fn copied(&self, to: u64, from: u64, count: u32) {
        // SAFETY: records of the engine's, as many as it says; what lies in its persistent heap is told as if it had been written there.
        unsafe {
            std::ptr::copy(from as *const Words, to as *mut Words, count as usize);
            let first = get::<u64>(self.first);
            for record in (0..u64::from(count)).map(|i| to + 32 * i) {
                let place = record.wrapping_sub(first) / 32;
                if first != 0 && place < u64::from(TITLE) {
                    self.views.entry(place as u32, record);
                }
            }
        }
    }
}

/// What a view of nothing says, for programs that read it as one of this kind.
fn null_view(dimension: u32) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    let mut w = [0u32; 10];
    (w[0], w[1], w[2]) = (28, dimension, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING);
    match dimension {
        decode::BUFFER => (w[0], w[8]) = (39, 1),
        3 | 5 => (w[5], w[7]) = (1, 1),
        7 => w[5] = 1,
        10 => (w[5], w[7]) = (1, 1),
        _ => w[5] = 1,
    }
    as_desc(&w)
}

/// See [`Views::texels`].
fn texels(device: &ID3D12Device) -> [u128; 2] {
    let read = D3D12_FORMAT_SUPPORT1_BUFFER;
    let mut can = [0; 2];
    for format in 1..128 {
        let mut s = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: DXGI_FORMAT(format), ..Default::default() };
        let size = size_of_val(&s) as u32;
        // SAFETY: a plain question, with room for the answer. (It is refused for numbers that are no formats.)
        if unsafe { device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut s).cast(), size) }.is_ok() {
            for (can, needs) in can.iter_mut().zip([read, read | D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW]) {
                *can |= u128::from(s.Support1.0 & needs.0 == needs.0) << format;
            }
        }
    }
    can
}

/// A whole buffer as raw bytes, in a view's words.
fn whole_buffer(bytes: u64, unordered: bool) -> [u32; 10] {
    let mut w = [0u32; 10];
    (w[0], w[1], w[8]) = (39, decode::BUFFER, 1);
    w[if unordered { 4 } else { 6 }] = (bytes / 4).min(u64::from(u32::MAX)) as u32;
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_texture_uav_keeps_its_view_format_and_dimension() {
        let format = DXGI_FORMAT_R32_UINT.0 as u32;
        let dimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY.0 as u32;
        let words = empty_uav_words(dimension, Some(format));
        let desc = as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&words);
        assert_eq!(desc.Format, DXGI_FORMAT_R32_UINT);
        assert_eq!(desc.ViewDimension, D3D12_UAV_DIMENSION_TEXTURE2DARRAY);
        // SAFETY: this is the member selected by the asserted dimension.
        assert_eq!(unsafe { desc.Anonymous.Texture2DArray.ArraySize }, 1);
        let default_format = DXGI_FORMAT_R8G8B8A8_UNORM.0 as u32;
        assert_eq!(empty_uav_words(dimension, None)[0], default_format);
    }

    #[test]
    fn places_the_engine_never_writes_a_sampler_to_end_at_the_edge() {
        for (slot, past) in [(0, 1), (SAMPLERS - 1, 1), (SAMPLERS, 3), (SAMPLER_SLOTS - 1, 3)] {
            assert_eq!(unwritten(slot), [0x15, past, past, past, 0, 1, 0, 0, 0, 0, 0, 0, 0x7f7f_ffff], "{slot}");
        }
    }

    /// What a run of 20 views from all over costs, asked for one by one and at once. (`--ignored --nocapture`)
    #[test]
    #[ignore = "a measurement"]
    fn how_long_runs_of_views_take() {
        let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
        let heap = |flags| {
            let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 400_000, Flags: flags, NodeMask: 0 };
            // SAFETY: a plain creation.
            unsafe { gpu.device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&desc) }.unwrap()
        };
        let (plain, seen) = (heap(D3D12_DESCRIPTOR_HEAP_FLAG_NONE), heap(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE));
        // SAFETY: slots of the two heaps, each made before it is copied.
        unsafe {
            let step = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let [from, to] = [&plain, &seen].map(|h| h.GetCPUDescriptorHandleForHeapStart().ptr);
            let at = |start: usize, slot: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + slot * step };
            let none = D3D12_CONSTANT_BUFFER_VIEW_DESC::default();
            (0..400_000).for_each(|i| gpu.device.CreateConstantBufferView(Some(&none), at(from, i)));
            const RUNS: usize = 10_000;
            let slot = |run: usize, i: usize| (run * 7919 + i * 104_729) % 400_000;
            for _ in 0..4 {
                let began = std::time::Instant::now();
                for run in 0..RUNS {
                    (0..20).for_each(|i| gpu.device.CopyDescriptorsSimple(1, at(to, run * 20 + i), at(from, slot(run, i)), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
                }
                let single = began.elapsed();
                let began = std::time::Instant::now();
                for run in 0..RUNS {
                    let starts: [_; 20] = std::array::from_fn(|i| at(from, slot(run, i)));
                    let sizes = [1; 20];
                    gpu.device.CopyDescriptors(1, &at(to, run * 20), Some(&20), 20, starts.as_ptr(), Some(sizes.as_ptr()), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
                }
                eprintln!("a run of 20: {:.2} us one by one, {:.2} us at once", single.as_secs_f64() * 1e6 / RUNS as f64, began.elapsed().as_secs_f64() * 1e6 / RUNS as f64);
            }
        }
    }
    use crate::render::testgpu::Gpu;

    const NOTHING: Says = Says::Constant { address: 0, size: 0 };

    /// Its own slot is emptied [`FRAMES`] after lists were given it last, whatever the place did before that.
    #[test]
    fn a_place_that_had_its_own_view_again_is_emptied_by_its_last_borrowing() {
        let mut vacant = Vacant::default();
        vacant.add(5, 10, true);
        // A view of its own at 12, and borrowed again at 14.
        vacant.add(5, 14, true);
        assert_eq!(vacant.done(10 + FRAMES), [0u32; 0], "lists of frame 13 read the slot yet");
        assert_eq!(vacant.done(14 + FRAMES), [5]);
        // From lender to lender, never its own in between: the first counts, or one that does so all the time would keep its texture for good.
        vacant.add(6, 20, true);
        (21..21 + FRAMES).for_each(|now| vacant.add(6, now, false));
        assert_eq!(vacant.done(20 + FRAMES), [6]);
        // One nobody saw begin is emptied all the same, and each of them once.
        vacant.add(7, 40, false);
        assert_eq!((vacant.done(40 + FRAMES), vacant.done(100)), (vec![7], vec![]));
        assert!(vacant.queue.is_empty() && vacant.since.is_empty());
    }

    #[test]
    fn blocks_go_round_and_say_when_they_are_too_few() {
        let b = Blocks::new(4);
        assert_eq!((b.take(), b.take(), b.take(), b.take()), (0, 1, 2, 3));
        assert_eq!(b.over.load(Relaxed), 0);
        assert_eq!((b.take(), b.over.load(Relaxed)), (0, 1));
        // A frame's blocks are free again when the frames after it have passed.
        (0..RING_FRAMES).for_each(|_| b.frame());
        assert_eq!((b.take(), b.over.load(Relaxed), b.most.load(Relaxed)), (1, 2, 5));
        b.frame();
        assert_eq!((b.take(), b.over.load(Relaxed)), (2, 2));
    }

    /// A ring with no room asks the card, waits for it a little, and hands out nothing that a list may read.
    #[test]
    fn a_full_ring_waits_for_the_card_and_not_for_long() {
        let b = Blocks::new(3);
        let nobody = |_| unreachable!("there is room");
        assert_eq!([b.free(&nobody), b.free(&nobody)], [Some(0), Some(1)]);
        b.frame();
        assert_eq!(b.free(&nobody), Some(2));
        // (Of the only frame that ended nobody knows yet whether a recorder goes on with its blocks.)
        let began = Instant::now();
        assert_eq!(b.free(&nobody), None);
        assert!(began.elapsed() >= ROOM);
        b.frame();
        // The card is not through: nobody waits a second time for the same.
        let asked = AtomicU64::new(0);
        let not_yet = |_| asked.fetch_add(1, Relaxed) > 1000;
        assert_eq!([b.free(&not_yet), b.free(&not_yet)], [None; 2]);
        assert_eq!((asked.load(Relaxed), b.over.load(Relaxed), b.next.load(Relaxed)), (2, 3, 3));
        // It is: the first frame's are there before others have ended, and the second's are not.
        assert_eq!([b.free(&|_| true), b.free(&nobody)], [Some(0), Some(1)]);
        assert_eq!((b.waited.load(Relaxed), b.says()), (1, "3 of 3 in use, at most 2 in a frame, 3 too many".into()));
        // Three frames on the next is free, whether anybody asked or not. One that comes while it is waited for is taken.
        (0..RING_FRAMES).for_each(|_| b.frame());
        assert_eq!(b.free(&nobody), Some(2));
        asked.store(0, Relaxed);
        let soon = |_| asked.fetch_add(1, Relaxed) >= 2;
        assert_eq!((b.free(&soon), asked.load(Relaxed) >= 3, b.waited.load(Relaxed)), (Some(0), true, 2));
    }

    #[test]
    fn ring_blocks_wait_for_the_same_frames_as_the_cards_check() {
        // `Ends::frame` only counts a frame once the card is through with lists begun `ends::BEHIND` counted frames ago;
        // keeping blocks for more counted frames than that lets the ring hand out blocks earlier lists may still read.
        assert_eq!(RING_FRAMES, super::super::ends::BEHIND);
    }

    #[test]
    fn a_texture_record_is_definitely_no_raw_bytes() {
        use crate::render::resources::tests::plain;
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let depth = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 20, 1, 0, 0, 2, 0];
        let words = [22, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0];
        let object = plain(depth, 0x5000_0000);
        let record = records::of_object(false, Name::of(object), Some(&words), 60).expect("room");
        let at = record.as_ptr() as u64;
        // SAFETY: a record of the test's.
        assert!(matches!(unsafe { v.raw_view(at) }, RawView::None));
    }

    /// The heaps, the views every signature has, and buffer views of every kind, with the debug layer's agreement.
    #[test]
    fn the_heap_holds_views_the_card_accepts() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let began = Instant::now();
        let v = Views::new(&gpu.device, space.clone(), textures, tables.clone(), Files::new(&gpu.device).expect("the books")).expect("views");
        println!("the heaps stand after {:?}", began.elapsed());
        let address = (9u64 << 30) + 0x1_2340;
        space.hold(address, 65536).expect("held");
        for (slot, words, unordered) in [
            (3, [0, 1, 0x1688, 0, 3, 0, 10, 20, 0, 0], false),
            (4, [39, 1, 1, 0, 100, 0, 0, 0, 1, 0], true),
            (5, [10, 1, 0x1688, 0, 2, 0, 100, 0, 0, 0], false),
            (6, [42, 1, 2, 0, 100, 0, 0, 0, 0, 0], true),
            (7, whole_buffer(65536, false), false),
        ] {
            v.described_buffer(slot, &words, unordered, address, &NOTHING, false);
        }
        v.constants(8, address & !255, 300, &NOTHING, false);
        v.constants(9, address + 4, 300, &NOTHING, false);
        v.described_buffer(10, &[71, 1, 0, 0, 0, 0, 5, 0, 0, 0], false, address, &NOTHING, false);
        assert_eq!((v.word(3, true), v.word(3, false), v.word(5, true)), (3 | 3 << 28, 3, 5));
        assert_eq!((v.va(3), v.va(9), v.va(10)), (space.va(address) + 3 * 20, 0, 0));
        // Constants up high are named by an address the short form has room for, and can still be named by their slot.
        let short = space.short(address & !255, 300).expect("a short address");
        assert!(v.is_short(8) && !v.is_short(9) && !v.is_short(3));
        assert_eq!(v.named(), (1, 1));
        assert_eq!((v.word(8, false), v.word(8, true), v.slot_word(8, true), v.va(8)), (short_word(short), short_word(short), 8, space.va(address & !255)));
        // The words of a ready table that begins at record 3, as programs read them.
        for packed in [false, true] {
            let read = gpu.read_buffer(&tables.resource, Views::table(3, packed), 6 * 4);
            let words: Vec<u32> = read.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            assert_eq!(words, (3..9).map(|n| v.word(n, packed)).collect::<Vec<_>>());
        }
        v.copy_run(Views::ring_slot(2, 7), &[3, 4, 5, 6, 7]);
        v.sampler(127, &[0x55, 1, 2, 3, 0, 16, 1, 0, 0, 0, 0, 0, 0x4480_0000]);
        gpu.run(|l| v.set_heaps(l, &v.present()));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
        println!("{}", v.line());
    }

    /// The engine keeps copies of a view's record for longer than what it is a view of, and the object's place has another one by then: a buffer in
    /// place of a depth texture's stencil took the card down, a buffer in place of a buffer would be shown as it.
    #[test]
    fn a_record_shows_nothing_of_what_came_after_its_object() {
        use crate::render::resources::tests::{another_at, buffer, plain, with_the_places};
        let Some(gpu) = Gpu::get() else { return };
        let _alone = with_the_places();
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let memory = 9u64 << 30;
        space.hold(memory, 65536).expect("held");
        let depth = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 20, 1, 0, 0, 2, 0];
        let (stencil, texels) = ([22, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0], [41, 1, 0x1688, 0, 0, 0, 16, 0, 0, 0]);
        for (object, words) in [(plain(depth, 0x5000_0000), stencil), (buffer(memory, 4096), texels)] {
            let record = records::of_object(false, Name::of(object), Some(&words), 60).expect("room");
            let at = record.as_ptr() as u64;
            textures.of(object, &depth).expect("a texture").depth();
            // SAFETY: a record of the test's.
            unsafe { v.record(60, at) };
            let shown = (v.shown(60).is_some(), v.va(60));
            assert_eq!(shown, if words == stencil { (true, 0) } else { (false, space.va(memory)) });
            textures.let_go(object, 0x5000_0000);
            assert_eq!(crate::render::objects::tests::call!(object, 0x10), 0);
            // Gone, and then with a buffer in its place.
            for next in [false, true] {
                if next {
                    another_at(object, memory, 4096);
                    assert!(resources::what(object).is_some());
                }
                // SAFETY: as above.
                unsafe {
                    v.record(60, at);
                    assert_eq!((v.shown(60), v.va(60), v.raw_bytes(at), v.bytes_shown(at)), (None, 0, None, None));
                }
            }
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        // SAFETY: a plain question.
        unsafe { gpu.device.GetDeviceRemovedReason() }.expect("the card is there");
    }

    /// Looking through many slots by shards finds the same as asking each of them.
    #[test]
    fn slots_are_looked_through_by_shards() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
        let _texture = v.textures.of(0x9100, &shape).expect("a texture");
        let all = 1000..1400;
        for slot in all.clone().step_by(3) {
            v.own(slot, 0x9100, &shape, None, false);
        }
        assert_eq!(v.stale_of(all.clone()), []);
        // Two of one shard, one of the last shard looked at, one that shows another texture than it keeps, and one behind the end.
        for slot in [1003, 1063, 1003 + 3 * SHARDS as u32, 1400 - 1] {
            v.turn(slot, None);
            assert!(v.is_stale(slot));
        }
        v.stands_in[1006].store(0xdead_bee0, Release);
        let mut found = v.stale_of(all.start..1399);
        found.sort_unstable();
        assert_eq!(found, all.clone().filter(|&slot| slot < 1399 && v.is_stale(slot)).collect::<Vec<_>>());
        assert_eq!(found, [1003, 1006, 1063, 1003 + 3 * SHARDS as u32]);
        assert_eq!((v.stale_of(1399..1400), v.stale_of(5..5)), (vec![1399], vec![]));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// A slot that was found right is looked at again when its view or what it keeps has changed, and not before.
    #[test]
    fn a_slot_is_looked_at_again_when_something_of_it_has_changed() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
        let texture = v.textures.of(0x9100, &shape).expect("a texture");
        let seen = |slot: u32| v.stands_in[slot as usize].load(Acquire) & SEEN_KEPT != 0;
        v.own(1000, 0x9100, &shape, None, false);
        assert!(!seen(1000) && v.stale_of(1000..1001).is_empty());
        assert!(seen(1000) && !v.is_stale(1000) && v.shows_texture(1000) && v.texture_shown(1000).is_some());
        // Its view is written anew, and then it is right again.
        v.texture(1000, &texture.resource, None, false, To::Now, (0, Of::Ours, true));
        assert!(!seen(1000) && v.stale_of(1000..1001).is_empty() && seen(1000));
        // It keeps nothing any more.
        v.turn(1000, None);
        assert!(!seen(1000) && v.is_stale(1000));
        assert_eq!((v.stale_of(1000..1001), seen(1000)), (vec![1000], false));
        // It shows nothing.
        v.null(1000, 4);
        assert!(v.stale_of(1000..1001).is_empty() && !seen(1000));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// What looking through a frame's share of the slots takes, asked one by one and by shards.
    #[test]
    #[ignore = "takes its time, for its numbers"]
    fn what_looking_through_the_slots_costs() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
        let _texture = v.textures.of(0x9100, &shape).expect("a texture");
        let share = 0..TITLE.div_ceil(ROUND);
        for every in [16, 4, 1] {
            for slot in share.clone().step_by(every) {
                v.own(slot, 0x9100, &shape, None, false);
            }
            let time = |look: &dyn Fn() -> usize| {
                let mut all: Vec<_> = (0..200)
                    .map(|_| {
                        let began = std::time::Instant::now();
                        assert_eq!(std::hint::black_box(look()), 0);
                        began.elapsed()
                    })
                    .collect();
                all.sort_unstable();
                all[100]
            };
            let one = time(&|| share.clone().filter(|&slot| v.is_stale(slot)).count());
            let shards = time(&|| v.stale_of(share.clone()).len());
            println!("one slot of {every} filled: one by one {one:?}, by shards {shards:?}");
        }
    }

    /// The engine makes views for shaders to write its depth textures through when it makes those, and hardly ever writes one: such a slot shows
    /// something from the first time on that it does, whether the view was there before or comes later.
    #[test]
    fn views_shaders_write_depth_through_wait_for_the_first_time_they_do() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let of = Arc::downgrade(&v);
        textures.on_birth(Box::new(move |object| of.upgrade().expect("the views").born(object)));
        let of = Arc::downgrade(&v);
        textures.on_twins(Box::new(move |object| of.upgrade().expect("the views").twins_changed(object)));
        const OBJECT: usize = 0x7000;
        let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 20, 1, 0, 0, 2 | 4, 0];
        let (depth, stencil) = ([41, 4, 0, 0, 0, 0, 0, 0, 0, 0], [62, 4, 0, 1, 0, 0, 0, 0, 0, 0]);
        let stands = |slot: u32| v.stands_in[slot as usize].load(Relaxed);
        // One view from before anything was done with the texture, one after; and one to read it.
        v.own(200, OBJECT, &shape, Some(&depth), true);
        let t = textures.of(OBJECT, &shape).expect("a texture");
        v.own(201, OBJECT, &shape, Some(&stencil), true);
        v.own(202, OBJECT, &shape, Some(&[46, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0]), false);
        let raw = |r: Option<ID3D12Resource>| r.map_or(0, |r| r.as_raw() as usize);
        assert_eq!([200, 201, 202].map(stands), [0, 0, raw(t.viewed(false, 0))]);
        let went = v.went();
        textures.to_be_written(OBJECT, &t);
        let both = || [raw(t.viewed(true, 0)), raw(t.viewed(true, 1))];
        assert!(both()[0] != 0 && both()[1] != 0 && both()[0] != both()[1]);
        assert_eq!([200, 201].map(stands), both());
        assert_ne!(v.went(), went, "copies of the views are looked at again");
        // A view that comes later shows them at once. One that was written over shows its own.
        v.own(203, OBJECT, &shape, Some(&depth), true);
        v.turn(201, None);
        v.null(201, 4);
        assert_eq!([203, 201].map(stands), [both()[0], 0]);
        assert!([200, 202, 203].iter().all(|&slot| !v.is_stale(slot)));
        // A view for one draw is there because that draw writes it.
        const OTHER: usize = 0x8000;
        let other = textures.of(OTHER, &shape).expect("a texture");
        assert!(other.twins().is_none());
        v.own(RING, OTHER, &shape, Some(&depth), true);
        assert!(other.twins().is_some());
        // When the object goes, nobody looks for its views any more.
        v.gone(OBJECT, 0, true);
        assert!(v.seen_in().is_empty());
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    #[test]
    fn let_go_of_keeps_the_writable_texture_view_type() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let files = Files::new(&gpu.device).expect("the books");
        let v = Views::new_with(&gpu.device, space, textures.clone(), tables, files, true, Heaps::new(&gpu.device).expect("heaps")).expect("views");
        let format = DXGI_FORMAT_R32_UINT.0 as u32;
        let dimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY.0 as u32;
        let shape = [3, 0, 0, 0, 64, 0, 64, 2 | 1 << 16, format, 1, 0, 0, 4, 0];
        let texture = textures.of(0x7000, &shape).expect("a writable texture");
        let slot = 101;
        v.own(slot, 0x7000, &shape, None, true);
        let kind = (format << 16) | dimension;
        assert!(v.shown(slot).is_some());
        assert_eq!(v.texture_uavs[slot as usize].load(Relaxed), kind);
        v.let_go_of(&HashSet::from([texture.id]));
        assert!(v.shown(slot).is_none());
        assert_eq!(v.texture_uavs[slot as usize].load(Relaxed), kind);
        assert_eq!(v.counts.empty_uavs_kept.load(Relaxed), 1);

        let mut words = empty_uav_words(dimension, Some(format));
        v.nothing_described(slot, true, Some(&words), dimension);
        assert_eq!(v.texture_uavs[slot as usize].load(Relaxed), kind);
        assert_eq!(v.empty_texture_uav_format(0), Some(DXGI_FORMAT_R8G8B8A8_UNORM.0 as u32));
        for unsupported in [118, 119, 120, DXGI_FORMAT_R32_TYPELESS.0 as u32, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB.0 as u32, DXGI_FORMAT_BC1_UNORM.0 as u32] {
            words[0] = unsupported;
            v.nothing_described(slot, true, Some(&words), dimension);
            assert_eq!(v.texture_uavs[slot as usize].load(Relaxed), 0, "format {unsupported}");
        }
        assert_eq!(v.counts.empty_uavs_kept.load(Relaxed), 2);
    }

    /// The engine gives up all its pictures and makes others in one frame: the old ones go first, though places still show them and frames would
    /// have to pass, if the card is through with the lists that may use them.
    #[test]
    fn what_was_given_up_makes_room_for_what_is_made() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space, textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
        // Whether the lists are through, and how many were to go each time that was asked.
        let asked = Arc::new(Mutex::new((false, Vec::new())));
        let (of, who) = (Arc::downgrade(&v), asked.clone());
        textures.on_want_of_room(Box::new(move |these| {
            let mut asked = who.lock().unwrap();
            asked.1.push(these.len());
            if !asked.0 {
                return Err([0, 1]);
            }
            of.upgrade().expect("the views").let_go_of(these);
            Ok(())
        }));
        let times = || asked.lock().unwrap().1.clone();
        // The engine makes an object for another one.
        let another = || v.made(0xf000, 0x5000_0000, true);
        let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
        let make = |object: usize| Arc::downgrade(&textures.of(object, &shape).expect("a texture"));
        let there = |all: &[&std::sync::Weak<Tex>]| all.iter().map(|t| t.strong_count() > 0).collect::<Vec<_>>();
        let (first, second, had, stays) = (make(0x7000), make(0x8000), make(0xa000), make(0x9000));
        // One is shown in two places, one in a place that showed the other before, and one goes on being used.
        for (slot, object) in [(101, 0x7000), (102, 0x7000), (103, 0x7000), (103, 0x8000), (104, 0x9000)] {
            v.own(slot, object, &shape, None, false);
        }
        textures.let_go(0x7000, 0);
        textures.let_go(0x8000, 0);
        // It is not much, so frames may pass.
        another();
        assert_eq!((times(), there(&[&first, &second])), (vec![], vec![true; 2]));
        // It is, but the card is not through: they stay, and in this frame nobody waits again.
        textures.enough.store(1, Relaxed);
        another();
        another();
        assert_eq!((times(), there(&[&first, &second])), (vec![2], vec![true; 2]));
        assert!(v.shown(101).is_some());
        // In the next one it is, and one more was given up, which somebody else has: the others are gone before anything is made, what showed them
        // shows nothing, and copies of views from before are none any more.
        textures.frame();
        let has = had.upgrade();
        textures.let_go(0xa000, 0);
        asked.lock().unwrap().0 = true;
        let went = v.went();
        another();
        assert_eq!((times(), there(&[&first, &second, &had, &stays])), (vec![2, 3], vec![false, false, true, true]));
        assert_eq!([101, 102, 103, 104].map(|slot| v.shown(slot).is_some()), [false, false, false, true]);
        assert_ne!(v.went(), went);
        // That one waits for its frames, whether it is had until then or not.
        assert_eq!(textures.waiting.load(Relaxed), 0);
        drop(has);
        another();
        assert_eq!((times().len(), there(&[&had]), textures.given_up() > 0), (2, vec![true], true));
        (0..=FRAMES).for_each(|_| textures.frame());
        assert_eq!((times().len(), textures.waiting.load(Relaxed), there(&[&had]), textures.given_up()), (2, 0, vec![false], 0));
        // By frames alone it goes as before.
        textures.enough.store(u64::MAX, Relaxed);
        textures.let_go(0x9000, 0);
        (0..=FRAMES).for_each(|_| textures.frame());
        assert_eq!((there(&[&stays]), textures.waiting.load(Relaxed)), (vec![true], 0));
        v.turn(104, None);
        (0..=FRAMES).for_each(|_| v.frame());
        assert_eq!(there(&[&stays]), [false]);
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// What is said to be a format for buffers is one, and what is none is refused before the card hears of it.
    #[test]
    fn a_buffer_is_shown_in_the_formats_there_are_for_it() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let address = (9u64 << 30) + 0x1_0000;
        space.hold(address, 65536).expect("held");
        let shown = |format: u32, unordered: bool| {
            let mut words = [0; 10];
            (words[0], words[1], words[if unordered { 4 } else { 6 }]) = (format, 1, 16);
            v.described_buffer(70, &words, unordered, address, &NOTHING, false);
            v.va(70) != 0
        };
        // Plain numbers and decimals, as the game's programs read and write them; a depth, a stencil, a compressed one.
        for format in [2, 6, 10, 16, 24, 26, 28, 34, 36, 41, 42, 54, 56, 57, 61, 62] {
            assert!(shown(format, false) && (format == 6 || shown(format, true)), "{format}");
        }
        for format in [19, 20, 21, 22, 40, 44, 45, 46, 47, 55, 71] {
            assert!(!shown(format, false) && !shown(format, true), "{format}");
        }
        (0..128).for_each(|format| _ = (shown(format, false), shown(format, true)));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
        // SAFETY: a plain question.
        unsafe { gpu.device.GetDeviceRemovedReason() }.expect("the card is there");
    }

    #[test]
    fn a_clear_of_a_written_typed_view_leaves_what_lies_behind_it() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let address = (9u64 << 30) + 0x1_0000;
        space.hold(address, 65536).expect("held");
        let (window, at) = space.place_of_any(address).expect("a window");
        gpu.write_buffer(window, at, &[0xaa; 8192]);
        // 256 numbers of format 42, to be written.
        v.described_buffer(70, &[42, 1, 0, 0, 256, 0, 0, 0, 0, 0], true, address, &NOTHING, false);
        gpu.run(|l| {
            // SAFETY: our own heaps and the view just written, over a buffer that is there.
            unsafe {
                v.set_heaps(l, &v.present());
                l.ClearUnorderedAccessViewUint(v.present().card(70), v.plain.at(70), window, &[0; 4], &[]);
            }
        });
        let read = gpu.read_buffer(window, at, 8192);
        assert_eq!(read.iter().position(|&byte| byte != 0), Some(1024));
        assert!(read[1024..].iter().all(|&byte| byte == 0xaa));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// What the engine has no object for is a view of nothing, of the kind the programs take it for: they read noughts there, and what they write
    /// goes nowhere.
    #[test]
    fn views_of_nothing_are_of_the_kind_that_was_asked_for() {
        const READS: &str = "struct Rows { uint4 row[4]; }; RWByteAddressBuffer o : register(u0);
            [RootSignature(\"RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), UAV(u0)\")] [numthreads(1, 1, 1)] void main() {
                ByteAddressBuffer bytes = ResourceDescriptorHeap[60]; Texture2D<float4> flat = ResourceDescriptorHeap[61];
                Texture2DArray<float4> layers = ResourceDescriptorHeap[62]; Texture3D<float4> deep = ResourceDescriptorHeap[63];
                ConstantBuffer<Rows> rows = ResourceDescriptorHeap[64];
                RWByteAddressBuffer to = ResourceDescriptorHeap[65]; RWTexture2D<float4> flat_to = ResourceDescriptorHeap[66];
                RWTexture3D<float4> deep_to = ResourceDescriptorHeap[67]; RWTexture2DArray<float4> layers_to = ResourceDescriptorHeap[68];
                to.Store(16, 7); flat_to[uint2(1, 1)] = 1; deep_to[uint3(1, 1, 1)] = 1; layers_to[uint3(1, 1, 1)] = 1;
                o.Store(0, bytes.Load(4)); o.Store(4, asuint(flat.Load(int3(1, 1, 0)).x)); o.Store(8, asuint(layers.Load(int4(1, 1, 0, 0)).x));
                o.Store(12, asuint(deep.Load(int4(1, 1, 0, 0)).x)); o.Store(16, rows.row[1].y); o.Store(20, rows.row[3].w); o.Store(24, to.Load(16)); }";
        let (Some(gpu), Some(code)) = (Gpu::get(), crate::render::pipelines::tests::compiled("cs_6_6", READS)) else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let resource = resources::Name { object: 0, turn: 0 };
        let of = |format: u32, dimension: u32| {
            let mut d = [0; 10];
            (d[0], d[1]) = (format, dimension);
            Some(d)
        };
        for (slot, format, dimension) in [(60, 39, 1), (61, 28, 4), (62, 28, 5), (63, 28, 8)] {
            v.describe(slot, &Says::Shader { resource, desc: of(format, dimension) });
        }
        v.describe(64, &NOTHING);
        for (slot, format, dimension) in [(65, 39, 1), (66, 28, 4), (67, 28, 8), (68, 28, 5)] {
            v.describe(slot, &Says::Unordered { resource, desc: of(format, dimension) });
        }
        let out = 20u64 << 30;
        space.hold(out, 4096).expect("held");
        // SAFETY: a program of ours with its own signature; heaps, views and memory that live until the list has run.
        unsafe {
            let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &code).expect("a signature");
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let state: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).expect("a pipeline");
            gpu.run(|l| {
                v.set_heaps(l, &v.present());
                l.SetComputeRootSignature(&signature);
                l.SetPipelineState(&state);
                l.SetComputeRootUnorderedAccessView(0, space.va(out));
                l.Dispatch(1, 1, 1);
            });
            let (buffer, at) = space.place(out).expect("memory");
            assert_eq!(gpu.read_buffer(buffer, at, 28), [0; 28]);
            gpu.device.GetDeviceRemovedReason().expect("the card is there");
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// A slot whose texture the engine streams shows what there is of it, then what comes, and nothing when the engine has given it up. The card
    /// reads the texels through the slot.
    #[test]
    fn a_slot_shows_what_its_handle_has() {
        use crate::render::files_tiles::{self as tiles, tests as painted};
        use crate::render::files::Landing;
        use crate::render::handles::{Content, Kind, Range};
        const READS: &str = "Texture2D<float4> of : register(t0); RWByteAddressBuffer o : register(u0);
            [RootSignature(\"DescriptorTable(SRV(t0)), UAV(u0)\")] [numthreads(4, 1, 1)] void main(uint i : SV_DispatchThreadID) {
                uint4 c = uint4(of.Load(int3(i, 3, 0)) * 255.0 + 0.5); o.Store(4 * i, c.x | c.y << 8 | c.z << 16 | c.w << 24); }";
        let (Some(gpu), Some(code)) = (Gpu::get(), crate::render::pipelines::tests::compiled("cs_6_6", READS)) else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let files = Files::new(&gpu.device).expect("the books");
        let v = Views::new(&gpu.device, space.clone(), textures, tables, files.clone()).expect("views");
        let port = files.clone();
        let key = painted::described(3, 256, 256, 1, 9, 28);
        let layout = tiles::layout(&key).expect("a layout");
        let (tiled, pieces) = painted::painted(&layout, 3);
        let brought_of = |tiled: &[u8], first: u32, content: Option<Content>| {
            let size = layout.bytes_from(first);
            let of = Range { kind: Kind::Whole, desc: key, first, cpu_read: false, shifted: false, content };
            let handle = port.hand_out(&of);
            let at = port.read_into(handle, 0, size) as usize;
            // SAFETY: memory of the read.
            unsafe { std::ptr::copy_nonoverlapping(tiled.as_ptr(), at as *mut u8, size as usize) };
            let Landing::Texture(memory, 0) = port.landing(at, size as usize) else { panic!("no place") };
            port.bytes_landed(&memory, 0, size as usize, true);
            port.issued(handle);
            handle
        };
        let brought = |first: u32| brought_of(&tiled, first, None);
        let record = |handle: u64, first: u32| {
            let mut desc = [0; 16];
            (desc[0], desc[1], desc[2], desc[4], desc[5]) = (28, 4, 0x1688, first, u32::MAX);
            (desc[10], desc[11]) = (handle as u32, (handle >> 32) as u32);
            Says::Placed { unordered: false, resource: key, desc }
        };
        let out = 20u64 << 30;
        space.hold(out, 4096).expect("held");
        let signature: ID3D12RootSignature = unsafe { gpu.device.CreateRootSignature(0, &code) }.expect("a signature");
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        // SAFETY: a program of ours with its own signature.
        let state: ID3D12PipelineState = unsafe { gpu.device.CreateComputePipelineState(&desc) }.expect("a pipeline");
        // The fourth row of the first level a slot shows.
        let reads_in = |heap: &Visible, slot: u32| -> Vec<u8> {
            // SAFETY: heaps, views and memory that live until the list has run.
            gpu.run(|l| unsafe {
                v.set_heaps(l, heap);
                l.SetComputeRootSignature(&signature);
                l.SetPipelineState(&state);
                l.SetComputeRootDescriptorTable(0, heap.card(slot));
                l.SetComputeRootUnorderedAccessView(1, space.va(out));
                l.Dispatch(1, 1, 1);
            });
            let (buffer, at) = space.place(out).expect("memory");
            gpu.read_buffer(buffer, at, 16)
        };
        // As lists read it that begin now, and as they do from the next frame on.
        let reads = |slot: u32| reads_in(&v.present(), slot);
        let next = |slot: u32| {
            v.turn_heaps();
            reads(slot)
        };
        let nothing = || vec![0u8; 16];
        let row = |level: u32| pieces[&(level, 0)][3 * 4 * (256 >> level) as usize..][..16].to_vec();
        let counts = || [&v.counts.brought, &v.counts.without].map(|c| c.load(Relaxed));

        // On its way: whoever needs it waits.
        let coarse = brought(3);
        v.describe(50, &record(coarse, 3));
        assert!(v.is_coming(50));
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(5));
                files.settle();
            });
            v.bring(50, None);
        });
        assert_eq!((v.is_coming(50), counts(), reads(50), next(50)), (false, [1, 0], nothing(), row(3)));
        assert_eq!(v.shown_so_far(), [1, 0], "it showed nothing until then");
        // A finer one is on its way: until it is there the slot shows what it did.
        let fine = brought(0);
        v.describe_with(50, &record(fine, 0), false, true);
        assert_eq!((v.is_coming(50), reads(50)), (true, row(3)));
        files.settle();
        assert_eq!((v.is_coming(50), reads(50), next(50)), (false, row(3), row(0)));
        assert_eq!(v.shown_so_far(), [2, 1], "and now the coarse one");
        assert_eq!(v.written_over(), "", "no frame has ended yet");
        v.frame();
        assert!(v.written_over().contains(" 0 of them got another view for the next heap"), "{}", v.written_over());
        for (all, over, most) in [(2, 1, 1), (0, 0, 0)] {
            let said = format!("since the last line {all} slots got another view because a texture of the files had come or moved, and {over} of them showed a texture until then, at most {most} within one second");
            assert!(v.line().contains(&said), "{}", v.line());
        }
        v.describe(55, &record(brought(2), 2));
        files.settle();
        let said = v.written_over();
        assert!(said.contains(" 1 of them got another view for the next heap, and 0 of those showed a texture until then"), "{said}");
        // It is there: seen at once, by a draw's own view as well, from the level each asks for.
        v.describe(51, &record(fine, 2));
        let of_a_draw = Views::ring_slot(v.block(&v.present(), &|_| true).expect("room"), 0);
        v.describe(of_a_draw, &record(fine, 1));
        assert_eq!((v.is_coming(51), reads(51), reads(of_a_draw)), (false, row(2), row(1)));
        // What is there already is not written again, but it counts as come.
        let (wrote, came) = (v.shown_so_far()[0], v.slots[51].waits.load(Acquire) / CAME);
        v.arrived(51, v.turns[51].load(Relaxed), &|| files.view(fine, 51, v.turns[51].load(Relaxed), Some(&[28, 4, 0x1688, 0, 2, u32::MAX, 0, 0, 0, 0])));
        assert_eq!((v.shown_so_far()[0], v.counts.files_same.load(Relaxed), v.slots[51].waits.load(Acquire) / CAME), (wrote, 1, (came + 1) % COUNTED));
        assert!(!v.present().is_behind(51));
        // One that is not there, nor on its way, and one without memory.
        port.release(coarse);
        v.describe(52, &record(coarse, 3));
        v.describe(53, &record(0, 0));
        assert_eq!((v.is_coming(52), v.is_coming(53), reads(52), reads(53)), (false, false, vec![0; 16], vec![0; 16]));
        // Given up: the frames that may still read it have it.
        port.release(fine);
        (0..FRAMES - 1).for_each(|_| v.frame());
        assert_eq!(reads(50), row(0));
        v.frame();
        assert_eq!((v.shown(50), reads(50), counts()), (None, row(0), [1, 0]), "a list may be recorded with this heap");
        // Its place shows another texture's view next, which is still to come: nobody who begins a list now finds the old one there.
        let another = brought(3);
        v.describe_with(50, &record(another, 3), false, true);
        assert_eq!((v.is_coming(50), reads(50)), (true, nothing()));
        files.settle();
        assert_eq!(next(50), row(3));
        // One the title writes itself, and faster than it is brought: whoever needs it waits for what was written before he came, and no longer.
        let at = tiled.as_ptr() as u64;
        v.describe(54, &record(at, 0));
        assert!(v.is_coming(54));
        files.settle();
        assert_eq!((v.is_coming(54), next(54)), (false, row(0)));
        files.memory_written(at);
        assert!(v.is_coming(54));
        std::thread::scope(|s| {
            let waits = s.spawn(|| v.bring(54, None));
            // (He counts what comes once he waits. On a full PC a thread may begin later than what was to come for it.)
            let since = Instant::now();
            while !files.somebody_waits() {
                assert!(since.elapsed() < Duration::from_secs(20), "nobody waits");
                std::thread::yield_now();
            }
            for _ in 0..2 {
                files.memory_written(at);
                files.once();
            }
            // (Nothing is on its way now: what nobody had begun to read is fetched once. So one more, that he does not wait for.)
            files.memory_written(at);
            waits.join().expect("he goes on");
        });
        assert_eq!((v.is_coming(54), counts()), (true, [2, 0]));
        files.settle();
        assert_eq!((v.is_coming(54), reads(54)), (false, row(0)));
        // One written again and again is waited for a short time only, and the slot shows the one before.
        let often = || v.slots[54].waits.load(Acquire) & OFTEN != 0;
        assert!(!often());
        for _ in 0..COUNTED {
            files.memory_written(at);
            files.settle();
        }
        assert!(often());
        files.memory_written(at);
        let began = Instant::now();
        v.bring(54, None);
        assert!((BRING_AGAIN..BRING).contains(&began.elapsed()), "{:?}", began.elapsed());
        assert_eq!((v.is_coming(54), counts(), reads(54)), (false, [2, 1], row(0)));
        files.settle();
        // Another texture in its place: from the beginning.
        v.describe(54, &record(at, 1));
        files.settle();
        assert_eq!((often(), next(54)), (false, row(1)));
        // It becomes ours while the engine writes another view into a slot that shows it: the engine's stays.
        let other = brought(2);
        files.settle();
        v.describe(55, &record(at, 0));
        let ours = std::thread::scope(|s| {
            let making = v.places.making(55);
            let ours = s.spawn(|| v.became_ours(0, at));
            std::thread::sleep(Duration::from_millis(50));
            v.describe(55, &record(other, 2));
            drop(making);
            ours.join().expect("he goes on")
        });
        assert_eq!((ours, next(55)), (1, row(2)), "the other slot that showed it, and not this one");
        // A list has its heap from its beginning until it is through. What comes meanwhile is not written there ...
        v.describe(56, &record(another, 3));
        assert_eq!(reads(56), row(3));
        let bound = || {
            let mut bound = None;
            gpu.run(|l| bound = Some(v.bind(l)));
            bound.expect("a list")
        };
        let mut older = bound();
        let whole = brought(0);
        v.describe_with(56, &record(whole, 0), false, true);
        files.settle();
        assert_eq!((v.is_coming(56), older.heap().is_behind(56), reads_in(older.heap(), 56)), (false, true, row(3)));
        // ... and it finds that in a copy, from which runs can be copied too.
        let first = Views::ring_slot(v.block(older.heap(), &|_| true).expect("room"), 0);
        assert_eq!(v.copy_of(first, 56, older.heap()), Some(v.turn_of(56)));
        v.copy_run(first + 1, &[50, first]);
        assert_eq!([0, 1, 2].map(|n| reads_in(older.heap(), first + n)), [row(0), row(3), row(0)]);
        // The next list has another heap, in which nothing is to be copied. What the first one reads stays as it is, and alive.
        let kept = || v.old.lock().unwrap().iter().filter(|(.., k)| matches!(k, Keep::File(_))).count();
        assert_eq!((next(56), reads_in(older.heap(), 56), older.heap().is_behind(56)), (row(0), row(3), true));
        assert_eq!(v.copy_of(first + 3, 56, &v.present()), None);
        (0..3 * FRAMES).for_each(|_| v.frame());
        assert_eq!((kept(), reads_in(older.heap(), 56)), (1, row(3)));
        // What the engine writes is there at once for as long as the list is recorded, and not any more when it is on its way.
        v.describe(57, &record(whole, 1));
        older.is_recorded();
        v.describe(58, &record(whole, 2));
        assert_eq!([57, 58].map(|slot| older.heap().is_behind(slot)), [false, true]);
        assert_eq!((reads_in(older.heap(), 57), [57, 58].map(reads)), (row(1), [row(1), row(2)]));
        drop(older);
        v.frame();
        assert_eq!(kept(), 0);
        // A single place that is given back shows nothing at once, and nothing of what it did when it is used again.
        let records = vec![0u64; 4 * 64];
        // SAFETY: records of this test's, and nobody borrowed from the place.
        unsafe { v.given_back(57, records.as_ptr() as u64 + 32 * 57) };
        assert_eq!(reads(57), nothing());
        v.describe_with(57, &record(brought(1), 1), false, true);
        assert_eq!((v.is_coming(57), reads(57)), (true, nothing()));
        files.settle();
        assert_eq!(next(57), row(1));
        // On a Mac: lists that were sent do not know what is made behind that. (A queue of the test's, which stands still until it says so.)
        let queue = crate::render::queues::Queue::of_kind(&gpu.device, D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        // SAFETY: a plain creation.
        let gate = unsafe { gpu.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        // SAFETY: a queue and a fence of this test's.
        let (stands, goes_on) = (|n| unsafe { queue.Wait(&gate, n) }.expect("a wait"), |n| unsafe { gate.Signal(n) }.expect("a signal"));
        /// (Where the test fails nobody would let the queue go on, and it would not end.)
        struct AtLast<F: Fn(u64)>(F);
        impl<F: Fn(u64)> Drop for AtLast<F> {
            fn drop(&mut self) {
                (self.0)(100);
            }
        }
        let _at_last = AtLast(goes_on);
        let behind = Behind::new(&gpu.device, [&queue].into_iter()).expect("a fence");
        let sends = || v.before_sending(&behind);
        let sends_as_it_goes_on = |n: u64| {
            std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(20));
                    let waits = v.any_late.load(Relaxed) != 0;
                    goes_on(n);
                    assert!(waits, "what the next lists have to have is waited for");
                });
                sends();
            });
        };
        v.hold_new_memory_back();
        let (other, its) = painted::painted(&layout, 4);
        // A texture in memory of its own, made behind what was sent: it comes for the slot.
        let new_of = |slot: u32, bytes: &[u8], index: u32, level: u32| {
            crate::render::fresh::sending();
            files.fresh_heaps();
            let handle = brought_of(bytes, level, Some(Content { path: 7, index }));
            v.describe(slot, &record(handle, level));
            files.settle();
            handle
        };
        let new = |slot: u32, level: u32| new_of(slot, &tiled, 0, level);
        // What comes is for the next heap, which no list has that was sent: nobody waits for anything.
        stands(1);
        let mut sent = bound();
        sent.is_recorded();
        let coarse = new(60, 3);
        sends();
        assert_eq!((v.any_late.load(Relaxed), v.is_coming(60), next(60), reads_in(sent.heap(), 60)), (0, false, row(3), nothing()));
        drop(sent);
        goes_on(1);
        // What the engine writes itself goes into heaps that lists have which were sent, too: so it stands aside. A call that names it has a copy, and so has the next heap.
        stands(2);
        let mut open = bound();
        v.describe(61, &record(coarse, 3));
        assert_eq!((v.is_coming(61), reads(61), open.heap().is_behind(61)), (false, nothing(), true), "it stands aside");
        let first = Views::ring_slot(v.block(open.heap(), &|_| true).expect("room"), 0);
        assert_eq!((v.copy_of(first, 61, open.heap()), reads_in(open.heap(), first)), (Some(v.turn_of(61)), row(3)));
        assert_eq!((next(61), reads_in(open.heap(), 61)), (row(3), nothing()));
        // The list goes out with the heap it has: there it is now, too.
        open.is_recorded();
        sends_as_it_goes_on(2);
        assert_eq!((reads_in(open.heap(), 61), open.heap().is_behind(61), v.any_late.load(Relaxed)), (row(3), false, 0));
        drop(open);
        // A finer one for a place that shows something may come a little later: nobody waits for it, until what was there before is about to go.
        let fine = new(62, 0);
        stands(3);
        v.describe(61, &record(fine, 0));
        let began = Instant::now();
        sends();
        assert!(reads(61) == row(3) && began.elapsed() < Duration::from_millis(300));
        goes_on(3);
        (0..200).take_while(|_| v.any_late.load(Relaxed) > 0).for_each(|_| {
            std::thread::sleep(Duration::from_millis(5));
            sends();
        });
        assert_eq!(reads(61), row(0));
        // Another texture is no finer form of the one that is there: the next lists have it, though the card has to be waited for.
        let another = new_of(63, &other, 1, 1);
        stands(4);
        v.describe(61, &record(another, 1));
        sends_as_it_goes_on(4);
        assert_eq!(reads(61), its[&(1, 0)][3 * 4 * 128..][..16].to_vec(), "what it showed before is another texture");
        // One the title writes itself is not the same any more once it is written. That is for the next heap, like all that comes. But a place that waits already has the newer one when its
        // turn comes, and not before the card is through with what does not know that one's memory.
        let mut own = tiled.clone();
        let of_title = own.as_ptr() as u64;
        crate::render::fresh::sending();
        files.fresh_heaps();
        v.describe(58, &record(of_title, 0));
        files.settle();
        assert_eq!(next(58), row(0));
        v.describe(59, &record(of_title, 0));
        let waits_for = |slot: u32| v.late.lock().unwrap().get(&slot).map(|l| l.since);
        let before = waits_for(59).expect("it stands aside");
        own.copy_from_slice(&other);
        crate::render::fresh::sending();
        files.fresh_heaps();
        files.memory_written(of_title);
        files.settle();
        assert!(waits_for(59).is_some_and(|since| since > before) && waits_for(58).is_none());
        assert_eq!([58, 59].map(reads), [row(0), nothing()]);
        sends();
        let written = || its[&(0, 0)][3 * 4 * 256..][..16].to_vec();
        assert_eq!(([58, 59].map(reads), next(58)), ([row(0), written()], written()), "what was written before is not what it is to show");
        // Textures of ours are to go at once: what showed one before may be gone when the next lists run. Where no list has a heap, all is shown there and then.
        let (half, quarter) = (new(64, 1), new(64, 2));
        let holds = bound();
        for (of, level) in [(half, 1), (quarter, 2)] {
            v.describe(62, &record(of, level));
        }
        assert!(v.late.lock().unwrap().values().all(|l| !l.needed));
        v.let_go_of(&HashSet::new());
        assert!(v.late.lock().unwrap().values().all(|l| l.needed) && reads(62) == row(0));
        sends();
        assert_eq!((reads(62), v.any_late.load(Relaxed)), (row(2), 0));
        drop(holds);
        v.describe(62, &record(new(64, 1), 1));
        v.let_go_of(&HashSet::new());
        assert_eq!(reads(62), row(1));
        // One that is taken back before it was shown.
        v.describe(56, &record(new(64, 3), 3));
        v.null(56, 4);
        sends();
        assert_eq!((reads(56), v.any_late.load(Relaxed)), (nothing(), 0));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Corners' positions begin on any four bytes of the game's buffers. A program reads two of them through each view.
    #[test]
    fn three_floats_are_read_wherever_they_begin() {
        const READS: &str = "Buffer<float3> of : register(t0); RWByteAddressBuffer o : register(u0);
            [RootSignature(\"DescriptorTable(SRV(t0)), UAV(u0)\")] [numthreads(1, 1, 1)] void main() { o.Store3(0, asuint(of[0])); o.Store3(12, asuint(of[1])); }";
        let (Some(gpu), Some(code)) = (Gpu::get(), crate::render::pipelines::tests::compiled("cs_6_6", READS)) else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables, Files::new(&gpu.device).expect("the books")).expect("views");
        let out = (20u64 << 30) + 0x4000;
        space.hold(out, 4096).expect("held");
        let base = (160u64 << 30) + 0x55_0010;
        space.hold(base, 4096).expect("held");
        let all: Vec<f32> = (0..64).map(|n| n as f32 + 0.5).collect();
        // SAFETY: our own numbers.
        unsafe { space.write(base, all.as_ptr().cast(), 256) }.expect("written");
        let begins = [0u32, 1, 2, 3, 7, 20];
        for (slot, first) in (30..).zip(begins) {
            let view = BufferView { unordered: false, form: Form::Typed { format: 6, texel: 12 }, address: base + 4 * u64::from(first), count: 2, shift: 0, stride: 12 };
            assert!(v.buffer(slot, &view), "a view of floats from number {first} on");
        }
        // SAFETY: a program of ours with its own signature; heaps, views and memory that live until the list has run.
        unsafe {
            let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &code).expect("a signature");
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let state: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).expect("a pipeline");
            gpu.run(|l| {
                v.set_heaps(l, &v.present());
                l.SetComputeRootSignature(&signature);
                l.SetPipelineState(&state);
                for (n, slot) in (0..begins.len() as u32).map(|n| (n, 30 + n)) {
                    l.SetComputeRootDescriptorTable(0, v.present().card(slot));
                    l.SetComputeRootUnorderedAccessView(1, space.va(out) + 32 * u64::from(n));
                    l.Dispatch(1, 1, 1);
                }
            });
        }
        let (buffer, at) = space.place(out).expect("memory");
        for (n, first) in begins.into_iter().enumerate() {
            let read: Vec<f32> = gpu.read_buffer(buffer, at + 32 * n as u64, 24).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            assert_eq!(read, all[first as usize..][..6], "from number {first} on");
        }
        assert_eq!((v.counts.between.load(Relaxed), gpu.complaints()), (0, Vec::new()));
    }

    /// The engine writes a buffer's views before it says that it made it. When it takes its time they show the title's memory until then.
    #[test]
    fn a_view_follows_its_buffer_to_the_cards_memory() {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        let Some(gpu) = Gpu::get() else { return };
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let piece = pieces::new(16 << 20, 0).expect("a piece") as u64;
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables.clone(), Files::new(&gpu.device).expect("the books")).expect("views");
        let memory = vec![0u64; 4 * TITLE as usize];
        let heap = memory.as_ptr() as u64;
        let device = Writer::new(v.clone(), (&raw const heap) as usize);
        let at = |slot: u32| heap + 32 * u64::from(slot);
        let write = |slot: u32, address: u64| {
            let mut desc = [0u32; 16];
            (desc[0], desc[1], desc[2], desc[4], desc[6], desc[8]) = (39, 1, 0x1688, 0, 16, 1);
            (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
            device.placed(at(slot), false, &[1; 14], &desc);
            // SAFETY: a record in memory of this test's.
            unsafe { v.record(slot, at(slot)) };
        };
        let words = |slot: u32| gpu.read_buffer(&tables.resource, Views::table(slot, true), 4);
        // Two buffers in different 64 KiB, and somebody has a copy of the first one's record.
        let (a, b) = (piece + 5 * 65536 + 256, piece + 9 * 65536 + 4);
        write(100, a);
        write(101, b);
        // SAFETY: as above.
        unsafe {
            std::ptr::copy_nonoverlapping(at(100) as *const Words, at(5000) as *mut Words, 1);
            v.entry(5000, at(5000));
        }
        assert_eq!(v.of(5000), 100);
        std::thread::sleep(2 * ANNOUNCED);
        v.settle();
        let shown = [a, b].map(|a| space.va(a));
        assert_eq!((space.may_go(a), space.may_go(b), [100, 101].map(|s| v.va(s))), (true, true, shown));
        // The first is announced: its view shows the card's memory now. Nothing happens to the other's, which has another view by then.
        assert_eq!(space.hold(a, 1024), Ok(true));
        let went = v.went();
        v.moved(a, 1024);
        assert_eq!((v.va(100), v.va(100) != shown[0], v.of(5000)), (space.va(a), true, 100));
        // (Copies of it are looked at again. Where no view is written they stay.)
        let after = v.went();
        v.moved(a, 1024);
        assert_eq!((after != went, v.went()), (true, after));
        assert!(words(5000) == words(100));
        // (Not either where the title's memory was shown before, to somebody who had an address alone. The view is written, and then comes the buffer.)
        let c = piece + 20 * 65536;
        assert_eq!(space.show(c + 512, 8, Wants::Always("a test")), Ok(true));
        write(102, c);
        let before = space.va(c);
        assert_eq!((v.va(102), space.hold(c, 4096)), (before, Ok(true)));
        v.moved(c, 4096);
        assert!(v.va(102) != before && v.va(102) == space.va(c));
        write(101, a + 16);
        assert_eq!(space.hold(b, 1024), Ok(true));
        v.moved(b, 1024);
        v.moved(a, 1024);
        assert_eq!((v.va(101), v.counts.moved.load(Relaxed), v.loose.lock().unwrap().at.len()), (space.va(a + 16), 2, 0));
        // Streamed memory is never shown for such a view. It names the buffer's place on the card from the beginning, however late that is announced.
        // SAFETY: a plain reservation of this test's.
        let streamed = unsafe { VirtualAlloc(None, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64 + 3 * 65536;
        write(103, streamed);
        std::thread::sleep(2 * ANNOUNCED);
        v.settle();
        assert_eq!((space.is_shown(streamed), space.opened_by_address(), space.hold(streamed, 1024)), (false, 0, Ok(false)));
        assert_eq!(v.va(103), space.va(streamed));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// On a Mac the card may read a page where it lies some time after the buffers in it were announced, and a copy again: their views follow, those too that were written
    /// before the buffer came, or long before. (In the first game with such pages the road and the people were gone: their views showed the copies that had gone.)
    #[test]
    fn a_view_follows_its_page_to_where_it_lies_and_back() {
        use crate::render::buffers::{SETTLED, tests::{frames, in_pages, object}};
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        let Some(gpu) = Gpu::get().filter(|_| crate::panels::on_mac()) else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables.clone(), Files::new(&gpu.device).expect("the books")).expect("views");
        let buffers = in_pages(&space, { let v = v.clone(); Box::new(move |address, len| v.moved(address, len)) });
        let memory = vec![0u64; 4 * TITLE as usize];
        let heap = memory.as_ptr() as u64;
        let device = Writer::new(v.clone(), (&raw const heap) as usize);
        let at = |slot: u32| heap + 32 * u64::from(slot);
        let write = |slot: u32, address: u64| {
            let mut desc = [0u32; 16];
            (desc[0], desc[1], desc[2], desc[4], desc[6], desc[8]) = (39, 1, 0x1688, 0, 16, 1);
            (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
            device.placed(at(slot), false, &[1; 14], &desc);
            // SAFETY: a record in memory of this test's.
            unsafe { v.record(slot, at(slot)) };
        };
        // SAFETY: a plain reservation of this test's.
        let m = unsafe { VirtualAlloc(None, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        let all: Vec<_> = (0..3).map(|i| object(m + i * 65536 + 0x100, 64, 4, 9, 0x1601)).collect();
        let places: Vec<u64> = all.iter().map(|o| o[3]).collect();
        let made = |i: usize| {
            // SAFETY: an object of the test's.
            unsafe { buffers.created(all[i].as_ptr() as usize) };
        };
        // Written before the buffer comes, and behind it; and the third's comes when nobody waits for it any more.
        write(100, places[0]);
        made(0);
        made(1);
        write(101, places[1]);
        write(102, places[2]);
        std::thread::sleep(2 * ANNOUNCED);
        v.settle();
        made(2);
        let on_card: Vec<u64> = places.iter().map(|&a| space.va(a)).collect();
        let shows = || [100, 101, 102].map(|slot| v.va(slot)).to_vec();
        assert_eq!(shows(), on_card);
        frames(&buffers, SETTLED + 2, true);
        let in_place: Vec<u64> = places.iter().map(|&a| space.va(a)).collect();
        assert!(places.iter().all(|&a| space.is_shown(a)) && in_place.iter().zip(&on_card).all(|(a, b)| a != b));
        assert_eq!(shows(), in_place, "where they lie");
        // A view that is written now shows the same, and has to follow as well.
        write(103, places[0] + 16);
        assert_eq!(v.va(103), in_place[0] + 16);
        let written = object(m + 65536 + 0x8000, 64, 4, 0x88, 0);
        // SAFETY: as above.
        unsafe { buffers.created(written.as_ptr() as usize) };
        let back: Vec<u64> = places.iter().map(|&a| space.va(a)).collect();
        assert!(places.iter().all(|&a| !space.is_shown(a)) && back.iter().zip(&in_place).all(|(a, b)| a != b));
        assert_eq!((shows(), v.va(103)), (back.clone(), back[0] + 16), "and to the copies again");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// The engine's persistent heap as its device and its tables' writers leave it: a copy of a record needs no view, unless its original
    /// is another by now.
    #[test]
    fn a_ready_tables_place_names_the_view_it_has_a_copy_of() {
        let Some(gpu) = Gpu::get() else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("space"));
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let tables = Arc::new(Mapped::new(&gpu.device, WORDS + 65536).expect("tables"));
        let v = Views::new(&gpu.device, space.clone(), textures, tables.clone(), Files::new(&gpu.device).expect("the books")).expect("views");
        let memory = vec![0u64; 4 * TITLE as usize];
        let heap = memory.as_ptr() as u64;
        let device = Writer::new(v.clone(), (&raw const heap) as usize);
        let at = |slot: u32| heap + 32 * u64::from(slot);
        let address = 9u64 << 30;
        space.hold(address, 65536).expect("held");
        let buffer = |slot: u32, first: u32| {
            let mut desc = [0u32; 16];
            (desc[0], desc[1], desc[2], desc[4], desc[6], desc[8]) = (39, 1, 0x1688, first, 16, 1);
            (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
            device.placed(at(slot), false, &[1; 14], &desc);
        };
        let words = |slot: u32| {
            let read = |packed| gpu.read_buffer(&tables.resource, Views::table(slot, packed), 4);
            let words = [false, true].map(|packed| u32::from_le_bytes(read(packed).try_into().unwrap()));
            // (A table put together for a draw gets the same ones.)
            assert_eq!([false, true].map(|packed| v.place_word(slot, packed)), words);
            assert_eq!([false, true].map(|packed| v.word(v.of(slot), packed)), words);
            words
        };
        // SAFETY: records in memory of this test's.
        unsafe {
            buffer(100, 5);
            v.record(100, at(100));
            let copy = |from: u32, to: u32| std::ptr::copy_nonoverlapping(at(from) as *const Words, at(to) as *mut Words, 1);
            copy(100, 5000);
            for n in 1..3 {
                v.entry(5000, at(5000));
                assert_eq!((v.of(5000), v.of(100), v.counts.same.load(Relaxed)), (100, 100, n));
                assert_eq!((words(5000), words(100)), ([100, 100 | 1 << 28], [100, 100 | 1 << 28]));
            }
            assert_eq!(v.counts.buffers.load(Relaxed), 1, "one view for all of them");
            // The original is another view now: the copy goes on showing what it showed, in its own slot, and nobody has to say so.
            buffer(100, 6);
            v.record(100, at(100));
            assert_eq!((v.of(5000), v.va(5000), v.va(100)), (5000, space.va(address + 20), space.va(address + 24)));
            assert_eq!((words(5000), words(100)), ([5000, 5000 | 1 << 28], [100, 100 | 2 << 28]));
            assert_eq!(v.counts.given.load(Relaxed), 1);
            // Copied again, by the device this time, it is the new one: of its own for a while, then the original's.
            device.copied(at(5000), at(100), 1);
            assert_eq!((v.of(5000), v.va(5000)), (5000, space.va(address + 24)));
            (0..200).for_each(|_| v.frame());
            v.entry(5000, at(5000));
            assert_eq!((v.of(5000), words(5000)), (100, [100, 100 | 2 << 28]));
            // A place the engine writes one view after the other into, to copy each away, and tells nobody of.
            for (n, to) in (7..).zip(5010..5014) {
                buffer(101, n);
                copy(101, to);
                v.entry(to, at(to));
            }
            assert_eq!((5010..5014).map(|to| (v.of(to), v.va(to))).collect::<Vec<_>>(), (0..4).map(|n| (5010 + n, space.va(address + 28 + 4 * u64::from(n)))).collect::<Vec<_>>());
            assert_eq!(v.va(101), 0, "it was never spoken of");
            // What the engine makes right in the table.
            device.constants(at(5001), address + 256, 256);
            v.entry(5001, at(5001));
            let short = short_word(space.short(address + 256, 256).expect("a short address"));
            assert_eq!((v.of(5001), v.va(5001), words(5001)), (5001, space.va(address + 256), [short; 2]));
            // A place that held a copy, written as a view of its own.
            buffer(5000, 8);
            v.record(5000, at(5000));
            assert_eq!((v.of(5000), words(5000)), (5000, [5000; 2]));
            // An original that is given back, once no list reads it: it keeps nothing alive, and the copy shows what it did.
            let shape = [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 1, 0];
            let object = 0x7000usize;
            let texture = v.textures.of(object, &shape).expect("a texture");
            let holders = || Arc::strong_count(&texture);
            let before = holders();
            buffer(102, 20);
            v.record(102, at(102));
            copy(102, 5020);
            v.entry(5020, at(5020));
            assert_eq!(v.of(5020), 102);
            v.own(102, object, &shape, None, false);
            assert_eq!(holders(), before + 1);
            v.given_back(102, at(102));
            assert_eq!((v.of(5020), v.va(5020), v.va(102)), (5020, space.va(address + 80), 0));
            (0..FRAMES).for_each(|_| v.frame());
            assert_eq!((holders(), v.counts.ended.load(Relaxed)), (before, 0));
            // A place with a texture of its own begins to borrow: programs may find its slot by the number, so it shows the texture and keeps it until
            // no list reads it, and nothing after that. (It showed a texture nobody kept, and the card read memory that was gone.)
            buffer(5030, 30);
            v.record(5030, at(5030));
            v.own(5030, object, &shape, None, false);
            copy(103, 5030);
            buffer(103, 21);
            v.record(103, at(103));
            (0..200).for_each(|_| v.frame());
            copy(103, 5030);
            v.entry(5030, at(5030));
            assert!(!v.is_stale(5030), "its slot shows a texture that nobody keeps");
            assert_eq!((v.of(5030), holders()), (103, before + 1));
            let frame = || {
                v.turn_heaps();
                v.frame();
            };
            (0..=2 * FRAMES).for_each(|_| frame());
            assert_eq!((holders(), v.stands_in[5030].load(Relaxed), v.counts.vacated.load(Relaxed)), (before, 0, 1));
            // One that borrows, has a view of its own again and borrows once more keeps it for the lists that were given it in between.
            let own = |n: u32| {
                buffer(5032, n);
                v.record(5032, at(5032));
                v.own(5032, object, &shape, None, false);
            };
            let borrows = || {
                copy(103, 5032);
                v.entry(5032, at(5032));
                assert_eq!(v.of(5032), 103);
            };
            own(32);
            borrows();
            (0..2).for_each(|_| v.frame());
            own(33);
            assert_eq!(v.of(5032), 5032);
            (0..2).for_each(|_| v.frame());
            borrows();
            (0..FRAMES - 1).for_each(|_| v.frame());
            assert_eq!((v.is_stale(5032), v.counts.vacated.load(Relaxed)), (false, 1), "emptied by the first borrowing");
            // (Whoever empties it may have been about to since before it borrowed again.)
            v.empty(5032);
            assert_eq!((v.stands_in[5032].load(Relaxed) != 0, v.counts.vacated.load(Relaxed)), (true, 1));
            v.frame();
            assert_eq!((v.stands_in[5032].load(Relaxed), v.counts.vacated.load(Relaxed)), (0, 2));
            // Were one to lose its texture any other way, it is found.
            v.own(5031, object, &shape, None, false);
            assert!(!v.is_stale(5031));
            v.turn(5031, None);
            assert!(v.is_stale(5031));
            (0..ROUND).for_each(|_| v.frame());
            assert_eq!((v.is_stale(5031), v.counts.stale.load(Relaxed), v.stands_in[5031].load(Relaxed)), (false, 1, 0));
            // (One that shows a buffer is left as it is.)
            v.given_back(100, at(100));
            assert_eq!(v.va(100), space.va(address + 24));
            // One made for a draw, somewhere else, copied into a table: it has no original.
            let mine = [0u64; 4];
            device.constants(mine.as_ptr() as u64, address + 512, 48);
            assert_eq!(Views::constants_at(mine.as_ptr() as u64), Some((address + 512, 48)));
            device.copied(at(5002), mine.as_ptr() as u64, 1);
            assert_eq!((v.of(5002), v.va(5002)), (5002, space.va(address + 512)));
        }
        let c = &v.counts;
        assert_eq!((c.entries.load(Relaxed), c.same.load(Relaxed), c.no_room.load(Relaxed)), (14, 7, 0));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}
