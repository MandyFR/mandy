//! The title's tick of the textures' levels without the game: the job lists
//! are built in memory, the title's functions the replacements call are
//! stand-ins that note each call, and everything of ours runs as in play (the
//! handles, their views' records, the storage queue and its workers).
//!
//! [`the_same_jobs_give_the_same_writes_in_the_same_order`] compares every
//! call, every write into the title's memory and every view with those the
//! tick gave before its cost was cut. [`tick_cost`] times it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::AtomicPtr;
use std::time::Instant;

use leonida_gpu::tickrig::{Settled, settle};

use super::*;

/// The build whose table the stand-ins take the place of.
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const CLASSES: usize = 4096;
const FILES: usize = 4;
const READBACK_HASH: u64 = 0xC0DE;
/// Status entries, one for each batch of reads.
const BATCHES: usize = 256;

/// What a stand-in of the title's notes.
#[derive(Clone, Copy, Debug)]
#[repr(u64)]
enum Call {
    PoolRelease = 1,
    Read,
    Created,
    TakeStorage,
    ReleaseRef,
    MinMip,
    SlotMinMip,
    PushFree,
    Published,
    Submitted,
    Settled,
    Slots,
    View,
}

/// A class, as the title's table has it, and the texture it is of.
#[derive(Clone, Copy)]
struct Made {
    entries: u32,
    whole: u32,
    slices: u32,
}

struct Rig {
    classes: usize,
    slots: usize,
    texinfos: usize,
    count: usize,
    made: Vec<Made>,
    pending: usize,
    pending_tail: Cell<usize>,
    reading: usize,
    releasing: RefCell<std::collections::VecDeque<usize>>,
    frame: Cell<u32>,
    // The storage queue, as the title's pager uses it.
    queue: *mut c_void,
    status: *mut c_void,
    issued: Cell<u64>,
    completed: Cell<u64>,
    open: Cell<bool>,
    source: usize,
    source_len: usize,
    reads: Cell<u64>,
    requests: Cell<u64>,
    textures: Cell<u64>,
    // The descriptor slots of the views, and those free.
    free_views: RefCell<Vec<usize>>,
    // The textures there are, by texinfo: the levels held, in a job or not.
    held: RefCell<Vec<(u8, bool)>>,
    random: Cell<u64>,
    /// The title's list of free jobs, and the rings of the jobs, which
    /// [`beside`]'s tick takes from them.
    free: usize,
    rings: RefCell<HashMap<usize, usize>>,
    trace: RefCell<Option<Trace>>,
}

/// The calls and writes noted: handles and the addresses of our tables by the
/// order they were first seen in, textures by their number.
#[derive(Default)]
struct Trace {
    names: HashMap<u64, u64>,
    hash: blake3::Hasher,
    words: u64,
}

impl Trace {
    fn put(&mut self, call: Call, words: &[u64]) {
        self.hash.update(&(call as u64).to_le_bytes());
        for &w in words {
            let named = if w >= 1 << 33 {
                let next = self.names.len() as u64;
                1 << 40 | *self.names.entry(w).or_insert(next)
            } else {
                w
            };
            self.hash.update(&named.to_le_bytes());
            self.words += 1;
        }
    }
}

/// What of ours is called from the title's functions, timed apart.
#[derive(Clone, Copy)]
enum Part {
    /// The requests of a read put on the storage queue.
    Enqueue,
    /// A batch submitted.
    Submit,
    /// A view written at a texture's creation, or again from another level.
    View,
}

static PARTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn timed<R>(part: Part, f: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let r = f();
    PARTS[part as usize].fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    r
}

static RIG: AtomicPtr<Rig> = AtomicPtr::new(std::ptr::null_mut());

fn rig() -> &'static Rig {
    // SAFETY: set once, never freed; used by the test's thread, and by the tick's
    // while that one waits.
    unsafe { &*RIG.load(Ordering::Relaxed) }
}

fn note(call: Call, words: &[u64]) {
    if let Some(trace) = rig().trace.borrow_mut().as_mut() {
        trace.put(call, words);
    }
}

/// A texture's number, by which the notes name it (0: none).
fn number(texture: u64) -> u64 {
    // SAFETY: a texture of ours, or none.
    if texture == 0 { 0 } else { unsafe { get(texture as usize + 0x50) } }
}

fn zeroed(bytes: usize) -> usize {
    Box::leak(vec![0u64; bytes.div_ceil(8)].into_boxed_slice()).as_mut_ptr() as usize
}

// The title's functions.

extern "system" fn pool_release(bytes: u64) -> u64 {
    note(Call::PoolRelease, &[bytes as u32 as u64]);
    0
}

extern "system" fn round_size(bytes: u64) -> u64 {
    if bytes >= 0x1_0000 { bytes.next_multiple_of(0x1_0000) } else { bytes.next_multiple_of(0x1000) }
}

extern "system" fn file_offset(texinfo: u64, entry: u64) -> u64 {
    let index = (texinfo as usize - rig().texinfos) / 8;
    (index as u64 * 8 + entry) << 12
}

extern "system" fn file_object(index: u64) -> u64 {
    index
}

extern "system" fn name_hash(texinfo: u64) -> u64 {
    let index = (texinfo as usize - rig().texinfos) / 8;
    if index == 7 { READBACK_HASH } else { 0x1_0000 + index as u64 }
}

/// A call of method `slot` of a storage object.
macro_rules! method {
    ($object:expr, $slot:expr, fn($($t:ty),*) -> $r:ty, $($a:expr),*) => {{
        let table = get::<usize>($object as usize);
        let f: extern "system" fn(*mut c_void, $($t),*) -> $r = std::mem::transmute(get::<usize>(table + 8 * $slot));
        f($object, $($a),*)
    }};
}

/// The title's: the read cut in the file's chunks, a request each.
extern "system" fn read(file: u64, offset: u64, destination: u64, _: u64, size: u64) -> u64 {
    const CHUNK: u64 = 64 << 10;
    const MEMORY_SOURCE: u64 = 1 << 22;
    let r = rig();
    note(Call::Read, &[file, offset, size]);
    if !r.open.replace(true) {
        r.issued.set(r.issued.get() + 1);
    }
    r.reads.set(r.reads.get() + 1);
    let mut done = 0;
    while done < size {
        let n = CHUNK.min(size - done);
        let from = (offset + done) as usize % (r.source_len - CHUNK as usize);
        let mut request = [0u64; 9];
        request[0] = MEMORY_SOURCE;
        request[1] = destination + done;
        request[3] = n;
        request[4] = (r.source + from) as u64;
        request[6] = n;
        // SAFETY: the queue's 0x18: a request of 0x48 bytes.
        timed(Part::Enqueue, || unsafe { method!(r.queue, 3, fn(*const u64) -> (), request.as_ptr()) });
        r.requests.set(r.requests.get() + 1);
        done += n;
    }
    1
}

extern "system" fn issued_seq() -> u64 {
    rig().issued.get()
}

/// The batch open goes: its status entry, then the title's submit.
fn submit() {
    let r = rig();
    if r.open.replace(false) {
        note(Call::Submitted, &[r.issued.get()]);
        // SAFETY: the queue's 0x20.
        timed(Part::Submit, || unsafe {
            method!(r.queue, 4, fn(*mut c_void, u32) -> (), r.status, (r.issued.get() % BATCHES as u64) as u32);
        });
        // (Where the calls are noted the reads land behind the tick, so that
        // what they queue comes in one order.)
        if r.trace.borrow().is_none() {
            timed(Part::Submit, submit_now);
        }
    }
}

fn submit_now() {
    // SAFETY: the queue's 0x30.
    unsafe { method!(rig().queue, 6, fn() -> (),) };
}

/// The last batch whose reads have all landed.
fn completed() -> u64 {
    let r = rig();
    while r.completed.get() < r.issued.get() {
        let next = r.completed.get() + 1;
        // (The batch open is not submitted.)
        if next == r.issued.get() && r.open.get() {
            break;
        }
        // SAFETY: the status array's 0x18.
        if !unsafe { method!(r.status, 3, fn(u32) -> bool, (next % BATCHES as u64) as u32) } {
            break;
        }
        r.completed.set(next);
    }
    r.completed.get()
}

extern "system" fn create_texture(
    owner: u64,
    desc: u64,
    _: u64,
    _: u64,
    placement: u64,
    bind: u64,
    _: u64,
    _: u64,
    _: u64,
    _: u64,
) -> u64 {
    let r = rig();
    // SAFETY: the texture and its view object, ours; the caller's blocks.
    unsafe {
        let texture = Box::leak(Box::new([0u64; 12])).as_mut_ptr() as usize;
        let view = Box::leak(Box::new([0u64; 6])).as_mut_ptr() as usize;
        put::<u32>(texture + 8, 1);
        put::<u16>(texture + 0xE, bind as u16);
        put::<u64>(texture + 0x18, get::<u64>(placement as usize + 0x10));
        put::<usize>(texture + 0x28, view);
        put::<[u8; 16]>(texture + 0x38, get(desc as usize));
        put::<usize>(view + 8, texture);
        r.textures.set(r.textures.get() + 1);
        put::<u64>(texture + 0x50, r.textures.get());
        note(Call::Created, &[owner, number(texture as u64), get::<u64>(placement as usize + 0x10), get::<u64>(placement as usize + 0x18)]);
        let mut params = Block::<32>::new();
        params.u32(0, 2);
        params.u32(8, u32::from(get::<u8>(texture + 0x42)));
        params.u32(0x10, u32::from(get::<u16>(texture + 0x3C)));
        timed(Part::View, || write_view(view as u64, texture as u64, params.at() as u64));
        texture as u64
    }
}

/// A texture of ours goes, with its view and the view's slot.
unsafe fn free_texture(texture: usize) {
    unsafe {
        let view = get::<usize>(texture + 0x28);
        rig().free_views.borrow_mut().push(get::<usize>(view + 0x18));
        drop(Box::from_raw(view as *mut [u64; 6]));
        drop(Box::from_raw(texture as *mut [u64; 12]));
    }
}

extern "system" fn take_storage(texture: u64, from: u64) -> u64 {
    note(Call::TakeStorage, &[number(texture), number(from)]);
    let (to, from) = (texture as usize, from as usize);
    // SAFETY: two of our textures (or none to take from).
    unsafe {
        if from != 0 {
            put::<u64>(to + 0x18, get(from + 0x18));
            put::<u64>(to + 0x20, get(from + 0x20));
            put::<u16>(to + 0xC, get::<u16>(to + 0xC) & 0xF000 | get::<u16>(from + 0xC) & 0xFFF);
            put::<u32>(to + 8, get(from + 8));
            free_texture(from);
        } else {
            put::<u32>(to + 8, 0);
            put::<u16>(to + 0xC, get::<u16>(to + 0xC) & 0xF000);
        }
    }
    0
}

extern "system" fn release_ref(texture: u64) -> u64 {
    note(Call::ReleaseRef, &[number(texture)]);
    // SAFETY: a texture of ours nothing names from here on.
    unsafe { free_texture(texture as usize) };
    0
}

extern "system" fn set_min_mip(texture: u64, mode: u64, first: u64) -> u64 {
    note(Call::MinMip, &[number(texture), mode, first]);
    // SAFETY: a texture of ours and its view.
    unsafe {
        let view = get::<u64>(texture as usize + 0x28);
        if get::<u32>(texture as usize + 8) == 0 {
            // The default view's record.
            let slot = get::<usize>(view as usize + 0x18);
            put::<[u8; 32]>(slot, [0; 32]);
            return publish_record(slot as u64, 0);
        }
        timed(Part::View, || rewrite_view(view, first, mode))
    }
}

extern "system" fn slot_set_min_mip(index: u64, first: u64) -> u64 {
    note(Call::SlotMinMip, &[index, first]);
    // SAFETY: the slot's texture and its view.
    unsafe {
        let texture = get::<usize>(rig().slots + 16 * index as usize);
        timed(Part::View, || rewrite_view(get::<u64>(texture + 0x28), first, 2))
    }
}

extern "system" fn level_bytes(key: u64, entry: u64) -> u64 {
    let class = Class(rig().classes + 56 * (key as usize & 0xFFF));
    u64::from(class.pages(entry as u32)) << 12
}

extern "system" fn requested_bytes(key: u64, index: u64) -> u64 {
    let class = Class(rig().classes + 56 * (key as usize & 0xFFF));
    let requested = Slot(rig().slots + 16 * index as usize).requested();
    if requested == 0 { 0 } else { u64::from(class.pages(class.first(u32::from(requested)))) << 12 }
}

extern "system" fn push_free(texinfo: u64) -> u64 {
    note(Call::PushFree, &[texinfo]);
    0
}

extern "system" fn d3d_desc(out: u64, desc: u64, bind: u64, _: u64) -> u64 {
    let (out, d) = (out as usize, desc as usize);
    // SAFETY: the caller's 56 bytes, a description of [`class_table`]'s.
    unsafe {
        let words: [u32; 14] = [
            3,
            // (The title's leaves its stack's bytes in the padding.)
            0xCDCD_CDCD,
            0,
            0,
            u32::from(get::<u16>(d)),
            0,
            u32::from(get::<u16>(d + 2)),
            u32::from(get::<u16>(d + 4)) | u32::from(get::<u8>(d + 0xA)) << 16,
            u32::from(get::<u8>(d + 7)),
            1,
            0,
            0x100 | u32::from(get::<u8>(d + 8)),
            if bind == 8 { 0 } else { bind as u32 },
            0xCDCD_CDCD,
        ];
        put(out, words);
    }
    0
}

extern "system" fn view_alloc(slot: u64) -> u64 {
    let free = rig().free_views.borrow_mut().pop().expect("a view slot");
    // SAFETY: the caller's qword.
    unsafe { put(slot as usize, free) };
    1
}

extern "system" fn view_desc(out: u64, srv: u64) -> u64 {
    // SAFETY: the caller's two blocks: the host's description is the first
    // 40 bytes of the console's.
    unsafe {
        put::<[u32; 16]>(out as usize, [0; 16]);
        put::<[u32; 10]>(out as usize, get(srv as usize));
    }
    0
}

extern "system" fn publish_record(slot: u64, _: u64) -> u64 {
    note(Call::Published, &[slot]);
    0
}

/// The title's making of a thread's TLS block: there is none to make.
extern "system" fn no_block() -> u64 {
    0
}

/// The title's lock: held by none, or once by the tick, with a texinfo's.
extern "system" fn lock(at: u64) -> u64 {
    // SAFETY: a lock's dword, ours.
    unsafe {
        assert_eq!(get::<u32>(at as usize), 0, "taken twice");
        put::<u32>(at as usize, 1);
    }
    0
}

extern "system" fn unlock(at: u64) -> u64 {
    // SAFETY: as above.
    unsafe {
        assert_eq!(get::<u32>(at as usize), 1, "not held");
        put::<u32>(at as usize, 0);
    }
    0
}

extern "system" fn guard_begin(guard: u64, _: u64, _: u64, _: u64, _: u64) -> u64 {
    // SAFETY: the caller's 16 bytes.
    unsafe { put::<u8>(guard as usize + 4, 1) };
    0
}

extern "system" fn guard_end(guard: u64) -> u64 {
    // SAFETY: as above.
    assert_eq!(unsafe { get::<u8>(guard as usize + 4) }, 1);
    submit();
    0
}

extern "system" fn completed_seq() -> u64 {
    completed()
}

extern "system" fn never() -> u64 {
    panic!("a title function the tick's mip textures never call")
}

/// The class table: block-compressed textures of 32 to 1024 texels, an array
/// of two and a cube, laid out by the layout library.
fn class_table(at: usize) -> Vec<Made> {
    use leonida_formats::texture::{Dimension, Swizzle, Texture, TextureDesc};
    let mut made = Vec::new();
    let sizes = [(32u16, 32u16), (64, 64), (128, 128), (256, 256), (512, 512), (1024, 1024), (128, 256), (512, 256)];
    for (width, height) in sizes {
        for (format, swizzle) in [(71u8, 5u8), (98, 5), (83, 9)] {
            made.push((width, height, 1u16, 1u8, format, swizzle));
        }
    }
    made.push((512, 512, 2, 1, 98, 9));
    made.push((256, 256, 6, 2, 98, 9));
    let all = made.into_iter().enumerate().map(|(i, (width, height, array, dim, format, swizzle))| {
        let levels = u32::from(width.max(height)).ilog2() + 1;
        let texture = Texture::new(&TextureDesc {
            dimension: Dimension::Tex2d,
            width: width.into(),
            height: height.into(),
            depth_or_array: array.into(),
            mips: levels,
            format: format.into(),
            samples: 1,
            swizzle: Swizzle(swizzle.into()),
        })
        .expect("a layout");
        let layout = &texture.planes[0].layout;
        // An entry for each level, four at most: the last holds every level
        // from its own on, as does the one the tail starts in.
        let entries = (layout.first_tail_mip + 1).min(levels).min(4);
        let own = |e: u32| {
            let m = &layout.mips[e as usize];
            match m.tail {
                Some(_) => layout.alignment,
                None => u64::from(m.pitch) * u64::from(m.rows) * u64::from(layout.desc.element_bytes),
            }
        };
        let start = |e: u32| if e == entries - 1 { 0 } else { layout.mips[e as usize].offset };
        // The bytes of a slice from its start that hold the levels from `e` on.
        let from = |e: u32| layout.mips[e as usize].offset + own(e);
        // The sets of up to 64 KiB reload whole.
        let whole = if array > 1 { 0 } else { (0..entries).filter(|&e| from(e) <= 64 << 10).count().max(1) as u32 };
        let class = at + 56 * i;
        // SAFETY: the class's 56 bytes of the table.
        unsafe {
            put::<u32>(class, i as u32);
            put::<u32>(class + 4, entries | whole << 24);
            let d = class + 8;
            put::<u16>(d, width);
            put::<u16>(d + 2, height);
            put::<u16>(d + 4, array);
            put::<u8>(d + 6, dim);
            put::<u8>(d + 7, format);
            put::<u8>(d + 8, swizzle);
            put::<u8>(d + 0xA, levels as u8);
            for e in 0..entries {
                let bytes = if e >= entries - whole || e == entries - 1 { from(e) } else { own(e) };
                put::<u16>(class + 24 + 2 * e as usize, (start(e) >> 12) as u16);
                put::<u16>(class + 32 + 2 * e as usize, bytes.div_ceil(4096) as u16);
            }
            put::<u16>(class + 40, layout.slices as u16);
            put::<u16>(class + 42, (layout.slice_size >> 12) as u16);
            put::<u32>(class + 44, layout.size as u32);
            put::<u16>(class + 48, 0);
        }
        Made { entries, whole, slices: layout.slices }
    });
    all.collect()
}

/// A storage object of the factory's method `slot`, which writes it to its
/// last argument.
fn storage() -> (*mut c_void, *mut c_void) {
    const FACTORY: (u32, u16, u16, [u8; 8]) =
        (0x6295_9d11, 0xd45f, 0x4884, [0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae]);
    #[repr(C)]
    struct QueueDesc {
        source_type: u64,
        capacity: u16,
        priority: i8,
        name: *const i8,
        unknown: u64,
    }
    let factory = leonida_hle::modules::dstorage::DStorageGetFactory as *const ();
    let (mut object, mut status, mut queue) = (std::ptr::null_mut::<c_void>(), std::ptr::null_mut::<c_void>(), std::ptr::null_mut::<c_void>());
    let desc = QueueDesc { source_type: 0, capacity: 4159, priority: 1, name: std::ptr::null(), unknown: 1 };
    // SAFETY: the export's signature, and the factory's methods 0x28 and 0x50.
    unsafe {
        let factory: extern "system" fn(*const (u32, u16, u16, [u8; 8]), *mut *mut c_void) -> i32 = std::mem::transmute(factory);
        assert_eq!(factory(&FACTORY, &mut object), 0);
        method!(object, 5, fn(u32, usize, usize, *mut *mut c_void) -> i32, BATCHES as u32, 0, 0, &mut status);
        method!(object, 10, fn(*const QueueDesc, usize, *mut *mut c_void) -> i32, &desc, 0, &mut queue);
    }
    assert!(!status.is_null() && !queue.is_null());
    (status, queue)
}

/// The rig, made once: `count` texinfos, and the table with the stand-ins.
fn make(count: usize) -> &'static Rig {
    let at = RIG.load(Ordering::Relaxed);
    if !at.is_null() {
        return rig();
    }
    let classes = zeroed(56 * CLASSES);
    let made = class_table(classes);
    let (slots, texinfos) = (zeroed(16 * (count + 1)), zeroed(8 * count));
    let files = zeroed(8 * FILES);
    // SAFETY: the tables just made.
    unsafe {
        for f in 0..FILES {
            let record = zeroed(56);
            put::<usize>(record, texinfos);
            put::<u32>(record + 36, 0x5EED + f as u32);
            put::<usize>(files + 8 * f, record);
        }
        for i in 0..count {
            let texinfo = texinfos + 8 * i;
            put::<u32>(texinfo, (i % made.len()) as u32);
            put::<u8>(texinfo + 4, (i % FILES) as u8);
            put::<u16>(texinfo + 6, i as u16 + 1);
        }
    }
    let globals = zeroed(4096);
    let (pending, reading, tail, slots_at) = (globals, globals + 8, globals + 16, globals + 24);
    // SAFETY: the globals just made.
    unsafe { put::<usize>(slots_at, slots) };
    let views = zeroed(32 * 2 * (count + 1));
    let (status, queue) = storage();
    let source_len = 8 << 20;
    let source = zeroed(source_len);
    // SAFETY: the source's bytes just made.
    let bytes = unsafe { std::slice::from_raw_parts_mut(source as *mut u64, source_len / 8) };
    bytes.iter_mut().enumerate().for_each(|(i, w)| *w = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let made = Rig {
        classes,
        slots,
        texinfos,
        count,
        made,
        pending,
        pending_tail: Cell::new(0),
        reading,
        releasing: Default::default(),
        frame: Cell::new(10),
        queue,
        status,
        issued: Cell::new(0),
        completed: Cell::new(0),
        open: Cell::new(false),
        source,
        source_len,
        reads: Cell::new(0),
        requests: Cell::new(0),
        textures: Cell::new(0),
        free_views: RefCell::new((0..2 * (count + 1)).rev().map(|i| views + 32 * i).collect()),
        held: RefCell::new(vec![(0, false); count]),
        random: Cell::new(0x2545_F491_4F6C_DD1D),
        free: globals + 56,
        rings: Default::default(),
        trace: RefCell::new(None),
    };
    RIG.store(Box::leak(Box::new(made)), Ordering::Relaxed);
    let mut m = *leonida_game::mips::mips(BUILD).expect("the build's table");
    let c = &mut m.calls;
    for (call, stand_in) in [
        (&mut c.pool_release, pool_release as *const ()),
        (&mut c.round_size, round_size as *const ()),
        (&mut c.file_offset, file_offset as *const ()),
        (&mut c.file_object, file_object as *const ()),
        (&mut c.read, read as *const ()),
        (&mut c.issued_seq, issued_seq as *const ()),
        (&mut c.create_texture, create_texture as *const ()),
        (&mut c.name_hash, name_hash as *const ()),
        (&mut c.take_storage, take_storage as *const ()),
        (&mut c.release_ref, release_ref as *const ()),
        (&mut c.set_min_mip, set_min_mip as *const ()),
        (&mut c.slot_set_min_mip, slot_set_min_mip as *const ()),
        (&mut c.level_bytes, level_bytes as *const ()),
        (&mut c.requested_bytes, requested_bytes as *const ()),
        (&mut c.push_free, push_free as *const ()),
        (&mut c.d3d_desc, d3d_desc as *const ()),
        (&mut c.view_alloc, view_alloc as *const ()),
        (&mut c.view_desc, view_desc as *const ()),
        (&mut c.publish_record, publish_record as *const ()),
        (&mut c.create_srv, never as *const ()),
        (&mut c.create_placed_srv, never as *const ()),
    ] {
        *call = stand_in as usize;
    }
    let g = &mut m.globals;
    (g.classes, g.slots, g.files) = (classes, slots_at, files);
    (g.jobs_pending, g.jobs_reading, g.jobs_reading_tail) = (pending, reading, tail);
    (g.tracked, g.readback_hash) = (globals + 32, READBACK_HASH);
    // (Index 0, this program's own block, which is made with the thread.)
    (g.tls_index, m.calls.tls_init) = (globals + 128, no_block as *const () as usize);
    let k = &mut m.tick;
    (k.lock, k.unlock) = (lock as *const () as usize, unlock as *const () as usize);
    (k.guard_begin, k.guard_end) = (guard_begin as *const () as usize, guard_end as *const () as usize);
    k.completed = completed_seq as *const () as usize;
    (k.releasing, k.releasing_tail, k.free) = (globals + 40, globals + 48, globals + 56);
    (k.lock_at, k.slot_locks) = (globals + 64, globals + 1024);
    assert!(AT.set(At { m: Box::leak(Box::new(m)), base: 0 }).is_ok(), "one rig in the process");
    rig()
}

impl Rig {
    fn random(&self) -> u64 {
        let mut x = self.random.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.random.set(x);
        x >> 11
    }

    /// The title's list of the levels to change: textures picked at random,
    /// until their changes ask for `reads` reads, in `jobs` jobs.
    fn ask(&self, reads: usize, jobs: usize) {
        let mut held = self.held.borrow_mut();
        let mut entries = Vec::new();
        let (mut asked, mut looked) = (0, 0);
        while asked < reads && looked < 20 * self.count {
            looked += 1;
            let i = self.random() as usize % self.count;
            let (cur, busy) = held[i];
            let made = self.made[i % self.made.len()];
            if busy {
                continue;
            }
            let (cur, all) = (u32::from(cur), made.entries);
            let of = self.random() % 100;
            let w = match cur {
                0 => 1 + self.random() as u32 % all,
                _ if of < 45 && cur < all => cur + 1 + self.random() as u32 % (all - cur),
                _ if of < 75 => cur - 1,
                _ => 0,
            };
            asked += match (w > cur, w >= 1 && made.whole >= w) {
                (_, true) => 1,
                (true, false) if made.slices == 1 => 1,
                (true, false) => (w - if cur > made.whole { cur } else { 0 }) * made.slices,
                (false, false) => 0,
            } as usize;
            held[i] = (w as u8, true);
            entries.push((i, cur, w));
        }
        for part in entries.chunks(entries.len().div_ceil(jobs).max(1)) {
            self.job(part);
        }
    }

    /// Every texture dropped to none, in one job.
    fn ask_none(&self) {
        let entries: Vec<(usize, u32, u32)> = {
            let mut held = self.held.borrow_mut();
            let there = held.iter_mut().enumerate().filter(|(_, (cur, busy))| *cur > 0 && !busy);
            there.map(|(i, held)| (i, u32::from(std::mem::replace(held, (0, true)).0), 0)).collect()
        };
        self.job(&entries);
    }

    fn job(&self, entries: &[(usize, u32, u32)]) {
        // SAFETY: the job, its ring and its entries, just made and ours.
        unsafe {
            let job = Box::leak(Box::new([0u64; 0x90 / 8])).as_mut_ptr() as usize;
            let ring = Box::leak(Box::new([0u64; 3])).as_mut_ptr() as usize;
            // (Its first entry is not the ring's first: it wraps.)
            let capacity = entries.len() + 3;
            let list = Box::leak(vec![[0u64; 2]; capacity].into_boxed_slice()).as_mut_ptr() as usize;
            let read_at = capacity - 2;
            for (n, &(i, cur, w)) in entries.iter().enumerate() {
                let at = list + 16 * ((read_at + n) % capacity);
                let texinfo = self.texinfos + 8 * i;
                put::<u64>(at, u64::from(cur) | texinfo as u64 | u64::from(w) << 61);
                // The title counts the change on the slot.
                if cur != w {
                    let pending = self.slots + 16 * (i + 1) + if cur > w { 11 } else { 10 };
                    put::<u8>(pending, get::<u8>(pending).wrapping_add(1));
                }
            }
            put::<usize>(ring, list);
            put::<u32>(ring + 0x10, capacity as u32);
            put::<usize>(job + 0x60, ring);
            self.rings.borrow_mut().insert(job, ring);
            put::<u32>(job + 0x68, read_at as u32);
            put::<u32>(job + 0x6C, ((read_at + entries.len()) % capacity) as u32);
            put::<i32>(job + 0x78, 3);
            put::<i32>(job + 0x7C, -2);
            put::<u32>(job + 0x8C, entries.len() as u32);
            if get::<usize>(self.pending) == 0 {
                put::<usize>(self.pending, job);
            } else {
                put::<usize>(self.pending_tail.get(), job);
            }
            self.pending_tail.set(job);
        }
    }

    /// The job's entries, in its ring's order.
    unsafe fn entries(&self, job: usize) -> impl Iterator<Item = Entry> + use<> {
        unsafe {
            let ring = get::<usize>(job + 0x60);
            let (list, capacity) = (get::<usize>(ring), get::<u32>(ring + 0x10));
            let (from, to) = (get::<u32>(job + 0x68), get::<u32>(job + 0x6C));
            let n = (to + capacity - from) % capacity;
            (0..n).map(move |k| Entry(list + 16 * ((from + k) % capacity) as usize))
        }
    }

    /// The tick of [`beside`], on its thread, while this one waits: the jobs it
    /// gave back to the title's free list are over.
    fn tick_beside(&self) {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| beside::start().expect("the thread"));
        beside::hand_over(self.frame.get());
        beside::over();
        // SAFETY: the free jobs, ours, each with its ring.
        unsafe {
            while get::<usize>(self.free) != 0 {
                let job = get::<usize>(self.free);
                put::<usize>(self.free, get::<usize>(job));
                assert_eq!(get::<usize>(job + 0x60), 0, "the ring let go");
                let ring = self.rings.borrow()[&job];
                assert_eq!(get::<u32>(ring + 8), get::<u32>(job + 0x6C), "read to the job's last entry");
                put::<usize>(job + 0x60, ring);
                self.done(job);
            }
        }
    }

    /// The job is over: its textures may change again.
    unsafe fn done(&self, job: usize) {
        self.rings.borrow_mut().remove(&job);
        unsafe {
            for entry in self.entries(job) {
                self.held.borrow_mut()[(entry.texinfo() - self.texinfos) / 8].1 = false;
            }
            let ring = get::<usize>(job + 0x60);
            let (list, capacity) = (get::<usize>(ring), get::<u32>(ring + 0x10));
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(list as *mut [u64; 2], capacity as usize)));
            drop(Box::from_raw(ring as *mut [u64; 3]));
            drop(Box::from_raw(job as *mut [u64; 0x90 / 8]));
        }
    }

    /// The title's tick: the jobs waiting are started, those whose reads have
    /// landed swapped in, those swapped in two frames ago released. The time of
    /// each part, in nanoseconds.
    fn tick(&self) -> [u64; 3] {
        let start = Instant::now();
        // SAFETY: the jobs' lists and the tables, ours.
        unsafe {
            while get::<usize>(self.pending) != 0 {
                let job = get::<usize>(self.pending);
                let ready = self.entries(job).all(|e| {
                    let (levels, w) = (e.levels(), e.wanted());
                    !(e.cur() > w && (w == 0 || self.class(e.texinfo()).n() < w)) || drop_ready(e.texinfo() as u64, levels) != 0
                });
                if !ready {
                    break;
                }
                residency_update(job as u64);
                submit();
            }
        }
        let started = start.elapsed();
        self.swap();
        let swapped = start.elapsed();
        self.release();
        let released = start.elapsed();
        [started, swapped - started, released - swapped].map(|d| d.as_nanos() as u64)
    }

    fn class(&self, texinfo: usize) -> Class {
        // SAFETY: a texinfo of ours.
        Class(self.classes + 56 * unsafe { get::<u32>(texinfo) } as usize)
    }

    fn swap(&self) {
        // SAFETY: as in `tick`.
        unsafe {
            loop {
                let job = get::<usize>(self.reading);
                if job == 0 || completed() < get::<u64>(job + 0x58) {
                    return;
                }
                put::<usize>(self.reading, get::<usize>(job));
                let mut kept = false;
                for entry in self.entries(job) {
                    let (cur, w, texinfo) = (entry.cur(), entry.wanted(), entry.texinfo());
                    let slot = self.slots + 16 * usize::from(get::<u16>(texinfo + 6));
                    if cur != w {
                        let pending = slot + if cur > w { 11 } else { 10 };
                        (*(pending as *const AtomicU8)).fetch_sub(1, Ordering::SeqCst);
                    }
                    if w != 0 {
                        swap_in(texinfo as u64, entry.0 as u64);
                        kept |= entry.memory() != 0;
                    } else if get::<u32>(slot + 8) == 0 {
                        let texture = slot_free_memory(texinfo as u64, slot as u64);
                        if texture != 0 {
                            release_ref(texture);
                        }
                    }
                }
                if !kept && self.releasing.borrow().is_empty() {
                    self.done(job);
                } else {
                    put::<u32>(job + 0x88, if kept { self.frame.get() + 2 } else { 0 });
                    self.releasing.borrow_mut().push_back(job);
                }
            }
        }
    }

    fn release(&self) {
        // SAFETY: as in `tick`.
        unsafe {
            loop {
                let Some(&job) = self.releasing.borrow().front() else { return };
                let at = get::<u32>(job + 0x88);
                if self.frame.get() < at {
                    return;
                }
                if at != 0 {
                    let kept = || self.entries(job).filter(|e| e.memory() != 0);
                    if !kept().all(|e| release_ready(u64::from(get::<u32>(e.texinfo())), e.levels(), e.memory()) != 0) {
                        return;
                    }
                    kept().for_each(|e| {
                        release_levels(e.texinfo() as u64, e.0 as u64);
                    });
                }
                self.releasing.borrow_mut().pop_front();
                self.done(job);
            }
        }
    }

    /// Whether every read asked for has landed.
    fn landed(&self) -> bool {
        completed() == self.issued.get()
    }

    /// The state of the title's memory and of the views, noted.
    fn note_state(&self) {
        // SAFETY: the tables, ours.
        unsafe {
            for i in 0..self.count {
                let slot = self.slots + 16 * (i + 1);
                let texture = get::<usize>(slot);
                note(Call::Slots, &[i as u64, number(texture as u64), u64::from(get::<u32>(slot + 8)), u64::from(get::<u32>(slot + 12))]);
                if texture == 0 {
                    continue;
                }
                let view = get::<usize>(texture + 0x28);
                note(
                    Call::View,
                    &[
                        get::<u64>(texture + 0x18),
                        u64::from(get::<u32>(texture + 8)),
                        u64::from(get::<u16>(texture + 0xC)),
                        get::<u64>(view + 0x18),
                    ],
                );
                if let Some((resource, desc)) = leonida_gpu::tickrig::placed_view(get::<u64>(view + 0x18)) {
                    let mut words: Vec<u64> = resource.iter().chain(&desc[..10]).chain(&desc[12..]).map(|&w| u64::from(w)).collect();
                    words.push(u64::from(desc[10]) | u64::from(desc[11]) << 32);
                    note(Call::View, &words);
                }
            }
        }
    }

    /// The ops queued since the last look, noted: the uploads (their order is
    /// the workers') by their sum.
    fn note_ops(&self, ops: &[Settled]) {
        let mut uploads = 0;
        for op in ops {
            match *op {
                Settled::Upload(n) => uploads += n as u64,
                Settled::Copy(n) => note(Call::Settled, &[1, n as u64]),
                Settled::Shows(handle) => note(Call::Settled, &[2, handle]),
            }
        }
        note(Call::Settled, &[0, uploads]);
    }
}

fn wait_landed(r: &Rig) {
    while !r.landed() {
        std::thread::yield_now();
    }
}

/// The digest of 400 frames of changes made by `tick`: see
/// [`the_same_jobs_give_the_same_writes_in_the_same_order`].
fn digest(r: &Rig, tick: impl Fn(&Rig)) -> String {
    *r.trace.borrow_mut() = Some(Trace::default());
    for frame in 0..400 {
        r.ask(12, 1 + frame % 3);
        tick(r);
        submit_now();
        wait_landed(r);
        r.note_state();
        r.note_ops(&settle());
        r.frame.set(r.frame.get() + 1);
    }
    let trace = r.trace.borrow_mut().take().expect("noted");
    println!("{} reads, {} requests, {} words noted", r.reads.get(), r.requests.get(), trace.words);
    // Every texture let go (once no job has it): nothing of a handle stays
    // anywhere.
    assert!(leonida_gpu::tickrig::held()[0] > 100);
    let ticks = || {
        for _ in 0..4 {
            tick(r);
            wait_landed(r);
            settle();
            r.frame.set(r.frame.get() + 1);
        }
    };
    ticks();
    r.ask_none();
    ticks();
    // (With the releases made beside, they are a moment later.)
    let since = Instant::now();
    while leonida_gpu::tickrig::held() != [0; 4] && since.elapsed().as_secs() < 5 {
        std::thread::yield_now();
    }
    assert_eq!(leonida_gpu::tickrig::held(), [0; 4], "records, buffers, registry entries, staged views' entries");
    trace.hash.finalize().to_hex()[..32].to_owned()
}

/// Every call into the title, every write into its memory, every view and
/// every op of 400 frames of changes, one after the other: the digest of those
/// the tick gave before (at 0675a1681). One storage worker, so that the reads land
/// in their order. Which kept textures go is by what each takes on the card, so
/// the digest is an NVIDIA card's; skipped where no card makes textures.
#[test]
fn the_same_jobs_give_the_same_writes_in_the_same_order() {
    if std::env::var_os("LEONIDA_TICK_COST").is_some() {
        return;
    }
    // SAFETY: before the storage queue and the layer read them; the other
    // tests of this file make no thread.
    unsafe {
        std::env::set_var("LEONIDA_DSTORAGE_WORKERS", "1");
        std::env::set_var("LEONIDA_KEPT_MIPS_MB", "2");
    }
    if !leonida_gpu::tickrig::card() {
        println!("SKIP: no Direct3D 12 device");
        return;
    }
    // One process has one rig: `LEONIDA_TICK_TRANSCRIBED` has the tick of
    // `beside` in the title's place, and the same digest is asked of it. With
    // the releases beside (`LEONIDA_MIPS_RELEASE_BESIDE`) a texture may still
    // be found where it was read again: nothing left is all that is asked.
    let on = |name| std::env::var_os(name).is_some();
    let (ours, released_beside) = (on("LEONIDA_TICK_TRANSCRIBED"), on("LEONIDA_MIPS_RELEASE_BESIDE"));
    let digest = digest(make(600), |r| {
        if ours {
            r.tick_beside();
        } else {
            r.tick();
        }
    });
    if released_beside {
        return;
    }
    assert_eq!(digest, BEFORE, "the tick {}", if ours { "transcribed" } else { "as the title's" });
    if ours {
        return;
    }
    for other in ["LEONIDA_TICK_TRANSCRIBED", "LEONIDA_MIPS_RELEASE_BESIDE"] {
        let again = std::process::Command::new(std::env::current_exe().expect("this program"))
            .args(["--exact", "mips::tick_tests::the_same_jobs_give_the_same_writes_in_the_same_order", "--nocapture"])
            .env(other, "1")
            .output()
            .expect("run again");
        assert!(again.status.success(), "{other}: {}", String::from_utf8_lossy(&again.stderr));
    }
}

const BEFORE: &str = "a27ef3aca6e2f91647a1aa90d0cc11f3";

/// A timed tick runs; the measure is over.
static TICKS: AtomicBool = AtomicBool::new(false);
static OVER: AtomicBool = AtomicBool::new(false);

/// The calling thread's stacks while a timed tick runs, asked some thousand
/// times a second: a line each, the innermost first, addresses from the
/// image's start.
fn sampled() -> std::thread::JoinHandle<String> {
    // SAFETY: no preconditions; null: this program's image.
    let (thread, base) = unsafe {
        (
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) as u64,
        )
    };
    std::thread::spawn(move || {
        use std::fmt::Write;
        let mut sampler = leonida_loader::sample::Sampler::open(thread).expect("the test's thread");
        let mut said = String::new();
        while !OVER.load(Ordering::Relaxed) {
            let began = Instant::now();
            if TICKS.load(Ordering::Relaxed) {
                for &at in sampler.frames(|| TICKS.load(Ordering::Relaxed)) {
                    let _ = write!(said, "{:x} ", at.wrapping_sub(base));
                }
                said.push('\n');
            }
            while began.elapsed().as_micros() < 400 {
                std::hint::spin_loop();
            }
        }
        said
    })
}

/// What the tick costs: `LEONIDA_TICK_COST=<reads a frame>,<frames>`, alone in
/// its process and in a release build. Between two ticks the processor's
/// caches are filled with other memory, as a frame does, and the reads land
/// while the next jobs start, as they do in play.
#[test]
#[ignore = "a measure, run alone in release: LEONIDA_TICK_COST=25,2000 with --nocapture"]
fn tick_cost() {
    let asked = std::env::var("LEONIDA_TICK_COST").unwrap_or_else(|_| "103,1000".into());
    let mut asked = asked.split(',').map(|n| n.trim().parse::<usize>().expect("a number"));
    let (reads, frames) = (asked.next().unwrap_or(103), asked.next().unwrap_or(1000));
    let r = make(4000);
    let mut other = vec![1u64; (32 << 20) / 8];
    let mut times: Vec<([u64; 3], u64)> = Vec::new();
    let stacks = std::env::var("LEONIDA_TICK_STACKS").ok().map(|to| (to, sampled()));
    for frame in 0..frames + 200 {
        other.iter_mut().step_by(8).for_each(|w| *w = w.wrapping_add(1));
        r.ask(reads, 3);
        let before = r.reads.get();
        TICKS.store(frame >= 200, Ordering::Relaxed);
        let took = r.tick();
        TICKS.store(false, Ordering::Relaxed);
        if frame >= 200 {
            times.push((took, r.reads.get() - before));
        } else {
            PARTS.iter().for_each(|p| p.store(0, Ordering::Relaxed));
        }
        r.frame.set(r.frame.get() + 1);
        let next = Instant::now();
        settle();
        while next.elapsed().as_millis() < 4 || !r.landed() {
            std::thread::yield_now();
        }
    }
    if let Some((to, sampled)) = stacks {
        OVER.store(true, Ordering::Relaxed);
        std::fs::write(to, sampled.join().expect("the samples")).expect("written");
    }
    let n: u64 = times.iter().map(|t| t.1).sum();
    let mut totals: Vec<u64> = times.iter().map(|t| t.0.iter().sum()).collect();
    totals.sort_unstable();
    let part = |k: usize| times.iter().map(|t| t.0[k]).sum::<u64>() as f64 / times.len() as f64 / 1e6;
    println!(
        "tick: {:.1} reads a frame ({:.1} requests); median {:.3} ms, mean {:.3} ms (started {:.3}, swapped in {:.3},          released {:.3}); {:.2} us a read",
        n as f64 / times.len() as f64,
        r.requests.get() as f64 / r.reads.get().max(1) as f64,
        totals[totals.len() / 2] as f64 / 1e6,
        part(0) + part(1) + part(2),
        part(0),
        part(1),
        part(2),
        totals.iter().sum::<u64>() as f64 / n.max(1) as f64 / 1e3,
    );
    let of = |p: Part| PARTS[p as usize].load(Ordering::Relaxed) as f64 / times.len() as f64 / 1e6;
    println!(
        "of it: requests put on the queue {:.3} ms, batches submitted {:.3}, views {:.3}",
        of(Part::Enqueue),
        of(Part::Submit),
        of(Part::View)
    );
}
