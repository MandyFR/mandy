//! The recorder with a context a test makes up: the engine's memory by its offsets, stand-ins for its functions, small programs of the
//! finished programs' kind, and the card to say what came of it.
use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use super::super::bindings::tests::{COMPUTE, Data, MESH, PIXEL, TABLE, VERTEX};
use super::super::decode::{BufferView, Form};
use super::super::files::Files;
use super::super::pack::tests::pack;
use super::super::pipelines::Pipelines;
use super::super::pipelines::tests::compiled;
use super::super::records::Says;
use super::super::resources::tests as api;
use super::super::testgpu::{Gpu, committed};
use super::super::textures::{DEPTH, TARGET, UNORDERED};
use super::*;

const CONTEXT: usize = 0x4_8000;
/// Where the tests' buffers lie in the title's space.
const HIGH: u64 = 0x5_0000_0000;
const RESULTS: u64 = 0x6_0000_0000;
/// (The title's arena is memory of its own, which Windows gives to nobody else. This is only a number: so it lies below all that a [`Space`] takes for itself,
/// or with several at a time a test's own tables come to lie over the end of its arena.)
const ARENA: u64 = 0xef3_0000;
const ARENA_LEN: u64 = (1 << 20) + (64 << 10);
const _: () = assert!(ARENA + ARENA_LEN <= super::super::space::LOWEST, "a space may take these addresses for itself");
/// The root parameters of the made-up signatures: two tables, the constants, root views.
const TABLE_A: u8 = 0;
const TABLE_B: u8 = 1;
const CONSTANTS: u8 = 2;
const ROOT_SRV: u8 = 3;
const ROOT_UAV: u8 = 4;
/// Sources of words, as the binding data numbers them.
const FROM_CONSTANTS: u32 = 0;
const MASK: u32 = 6 + 0x109;
const SHIFTS: u32 = 6 + 0x10b;

/// Runs each list as soon as it is sent, and waits for it.
#[derive(Default)]
struct Ran {
    /// The engine's list each ran in front of.
    tokens: Vec<usize>,
    wasted: usize,
    /// Lists that were sent and that the card is not through with, where a test wants to say when it is.
    at_the_card: Option<Vec<Open>>,
}

struct AtOnce {
    gpu: Arc<Gpu>,
    ran: Arc<Mutex<Ran>>,
    open: Mutex<HashMap<usize, (ID3D12CommandAllocator, Instant)>>,
    next: AtomicUsize,
    /// Every list is this one, which only writes down what it is told, and none runs.
    told: Option<ID3D12GraphicsCommandList7>,
}

// SAFETY: the list of a test, which one thread records.
unsafe impl Send for AtOnce {}
// SAFETY: as above.
unsafe impl Sync for AtOnce {}

impl Lists for AtOnce {
    fn open(&self, compute: bool) -> Result<Open, String> {
        let kind = if compute { D3D12_COMMAND_LIST_TYPE_COMPUTE } else { D3D12_COMMAND_LIST_TYPE_DIRECT };
        // SAFETY: plain creations.
        unsafe {
            let a: ID3D12CommandAllocator = self.gpu.device.CreateCommandAllocator(kind).unwrap();
            let list: ID3D12GraphicsCommandList = self.gpu.device.CreateCommandList(0, kind, &a, None).unwrap();
            let number = self.next.fetch_add(1, Relaxed);
            self.open.lock().unwrap().insert(number, (a, Instant::now()));
            let list = self.told.clone().unwrap_or_else(|| list.cast().unwrap());
            let mut open = Open { list, number, name: 0, heap: None, bench: None, marks: Vec::new(), crumbs: Vec::new(), stood: Default::default() };
            if let Some(at) = super::super::stood::tests::AS_IF.get() {
                super::super::stood::tests::as_if_marked(&mut open, at);
            }
            Ok(open)
        }
    }
    fn send(&self, open: Open, token: usize) {
        let allocator = self.open.lock().unwrap().remove(&open.number);
        super::super::suns_rays::suns().went(0, [open.number]);
        if self.told.is_none() {
            listing::ran(open.name, 0);
            self.gpu.execute(&open.list);
        }
        drop(allocator);
        let mut ran = self.ran.lock().unwrap();
        ran.tokens.push(token);
        if let Some(all) = &mut ran.at_the_card {
            all.push(open);
        }
    }
    fn waste(&self, open: Open) {
        self.open.lock().unwrap().remove(&open.number);
        self.ran.lock().unwrap().wasted += 1;
    }
    fn still(&self, f: &mut dyn FnMut()) -> Result<(), [usize; 2]> {
        let open = self.open.lock().unwrap();
        if open.is_empty() { Ok(f()) } else { Err([open.len(), 0]) }
    }
    fn through(&self, when: Instant) -> bool {
        self.open.lock().unwrap().values().all(|(_, since)| *since > when)
    }
}

// The engine's functions.

static TOKENS: AtomicUsize = AtomicUsize::new(0x1000);

/// The contexts of the tests that run now: a stand-in is given a place in one and writes there, so it looks first whether it is one.
static CONTEXTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// One of them, for as long as this is there.
struct Known(usize);

impl Known {
    fn new(ctx: usize) -> Known {
        CONTEXTS.lock().unwrap_or_else(|e| e.into_inner()).push(ctx);
        Known(ctx)
    }
}

impl Drop for Known {
    fn drop(&mut self) {
        let mut all = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = all.iter().position(|&ctx| ctx == self.0) {
            all.swap_remove(n);
        }
    }
}

/// The context that has its block for a queue at `b`; `of`: where that kind of queue has it.
fn context_of(b: usize, of: usize) -> usize {
    let (ctx, all) = (b.wrapping_sub(of), CONTEXTS.lock().unwrap_or_else(|e| e.into_inner()));
    assert!(all.contains(&ctx), "{b:#x} is not {of:#x} into the context of a test");
    ctx
}

/// A place in a context.
fn in_a_context(at: usize) -> usize {
    let all = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
    assert!(all.iter().any(|&ctx| (ctx..ctx + CONTEXT).contains(&at)), "{at:#x} is in no context of a test");
    at
}

thread_local! {
    /// The engine has no list for this thread.
    static NO_LIST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn takes(b: usize, of: usize) {
    if NO_LIST.get() {
        return;
    }
    let ctx = context_of(b, of);
    // SAFETY: a context of these tests, and its block.
    unsafe {
        assert_eq!(get::<usize>(b + block::LIST), 0, "a list is open already");
        ((b + block::LIST) as *mut usize).write(TOKENS.fetch_add(0x10, Relaxed));
        ((ctx + at::PENDING) as *mut u64).write(0xff_ffff_ffff);
    }
}
extern "system" fn take(b: usize) {
    takes(b, engine::GRAPHICS_BLOCK);
}
extern "system" fn take_async(b: usize) {
    takes(b, engine::COMPUTE_BLOCK);
}
/// What a slot says of its bytes until the engine has brought them to the card.
const LATE_BYTES: u16 = 48;
extern "system" fn resolve(_: usize, _: usize, object: usize, bytes: usize) -> usize {
    assert_eq!(bytes, LATE_BYTES as usize, "the size the slot had");
    object
}
/// The pipeline's record is what the layout says (its last field here).
extern "system" fn look_up(key: *const u8, now: u8) -> usize {
    assert_eq!(now, 1, "made here, not put on the engine's list");
    // SAFETY: the key begins with the layout, one of these tests'.
    unsafe { get::<usize>(key.cast::<usize>().read() + 0x80) }
}
/// Rows of 256 bytes, the levels 4096 bytes apart.
extern "system" fn location(out: *mut [u64; 6], _: *const [u16; 3], mip: u32, _: u32, _: u32, object: usize) {
    // SAFETY: a texture object of these tests, and room for the answer.
    unsafe {
        let (width, height) = (u32::from(get::<u16>(object + 0x38)) >> mip, u32::from(get::<u16>(object + 0x3a)) >> mip);
        out.write([1, 1, 4096 * u64::from(mip), 28 | u64::from(width) << 32, u64::from(height) | 1 << 32, 256]);
    }
}
extern "system" fn address_of(object: usize) -> u64 {
    // SAFETY: a buffer object of these tests.
    unsafe { get::<u64>(object + 0x38) }
}
/// The three queries of the test lie the other way round.
extern "system" fn query(_: usize, i: u32, _: usize) -> u32 {
    2 - i
}
extern "system" fn query_ended(_: usize, room: usize, i: u32) {
    // SAFETY: the room of the arena segment in a test's context.
    unsafe { (in_a_context(room) as *mut u32).write(i + 100) };
}

/// Memory of the engine's that a test puts things into, and that lives as long as the test.
struct Memory(Vec<Box<[u64]>>);

impl Memory {
    fn take(&mut self, bytes: usize) -> usize {
        self.0.push(vec![0; bytes.div_ceil(8)].into());
        self.0.last().unwrap().as_ptr() as usize
    }
    fn of<T: Copy>(&mut self, value: T) -> usize {
        let at = self.take(size_of::<T>());
        put(at, value);
        at
    }
}

fn put<T>(at: usize, value: T) {
    // SAFETY: places in memory the tests made for it.
    unsafe { (at as *mut T).write_unaligned(value) }
}

/// Everything a test needs.
struct Desk {
    gpu: Arc<Gpu>,
    r: Arc<Renderer>,
    ran: Arc<Mutex<Ran>>,
    /// (In front of the memory, which goes after it.)
    _known: Known,
    m: Memory,
    ctx: usize,
    /// The arena's memory for the processor.
    arena: usize,
    /// The engine's persistent records.
    records: usize,
    rec: Recorder,
}

/// An API object of the engine's: the programs and the parts of its description.
struct Object {
    programs: Vec<(u8, u64)>,
    parts: Vec<(i32, Vec<u8>)>,
}

fn description(o: &Object) -> Arc<[u8]> {
    let mut d = vec![o.programs.len() as u8];
    for (stage, hash) in &o.programs {
        d.push(*stage);
        d.extend(hash.to_le_bytes());
    }
    d.push(1);
    for (kind, bytes) in &o.parts {
        d.extend(kind.to_le_bytes());
        d.extend((bytes.len() as u32).to_le_bytes());
        d.extend(bytes);
    }
    d.into()
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|w| w.to_le_bytes()).collect()
}

impl Desk {
    fn new(name: &str, programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)], objects: &[Object]) -> Option<Desk> {
        Self::on(Gpu::get()?, name, programs, objects)
    }
    fn on(gpu: Gpu, name: &str, programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)], objects: &[Object]) -> Option<Desk> {
        Self::with(gpu, name, programs, objects, false, None)
    }

    /// `near`: targets and depth rest in the graphics queue's own layout; `told`: see [`AtOnce::told`].
    fn with(gpu: Gpu, name: &str, programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)], objects: &[Object], near: bool, told: Option<ID3D12GraphicsCommandList7>) -> Option<Desk> {
        let gpu = Arc::new(gpu);
        let mut m = Memory(Vec::new());
        // (As large as the engine's: what lies in it is told from what is made for a draw by its address.)
        let records = m.take(32 * TITLE as usize);
        let nulls = m.take(8 * 8);
        // (A state with depth bounds is the second of two.)
        let states = [m.take(0x48), m.take(0x48)];
        put(states[1] + 0x44, 1u32);
        let states = m.of(states);
        let engine = Engine {
            take,
            take_async,
            resolve: [resolve; 4],
            pipeline: look_up,
            views: m.of(records as u64),
            views_delta: m.of(0x7000_0000_0000u64),
            nulls: [nulls, nulls + 24, nulls + 56],
            depth_states: states,
            quad_indices: m.of(0usize),
            fan_indices: 0,
            trackers: m.of(0usize),
            location,
            address_of,
            query_begins: query,
            query_ends: query,
            query_ended,
            time_ended: query_ended,
        };
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let arena = space.arena(ARENA, ARENA_LEN, 1 << 20, 1 << 20).expect("the arena");
        for address in [HIGH, RESULTS] {
            space.hold(address, 1 << 16).expect("memory");
        }
        let textures = Arc::new(Textures::new(&gpu.device).expect("textures").on_one_queue(near));
        let tables = Arc::new(space.near(WORDS + 16 * PIECE).expect("the tables' buffer"));
        let files = Files::new(&gpu.device).expect("the books");
        let views = Views::new(&gpu.device, space.clone(), textures.clone(), tables, files).expect("views");
        let descriptions: Vec<Arc<[u8]>> = objects.iter().map(description).collect();
        let programs = Programs::new(
            Pipelines::new(&gpu.device, Arc::new(pack(name, programs)), 2).expect("pipelines"),
            // (The objects are numbers from one.)
            Box::new(move |o| descriptions.get(o.checked_sub(1)?).cloned()),
            Duration::from_secs(20),
        );
        let ran = Arc::new(Mutex::new(Ran::default()));
        let lists = AtOnce { gpu: gpu.clone(), ran: ran.clone(), open: Mutex::default(), next: AtomicUsize::new(0), told };
        let r = Arc::new(Renderer::new(&gpu.device, engine, space, textures, views, programs, Arc::new(lists)).expect("the renderer"));
        let ctx = m.take(CONTEXT);
        put(ctx + at::STATUS, m.take(4));
        put(ctx + at::QUAD_MASK, u64::MAX);
        let rec = Recorder::new(r.clone(), ctx, false, Arc::default()).expect("the recorder");
        Some(Desk { gpu, r, ran, _known: Known::new(ctx), m, ctx, arena, records, rec })
    }

    fn set<T>(&self, at: usize, value: T) {
        put(self.ctx + at, value);
    }
    /// The engine's setters say what changed.
    fn raise(&self, bits: u64) {
        // SAFETY: a place in the context.
        put(self.ctx + at::PENDING, unsafe { get::<u64>(self.ctx + at::PENDING) } | bits);
    }

    /// A table's layout: (slot of the context, entry) of shader views, of unordered ones, of constants.
    fn layout(&mut self, size: u16, shader: &[(u32, u32)], unordered: &[(u32, u32)], constants: &[(u32, u32)]) -> usize {
        let l = self.m.take(0x18 + 4 * 32);
        put(l + 8, size);
        put(l + 0xb, shader.len() as u8);
        put(l + 0xd, unordered.len() as u8);
        put(l + 0xf, constants.len() as u8);
        for (i, (slot, entry)) in shader.iter().chain(unordered).chain(constants).enumerate() {
            put(l + 0x18 + 4 * i, slot | entry << 16);
        }
        l
    }

    /// Binds the record of a persistent view, or of constants, to a slot of the context.
    fn bind(&mut self, kind: usize, slot: usize, record: usize) {
        let (place, field) = [(at::SHADER, engine::VIEW_RECORD), (at::UNORDERED, engine::VIEW_RECORD), (at::CONSTANT, engine::CONSTANT_RECORD)][kind];
        let object = self.m.take(0x40);
        put(object + field, record);
        self.set(place + 8 * slot, object);
        // (Every other one is bytes that still have to go to the card.)
        if let Some(sizes) = [Some(at::SHADER_LAZY), None, Some(at::CONSTANT_LAZY)][kind].filter(|_| slot % 2 == 1) {
            self.set(sizes + 2 * slot, LATE_BYTES);
        }
    }

    fn record(&self, slot: u32) -> usize {
        self.records + 32 * slot as usize
    }

    /// Constants of one draw: a record as the device writes it for the engine.
    fn constants(&mut self, slot: usize, address: u64, size: u32) {
        let record = self.m.of(constant_record(address, size));
        // SAFETY: just made.
        assert_eq!(unsafe { Views::constants_at(record as u64) }, Some((address, size)));
        self.bind(2, slot, record);
    }

    fn arena_words(&self, at: usize, w: &[u32]) {
        w.iter().enumerate().for_each(|(i, w)| put(self.arena + at + 4 * i, *w));
    }

    fn write(&self, address: u64, w: &[u32]) {
        // SAFETY: the tests' own words.
        unsafe { self.r.space.write(address, w.as_ptr().cast(), 4 * w.len() as u64) }.expect("written");
    }

    /// Ends the recorder's list (it runs at once) and reads what programs wrote.
    fn results(&mut self, count: usize) -> Vec<u32> {
        self.rec.end();
        let (buffer, at) = self.r.space.place(RESULTS).expect("the results' memory");
        let bytes = self.gpu.read_buffer(buffer, at, 4 * count as u64);
        bytes.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    /// (What the recorder counted in a list that is still open is not in it before [`Recorder::tell`].)
    fn count(&self, of: impl Fn(&Counts) -> &AtomicU64) -> u64 {
        of(&self.r.counts).load(Relaxed)
    }

    fn quiet(&self) {
        let mut said = self.gpu.complaints();
        // (A remark on speed: the engine says what it clears a texture to when it does.)
        said.retain(|s| !s.contains("did not pass any clear value"));
        assert!(said.is_empty(), "{}", said.join(" | "));
        assert!(self.r.whys.lock().unwrap().is_empty(), "{}", self.r.line());
    }
}

/// What stands in for the engine's functions writes into the context it is given a place of, and nowhere else. (The stand-in for the graphics queue's list
/// once took those for the compute queues too, and wrote a little in front of the test's memory: into another test's, or what holds the heap together.)
#[test]
fn a_list_is_taken_in_the_context_it_is_asked_for() {
    let mut m = Memory(Vec::new());
    // (Room on both sides, where a wrong one would write.)
    let before = m.take(3 * CONTEXT);
    let ctx = before + CONTEXT;
    let _known = Known::new(ctx);
    for (kind, take, of) in [("graphics", take as extern "system" fn(usize), engine::GRAPHICS_BLOCK), ("compute", take_async, engine::COMPUTE_BLOCK)] {
        take(ctx + of);
        // SAFETY: memory of this test's.
        let words = unsafe { std::slice::from_raw_parts_mut(before as *mut u64, 3 * CONTEXT / 8) };
        let written: Vec<isize> = (0..).zip(&*words).filter(|(_, word)| **word != 0).map(|(n, _)| 8 * n - CONTEXT as isize).collect();
        assert_eq!(written, [at::PENDING, of + block::LIST].map(|at| at as isize), "{kind}");
        words.fill(0);
    }
    // Another queue's block, or a place that is in no context: it says so and writes nothing.
    let refused = |f: &(dyn Fn() + std::panic::RefUnwindSafe)| std::panic::catch_unwind(f).is_err();
    for (b, of) in [(ctx + engine::COMPUTE_BLOCK, engine::GRAPHICS_BLOCK), (ctx + engine::GRAPHICS_BLOCK, engine::COMPUTE_BLOCK), (before, 0)] {
        assert!(refused(&move || _ = context_of(b, of)), "{:#x} for {of:#x}", b - before);
    }
    assert!([ctx - 1, ctx + CONTEXT].iter().all(|&at| refused(&move || _ = in_a_context(at))) && in_a_context(ctx + CONTEXT - 1) != 0);
}

/// The libraries and our own filters say their own barriers, and begin with a texture in `COMMON`: a list of our own finds it there and leaves it to rest,
/// wherever that is. (`super::super::layouts` has a card that follows the barriers.)
#[test]
fn a_list_of_our_own_finds_its_textures_laid_open() {
    use super::super::passes::{Is, turn};
    for near in [true, false] {
        let mut card = super::super::layouts::tests::Follower::new();
        let Some(gpu) = Gpu::get() else { return };
        let Some(mut d) = Desk::with(gpu, "laid open", &[], &[], near, Some(card.list.clone())) else { return };
        let shape = |format: u32, flags: u32| [3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, format, 1, 0, 0, flags, 0u32];
        let colour = d.r.textures.of(0xa000, &shape(28, TARGET | UNORDERED)).expect("a target");
        card.has_new("colour", &colour);
        let depth = d.r.textures.of(0xa100, &shape(40, DEPTH)).expect("depth");
        card.has_new("depth", &depth);
        let own = |list: &ID3D12GraphicsCommandList7| {
            turn(list, &colour.resource, Is::Home, Is::Written);
            turn(list, &colour.resource, Is::Written, Is::Home);
            turn(list, &depth.resource, Is::Home, Is::Read);
            turn(list, &depth.resource, Is::Read, Is::Home);
        };
        // SAFETY: the context's thread; a list that only writes down what it is told.
        assert!(unsafe { d.rec.aside(&[colour.clone(), depth.clone()], own) });
        card.follow();
        assert_eq!(card.wrong, Vec::<String>::new(), "near: {near}");
        let rest = if near { D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON } else { D3D12_BARRIER_LAYOUT_COMMON }.0 as u64;
        assert!(["colour", "depth"].iter().all(|name| card.lies(name).iter().all(|&l| l == rest)), "near: {near}");
    }
}

/// Everything rests on the title's switch for async compute: should a list for one of its other queues come all the same, the log says so.
#[test]
fn a_list_for_another_queue_is_told_of_where_there_should_be_none() {
    let Some(d) = Desk::new("another queue", &[], &[]) else { return };
    for off in [false, true] {
        crate::engine::threads::TEST_ONE_QUEUE.set(off);
        for compute in [false, true, true] {
            let mut rec = Recorder::new(d.r.clone(), d.ctx, compute, Arc::default()).expect("a recorder");
            // SAFETY: the context's thread, as in the other tests.
            assert!(unsafe { rec.begin() });
            rec.end();
        }
        crate::engine::threads::TEST_ONE_QUEUE.set(false);
        let said: Vec<_> = d.r.whys.lock().unwrap().iter().map(|(why, n)| (why.clone(), *n)).collect();
        assert_eq!(said, if off { vec![(ANOTHER_QUEUE.to_owned(), 2)] } else { Vec::new() });
    }
}

/// As the engine's device writes it ([`super::super::records`]).
fn constant_record(address: u64, size: u32) -> [u32; 8] {
    super::super::records::constants(address, size, super::super::records::NOWHERE)
}

/// How the finished programs find what a word names (`native_compute.hlsli`).
const FINDS: &str = "
    ByteAddressBuffer t_tables : register(t252, space1);
    ByteAddressBuffer t_shifts : register(t253, space1);
    uint table_at(uint word) { return (word >> 5) << 2; }
    uint entry(uint word, uint n) { return t_tables.Load(table_at(word) + 4 * n); }
    uint plain_raw(uint word, uint at) {
        bool arena = int(word) < 0;
        ByteAddressBuffer b = ResourceDescriptorHeap[arena ? 606783 : word];
        return b.Load((arena ? word << 4 : t_shifts.Load(4 * word)) + at);
    }
    uint packed_raw(uint word, uint at) {
        bool arena = int(word) < 0;
        ByteAddressBuffer b = ResourceDescriptorHeap[arena ? 606783 : word & 0xfffffff];
        return b.Load((arena ? word << 4 : (word >> 28) * 4) + at);
    }
    struct Rows { uint4 row[16]; };
";

const READS: &str = "
    cbuffer W : register(b0) { uint4 w[2]; };
    ByteAddressBuffer taken : register(t128, space1);
    cbuffer Taken : register(b128, space1) { uint4 taken_rows[1]; };
    Buffer<float4> alone : register(t0, space2);
    Buffer<float4> first : register(t1, space2);
    Buffer<float4> second : register(t2, space2);
    ByteAddressBuffer raw_alone : register(t3, space2);
    Buffer<float4> third : register(t4, space2);
    ByteAddressBuffer raw_among : register(t5, space2);
    ByteAddressBuffer theirs : register(t3, space1);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(1, 1, 1)] void main() {
        o.Store(0, w[0].x);
        o.Store(4, raw(entry(w[0].y, 0), 4));
        o.Store(8, raw(entry(w[0].y, 1), 8));
        ConstantBuffer<Rows> c = ResourceDescriptorHeap[entry(w[0].y, 5)];
        o.Store(12, c.row[1].y);
        o.Store(16, raw(entry(w[0].z, 0), 0));
        o.Store(20, raw(entry(w[0].z, 1), 4));
        ConstantBuffer<Rows> d = ResourceDescriptorHeap[entry(w[0].z, 2)];
        o.Store(24, d.row[0].z);
        o.Store(28, taken.Load((w[1].x & 3) * 4));
        o.Store(32, taken_rows[0].w);
        o.Store(36, asuint(alone[1].x));
        o.Store(40, asuint(first[0].y));
        o.Store(44, asuint(second[0].z));
        o.Store(48, theirs.Load(4));
        o.Store(52, raw(entry(w[0].y, 6), 0));
        o.Store(56, w[1].y);
        // (Views in tables have their shifts from the top of the word down.)
        o.Store(60, raw_alone.Load((w[1].x >> 2 * (15 - 3) & 3) * 4 + 4));
        o.Store(64, raw_among.Load((w[1].x >> 2 * (15 - 5) & 3) * 4 + 4));
        o.Store(68, asuint(third[1].x));
#ifdef OWN_VIEW
        o.Store(72, raw(entry(w[0].y, 8), 0));
#endif
    }";

/// Persistent views of the tests: bytes with their shift, numbers, constants.
fn persistent(d: &Desk) {
    let bytes = |address, shift| BufferView { unordered: false, form: Form::Raw, address, count: 64, shift, stride: 1 };
    let numbers = |address| BufferView { unordered: false, form: Form::Typed { format: 2, texel: 16 }, address, count: 8, shift: 0, stride: 0 };
    assert!(d.r.views.buffer(7, &bytes(HIGH + 0x100, 4)));
    assert!(d.r.views.buffer(8, &bytes(HIGH + 0x200, 8)));
    assert!(d.r.views.buffer(9, &numbers(HIGH + 0x300)));
    assert!(d.r.views.buffer(10, &numbers(HIGH + 0x400)));
    for (slot, at) in [(20, 0x1000), (22, 0x1100)] {
        d.r.views.describe(slot, &Says::Constant { address: HIGH + at, size: 256 });
        assert!(d.r.views.is_short(slot), "constants of the card's memory have a short address");
    }
    assert!(d.r.views.buffer(21, &bytes(HIGH + 0x500, 12)));
}

/// Every way a program gets at something, in a dispatch between draws; then what a change costs. Both kinds of programs: those that find
/// a raw view's shift in a list, and those that find it in the table's word.
/// Its arguments and what its shaders read come from a dispatch without a barrier of the engine's between them.
#[test]
fn a_draw_waits_for_another_threads_pipeline_but_not_for_long() {
    use std::time::Duration;
    let asked = std::cell::Cell::new(0);
    let third = || {
        asked.set(asked.get() + 1);
        asked.get() == 3
    };
    assert!(soon(Duration::from_secs(5), third) && asked.get() == 3);
    assert!(!soon(Duration::from_millis(1), || false));
}

#[test]
fn whatever_makes_blocks_waits_unasked() {
    let of = |compute, pixel| [compute, None, pixel];
    assert!(waits_for_blocks(of(None, Some(0x7684_dd77_8f02_c82f)), false) && !waits_for_blocks(of(None, Some(0x52)), false));
    assert!(waits_for_blocks(of(Some(0x542c_f11d_9113_c8ad), None), true) && !waits_for_blocks(of(Some(0x54), None), true));
    // (A context keeps the names of the last program of the other kind.)
    assert!(!waits_for_blocks(of(Some(0x542c_f11d_9113_c8ad), Some(0x52)), false) && !waits_for_blocks(of(None, None), true));
}

/// A copy out of a texture shaders write waits for them, also where the engine has no barrier in between; one out of any other does not.
#[test]
fn a_copy_waits_for_the_shaders_that_wrote_its_source() {
    let Some(mut d) = Desk::new("copy_waits", &[], &[]) else { return };
    let (to, ..) = d.texture(28, 0, 1, false, 0x9_0000_0000);
    let (written, ..) = d.texture(28, crate::render::textures::UNORDERED, 1, false, 0);
    let (plain, ..) = d.texture(28, 0, 1, false, 0x9_0010_0000);
    for (from, waits) in [(written, 1), (plain, 0), (written, 1)] {
        let (to, from) = (d.end(0, to, [0; 2], [0; 6], 0), d.end(0, from, [0; 2], [0; 6], 0));
        // Once so that all three are known, and then with nothing left to wait for.
        d.copy(to, from);
        let list = d.rec.list();
        d.rec.tracker.emit(&list);
        let before = d.rec.tracker.counts.emitted;
        d.copy(to, from);
        assert_eq!(d.rec.tracker.counts.emitted - before, waits);
    }
}

#[test]
fn only_the_far_windows_wait_unasked() {
    let indirect = Work::Indirect { kind: 0, address: HIGH };
    assert!(waits_for_windows(Some(0xa09d_cf11_2c93_45a7), indirect));
    assert!(!waits_for_windows(Some(0xa09d_cf11_2c93_45a7), Work::Vertices { count: 3, instances: 1, first: 0 }));
    assert!(!waits_for_windows(Some(0xa09d_cf11_2c93_45a6), indirect) && !waits_for_windows(None, indirect));
}

/// The exposure's sums wait for the dispatch that cleared them, though the engine does not say so; nothing else waits for what it did not.
#[test]
fn the_exposures_sums_wait_for_what_was_cleared() {
    let Some(code) = compiled("cs_6_6", "[numthreads(1, 1, 1)] void main() {}") else { return };
    let programs = [0xc0de, 0x214c_ae4f_6e1e_f745u64].map(|hash| (hash, 3, 0, Data { stage: COMPUTE, ..Data::default() }.written(), code.clone()));
    let objects = [0xc0de, 0x214c_ae4f_6e1e_f745].map(|hash| Object { programs: vec![(5, hash)], parts: vec![] });
    let Some(mut d) = Desk::new("sums", &programs, &objects) else { return };
    let mut waits = |object: usize| {
        let program = d.m.take(0x130);
        put(program + 0x120, object);
        d.set(at::PROGRAM, program);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        let before = d.rec.tracker.counts.emitted;
        // SAFETY: as above.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        d.rec.tracker.counts.emitted - before
    };
    assert_eq!((waits(1), waits(2), waits(1)), (0, 1, 0));
    d.rec.segment();
    d.quiet();
}

/// The screen's particles get no more groups than a card may be given, and the engine's own number where that is one.
#[test]
fn a_runaway_count_of_particles_is_held() {
    let Some(code) = compiled("cs_6_6", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.InterlockedAdd(0, 1); }") else { return };
    let data = Data { stage: COMPUTE, roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::default() }.written();
    const PARTICLES: u64 = 0x186d_e577_8eb5_55c8;
    let object = Object { programs: vec![(5, PARTICLES)], parts: vec![] };
    let Some(mut d) = Desk::new("particles", &[(PARTICLES, 3, 0, data, code)], &[object]) else { return };
    let program = d.m.take(0x130);
    put(program + 0x108, [0xffu8; 4]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    let mut ran = |groups: [u32; 3]| {
        d.write(RESULTS, &[0]);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch(groups, None) };
        (d.results(1)[0], d.r.whys.lock().unwrap().values().sum::<u64>())
    };
    assert_eq!(ran([3, 2, 1]), (6, 0));
    assert_eq!(ran([70_000, 1, 1]), (65_535, 1));
    assert_eq!(ran([u32::MAX, u32::MAX, 1]), (0, 2));
    d.rec.segment();
    let said = d.gpu.complaints();
    assert!(said.is_empty(), "{said:?}");
}

/// A root view of the title's own that names nothing: its program reads noughts, and the log counts it, for behind them it may read what is nobody's.
#[test]
fn a_root_view_that_names_nothing_is_counted() {
    const READS: &str = "ByteAddressBuffer i : register(t3, space1); RWByteAddressBuffer o : register(u4, space1);
        [numthreads(1, 1, 1)] void main() { o.Store2(0, uint2(i.Load(4), 7)); }";
    let Some(code) = compiled("cs_6_6", READS) else { return };
    let data = Data { stage: COMPUTE, roots: [vec![], vec![ROOT_SRV], vec![ROOT_UAV]], ..Data::default() }.written();
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new("rootless", &[(0xc0de, 3, 0, data, code)], &[object]) else { return };
    d.write(HIGH + 0x200, &[0, 41]);
    let program = d.m.take(0x130);
    put(program + 0x108, [0xffu8; 4]);
    put(program + 0x110, [ROOT_SRV, 1]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    let (_, _, shader, unordered) = Pipe::Compute.values();
    d.set(unordered, RESULTS);
    let mut ran = |view: u64| {
        d.write(RESULTS, &[9, 9]);
        d.set(shader, view);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        (d.results(2), d.count(|c| &c.rootless))
    };
    assert_eq!(ran(HIGH + 0x200), (vec![41, 7], 0));
    assert_eq!(ran(0), (vec![0, 7], 1));
    assert_eq!(ran(HIGH + 0x200), (vec![41, 7], 1));
    assert!(d.r.line().contains("; 1 root views named nothing"), "{}", d.r.line());
    let said = d.r.behind_the_noughts();
    let at = format!("what nobody bound gets {} MiB at {:#x}", d.r.nothing.bytes >> 20, d.r.nothing.va);
    assert!(said.starts_with(&at), "{said}");
    d.quiet();
}

/// A program that reads constants nobody bound gets what lies in the noughts' place, whatever that is: a colour, a light or a size out of nowhere. So somebody
/// has to write them.
#[test]
fn constants_nobody_bound_are_what_lies_in_the_noughts_place() {
    const READS: &str = "cbuffer A : register(b128, space1) { uint4 a; }; cbuffer B : register(b129, space1) { uint4 b; };
        RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.Store2(0, uint2(a.y, b.y)); }";
    let Some(code) = compiled("cs_6_6", READS) else { return };
    let data = Data {
        stage: COMPUTE,
        roots: [vec![128, 129], vec![], vec![ROOT_UAV]],
        cbvs: vec![[128, u32::from(TABLE_A), 0], [129, u32::from(TABLE_A), 1]],
        ..Data::default()
    };
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new("constants-nobody-bound", &[(0xc0de, 3, 0, data.written(), code)], &[object]) else { return };
    let table = d.layout(2, &[], &[], &[(1, 0), (2, 1)]);
    let program = d.m.take(0x130);
    [0xffu8, 0xff, TABLE_A, 0xff].iter().enumerate().for_each(|(i, s)| put(program + 0x108 + i, *s));
    put(program + 0xe8 + 16, table);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    // (The first has some, the second none.)
    d.arena_words(0x100, &[0, 41, 0, 0]);
    d.constants(1, ARENA + 0x100, 16);
    let ran = |d: &mut Desk| {
        d.write(RESULTS, &[9, 9]);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        d.results(2)
    };
    assert_eq!(ran(&mut d), [41, 0]);
    // SAFETY: a row of constants in the mapping; nothing runs on the card.
    (0..64).for_each(|n| unsafe { (d.r.nothing.cpu as *mut u32).add(n).write_volatile(0x3f00_0000) });
    assert_eq!(ran(&mut d), [41, 0x3f00_0000]);
    assert_eq!(d.gpu.complaints(), Vec::<String>::new());
}

/// Somebody writes those noughts: new memory can hold anything. (On Intel's cards it is addresses without memory; where they are not to be had, the same.)
#[test]
fn what_nobody_bound_is_nought_whatever_the_memory_held() {
    let Some(gpu) = Gpu::get() else { return };
    super::super::views::OLD.set(Some([0x3f00_0000, 0x7fc0_0000, 7, u32::MAX]));
    let (nothing, other) = (super::nothing(&gpu.device), Mapped::new(&gpu.device, 256));
    super::super::views::OLD.set(None);
    let (nothing, other) = (nothing.expect("a buffer"), other.expect("a buffer"));
    assert!(gpu.read_buffer(&nothing.resource, 0, nothing.bytes.min(super::NOTHING)).iter().all(|b| *b == 0));
    // (Memory nobody writes is as it was: so this test sees it.)
    assert_eq!(gpu.read_buffer(&other.resource, 16, 8), [0, 0, 0, 0x3f, 0, 0, 0xc0, 0x7f]);
    assert_eq!(gpu.complaints(), Vec::<String>::new());
}

/// The gathers of far light stand between barriers on a Radeon alone, and do what they did there.
#[test]
fn a_gather_of_far_light_runs_between_barriers_on_a_radeon() {
    use super::super::card::{Radeon, TEST_RADEON};
    const GATHER: u64 = 0x3592_426e_3e91_42d8;
    let Some(code) = compiled("cs_6_6", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.InterlockedAdd(0, 1); }") else { return };
    for (card, alone) in [(None, false), (Some(Radeon::Rdna3), true)] {
        let data = Data { stage: COMPUTE, roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::default() }.written();
        let object = Object { programs: vec![(5, GATHER)], parts: vec![] };
        TEST_RADEON.set(card);
        let desk = Desk::new("gathers", &[(GATHER, 3, 0, data, code.clone())], &[object]);
        TEST_RADEON.set(None);
        let Some(mut d) = desk else { return };
        let program = d.m.take(0x130);
        put(program + 0x108, [0xffu8; 4]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, 1usize);
        d.set(at::PROGRAM, program);
        d.set(Pipe::Compute.values().3, RESULTS);
        d.write(RESULTS, &[0]);
        let groups = HIGH + 0x1800;
        d.write(groups, &[3, 2, 1]);
        TEST_RADEON.set(card);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch([0; 3], Some(groups)) };
        TEST_RADEON.set(None);
        assert_eq!(d.rec.program.as_ref().map(|(_, p)| p.alone), Some(alone), "{card:?}");
        assert_eq!(d.results(1), [6], "{card:?}");
        d.rec.segment();
        let said = d.gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }
}

/// Constants read at a place a program works out: as they are within the engine's view of them, and nought past its end where they have one.
#[test]
fn constants_read_anywhere_end_on_amds_cards() {
    use super::super::card::{Radeon, TEST_RADEON};
    const READS: &str = "
        cbuffer W : register(b0) { uint4 w[1]; };
        cbuffer Taken : register(b128, space1) { uint4 rows[4096]; };
        RWByteAddressBuffer o : register(u4, space1);
        [numthreads(1, 1, 1)] void main() { o.Store2(0, uint2(rows[w[0].x].y, rows[w[0].y].x)); }";
    let Some(code) = compiled("cs_6_6", READS) else { return };
    let (a, constants) = (u32::from(TABLE_A), u32::from(CONSTANTS));
    let data = Data {
        words: vec![[0, constants, FROM_CONSTANTS, 0], [1, constants, FROM_CONSTANTS, 1]],
        constant_reads: vec![[a, 0, 0, 2]],
        cbvs: vec![[128, a, 0]],
        roots: [vec![128], vec![], vec![ROOT_UAV]],
        ..Data::of(COMPUTE)
    };
    const ONE: u64 = 0x1d44_a723_bdeb_bf27;
    for amd in [false, true] {
        TEST_RADEON.set(amd.then_some(Radeon::Rdna3));
        let object = Object { programs: vec![(5, ONE)], parts: vec![] };
        let Some(mut d) = Desk::new("anywhere", &[(ONE, 3, 0, data.written(), code.clone())], &[object]) else { return };
        let layout = d.layout(1, &[], &[], &[(1, 0)]);
        let program = d.m.take(0x130);
        put(program + 0xe8, layout);
        put(program + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, 1usize);
        d.set(at::PROGRAM, program);
        d.set(Pipe::Compute.values().3, RESULTS);
        // (The second time they begin on a multiple of 16 bytes and not of 256: a copy is read then.)
        for at in [0x400, 0x810] {
            d.arena_words(at, &(100..164).collect::<Vec<u32>>());
            // Behind the view, in the same memory.
            d.arena_words(at + 0x100, &(900..964).collect::<Vec<u32>>());
            d.constants(1, ARENA + at as u64, 256);
            d.set(Pipe::Compute.values().1, [3u32, 16]);
            d.raise(engine::table_bits(0));
            // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
            unsafe { d.rec.dispatch([1, 1, 1], None) };
            let read = d.results(2);
            assert_eq!(read[0], 113, "{amd} {at:#x}");
            if amd {
                assert_eq!(read[1], 0, "{at:#x}: past the end");
            } else if at == 0x400 {
                assert_eq!(read[1], 900, "a root view has no end");
            }
        }
        d.rec.segment();
        d.quiet();
    }
    TEST_RADEON.set(None);
}

/// A texture that was read and is copied into stays at home for both: the engine's wait is all there is.
#[test]
fn a_copy_over_a_texture_waits_for_who_read_it() {
    let Some(mut d) = Desk::new("over", &[], &[]) else { return };
    let mut waits = |layouts: [u32; 2]| {
        d.rec.tracker.forget();
        d.rec.texture_barrier(layouts, 0, [0; 6]);
        d.rec.tracker.waits()
    };
    assert!(waits([6, 8]) && waits([6, 10]), "read, then written by a copy");
    assert!(waits([8, 6]) && waits([3, 6]), "written, then read");
    // (The change of the layout waits itself.)
    assert!(!waits([2, 6]) && !waits([6, 3]));
}

/// The program that has leaves come off plants gets what it asks for in y in y and z, where that is more than a card may be given along one side, and each
/// group has a number of its own. Up to there, for numbers the card reads, and for every other program the call is the engine's.
#[test]
fn too_many_groups_in_y_are_folded_into_z() {
    let source = "RWByteAddressBuffer o : register(u4, space1);
        [numthreads(1, 1, 1)] void main(uint3 g : SV_GroupID) { uint n = g.y | g.z << 16; o.InterlockedAdd(0, 1); o.InterlockedAdd(4, n); o.InterlockedMax(8, n); o.InterlockedMax(12, g.x); }";
    let Some(code) = compiled("cs_6_6", source) else { return };
    const LEAVES: u64 = 0xe75a_b410_050a_e3e0;
    for (hash, folds) in [(LEAVES, true), (0xc0de, false)] {
        let data = Data { stage: COMPUTE, roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::default() }.written();
        let object = Object { programs: vec![(5, hash)], parts: vec![] };
        let Some(mut d) = Desk::new(if folds { "folded" } else { "not-folded" }, &[(hash, 3, 0, data, code.clone())], &[object]) else { return };
        let program = d.m.take(0x130);
        put(program + 0x108, [0xffu8; 4]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, 1usize);
        d.set(at::PROGRAM, program);
        d.set(Pipe::Compute.values().3, RESULTS);
        let numbers = HIGH + 0x2000;
        d.write(numbers, &[3, 2, 1]);
        let mut ran = |groups: [u32; 3], read: bool| {
            d.write(RESULTS, &[0; 4]);
            // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
            unsafe { d.rec.dispatch(groups, read.then_some(numbers)) };
            let found = d.results(4);
            [found[0], found[1], found[2], found[3]]
        };
        // How many run, the sum of their numbers and the last one where `y` of them lie in each of `z`, for so many along x.
        let all = |x: u32, y: u32, z: u32| {
            let sum = (0..z).flat_map(|z| (0..y).map(move |y| y | z << 16)).fold(0u32, u32::wrapping_add);
            [x * y * z, sum.wrapping_mul(x), (y - 1) | (z - 1) << 16, x - 1]
        };
        assert_eq!(ran([2, 52, 1], false), all(2, 52, 1), "{hash:#x}");
        assert_eq!(ran([1, 65_535, 1], false), all(1, 65_535, 1), "{hash:#x}");
        assert_eq!(ran([0; 3], true), all(3, 2, 1), "{hash:#x}: the card's own numbers");
        if folds {
            assert_eq!(ran([1, 65_536, 1], false), all(1, 32_768, 2));
            assert_eq!(ran([1, 140_559, 1], false), all(1, 46_853, 3));
            assert_eq!(ran([17, 140_950, 1], false), all(17, 46_983, 3));
        } else if !matches!(std::env::var("LEONIDA_NATIVE_TEST_CARD").as_deref(), Ok("1" | "intel")) {
            // (Windows' software card runs all of them: nothing here holds another program's. A real one may leave out a call over the promise, so none is asked.)
            assert_eq!(ran([1, 65_537, 1], false), all(1, 65_537, 1));
        }
        d.rec.segment();
    }
}

#[test]
fn a_dispatch_reads_everything_the_engine_bound() {
    // (It has the frame's list written, and all lists that run meanwhile name what that is written to.)
    let Some(_alone) = Gpu::alone() else { return };
    if Gpu::seen().is_none() {
        return;
    }
    for (flags, raw) in [(0, "plain_raw"), (1, "packed_raw")] {
        let Some(code) = compiled("cs_6_6", &format!("#define raw {raw}\n#define OWN_VIEW\n{FINDS}{READS}")) else { return };
        if !reads(raw, flags, code) {
            return;
        }
    }
}

/// The same work with the card noting how far it is: its lists run as they did, and the report would name the program of each.
#[test]
fn the_card_notes_which_program_a_list_is_at() {
    use super::super::stood;
    let Some(_alone) = Gpu::alone() else { return };
    if Gpu::seen().is_none() {
        return;
    }
    let Some(code) = compiled("cs_6_6", &format!("#define raw plain_raw\n#define OWN_VIEW\n{FINDS}{READS}")) else { return };
    stood::tests::MARKED.set(true);
    let ran = reads("noted", 0, code);
    stood::tests::MARKED.set(false);
    if ran {
        assert!(stood::tests::all_came_to_their_last_program() > 0);
        let told = stood::told();
        assert!(told.contains(", begun and not finished 0, and not begun 0: it was not at our work"), "{told}");
        // (Behind that the lists without programs of the game's, if there were any on this thread: the card is through with them as well.)
        assert!(!told.contains("BEGUN AND NOT FINISHED") && !told.contains(" not begun;") && !told.ends_with(" not begun"), "{told}");
        // A game that has stood still for half a minute has the same in its report, though its card is there.
        let far = crate::render::how_far();
        assert!(far.contains(&told), "{far}");
    }
}

/// The title's own clock, and ours at the end of a list whose parts are timed, are work of their own: a card that stops there is not said to stand at the
/// program before.
#[test]
fn the_card_notes_a_clock_by_its_own_name() {
    use super::super::stood;
    let Some(_alone) = Gpu::alone() else { return };
    let Some(gpu) = Gpu::seen() else { return };
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some(mut d) = Desk::with(gpu, "clocks", &[], &[], false, Some(list)) else { return };
    clock::start(&d.gpu.device);
    let q = d.m.take(0x60);
    put(q + 0x58, RESULTS);
    // SAFETY: the context is as the engine leaves it, and this is its thread; the query object has its answers where the engine's have them.
    let pieces = unsafe {
        assert!(d.rec.begin());
        let open = d.rec.open.as_mut().expect("a list");
        stood::tests::as_if_marked(open, 0x1000);
        stood::goes_on_with_ours(open, clock::COPIES);
        stood::is_next(open, false);
        d.rec.tracker.memory();
        d.rec.end_time(q, 3);
        let open = d.rec.open.as_mut().expect("a list");
        // (As it is where the parts of a list are timed.)
        open.marks.push(clock::COPIES);
        let pieces = stood::tests::pieces(open);
        d.rec.end();
        pieces
    };
    assert_eq!(pieces, ["copies", "the title's own clock"]);
    assert_eq!(stood::tests::name_of_ours(stood::MEASURED), "our measurement of the list");
    let kinds = |said: &String| ["marks", "barriers", "query ends", "queries", "close"].into_iter().find(|k| said.starts_with(k)).map(|k| if k == "marks" { said.clone() } else { k.to_owned() });
    let order: Vec<String> = all.lock().unwrap().iter().filter_map(kinds).collect();
    let note = |place: u32| format!("marks 1008={place:x} as 1");
    let [barriers, asked, read] = ["barriers", "query ends", "queries"].map(str::to_owned);
    let want = [note(1), barriers.clone(), note(2), asked.clone(), read.clone(), barriers, note(3), asked, read, "marks 1004=7 as 2".to_owned(), "close".to_owned()];
    assert_eq!(order, want);
}

/// What a list was told of notes, of work and of its end.
fn noted_in(all: &Mutex<Vec<String>>) -> Vec<String> {
    let kinds = |said: &String| ["dispatch", "copy", "close"].into_iter().find(|kind| said.starts_with(kind)).map(str::to_owned);
    all.lock().unwrap().iter().filter_map(|said| if said.starts_with("marks") { Some(said.clone()) } else { kinds(said) }).collect()
}

/// Our own pass right behind a dispatch brings its own waits: its note stands in front of them, or it would come with the next piece only.
#[test]
fn our_pass_behind_a_dispatch_is_noted_in_front_of_it() {
    use super::super::stood;
    let Some(_alone) = Gpu::alone() else { return };
    let Some(gpu) = Gpu::seen() else { return };
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some(mut d) = Desk::with(gpu, "behind", &[], &[], false, Some(list)) else { return };
    // SAFETY: the context is as the engine leaves it, and this is its thread; the list only writes down what it is told.
    unsafe {
        assert!(d.rec.begin());
        stood::tests::as_if_marked(d.rec.open.as_mut().expect("a list"), 0x1000);
        d.rec.behind(clock::DOTS, "dots", |list| list.Dispatch(1, 1, 1));
    }
    let open = d.rec.open.as_ref().expect("the same list");
    assert_eq!((stood::tests::pieces(open), stood::tests::waited(open)), (vec!["dots taken out of traced fog"], vec![false]));
    assert_eq!(noted_in(all), ["marks 1008=1 as 1", "dispatch"]);
}

/// Long work of ours that goes on in the next list has its name there too: a card that stops in it is not said to be at nothing.
#[test]
fn the_rest_of_long_work_has_its_name_in_the_next_list() {
    use super::super::stood;
    let Some(_alone) = Gpu::alone() else { return };
    let Some(gpu) = Gpu::seen() else { return };
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some(mut d) = Desk::with(gpu, "rest", &[], &[], false, Some(list)) else { return };
    d.rec.work_cut = 2 * COPY;
    stood::tests::AS_IF.set(Some(0x1000));
    // SAFETY: as above.
    let pieces = unsafe {
        assert!(d.rec.begin());
        d.rec.mark(clock::COPIES, || "copies".into());
        let mut list = d.rec.list();
        d.rec.emit(&list);
        let cut = (0..8).find(|_| d.rec.grows(&mut list, COPY).expect("a list for the rest"));
        assert!(cut.is_some(), "it is cut");
        stood::tests::pieces(d.rec.open.as_ref().expect("the next list"))
    };
    stood::tests::AS_IF.set(None);
    assert_eq!(pieces, ["copies"]);
    assert_eq!(noted_in(all), ["marks 1008=1 as 1", "marks 1004=7 as 2", "close", "marks 1008=1 as 1"]);
}

/// No mesh pipeline stands in front of a note, where none may stand in front of a barrier ([`mesh_rest`]).
#[test]
fn a_mesh_pipeline_goes_before_the_next_ones_note() {
    use super::super::stood;
    let Some(gpu) = Gpu::seen() else { return };
    let (_all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some(mut d) = Desk::with(gpu, "rests", &[], &[], false, Some(list)) else { return };
    // SAFETY: as above.
    assert!(unsafe { d.rec.begin() });
    // (Every list begins with a barrier for all of memory.)
    let list = d.rec.list();
    d.rec.emit(&list);
    stood::tests::as_if_marked(d.rec.open.as_mut().expect("a list"), 0x1000);
    let due = |d: &mut Desk, mesh: bool| {
        d.rec.mesh = mesh;
        let is = d.rec.rests_for_draw();
        d.rec.mesh = false;
        is
    };
    assert!(!due(&mut d, true), "nothing comes in front of it");
    stood::goes_on(d.rec.open.as_mut().expect("a list"), 20);
    assert_eq!([true, false].map(|mesh| due(&mut d, mesh)), [true, false]);
    stood::is_next(d.rec.open.as_mut().expect("a list"), false);
    assert!(!due(&mut d, true), "noted");
}

/// The mark that a program is begun stands behind the barriers it waits at: in front of them the card would write it while it still stands at the work before,
/// and the report would name a program that never ran.
#[test]
fn the_card_notes_a_program_behind_its_barriers() {
    use super::super::stood;
    let Some(_alone) = Gpu::alone() else { return };
    let Some(gpu) = Gpu::seen() else { return };
    let Some(code) = compiled("cs_6_6", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.InterlockedAdd(0, 1); }") else { return };
    let data = || Data { stage: COMPUTE, roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::default() }.written();
    let (a, b) = (0xa11a_0000_0000_0001, 0xa11a_0000_0000_0002);
    let objects = [a, b].map(|hash| Object { programs: vec![(5, hash)], parts: vec![] });
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some(mut d) = Desk::with(gpu, "marks", &[(a, 3, 0, data(), code.clone()), (b, 3, 0, data(), code)], &objects, false, Some(list)) else { return };
    let programs = [1usize, 2].map(|object| {
        let program = d.m.take(0x130);
        put(program + 0x108, [0xffu8; 4]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, object);
        program
    });
    d.set(Pipe::Compute.values().3, RESULTS);
    // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
    unsafe {
        assert!(d.rec.begin());
        stood::tests::as_if_marked(d.rec.open.as_mut().expect("a list"), 0x1000);
        // (Which program, and whether it waits for what was before it.)
        for (program, waits) in [(0, true), (1, true), (1, true), (0, false)] {
            if waits {
                d.rec.tracker.memory();
            }
            d.set(at::PROGRAM, programs[program]);
            d.rec.dispatch([1, 1, 1], None);
        }
        assert_eq!(stood::tests::waited(d.rec.open.as_ref().expect("a list")), [true, true, false], "the last one runs beside the one before it");
        d.rec.end();
    }
    let kinds = |said: &String| ["marks", "barriers", "dispatch", "close"].into_iter().find(|kind| said.starts_with(kind)).map(|kind| if kind == "marks" { said.clone() } else { kind.to_owned() });
    let order: Vec<String> = all.lock().unwrap().iter().filter_map(kinds).collect();
    let note = |place: u32| format!("marks 1008={place:x} as 1");
    let [barriers, dispatch] = ["barriers", "dispatch"].map(str::to_owned);
    let want = vec![
        vec![barriers.clone(), note(1), dispatch.clone()],
        vec![barriers.clone(), note(2), dispatch.clone()],
        // The same program again: nothing new to note.
        vec![barriers.clone(), dispatch.clone()],
        // One that waits for nothing: where it is.
        vec![note(3), dispatch],
        vec![barriers, "marks 1004=7 as 2".to_owned(), "close".to_owned()],
    ];
    assert_eq!(order, want.concat());
}

fn reads(name: &str, flags: u32, code: Vec<u8>) -> bool {
    let data = Data {
        stage: COMPUTE,
        // (Number, title's parameter, source, dword.)
        words: vec![
            [0, u32::from(CONSTANTS), FROM_CONSTANTS, 2],
            [1, u32::from(TABLE_A), TABLE, 0],
            [2, u32::from(TABLE_B), TABLE, 0],
            [4, 0, SHIFTS, 0],
            [5, u32::from(CONSTANTS), FROM_CONSTANTS, 0],
        ],
        roots: [vec![128], vec![ROOT_SRV, 252, 253, 128], vec![ROOT_UAV]],
        slot_views: vec![[u32::from(TABLE_A), 5], [u32::from(TABLE_B), 2]],
        cbvs: vec![[128, u32::from(TABLE_A), 4]],
        raw_srvs: vec![[128, u32::from(TABLE_A), 3, 0]],
        srvs: [(2, 10), (2, 10), (7, 10), (1, 11), (2, 10), (3, 11)].iter().zip(0..).map(|(&(entry, shape), n)| [n, u32::from(TABLE_A), entry, shape]).collect(),
        bundle: 2,
        flags,
        ..Data::default()
    };
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new(name, &[(0xc0de, 3, 0, data.written(), code)], &[object]) else { return false };
    persistent(&d);
    let floats = |f: [f32; 8]| f.map(f32::to_bits);
    d.write(HIGH + 0x100, &[0, 70, 71, 72, 73]);
    d.write(HIGH + 0x200, &[0, 0, 80, 81, 82]);
    d.write(HIGH + 0x300, &floats([0.0, 0.5, 0.0, 0.0, 9.25, 0.0, 0.0, 0.0]));
    d.write(HIGH + 0x400, &floats([0.0, 0.0, 10.5, 0.0, 0.0, 0.0, 0.0, 0.0]));
    d.write(HIGH + 0x500, &[0, 0, 0, 210, 211]);
    d.write(HIGH + 0x1000, &[200, 201]);
    d.write(HIGH + 0x1100, &[220, 221, 222]);
    // A view of a draw's own buffer, with no short address (its memory is shown in place): its cell decodes it, and the
    // table's word must use that decoding rather than decode the record again.
    crate::system::pieces::open_with(&d.gpu.device).expect("pieces of memory");
    let piece = crate::system::pieces::new(1 << 20, 0).expect("a piece of memory") as u64;
    let transient_at = piece + 0x100;
    // SAFETY: the piece is ours and is large enough.
    unsafe { std::ptr::copy_nonoverlapping([111u32, 222, 333].as_ptr().cast::<u8>(), transient_at as *mut u8, 12) };
    d.r.space.show(transient_at, 12, Wants::Always("a test's own view")).expect("shown");
    assert!(d.r.space.is_shown(transient_at));
    assert!(d.r.space.short(transient_at, 12).is_none(), "the view should need a slot of the ring");
    let own_record = d.m.of(
        super::super::records::of_object(false, Name::of(api::buffer(transient_at, 12)), None, super::super::records::NOWHERE)
            .expect("a record of the view"),
    );
    d.bind(0, 8, own_record);
    // The first table is put together for the draw, the second is a run of persistent records from number 20 on.
    let a = d.layout(9, &[(3, 1), (4, 3), (5, 2), (6, 7), (8, 8)], &[], &[(1, 0), (2, 4), (9, 5), (11, 6)]);
    let b = d.layout(3, &[(3, 0), (3, 1), (3, 2)], &[], &[]);
    let program = d.m.take(0x130);
    [0xffu8, 0xff, TABLE_A, TABLE_B].iter().enumerate().for_each(|(i, s)| put(program + 0x108 + i, *s));
    put(program + 0xe8 + 16, a);
    put(program + 0xe8 + 24, b);
    put(program + 0x10e, [CONSTANTS, 4]);
    put(program + 0x110, [ROOT_SRV, 1]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    [(3, 7), (4, 8), (5, 9), (6, 10)].iter().for_each(|&(slot, record)| d.bind(0, slot, d.record(record)));
    d.arena_words(0x40, &[11, 12, 13, 14]);
    d.arena_words(0x100, &[0, 0, 0, 42]);
    d.arena_words(0x200, &[0, 0, 0, 0, 0, 52]);
    d.constants(1, ARENA + 0x40, 16);
    // (The engine's own code names the arena by the processor's address in places.)
    d.constants(2, d.arena as u64 + 0x100, 16);
    d.constants(9, ARENA + 0x200, 64);
    let (ready, constants, shader, unordered) = Pipe::Compute.values();
    d.set(ready + 24, d.record(20) as u64 + 0x7000_0000_0000);
    d.set(constants, [1u32, 2, 1234, 4]);
    d.set(shader, HIGH + 0x204);
    d.set(unordered, RESULTS);

    let transient_before = d.r.views.transient_count();
    // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    // (Nothing is bound to the slot of entry 6, and the engine has no null for it here: zero.)
    let mut want = [1234, 12, 72, 52, 200, 211, 222, 80, 42, 9.25f32.to_bits(), 0.5f32.to_bits(), 10.5f32.to_bits(), 80, 0, 1, 71, 81, 9.25f32.to_bits(), 111];
    assert_eq!(d.results(want.len()), want);
    assert_eq!(d.r.views.transient_count(), transient_before, "a cell's decoded view is reused by the table's word");
    assert_eq!((d.ran.lock().unwrap().tokens.len(), d.count(|c| &c.lists), d.count(|c| &c.dispatches)), (1, 1, 1));

    // The same again: nothing is put together anew but what a new list has to have.
    unsafe {
        d.rec.dispatch([1, 1, 1], None);
        d.rec.tell();
        let before = [&d.r.counts.tables, &d.r.counts.table_words, &d.r.counts.runs].map(|c| c.load(Relaxed));
        assert_eq!((d.count(|c| &c.constants), d.count(|c| &c.constants_kept)), (2, 0), "a list looks them up once");
        d.rec.dispatch([1, 1, 1], None);
        d.rec.tell();
        assert_eq!((d.count(|c| &c.constants), d.count(|c| &c.constants_kept)), (3, 1));
        assert_eq!([&d.r.counts.tables, &d.r.counts.table_words, &d.r.counts.runs].map(|c| c.load(Relaxed)), before);
        // Other constants for the next one: the table is another, and only it. (It writes where the others did, in the same list: the engine
        // says so between them, else the card may run them side by side and any of them can be the last to write.)
        d.rec.tracker.memory();
        d.arena_words(0x300, &[0, 99]);
        d.constants(1, ARENA + 0x300, 16);
        d.raise(engine::table_bits(2));
        d.set(constants + 8, 77u32);
        d.rec.dispatch([1, 1, 1], None);
        d.rec.tell();
        assert_eq!(d.count(|c| &c.tables), before[0] + 1);
        assert_eq!(d.count(|c| &c.constants_kept), 1, "another table");
    }
    (want[0], want[1]) = (77, 99);
    assert_eq!(d.results(want.len()), want);

    // A wait the engine puts into its list ends ours: what comes is another, of the same list of its.
    unsafe {
        d.rec.end();
        d.set(constants + 8, 78u32);
        d.rec.dispatch([1, 1, 1], None);
        want[0] = 78;
        assert_eq!(d.results(want.len()), want);
        let tokens = d.ran.lock().unwrap().tokens.clone();
        assert!(tokens.len() > 2 && tokens.iter().all(|t| *t == tokens[0]), "{tokens:x?}");
    }

    // The number of groups by an address of the card's: none is a dispatch of nothing.
    d.write(HIGH + 0x2000, &[0, 1, 1, 1, 1, 1]);
    let looks = crate::render::sheet::Programs::new(&d.gpu.device).unwrap();
    listing::begin(&d.gpu.device, &looks).unwrap();
    unsafe {
        d.set(constants + 8, 79u32);
        d.rec.dispatch([0; 3], Some(HIGH + 0x2000));
        assert_eq!(d.results(want.len()), want);
        d.rec.dispatch([0; 3], Some(HIGH + 0x200c));
        want[0] = 79;
        assert_eq!(d.results(want.len()), want);
    }
    // (And both are in the list of the frame, with the numbers the card used.)
    let list = listing::end().unwrap().text().unwrap();
    let mut lines: Vec<&str> = list.lines().collect();
    // (First the lists in the order they ran in: each dispatch had one to itself.)
    let ran = lines.remove(0).strip_prefix("RAN ").unwrap();
    // (What tests beside this one did meanwhile is in it as well.)
    lines.retain(|l| l.contains(&format!("dispatch at {:#x}", HIGH + 0x2000)) || l.contains(&format!("dispatch at {:#x}", HIGH + 0x200c)));
    assert_eq!(lines.len(), 2, "{list}");
    let ours: Vec<&str> = lines.iter().map(|l| l.split('.').next().unwrap()).collect();
    assert_eq!(ran.split(' ').filter(|n| ours.contains(n)).collect::<Vec<_>>(), ours);
    let bytes = d.r.bytes_at(HIGH + 0x2000, 24);
    assert!(bytes.starts_with("     0: 00000000 00000001 00000001 00000001 | 0.000000e0 1.4") && bytes.lines().count() == 2, "{bytes}");
    for (line, end) in lines.iter().zip([format!("dispatch at {:#x}", HIGH + 0x2000), format!("dispatch at {:#x}", HIGH + 0x200c)]) {
        assert!(line.contains(" cs=") && line.contains(&end), "{line}");
    }
    assert!(lines[0].ends_with(" ARGS [0, 1, 1]") && lines[1].ends_with(" ARGS [1, 1, 1]"), "{list}");
    println!("{list}");
    // Constants that begin between two multiples of 256, as in the game's files: read by their address, and from one copy both as a root
    // view and through a slot, for as long as nobody writes them.
    let between = HIGH + 0x1250;
    d.write(between, &[600, 601, 602, 603, 604, 605]);
    d.r.views.describe(23, &Says::Constant { address: between, size: 64 });
    put(d.record(23), constant_record(between, 64));
    [1, 2, 9].iter().for_each(|&slot| d.bind(2, slot, d.record(23)));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (601, 603, 605);
    assert_eq!(d.results(want.len()), want);
    assert_eq!((d.r.kept.numbers(), d.count(|c| &c.beside)), ((1, 0, 0), 0));
    // (`results` ran the list: the next one asks again.)
    for (n, first) in [600u32, 610].into_iter().enumerate() {
        d.write(between, &[first, first + 1, first + 2, first + 3, first + 4, first + 5]);
        d.raise(engine::table_bits(2));
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        (want[1], want[8], want[3]) = (first + 1, first + 3, first + 5);
        assert_eq!(d.results(want.len()), want);
        assert_eq!((d.r.kept.numbers(), d.count(|c| &c.beside)), ((1, n as u64 + 1, 0), 0));
    }
    // Constants in the title's own memory, which has no short address: a draw's own (one copy for the list), and those a record keeps.
    let own = d.m.take(3 << 16).next_multiple_of(1 << 16);
    put(own + 0x50, [700u32, 701, 702, 703, 704, 705]);
    put(own + 0x150, [800u32, 801, 802, 803, 804, 805]);
    [1, 2, 9].iter().for_each(|&slot| d.constants(slot, own as u64 + 0x50, 64));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (701, 703, 705);
    assert_eq!(d.results(want.len()), want);
    assert_eq!((d.count(|c| &c.beside), d.count(|c| &c.beside_bytes)), (1, 64));
    put(d.record(24), constant_record(own as u64 + 0x150, 64));
    d.r.views.describe(24, &Says::Constant { address: own as u64 + 0x150, size: 64 });
    // (Copied with the record: what the engine does there afterwards belongs to another.)
    put(own + 0x150, [0u32; 6]);
    [1, 2, 9].iter().for_each(|&slot| d.bind(2, slot, d.record(24)));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (801, 803, 805);
    assert_eq!(d.results(want.len()), want);
    assert_eq!((d.count(|c| &c.beside), d.r.kept.numbers().0), (1, 1));
    // A lasting record the engine writes anew while it is bound, and says nothing of it: the next call in the same list has what it says now.
    let kept = d.count(|c| &c.constants_kept);
    for (n, first) in [850u32, 860].into_iter().enumerate() {
        let at = HIGH + 0x1400 + 0x100 * n as u64;
        d.write(at, &[first, first + 1, first + 2, first + 3, first + 4, first + 5]);
        put(d.record(24), constant_record(at, 64));
        d.r.views.describe(24, &Says::Constant { address: at, size: 64 });
        d.rec.tracker.memory();
        unsafe { d.rec.dispatch([1, 1, 1], None) };
    }
    assert_eq!(d.results(want.len())[8], 863);
    assert_eq!(d.count(|c| &c.constants_kept), kept);
    // The engine's own record for no constants, copied into a slot: nought, and nothing is said about it.
    let none = constant_record(0, 0);
    let engines = d.m.of(none);
    put(d.r.engine.nulls[2], engines);
    put(d.record(25), none);
    unsafe { d.r.views.record(25, d.record(25) as u64) };
    [1, 2, 9].iter().for_each(|&slot| d.bind(2, slot, d.record(25)));
    d.raise(engine::table_bits(2));
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    (want[1], want[8], want[3]) = (0, 0, 0);
    assert_eq!(d.results(want.len()), want);
    d.rec.segment();
    d.r.frame();
    d.quiet();
    true
}

/// Double glass is looked for in the table of the very dispatch that chooses its rays, which comes behind one with another table. (It once was looked for in
/// that one's, and so never found.)
#[test]
fn double_glass_is_found_in_the_table_of_its_own_dispatch() {
    use super::super::smooth::tests as glass;
    let _one = super::super::smooth::held(&glass::ONE);
    const CHOOSES: u64 = 0xd2b1_69b8_2f67_ec5b;
    let Some(code) = compiled("cs_6_0", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.Store(0, 7); }") else { return };
    let data = || Data { roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written();
    let objects = [0xc0de, CHOOSES].map(|hash| Object { programs: vec![(5, hash)], parts: vec![] });
    let Some(mut d) = Desk::new("double-glass", &[0xc0de, CHOOSES].map(|hash| (hash, 3, 0, data(), code.clone())), &objects) else { return };
    let shape = glass::LAYER_OF_GLASS;
    let api = api::plain(shape, 0);
    let layer = d.r.textures.of(api, &shape).expect("the layer");
    d.r.views.own(40, api, &shape, None, false);
    put(d.record(40), super::super::records::of_object(false, Name::of(api), None, 40).expect("a record"));
    // (The first has a small table with nothing of ours in it; the other's is as long as the one every program can read, up to the glass.)
    let tables = [d.layout(1, &[(6, 0)], &[], &[]), d.layout(118, &[(3, 117)], &[], &[])];
    let programs = [(tables[0], 1usize), (tables[1], 2)].map(|(table, object)| {
        let p = d.m.take(0x130);
        put(p + 0xe8, table);
        put(p + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
        put(p + 0x112, [ROOT_UAV, 1]);
        put(p + 0x120, object);
        p
    });
    d.bind(0, 3, d.record(40));
    d.set(Pipe::Compute.values().3, RESULTS);
    glass::no_glass_yet();
    // (The first frame only finds that there is some.)
    for frame in 0..2 {
        glass::draw_glass(&d.gpu, &layer, &glass::two_panes);
        for program in programs {
            d.set(at::PROGRAM, program);
            d.raise(engine::table_bits(0));
            // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
            unsafe { d.rec.dispatch([1, 1, 1], None) };
        }
        assert_eq!(d.results(1), [7], "the engine's own step runs behind it");
        let mut ways = std::collections::BTreeMap::<u32, usize>::new();
        glass::glass_drawn(&d.gpu, &layer).iter().for_each(|(way, _)| *ways.entry(way & 0xff_ffff).or_default() += 1);
        let points: usize = ways.values().sum();
        // (The points in the picture's corners have none to both sides of them.)
        let fewer = if ways.len() == 2 { *ways.values().min().unwrap() } else { 0 };
        assert!(if frame == 0 { fewer * 2 == points } else { fewer <= 4 }, "frame {frame}: {ways:x?} of {points}");
    }
    d.rec.segment();
    d.r.frame();
    d.quiet();
}

/// The same program finds its two tables at each other's slots in the same list, though neither table is another one: what was put together
/// for the first call must not answer for the second.
#[test]
fn tables_that_change_places_show_what_they_hold_now() {
    let Some(code) = compiled("cs_6_6", &format!("#define raw plain_raw\n{FINDS}{READS}")) else { return };
    let data = Data {
        stage: COMPUTE,
        words: vec![
            [0, u32::from(CONSTANTS), FROM_CONSTANTS, 2],
            [1, u32::from(TABLE_A), TABLE, 0],
            [2, u32::from(TABLE_B), TABLE, 0],
            [4, 0, SHIFTS, 0],
            [5, u32::from(CONSTANTS), FROM_CONSTANTS, 0],
        ],
        roots: [vec![128], vec![ROOT_SRV, 252, 253, 128], vec![ROOT_UAV]],
        slot_views: vec![[u32::from(TABLE_A), 5], [u32::from(TABLE_B), 2]],
        cbvs: vec![[128, u32::from(TABLE_A), 4]],
        raw_srvs: vec![[128, u32::from(TABLE_A), 3, 0]],
        srvs: [(2, 10), (2, 10), (7, 10), (1, 11), (2, 10), (3, 11)].iter().zip(0..).map(|(&(entry, shape), n)| [n, u32::from(TABLE_A), entry, shape]).collect(),
        bundle: 2,
        ..Data::default()
    };
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new("tables-change-places", &[(0xc0de, 3, 0, data.written(), code)], &[object]) else { return };
    persistent(&d);
    d.write(HIGH + 0x100, &[0, 70, 71, 72, 73]);
    d.write(HIGH + 0x200, &[0, 0, 80, 81, 82]);
    d.write(HIGH + 0x300, &[0, 0.5f32.to_bits(), 0, 0, 9.25f32.to_bits(), 0, 0, 0]);
    d.write(HIGH + 0x400, &[0, 0, 10.5f32.to_bits(), 0, 0, 0, 0, 0]);
    d.write(HIGH + 0x500, &[0, 0, 0, 210, 211]);
    d.write(HIGH + 0x1000, &[200, 201]);
    d.write(HIGH + 0x1100, &[220, 221, 222]);
    let a = d.layout(8, &[(3, 1), (4, 3), (5, 2), (6, 7)], &[], &[(1, 0), (2, 4), (9, 5), (11, 6)]);
    let b = d.layout(3, &[(3, 0), (3, 1), (3, 2)], &[], &[]);
    let program = d.m.take(0x130);
    [0xffu8, 0xff, TABLE_A, TABLE_B].iter().enumerate().for_each(|(i, s)| put(program + 0x108 + i, *s));
    put(program + 0xe8 + 16, a);
    put(program + 0xe8 + 24, b);
    put(program + 0x10e, [CONSTANTS, 4]);
    put(program + 0x110, [ROOT_SRV, 1]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    [(3, 7), (4, 8), (5, 9), (6, 10)].iter().for_each(|&(slot, record)| d.bind(0, slot, d.record(record)));
    d.arena_words(0x40, &[11, 12, 13, 14]);
    d.arena_words(0x100, &[0, 0, 0, 42]);
    d.arena_words(0x200, &[0, 0, 0, 0, 0, 52]);
    d.constants(1, ARENA + 0x40, 16);
    d.constants(2, d.arena as u64 + 0x100, 16);
    d.constants(9, ARENA + 0x200, 64);
    let (ready, constants, shader, unordered) = Pipe::Compute.values();
    d.set(ready + 24, d.record(20) as u64 + 0x7000_0000_0000);
    d.set(constants, [1u32, 2, 1234, 4]);
    d.set(shader, HIGH + 0x204);
    d.set(unordered, RESULTS);
    // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
    unsafe {
        d.rec.dispatch([1, 1, 1], None);
        // Swap which root slot (0/1) names table a and table b. Layouts, ready tables and their stamps stay the same.
        put(program + 0x108 + 2, TABLE_B);
        put(program + 0x108 + 3, TABLE_A);
        d.rec.tracker.memory();
        d.rec.dispatch([1, 1, 1], None);
    }
    let same_list = d.results(18);
    // SAFETY: as above; a fresh list resolves the swapped mapping without any cached run.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    let fresh_list = d.results(18);
    assert_eq!(same_list, fresh_list, "a list goes on with what a new one would show");
    // The first way round its views are copied into a run.
    put(program + 0x108 + 2, [TABLE_A, TABLE_B]);
    next_frame(&mut d);
    // SAFETY: as above.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    let whole = d.results(18);
    assert_ne!(whole, fresh_list);
    // There is no room in the ring for it, for this list is open: it is left out, and nothing of it is kept for the next one.
    next_frame(&mut d);
    d.write(RESULTS, &[0; 18]);
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    let heap = d.rec.heap.clone();
    while d.r.block(&heap).is_some() {}
    d.rec.ring.1 = BLOCK;
    let left = |d: &Desk| d.r.counts.left_out.load(Relaxed);
    let before = left(&d);
    // SAFETY: as above.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    assert_eq!((left(&d), d.rec.runs.len(), d.rec.no_room), (before + 1, 0, false));
    assert_eq!(d.results(18), [0; 18], "nothing was drawn with somebody else's views");
    assert!(d.r.line().contains("no room in the ring of views"), "{}", d.r.line());
    let said = d.r.as_of_now();
    assert!(said.contains(" too many (not handed out); pieces of the tables' buffer ") && said.contains(" frames did not count"), "{said}");
    // (In the same list, too.)
    // SAFETY: as above.
    assert!(unsafe { d.rec.begin() });
    d.rec.ring.1 = BLOCK;
    // SAFETY: as above.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    d.rec.ring.1 = 0;
    // SAFETY: as above.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    assert_eq!((left(&d), d.results(18)), (before + 2, whole.clone()));
    // Once the card is through with older frames there is room again, and nobody had to wait for more of them.
    next_frame(&mut d);
    next_frame(&mut d);
    // SAFETY: as above.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    assert_eq!((left(&d), d.results(18)), (before + 2, whole));
    d.rec.segment();
    d.r.frame();
}

#[test]
fn a_plain_table_word_reuses_the_cell_view_and_rejects_a_stale_one() {
    let Some(code) = compiled("cs_6_6", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1,1,1)] void main() { o.Store(0, 0); }") else { return };
    let data = Data::of(COMPUTE).written();
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new("words", &[(0xc0de, 3, 0, data, code)], &[object]) else { return };
    crate::system::pieces::open_with(&d.gpu.device).expect("pieces of memory");
    let piece = crate::system::pieces::new(1 << 20, 0).expect("a piece of memory") as u64;
    let shown = |d: &mut Desk, at: u64, bytes: [u32; 3]| {
        // SAFETY: the piece is ours and is large enough.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<u8>(), at as *mut u8, 12) };
        d.r.space.show(at, 12, Wants::Always("a test's own view")).expect("shown");
        assert!(d.r.space.short(at, 12).is_none(), "no short address");
        d.m.of(
            super::super::records::of_object(false, Name::of(api::buffer(at, 12)), None, super::super::records::NOWHERE)
                .expect("a record of the view"),
        )
    };
    let first = shown(&mut d, piece + 0x100, [111, 222, 333]) as u64;
    let second = shown(&mut d, piece + 0x200, [444, 555, 666]) as u64;
    // A table put together for the draw, with no numbered or halved entries: `words` takes its plain loop.
    d.rec.tables[1][0] = Table { run: NONE, cells: vec![Cell { record: first, known: false, ..EMPTY }], stamp: 1, ..Default::default() };
    let plan = Plan { slot_entries: Vec::new(), slot_ranges: Vec::new(), system: None, stages: Vec::new(), dwords: 0, inputs: false };
    let stage = StagePlan {
        stage: super::super::desc::Stage::Compute,
        words: None,
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_cbvs: Vec::new(),
        cbvs: Vec::new(),
        raw_srvs: Vec::new(),
        structures: Vec::new(),
        pool: None,
        srvs: Vec::new(),
        uavs: Vec::new(),
        samplers: Vec::new(),
        halves: Vec::new(),
        half_ranges: Vec::new(),
        asks: Default::default(),
    };
    let before = d.r.views.transient_count();
    // SAFETY: the table and plan are ours, and the recorder records on this thread.
    let _at = unsafe { d.rec.words(1, 0, 0, false, &plan, 0, &stage) };
    assert_ne!(d.rec.tables[1][0].cells[0].slot, NONE);
    assert_eq!(d.r.views.transient_count(), before, "the cell's decoded view is reused by the plain table word");
    // A view decoded for another record must not be taken for this one.
    let v = match unsafe { d.r.views.raw_view(first) } {
        RawView::Buffer(v) => v,
        RawView::None | RawView::Other => panic!("the record is a buffer view"),
    };
    d.rec.last_view = Some((first, v));
    let cell = Cell { record: second, slot: NONE, short: 0, va: 0, known: true, ..EMPTY };
    // SAFETY: this cell's record is valid and the recorder records on this thread.
    let slot = unsafe { d.rec.slot_of_cell(1, 0, 0, cell) };
    assert_ne!(slot, NONE);
    assert_eq!(d.r.views.transient_count(), before + 1, "a stale view is not reused");
}

/// Behind one row of the engine's a dispatch has to find noughts, so it reads the row through a view, which ends. Draws, longer lists and constants
/// keep their short addresses.
#[test]
fn a_row_that_a_dispatch_reads_ends() {
    let Some(mut d) = Desk::new("rows-end", &[], &[]) else { return };
    let bytes = |d: &mut Desk, address: u64, len: u64| {
        d.m.of(super::super::records::of_object(false, Name::of(api::buffer(address, len as _)), None, super::super::records::NOWHERE).expect("a record")) as u64
    };
    let (row, rows) = (bytes(&mut d, ARENA + 0x400, 64), bytes(&mut d, ARENA + 0x800, 128));
    let constants = d.m.of(constant_record(ARENA + 0x100, 64)) as u64;
    for n in [0, 1] {
        d.rec.tables[n][0] = Table { run: NONE, cells: [row, rows, constants].map(|record| Cell { record, known: false, ..EMPTY }).to_vec(), stamp: 1, ..Default::default() };
        // SAFETY: the table is ours, its records are of the engine's form, and the recorder records on this thread.
        let cells = [0, 1, 2].map(|e| unsafe { d.rec.cell(n, 0, e) });
        assert_eq!(cells.map(|c| c.short != 0), [n == 0, true, true], "{n}");
        assert_eq!(cells[0].va, d.r.space.va(ARENA + 0x400));
        if n == 1 {
            d.rec.tables[n][0].cells[0].known = false;
            // SAFETY: as above.
            let word = unsafe { d.rec.word_of(n, 0, 0, Cell { record: row, known: false, ..EMPTY }, false) };
            let slot = d.rec.tables[n][0].cells[0].slot;
            assert!(slot != NONE && word == d.r.views.slot_word(slot, false), "a view of its own");
        }
    }
    d.quiet();
}

/// Every kind of line, slots with nothing in them and bytes that still go to the card: a table is the same whether the objects it names were asked for ahead
/// or not, and what waits is brought once.
#[test]
fn a_table_is_the_same_whether_its_objects_are_asked_for_ahead() {
    let Some(mut d) = Desk::new("tables ahead", &[], &[]) else { return };
    let layout = d.layout(9, &[(2, 0), (3, 4), (6, 1)], &[(5, 2), (7, 7)], &[(3, 3), (4, 8), (8, 5)]);
    d.bind(0, 2, d.record(9));
    d.bind(0, 3, d.record(TITLE - 1));
    d.bind(1, 5, d.record(8));
    d.constants(3, ARENA + 0x100, 64);
    d.bind(2, 4, d.record(20));
    let nulls = [0x1110u64, 0x2220, 0x3330];
    d.r.engine.nulls.iter().zip(nulls).for_each(|(&at, null)| put(at, null));
    let mut roots = Roots::at([TABLE_A, 0xff, 0xff, 0xff]);
    roots.tables[0] = (layout, TABLE_A);
    let late = [at::SHADER_LAZY + 6, at::CONSTANT_LAZY + 6];
    let made = [false, true].map(|ahead| {
        d.rec.tables_ahead = ahead;
        d.rec.tables[0][0] = Table::default();
        late.iter().for_each(|&at| d.set(at, LATE_BYTES));
        // SAFETY: the desk's context and layout, and objects that are there as long as it.
        unsafe { d.rec.table(Pipe::Graphics, 0, 0, &roots) };
        // SAFETY: places in the context.
        assert_eq!(late.map(|at| unsafe { get::<u16>(d.ctx + at) }), [0; 2], "brought to the card");
        let t = &d.rec.tables[0][0];
        (t.run, t.cells.iter().map(|c| (c.record, c.slot, c.lasting, c.known)).collect::<Vec<_>>())
    });
    assert_eq!(made[0], made[1]);
    let records: Vec<u64> = made[1].1.iter().map(|c| c.0).collect();
    assert_eq!([1, 7, 5].map(|entry| records[entry]), nulls, "nothing is bound there");
    assert_eq!([0, 4, 2, 8].map(|entry| records[entry]), [9, TITLE - 1, 8, 20].map(|place| d.record(place) as u64));
    d.quiet();
}

/// Ends the list and the frame, and begins the next.
fn next_frame(d: &mut Desk) {
    d.rec.end();
    d.r.frame();
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
}

/// What came of a run of views is known again by the tables it reads and by nothing else, and forgotten with whatever could make it another.
#[test]
fn a_run_is_known_by_the_tables_it_reads() {
    let Some(mut d) = Desk::new("runs known", &[], &[]) else { return };
    // Lasting records of views of numbers, each as the engine's device writes it.
    let typed = [2, 1, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, 0, 0, 0, 8, 0, 0, 0];
    let mut words = HashMap::new();
    for (n, place) in [30u32, 32, 34, 36].into_iter().enumerate() {
        let object = Name::of(api::buffer(HIGH + 0x1000 * (n as u64 + 1), 128));
        words.insert(place, super::super::records::of_object(false, object, Some(&typed), place).expect("a record of the view"));
        put(d.record(place), words[&place]);
        // SAFETY: the record was just written.
        unsafe { d.r.views.record(place, d.record(place) as u64) };
    }
    let lasting = |d: &Desk, place: u32| Cell { record: d.record(place) as u64, slot: place, lasting: true, ..EMPTY };
    let table = |d: &Desk, places: &[u32], stamp: u64| Table { run: NONE, cells: places.iter().map(|&p| lasting(d, p)).collect(), stamp, ..Default::default() };
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    d.rec.keeps_runs = true;
    d.rec.tables[0][0] = table(&d, &[30, 32, 34], 5);
    d.rec.tables[0][1] = table(&d, &[36, 30, 32], 6);
    let views = [0u32, 1, 2].map(|e| Ask { entry: e, at: e as u16, slot: TABLE_A, how: Ask::SHIFT });
    let reads = Reads::of(3, &views);
    let as_they_are = Roots::at([TABLE_A, TABLE_B, 0xff, 0xff]);
    // The run's place, and how many were copied, had been copied and were known since the last time.
    let run = |d: &mut Desk, roots: &Roots| {
        let before = [d.rec.tally.runs, d.rec.tally.runs_again, d.rec.tally.runs_kept];
        // SAFETY: tables of lasting records, on the context's thread.
        let (first, shifts) = unsafe { d.rec.run(0, roots, 3, &views, Some(&reads)) };
        assert_eq!(shifts, 0);
        let now = [d.rec.tally.runs, d.rec.tally.runs_again, d.rec.tally.runs_kept];
        (first, [0, 1, 2].map(|i| now[i] - before[i]))
    };
    let (first, how) = run(&mut d, &as_they_are);
    assert_eq!(how, [1, 0, 0]);
    assert_eq!(run(&mut d, &as_they_are), (first, [0, 0, 1]));
    // A table it does not read is another one; then its own is, with the same in it.
    d.rec.tables[0][1].stamp = 7;
    assert_eq!(run(&mut d, &as_they_are), (first, [0, 0, 1]));
    d.rec.tables[0][0].stamp = 8;
    assert_eq!(run(&mut d, &as_they_are), (first, [0, 1, 0]));
    assert_eq!(run(&mut d, &as_they_are), (first, [0, 0, 1]));
    // The two tables change places.
    let changed = Roots::at([TABLE_B, TABLE_A, 0xff, 0xff]);
    let (other, how) = run(&mut d, &changed);
    assert!(other != first && how == [1, 0, 0]);
    assert_eq!((run(&mut d, &changed), run(&mut d, &as_they_are)), ((other, [0, 0, 1]), (first, [0, 0, 1])));
    // Textures went: copies from before may show one.
    d.r.views.twins_changed(0x7000);
    let (second, how) = run(&mut d, &as_they_are);
    assert!(second != first && how == [1, 0, 0]);
    // The next frame's copies are its own.
    next_frame(&mut d);
    let (third, how) = run(&mut d, &as_they_are);
    assert!(third != second && how == [1, 0, 0]);
    assert_eq!(run(&mut d, &as_they_are), (third, [0, 0, 1]));
    // A place becomes the entry of a ready table with another's record: the table is the same, and shows another view. As long as it is one it is asked.
    put(d.record(32), words[&36]);
    // SAFETY: the record was just written.
    unsafe { d.r.views.entry(32, d.record(32) as u64) };
    assert_eq!(d.r.views.of(32), 36);
    let (fourth, how) = run(&mut d, &as_they_are);
    assert!(fourth != third && how == [1, 0, 0]);
    assert_eq!(run(&mut d, &as_they_are), (fourth, [0, 1, 0]));
    // It has a view of its own again.
    put(d.record(32), words[&32]);
    // SAFETY: as above.
    unsafe { d.r.views.record(32, d.record(32) as u64) };
    assert_eq!((run(&mut d, &as_they_are), run(&mut d, &as_they_are)), ((third, [0, 1, 0]), (third, [0, 0, 1])));
    // A ready table is asked each time, and so is a run whose views lie in a row already, for one of them may wait for its texture.
    d.rec.tables[0][0] = Table { run: 30, stamp: 1 << 40 | 30, ..Default::default() };
    assert_eq!((run(&mut d, &as_they_are).1[2], run(&mut d, &as_they_are).1), (0, [0; 3]));
    d.rec.tables[0][0] = table(&d, &[30, 31, 32], 9);
    assert_eq!((run(&mut d, &as_they_are), run(&mut d, &as_they_are)), ((30, [0; 3]), (30, [0; 3])));
    // Switched off, everything is.
    d.rec.keeps_runs = false;
    d.rec.tables[0][0] = table(&d, &[30, 32, 34], 5);
    assert_eq!((run(&mut d, &as_they_are).1[2], run(&mut d, &as_they_are).1), (0, [0, 1, 0]));
    d.quiet();
}

/// A view that draws bring themselves is made once a frame, for whichever table wants it, and anew as soon as it could show something else.
#[test]
fn a_view_draws_bring_themselves_is_made_once_a_frame() {
    use super::super::records::{NOWHERE, Shapes, of_object, placed};
    const FAR: u64 = 0x7_0000_0000;
    let Some(mut d) = Desk::new("views once", &[], &[]) else { return };
    crate::system::pieces::open_with(&d.gpu.device).expect("pieces of memory");
    let piece = crate::system::pieces::new(1 << 20, 0).expect("a piece of memory") as u64;
    d.r.space.show(piece, 4096, Wants::Perhaps).expect("shown");
    // A view of numbers in memory without an object, from a record that was written to no place first, or to one.
    let view = |d: &mut Desk, address: u64, count: u32, unordered: bool, origin: u32| {
        let mut desc = [0u32; 16];
        (desc[0], desc[1], desc[2], desc[6]) = (2, 1, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, count);
        if unordered {
            (desc[2], desc[4], desc[6]) = (0, count, 0);
        }
        (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
        let mut resource = [0u32; 14];
        resource[0] = 1;
        d.m.of(placed(&Shapes::new(0), unordered, &resource, &desc, origin).expect("a record of the view")) as u64
    };
    let table = |records: &[u64]| Table { run: NONE, cells: records.iter().map(|&record| Cell { record, known: false, ..EMPTY }).collect(), stamp: 1, ..Default::default() };
    // SAFETY: records of this test's, on the context's thread (as everywhere below).
    let slot = |d: &mut Desk, i: usize, entry: u32| unsafe { d.rec.slot_of(0, i, entry) };
    let (one, again, from_a_place) = (view(&mut d, piece, 16, false, NOWHERE), view(&mut d, piece, 16, false, NOWHERE), view(&mut d, piece, 16, false, 42));
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    (d.rec.once, d.rec.apart) = (true, true);
    d.rec.tables[0][0] = table(&[one, again, one, one, one]);
    d.rec.tables[0][1] = table(&[from_a_place, one]);
    let first = slot(&mut d, 0, 0);
    let used = d.rec.ring.1;
    assert_eq!([(0, 0), (0, 1), (1, 0)].map(|(i, e)| slot(&mut d, i, e)), [first; 3]);
    assert_eq!((d.rec.ring.1, d.rec.tally.own_views, d.rec.tally.own_again), (used, 1, 2));
    // What the cells say is what the first one's says.
    let cells = [&d.rec.tables[0][0].cells[0], &d.rec.tables[0][0].cells[1], &d.rec.tables[0][1].cells[0]].map(|c| (c.slot, c.short, c.va, c.known));
    assert_eq!(cells, [(first, 0, d.r.space.va(piece), true); 3]);
    // Both tables have it copied into a run: it is written once where runs are copied from, for one that comes later too.
    // SAFETY: as above.
    let copied = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, e)| unsafe { d.rec.slot_to_copy(0, i, e) });
    assert_eq!((copied, d.rec.tally.own_copied), ([first; 4], 1));
    // Another view of the same bytes is another.
    let others = [view(&mut d, piece, 8, false, NOWHERE), view(&mut d, piece + 16, 16, false, NOWHERE), view(&mut d, piece, 16, true, NOWHERE)];
    d.rec.tables[0][1] = table(&others);
    let mut all: Vec<u32> = (0..3).map(|e| slot(&mut d, 1, e)).chain([first]).collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 4);
    // In the middle of the list the bytes become the card's own memory: nobody is given the view of the title's any more.
    let before = d.r.views.va(first);
    assert_eq!(d.r.space.hold(piece, 4096), Ok(true));
    let second = slot(&mut d, 0, 2);
    assert!(second != first && d.r.views.va(first) == before && d.r.views.va(second) == d.r.space.va(piece) && d.r.space.va(piece) != before);
    assert_eq!(slot(&mut d, 0, 3), second);
    // Memory goes somewhere, and so does a texture from under the views.
    d.r.space.hold(FAR, 64).expect("memory");
    d.r.space.let_go(FAR, 64);
    (0..12).for_each(|_| d.r.space.frame());
    let third = slot(&mut d, 0, 4);
    assert_ne!(third, second);
    d.r.views.twins_changed(0x7000);
    d.rec.tables[0][1] = table(&[one]);
    let fourth = slot(&mut d, 1, 0);
    assert!(fourth != third && fourth != second);
    // Constants by where they lie and how many slots of 256 bytes they take.
    let va = d.r.space.va(HIGH);
    let constants = [(va, 100), (va, 256), (va, 512), (va + 256, 100)].map(|(va, size)| d.rec.slot_of_constants(va, size));
    assert!(constants[0] == constants[1] && constants[1] != constants[2] && constants[0] != constants[3] && constants[2] != constants[3]);
    // The next frame's are its own.
    next_frame(&mut d);
    assert!(d.rec.own.is_empty() && d.rec.own_constants.is_empty() && d.rec.decoded.is_empty());
    d.rec.tables[0][0] = table(&[one, one]);
    let fifth = slot(&mut d, 0, 0);
    assert!(![first, second, third, fourth].contains(&fifth) && slot(&mut d, 0, 1) == fifth && !constants.contains(&d.rec.slot_of_constants(va, 100)));
    // A texture nothing was done with yet shows nothing, and itself as soon as something is; a record that says nothing is asked each time as well.
    let (_, object, shape) = d.texture(28, TARGET, 1, false, 0x8_1000_0000);
    let unborn = d.m.of(of_object(false, Name::of(object), None, NOWHERE).expect("a record of the view")) as u64;
    let nothing = d.m.of([0u32; 8]) as u64;
    d.rec.tables[0][0] = table(&[unborn, unborn, nothing, nothing]);
    let known = d.rec.own.len();
    let nobody = slot(&mut d, 0, 0);
    assert!(d.r.textures.of(object, &shape).is_some());
    let born = slot(&mut d, 0, 1);
    assert!(born != nobody && slot(&mut d, 0, 2) != slot(&mut d, 0, 3));
    assert_eq!((d.rec.own.len(), known), (1, 1));
    // Switched off, each has its own.
    d.rec.once = false;
    d.rec.tables[0][0] = table(&[one, one]);
    assert!(slot(&mut d, 0, 0) != slot(&mut d, 0, 1) && d.rec.slot_of_constants(va, 100) != d.rec.slot_of_constants(va, 100));
    d.rec.end();
    d.quiet();
    // Where there is no memory the view shows none, and is not kept: some may come. (Direct3D's own layer may have a word on the attempt.)
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    d.rec.once = true;
    let nowhere = view(&mut d, 0x7_8000_0000, 16, false, NOWHERE);
    d.rec.tables[0][0] = table(&[nowhere, nowhere]);
    let known = d.rec.own.len();
    assert!(slot(&mut d, 0, 0) != slot(&mut d, 0, 1) && d.rec.own.len() == known);
    d.r.space.hold(0x7_8000_0000, 4096).expect("memory");
    d.rec.tables[0][0] = table(&[nowhere, nowhere]);
    assert_eq!(slot(&mut d, 0, 0), slot(&mut d, 0, 1));
    assert_eq!(d.rec.own.len(), known + 1);
    d.rec.end();
}

/// Where a buffer lies on the card is kept from draw to draw, and asked again when memory went or is other memory.
#[test]
fn a_place_on_the_card_is_kept_until_memory_goes() {
    const FAR: u64 = 0x7_0000_0000;
    let Some(mut d) = Desk::new("places", &[], &[]) else { return };
    let space = d.r.space.clone();
    space.hold(FAR, 1 << 17).expect("memory");
    for address in [FAR, FAR + 4, FAR + 0xffff, FAR + 0x1_0000, HIGH + 8, ARENA + 0x100, FAR + 0x40] {
        assert_eq!(d.rec.reached("a test", address, 4), space.va(address), "{address:#x}");
        assert_eq!(d.rec.near.get(space.gone(), address, 4), d.rec.near.on.then(|| space.va(address)), "{address:#x}");
    }
    // (Past the end of what was asked for, nobody knows.)
    assert_eq!(d.rec.near.get(space.gone(), FAR + 0x40, 1 << 17), None);
    let gone = space.gone();
    space.let_go(FAR, 1 << 17);
    (0..12).for_each(|_| space.frame());
    assert!(!space.backed(FAR, 4) && space.gone() != gone);
    assert_eq!(d.rec.near.get(space.gone(), FAR, 4), None);
    // Shown in place, and then a buffer of the card's takes its place.
    crate::system::pieces::open_with(&d.gpu.device).expect("pieces of memory");
    let piece = crate::system::pieces::new(1 << 20, 0).expect("a piece of memory") as u64;
    let before = d.rec.reached("a test", piece + 64, 16);
    assert!(space.is_shown(piece + 64) && before == space.va(piece + 64));
    assert_eq!((d.rec.reached("a test", piece + 64, 16), space.hold(piece, 4096)), (before, Ok(true)));
    let after = d.rec.reached("a test", piece + 64, 16);
    assert!(after != before && after == space.va(piece + 64));
    d.rec.near.on = false;
    space.hold(FAR, 64).expect("memory");
    assert_eq!((d.rec.reached("a test", FAR, 4), d.rec.near.get(space.gone(), FAR, 4)), (space.va(FAR), None));
    d.quiet();
}

/// A table of as many entries as fit into a piece is written there; the call that wants a longer one is left out, and the next one runs again.
#[test]
fn a_table_longer_than_its_room_is_refused() {
    let code = format!("{FINDS} cbuffer W : register(b0) {{ uint4 w[1]; }}; RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() {{ o.Store(0, entry(w[0].x, 0) + 1); }}");
    let Some(code) = compiled("cs_6_6", &code) else { return };
    let data = Data { stage: COMPUTE, words: vec![[0, u32::from(TABLE_A), TABLE, 0]], roots: [vec![], vec![252, 253], vec![ROOT_UAV]], ..Data::default() }.written();
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new("too-long", &[(0xc0de, 3, 0, data, code)], &[object]) else { return };
    let program = d.m.take(0x130);
    put(program + 0x108, [0xffu8, 0xff, TABLE_A, 0xff]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    let mut ran = |entries: u16| {
        let layout = d.layout(entries, &[], &[], &[]);
        put(program + 0xe8 + 16, layout);
        d.raise(engine::table_bits(2));
        d.write(RESULTS, &[0]);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        assert!(d.rec.piece.1 <= PIECE);
        (d.results(1)[0] != 0, d.count(|c| &c.left_out), d.r.whys.lock().unwrap().values().sum::<u64>())
    };
    assert_eq!(ran(3), (true, 0, 0));
    assert_eq!(ran(MOST_WORDS as u16), (true, 0, 0));
    assert_eq!(ran(MOST_WORDS as u16 + 1), (false, 1, 1));
    assert_eq!(ran(u16::MAX), (false, 2, 2));
    assert_eq!(ran(4), (true, 2, 2));
    d.rec.segment();
    let said = d.gpu.complaints();
    assert!(said.is_empty(), "{said:?}");
}

const PLACES: &str = "
    cbuffer W : register(b0) { uint4 w[1]; };
    struct I { float2 at : POSITION; float4 colour : COLOR; };
    struct O { float4 at : SV_Position; float4 colour : TEXCOORD0; };
    O main(I i) { O o; o.at = float4(i.at, asfloat(w[0].x), 1); o.colour = i.colour; return o; }";
const COLOURS: &str = "
    cbuffer W : register(b0) { uint4 w[1]; };
    float4 main(float4 at : SV_Position, float4 colour : TEXCOORD0) : SV_Target {
        #ifdef QUAD
        if ((w[0].y >> ((uint(at.x) & 1) | (uint(at.y) & 1) << 1) & 1) == 0) discard;
        #endif
        return colour + float4(asfloat(plain_raw(entry(w[0].x, 0), 0)), 0, 0, 0); }";
/// Shows the depth it is tested against.
const SHOWS_DEPTH: &str = "
    Texture2D<float> depth : register(t0, space2);
    float4 main(float4 at : SV_Position, float4 colour : TEXCOORD0) : SV_Target { return float4(depth[uint2(at.xy)].xxx, 1); }";
const READS_PICTURE: &str = "
    Texture2D<float4> picture : register(t0, space2);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) {
        uint4 c = uint4(picture[p] * 255 + 0.5);
        o.Store(4 * (p.y * 8 + p.x), c.x | c.y << 8 | c.z << 16 | c.w << 24); }";
const WRITES_PICTURE: &str = "
    RWTexture2D<unorm float4> picture : register(u0, space2);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) { picture[p] = float4(p.x / 255.0, p.y / 255.0, 0, 1); }";

const RED: u32 = 0xff00_00ff;
const GREEN: u32 = 0xff00_ff00;
const BLUE: u32 = 0xffff_0000;
const MAGENTA: u32 = 0xffff_00ff;

/// A pipeline of the test: the console's topology, the pixel program, whether depth is written (else tested: at least as near as what is
/// there), whether it has bounds.
fn drawing(topology: u32, pixel: u64, writes: bool) -> Object {
    let mut inputs = words(&[2]);
    for (name, rest) in [(&b"POSITION\0"[..], [0, 16, 0, 0, 0, 0]), (b"COLOR\0", [0, 2, 1, 0, 0, 0])] {
        inputs.extend(words(&[name.len() as u32]));
        inputs.extend(name);
        inputs.extend(words(&rest));
    }
    Object {
        programs: vec![(0, 0x51), (1, pixel)],
        parts: vec![
            (10, words(&[3, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0])),
            (12, inputs),
            (14, words(&[topology])),
            (15, words(&[28, 0, 0, 0, 0, 0, 0, 0, 1])),
            (16, words(&[40])),
            (21, words(&[1, u32::from(writes), if writes { 8 } else { 7 }, 0, 0xffff, 1, 1, 1, 8, 1, 1, 1, 8, 1, 0])),
        ],
    }
}

/// Draws of every kind into one picture, read by a dispatch after a barrier of the engine's.
#[test]
fn draws_of_every_kind_make_the_picture_they_should() {
    // (The frame's list names every list that runs meanwhile, other tests' too.)
    let Some(_alone) = Gpu::alone() else { return };
    let _one = crate::render::rr::MEASURES.lock().unwrap_or_else(|e| e.into_inner());
    let quad = format!("#define QUAD\n{FINDS}{COLOURS}");
    let sources = [("vs_6_0", PLACES), ("ps_6_6", &format!("{FINDS}{COLOURS}")), ("ps_6_6", &quad), ("ps_6_0", SHOWS_DEPTH), ("cs_6_0", READS_PICTURE), ("cs_6_0", WRITES_PICTURE)];
    let code: Vec<_> = sources.iter().map_while(|(profile, source)| compiled(profile, source)).collect();
    let Ok([places, colours, masked, shows, picture, writes]) = <[Vec<u8>; 6]>::try_from(code) else { return };
    let table = [0, u32::from(TABLE_A), TABLE, 0];
    let system = [vec![], vec![252, 253], vec![]];
    let a = u32::from(TABLE_A);
    let programs = [
        (0x51, 1, 0, Data { words: vec![[0, u32::from(CONSTANTS), FROM_CONSTANTS, 1]], ..Data::of(VERTEX) }.written(), places),
        (0x52, 2, 0, Data { words: vec![table], roots: system.clone(), ..Data::of(PIXEL) }.written(), colours),
        (0x52, 0, 0, Data { words: vec![table, [1, 0, MASK, 0]], roots: system, ..Data::of(PIXEL) }.written(), masked),
        (0x53, 2, 0, Data { srvs: vec![[0, a, 1, 2]], ..Data::of(PIXEL) }.written(), shows),
        (0x54, 3, 0, Data { srvs: vec![[0, a, 0, 2]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written(), picture),
        (0x55, 3, 0, Data { uavs: vec![[0, a, 1, 2]], ..Data::of(COMPUTE) }.written(), writes),
    ];
    let objects = [
        drawing(19, 0x52, true),
        drawing(32, 0x52, true),
        drawing(3, 0x52, true),
        drawing(3, 0x53, false),
        Object { programs: vec![(5, 0x54)], parts: vec![] },
        Object { programs: vec![(5, 0x55)], parts: vec![] },
    ];
    let Some(mut d) = Desk::new("draws", &programs, &objects) else { return };
    // The engine's records of pipelines: made (its sign), and the API's object.
    let pipelines: Vec<usize> = (1..=4usize)
        .map(|object| {
            let p = d.m.take(0x40);
            put(p + 0x1d, 0x80u8);
            put(p + 0x38, object);
            p
        })
        .collect();
    // Both kinds of programs have one table: constants, a texture or two.
    let of_draws = d.layout(2, &[(4, 1)], &[], &[(1, 0)]);
    let of_dispatches = d.layout(2, &[(6, 0)], &[(2, 1)], &[]);
    let layout = d.m.take(0x90);
    put(layout + 0x30, of_draws);
    put(layout + 0x50, [TABLE_A, 0xff, 0xff, 0xff]);
    put(layout + 0x56, [CONSTANTS, 2]);
    // (Looked up, the pipeline is the one for triangles.)
    put(layout + 0x80, pipelines[2]);
    d.set(at::LAYOUT, layout);
    let compute = [5usize, 6].map(|object| {
        let p = d.m.take(0x130);
        put(p + 0xe8, of_dispatches);
        put(p + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
        put(p + 0x112, [ROOT_UAV, 1]);
        put(p + 0x120, object);
        p
    });
    d.set(Pipe::Compute.values().3, RESULTS);

    // The pictures: what the draws go to, their depth, and one a dispatch writes.
    let shape = |format, flags| [3, 0, 0, 0, 8, 0, 8, 1 | 1 << 16, format, 1, 0, 0, flags, 0u32];
    let [colour, depth, other] = [(28, TARGET), (40, DEPTH), (28, UNORDERED)].map(|(format, flags)| api::plain(shape(format, flags), 0));
    let onto = d.onto(0, colour, false, None);
    let deep = d.onto(0, depth, true, None);
    // Tested only: bit 0 of the third word.
    let tested = d.onto(0, depth, true, Some([40, 3, 1, 0, 0, 0]));
    d.r.views.own(30, colour, &shape(28, TARGET), None, false);
    d.r.views.own(31, depth, &shape(40, DEPTH), Some(&[41, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0]), false);
    d.r.views.own(32, other, &shape(28, UNORDERED), Some(&[28, 4, 0, 0, 0, 0, 0, 0, 0, 0]), true);
    d.r.views.own(33, other, &shape(28, UNORDERED), None, false);
    d.set(at::TARGETS, onto);
    d.set(at::TARGET_COUNT, 1u32);
    d.set(at::DEPTH, deep);
    d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 8.0, 0.0, 1.0]);

    // Vertices: three corners of all of it, four of its left half, a triangle over all of it.
    let places: [[f32; 2]; 10] =
        [[-1.0, 1.0], [-1.0, -1.0], [1.0, 1.0], [-1.0, 1.0], [0.0, 1.0], [0.0, -1.0], [-1.0, -1.0], [-1.0, 1.0], [3.0, 1.0], [-1.0, -3.0]];
    let colours = |n| [f32::from(n < 3), f32::from((3..7).contains(&n)), f32::from(n >= 7), 1.0];
    d.write(HIGH, &places.concat().iter().map(|f| f.to_bits()).collect::<Vec<_>>());
    d.write(HIGH + 0x100, &(0..10).flat_map(colours).map(f32::to_bits).collect::<Vec<_>>());
    d.write(HIGH + 0x400, &[1 << 16, 2, 2 | 3 << 16]);
    d.write(HIGH + 0x500, &[8 << 16 | 7, 9]);
    let buffer = |d: &mut Desk, address: u64, count: u32, stride: u16| {
        let o = d.m.take(0x40);
        put(o + 0x38, address);
        put(o + 8, count);
        // (Some engine buffers have more in the bits above.)
        put(o + 0xc, stride | 0x3000);
        o
    };
    let (of_places, of_colours) = (buffer(&mut d, HIGH, 10, 8), buffer(&mut d, HIGH + 0x80, 288, 1));
    // A place with nothing in it: the engine moves the rest up. The colours begin 128 bytes into their buffer.
    d.set(at::VERTEX, [of_places, 0, of_colours]);
    d.set(at::VERTEX_COUNT, 3u32);
    d.set(at::VERTEX_PLACE, [8u64, 0, 0x80 << 32 | 16]);
    let quads = buffer(&mut d, HIGH + 0x400, 6, 2);
    put(d.r.engine.quad_indices, quads);
    let own = buffer(&mut d, HIGH + 0x500, 3, 2);
    d.set(at::INDEX, own);
    d.arena_words(0x40, &[0f32.to_bits()]);
    d.arena_words(0x80, &[1f32.to_bits()]);
    d.constants(1, ARENA + 0x40, 16);
    d.bind(0, 4, d.record(31));
    let constants = Pipe::Graphics.values().1;
    let rows = |d: &Desk, from: i32, to: i32| d.set(at::SCISSOR, [0, from, 8, to - from]);

    // SAFETY: the context is as the engine leaves it before each draw, and this is its thread.
    unsafe {
        d.set(constants, [0u32, 0.6f32.to_bits()]);
        // All of it red, by three corners; wider than the viewport, as passes leave it that want no scissor.
        d.set(at::SCISSOR, [0i32, 0, 16384, 16384]);
        d.set(at::PIPELINE, pipelines[0]);
        d.set(at::TOPOLOGY, engine::RECTANGLES);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 });
        // The left half green, by four.
        d.set(at::PIPELINE, pipelines[1]);
        d.set(at::TOPOLOGY, engine::QUADS);
        d.rec.draw(Work::Vertices { count: 4, instances: 1, first: 3 });
        // Two rows blue, by indices, with the pipeline looked up.
        d.set(at::PIPELINE, 0usize);
        d.set(at::TOPOLOGY, 4u8);
        d.raise(engine::PIPELINE);
        rows(&d, 0, 2);
        d.rec.draw(Work::Indices { count: 3, instances: 1, first: 0, base: 0 });
        // Two rows with other constants, by arguments of the card's.
        d.write(HIGH + 0x600, &[3, 1, 7, 0]);
        d.constants(1, ARENA + 0x80, 16);
        d.raise(engine::table_bits(0));
        rows(&d, 6, 8);
        d.rec.draw(Work::Indirect { kind: 0, address: HIGH + 0x600 });
        // In two more only the second pixel of each four.
        d.set(at::QUAD_MASK, 0xffff_0000u64);
        rows(&d, 4, 6);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        // None of them: nothing to draw.
        d.set(at::QUAD_MASK, 0u64);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        assert_eq!(d.count(|c| &c.masked), 1);
        d.set(at::QUAD_MASK, u64::MAX);
        // The depth there is out of these bounds: nothing.
        d.set(at::DEPTH_STATE, 1u16);
        d.set(at::DEPTH_BOUNDS, [0.75f32, 1.0]);
        rows(&d, 0, 8);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        d.set(at::DEPTH_STATE, 0u16);
        // The depth on the picture where it is tested against: in the two last columns. (This one and the next are written down.)
        let looks = crate::render::sheet::Programs::new(&d.gpu.device).unwrap();
        listing::begin(&d.gpu.device, &looks).unwrap();
        d.set(at::DEPTH, tested);
        d.set(at::PIPELINE, pipelines[3]);
        d.raise(engine::PIPELINE | engine::TARGETS);
        d.set(at::SCISSOR, [6i32, 0, 2, 8]);
        d.set(constants, [0u32, 0.75f32.to_bits()]);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
        // Farther than what is there: nothing.
        d.set(at::SCISSOR, [0i32, 0, 8, 8]);
        d.set(constants, [0u32, 0.25f32.to_bits()]);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 7 });
    }
    d.rec.tell();
    assert_eq!((d.count(|c| &c.draws), d.count(|c| &c.left_out)), (8, 1), "{}", d.r.line());
    let mut want = [[0u32; 8]; 8];
    for (y, row) in want.iter_mut().enumerate() {
        for (x, p) in row.iter_mut().enumerate() {
            *p = match (x, y) {
                // (0.6 of 255.)
                (6.., _) => 0xff99_9999,
                (_, 0..2) => BLUE,
                (_, 6..) => MAGENTA,
                (_, 4..6) if x & 1 == 1 && y & 1 == 0 => MAGENTA,
                (0..4, _) => GREEN,
                _ => RED,
            };
        }
    }

    // A dispatch reads the picture: the engine says so first, by a record among its barriers.
    let barrier = |d: &mut Desk, object: usize, from: u32, to: u32| {
        let record = d.m.take(64);
        put(record + 0x10, [from, to]);
        put(record + 0x18, object);
        put(record + 0x20, [u32::MAX, 0, 0, 0, 0, 0]);
        let b = engine::GRAPHICS_BLOCK;
        d.set(b + block::GROUPS, [1u32, 1]);
        d.set(b + block::GROUPS + 8, record);
        d.set(b + block::GROUP_COUNT, 1u32);
    };
    let picture = |d: &mut Desk, slot: u32| {
        d.set(at::PROGRAM, compute[0]);
        d.bind(0, 6, d.record(slot));
        d.raise(engine::table_bits(0));
        // SAFETY: as above.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        let all = d.results(64);
        <[[u32; 8]; 8]>::try_from(all.chunks(8).map(|r| r.try_into().unwrap()).collect::<Vec<_>>()).unwrap()
    };
    barrier(&mut d, colour, 2, 6);
    let got = picture(&mut d, 30);
    assert_eq!(got, want, "{got:08x?}");
    // The list's end is written down too: what became of the draws, and what is in the textures behind them.
    let listing = listing::end().unwrap();
    // SAFETY: as above.
    assert!(unsafe { d.rec.aside(&[], |list| listing.resolve(list, &d.gpu.device)) });
    assert_eq!(d.results(1).len(), 1);
    let line = d.r.textures.of(0xb000, &[2, 0, 0, 0, 64, 0, 1, 1 | 1 << 16, 10, 1, 0, 0, UNORDERED, 0]).expect("a texture of one dimension");
    let views: ID3D12DescriptorHeap = unsafe {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default() };
        d.gpu.device.CreateDescriptorHeap(&desc).unwrap()
    };
    let at = unsafe { views.GetCPUDescriptorHandleForHeapStart() };
    assert!(crate::render::sheet::look_at(&d.gpu.device, &line, at).is_none(), "no picture of it");
    let list = listing.text().unwrap();
    println!("{list}");
    let counts: Vec<&str> = list.lines().filter_map(|l| l.split(" COUNTS ").nth(1)).collect();
    assert_eq!(counts, ["vertices 3 groups 0 triangles 1 clipped 1 pixels 16", "vertices 3 groups 0 triangles 1 clipped 1 pixels 0"], "{list}");
    let left = |object: usize| {
        let name = format!(" LEFT tex{}: ", d.r.textures.get(object).unwrap().id);
        list.lines().find_map(|l| l.split(&name).nth(1)).unwrap_or_else(|| panic!("{name}: {list}"))
    };
    assert!(left(colour).starts_with("least [0.0, 0.0, 0.0] greatest [1.0, 1.0, 1.0] mean "), "{list}");
    // First stand the lists in the order they ran in, those of the frame alone: here it is one.
    let ran = list.lines().next().and_then(|l| l.strip_prefix("RAN ")).unwrap();
    assert!(list.lines().skip(1).all(|l| l.starts_with(&format!("{ran}.")) || l.starts_with(&format!("{ran} LEFT "))), "{list}");

    // Another list: the target is one again without a word of the engine's, and what a dispatch wrote is read by the next.
    unsafe {
        d.set(at::DEPTH, deep);
        d.set(at::PIPELINE, pipelines[0]);
        d.set(at::TOPOLOGY, engine::RECTANGLES);
        d.raise(engine::PIPELINE | engine::TARGETS);
        d.set(at::SCISSOR, [0i32, 0, 8, 1]);
        d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 });
        want[0] = [RED; 8];
        barrier(&mut d, colour, 2, 6);
        assert_eq!(picture(&mut d, 30), want);

        // Nothing was done with the other one so far: it takes no memory, and its views show nothing. A barrier for programs that read it
        // changes nothing of that; when some are to write it, it is there, and in the views that were written before.
        assert!(d.r.textures.get(other).is_none() && d.r.textures.get(colour).is_some());
        assert_eq!(picture(&mut d, 33), [[0; 8]; 8]);
        d.rec.first_use(other, [0xffff; 3], false);
        assert!(d.r.textures.get(other).is_none());
        println!("{}", d.r.views.line());
        d.rec.first_use(other, [0xffff; 3], true);
        assert!(d.r.textures.get(other).is_some_and(|t| t.bytes >= 4 * 64));
        println!("{}\n{}", d.r.views.line(), d.r.textures.line());
        d.set(at::PROGRAM, compute[1]);
        d.bind(1, 2, d.record(32));
        d.raise(engine::table_bits(0));
        d.rec.dispatch([1, 1, 1], None);
        barrier(&mut d, other, 3, 6);
        let got = picture(&mut d, 33);
        assert_eq!(got, std::array::from_fn(|y| std::array::from_fn(|x| 0xff00_0000 | (y as u32) << 8 | x as u32)));
    }
    d.rec.segment();
    d.r.frame();
    d.quiet();
}

/// The line of a long wait names the program that reads the texture: of a draw that of the stage whose view it is, and not the first the draw has.
#[test]
fn a_long_wait_names_the_program_of_the_stage_that_reads() {
    use super::super::files_tiles::{self as tiles, tests as painted};
    let sources = [("vs_6_0", PLACES), ("ps_6_0", SHOWS_DEPTH), ("cs_6_0", READS_PICTURE)];
    let code: Vec<_> = sources.iter().map_while(|(profile, source)| compiled(profile, source)).collect();
    let Ok([places, shows, picture]) = <[Vec<u8>; 3]>::try_from(code) else { return };
    let a = u32::from(TABLE_A);
    let programs = [
        (0x51, 1, 0, Data { words: vec![[0, u32::from(CONSTANTS), FROM_CONSTANTS, 1]], ..Data::of(VERTEX) }.written(), places),
        (0x53, 2, 0, Data { srvs: vec![[0, a, 1, 2]], ..Data::of(PIXEL) }.written(), shows),
        (0x54, 3, 0, Data { srvs: vec![[0, a, 0, 2]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written(), picture),
    ];
    let objects = [drawing(3, 0x53, false), Object { programs: vec![(5, 0x54)], parts: vec![] }];
    let Some(mut d) = Desk::new("reader", &programs, &objects) else { return };
    let pipeline = d.m.take(0x40);
    put(pipeline + 0x1d, 0x80u8);
    put(pipeline + 0x38, 1usize);
    let (of_draws, of_dispatches) = (d.layout(2, &[(4, 1)], &[], &[(1, 0)]), d.layout(2, &[(6, 0)], &[], &[]));
    let layout = d.m.take(0x90);
    put(layout + 0x30, of_draws);
    put(layout + 0x50, [TABLE_A, 0xff, 0xff, 0xff]);
    put(layout + 0x56, [CONSTANTS, 2]);
    put(layout + 0x80, pipeline);
    d.set(at::LAYOUT, layout);
    let program = d.m.take(0x130);
    put(program + 0xe8, of_dispatches);
    put(program + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 2usize);
    d.set(Pipe::Compute.values().3, RESULTS);
    let shape = |format, flags| [3, 0, 0, 0, 8, 0, 8, 1 | 1 << 16, format, 1, 0, 0, flags, 0u32];
    let [colour, depth] = [(28, TARGET), (40, DEPTH)].map(|(format, flags)| api::plain(shape(format, flags), 0));
    let (onto, deep) = (d.onto(0, colour, false, None), d.onto(0, depth, true, None));
    d.set(at::TARGETS, onto);
    d.set(at::TARGET_COUNT, 1u32);
    d.set(at::DEPTH, deep);
    d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 8.0, 0.0, 1.0]);
    d.set(at::SCISSOR, [0i32, 0, 8, 8]);
    d.write(HIGH, &[-1f32, 1.0, 3.0, 1.0, -1.0, -3.0].map(f32::to_bits));
    d.write(HIGH + 0x100, &[1f32.to_bits(); 12]);
    let buffer = |d: &mut Desk, address: u64, count: u32, stride: u16| {
        let o = d.m.take(0x40);
        put(o + 0x38, address);
        put(o + 8, count);
        put(o + 0xc, stride | 0x3000);
        o
    };
    let (of_places, of_colours) = (buffer(&mut d, HIGH, 3, 8), buffer(&mut d, HIGH + 0x100, 3, 16));
    d.set(at::VERTEX, [of_places, 0, of_colours]);
    d.set(at::VERTEX_COUNT, 3u32);
    d.set(at::VERTEX_PLACE, [8u64, 0, 16]);
    d.arena_words(0x40, &[0f32.to_bits()]);
    d.constants(1, ARENA + 0x40, 16);
    d.set(Pipe::Graphics.values().1, [0u32, 0.5f32.to_bits()]);
    d.set(at::PIPELINE, pipeline);
    d.set(at::TOPOLOGY, 4u8);
    // A texture of the title's in place 34, too large to be had any other way, which comes only when somebody has waited long enough.
    let key = painted::described(3, 256, 256, 1, 1, 28);
    let (texels, _) = painted::painted(&tiles::layout(&key).expect("a layout"), 3);
    let address = texels.as_ptr() as u64;
    let mut desc = [0; 16];
    (desc[0], desc[1], desc[2], desc[5], desc[10], desc[11]) = (28, 4, 0x1688, 1, address as u32, (address >> 32) as u32);
    d.r.views.describe(34, &Says::Placed { unordered: false, resource: key, desc });
    let record = d.record(34);
    d.bind(0, 4, record);
    d.bind(0, 6, record);
    let files = d.r.views.files.clone();
    let late = |work: &mut dyn FnMut()| {
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(60));
                files.settle();
            });
            work();
        });
        files.said().pop().expect("a line")
    };
    // SAFETY: the context is as the engine leaves it before a draw and a dispatch, and this is its thread.
    let of_a_draw = late(&mut || unsafe { d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 }) });
    assert!(of_a_draw.contains("256x256, format 28, ") && of_a_draw.contains("; pixel program 0000000000000053 reads it; "), "{of_a_draw}");
    files.memory_written(address);
    d.set(at::PROGRAM, program);
    d.raise(engine::table_bits(0));
    // SAFETY: as above.
    let of_a_dispatch = late(&mut || unsafe { d.rec.dispatch([1, 1, 1], None) });
    assert!(of_a_dispatch.contains("; compute program 0000000000000054 reads it; "), "{of_a_dispatch}");
    d.rec.tell();
    assert_eq!((d.count(|c| &c.draws), d.count(|c| &c.left_out), files.said().len()), (1, 0, 2), "{}", d.r.line());
    d.rec.end();
    d.quiet();
}

/// What the steps of [`meshes`] leave: the picture, how many lists they took, and after which of them a mesh pipeline was in place.
struct Meshes {
    picture: Vec<u32>,
    lists: usize,
    barriers: u64,
    stays: Vec<bool>,
}

/// A recorder in front of mesh draws into one target, and what the engine says before a program reads that. `told`: see [`AtOnce::told`].
fn before_meshes(name: &str, hash: u64, told: Option<ID3D12GraphicsCommandList7>) -> Option<(Desk, usize)> {
    const MESHES: &str = "
        cbuffer W : register(b0) { uint4 w[1]; };
        struct O { float4 at : SV_Position; };
        [outputtopology(\"triangle\")] [numthreads(1, 1, 1)] void main(out vertices O v[3], out indices uint3 t[1]) {
            SetMeshOutputCounts(3, 1);
            for (uint n = 0; n < 3; ++n) v[n].at = float4(n == 1 ? 3 : -1, n == 2 ? 3 : -1, 0, 1);
            t[0] = uint3(0, 1, 2);
        }";
    const COLOUR: &str = "cbuffer W : register(b0) { uint4 w[1]; }; float4 main() : SV_Target { return float4(w[0].x / 255.0, 0, 0, 1); }";
    let code: Vec<_> = [("ms_6_5", MESHES), ("ps_6_0", COLOUR), ("cs_6_0", READS_PICTURE)].iter().map_while(|(profile, source)| compiled(profile, source)).collect();
    let Ok([mesh, colour, picture]) = <[Vec<u8>; 3]>::try_from(code) else { return None };
    let (a, constant) = (u32::from(TABLE_A), [0, u32::from(CONSTANTS), FROM_CONSTANTS, 0]);
    let programs = [
        (hash, 4, 0, Data { words: vec![constant], ..Data::of(MESH) }.written(), mesh),
        (0x62, 2, 0, Data { words: vec![constant], ..Data::of(PIXEL) }.written(), colour),
        (0x54, 3, 0, Data { srvs: vec![[0, a, 0, 2]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written(), picture),
    ];
    let mut parts = drawing(3, 0x62, false).parts;
    parts.retain(|(kind, _)| !matches!(kind, 12 | 14 | 16 | 21));
    let objects = [Object { programs: vec![(7, hash), (1, 0x62)], parts }, Object { programs: vec![(5, 0x54)], parts: vec![] }];
    let mut d = Desk::with(Gpu::get()?, name, &programs, &objects, false, told)?;
    let pipeline = d.m.take(0x40);
    put(pipeline + 0x1d, 0x80u8);
    put(pipeline + 0x38, 1usize);
    let layout = d.m.take(0x90);
    put(layout + 0x30, d.layout(0, &[], &[], &[]));
    put(layout + 0x50, [0xffu8; 4]);
    put(layout + 0x56, [CONSTANTS, 2]);
    d.set(at::LAYOUT, layout);
    let of_dispatches = d.layout(1, &[(6, 0)], &[], &[]);
    let program = d.m.take(0x130);
    put(program + 0xe8, of_dispatches);
    put(program + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 2usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    let shape = [3, 0, 0, 0, 8, 0, 8, 1 | 1 << 16, 28, 1, 0, 0, TARGET, 0u32];
    let target = api::plain(shape, 0);
    let onto = d.onto(0, target, false, None);
    d.r.views.own(30, target, &shape, None, false);
    d.set(at::TARGETS, onto);
    d.set(at::TARGET_COUNT, 1u32);
    d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 8.0, 0.0, 1.0]);
    d.set(at::PIPELINE, pipeline);
    d.bind(0, 6, d.record(30));
    // The engine says so before a program reads the target.
    let record = d.m.take(64);
    put(record + 0x10, [2u32, 6]);
    put(record + 0x18, target);
    put(record + 0x20, [u32::MAX, 0, 0, 0, 0, 0]);
    Some((d, record))
}

/// The next mesh draw is of this row.
fn of_row(d: &mut Desk, y: i32) {
    d.set(at::SCISSOR, [0i32, y, 8, 1]);
    d.set(Pipe::Graphics.values().1, [10 * (y as u32 + 1), 0]);
}

/// Mesh draws of a row each with a dispatch, copied bytes and a wait between them, eight rows in all, and then so many `more` of the last.
/// `cut`: how long a list gets ([`list_cut`]); as it is by itself without.
fn meshes(name: &str, hash: u64, cut: Option<u32>, more: usize) -> Option<Meshes> {
    let (mut d, record) = before_meshes(name, hash, None)?;
    (d.rec.cut, d.rec.work_cut) = cut.map_or((d.rec.cut, d.rec.work_cut), |cut| (cut, cut));
    let reads = |d: &mut Desk| {
        let b = engine::GRAPHICS_BLOCK;
        d.set(b + block::GROUPS, [1u32, 1]);
        d.set(b + block::GROUPS + 8, record);
        d.set(b + block::GROUP_COUNT, 1u32);
        d.raise(engine::table_bits(0));
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
    };
    let mut stays = Vec::new();
    // SAFETY: the context is as the engine leaves it before each call, and this is its thread.
    unsafe {
        for row in 0..8 + more as i32 {
            of_row(&mut d, row.min(7));
            d.rec.draw(Work::Groups { count: 1 });
            stays.push(d.rec.mesh);
            match row {
                // A dispatch that reads what is there so far, bytes copied, and a wait alone.
                2 => reads(&mut d),
                4 => assert!(d.rec.begin() && d.rec.copy_bytes(HIGH + 0x40, HIGH, 16).is_ok()),
                5 => d.rec.tracker.memory(),
                _ => continue,
            }
            stays.push(d.rec.mesh);
        }
    }
    reads(&mut d);
    let picture = d.results(64);
    d.rec.segment();
    d.rec.tell();
    assert_eq!((d.count(|c| &c.draws), d.count(|c| &c.left_out)), (8 + more as u64, 0), "{}", d.r.line());
    d.quiet();
    let lists = d.ran.lock().unwrap().tokens.len();
    Some(Meshes { picture, lists, barriers: d.count(|c| &c.barriers), stays })
}

fn rows_of_meshes() -> Vec<u32> {
    (0..64).map(|n| 0xff00_0000 | 10 * (n / 8 + 1)).collect()
}

/// On Intel's cards no mesh pipeline is in place when something else is recorded; on others all is as it was. The picture is the same.
#[test]
fn a_mesh_pipeline_does_not_stay_behind_its_draws_on_intels_cards() {
    use super::super::card::{Intel, TEST_INTEL};
    let Some(usual) = meshes("meshes", 0x61, None, 0) else { return };
    assert_eq!((&usual.picture, usual.lists), (&rows_of_meshes(), 1));
    assert!(usual.stays.iter().all(|stays| !stays), "nothing is kept of it on another card");
    for card in [Intel::First, Intel::Other] {
        TEST_INTEL.set(Some(card));
        let spared = meshes("meshes-rest", 0x61, None, 0);
        TEST_INTEL.set(None);
        let spared = spared.expect("as before");
        assert_eq!((spared.picture, spared.lists), (usual.picture.clone(), 1), "{card:?}");
        // (Behind each draw; not behind the dispatch and the copy. What only waits comes with the next draw.)
        assert_eq!(spared.stays, [true, true, true, false, true, true, false, true, true, true, true], "{card:?}");
    }
}

/// What a list is told around three mesh draws of one pipeline, the first thing in it, the second behind a wait.
fn order_of_meshes(name: &str) -> Option<Vec<&'static str>> {
    use super::super::stood;
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let (mut d, _) = before_meshes(name, 0x61, Some(list))?;
    of_row(&mut d, 0);
    // SAFETY: the context is as the engine leaves it before a draw, and this is its thread; the list only writes down what it is told.
    unsafe {
        assert!(d.rec.begin());
        stood::tests::as_if_marked(d.rec.open.as_mut().expect("a list"), 0x1000);
        for waits in [false, true, false] {
            if waits {
                d.rec.tracker.memory();
            }
            d.rec.draw(Work::Groups { count: 1 });
        }
        d.rec.end();
    }
    d.rec.tell();
    assert_eq!((d.count(|c| &c.draws), d.count(|c| &c.left_out)), (3, 0), "{}", d.r.line());
    let kinds = |said: &String| {
        let kind = ["targets", "state", "marks", "mesh", "close"].into_iter().find(|kind| said.starts_with(kind));
        // (A group of barriers of textures among them: layouts change.)
        kind.or_else(|| said.starts_with("barriers").then_some(if said.contains("D3D12_BARRIER_TYPE(1)") { "wait, layouts" } else { "wait" }))
    };
    Some(all.lock().unwrap().iter().filter_map(kinds).collect())
}

/// Where a mesh pipeline stands to the barriers in front of its draw: on an RX 7000 behind them, also those a list begins with, the change of its targets'
/// layouts among them, and it stays there. On Intel's cards a plain one takes its place behind the draw as well. On every other card it stands in front of them,
/// and under Wine on an RX 7000 too: that is for AMD's own driver ([`mesh_rest`]).
#[test]
fn a_mesh_pipeline_is_set_behind_the_barriers_of_its_draw_on_an_rx_7000() {
    use super::super::card::{Intel, Radeon, TEST_INTEL, TEST_RADEON};
    let Some(_alone) = Gpu::alone() else { return };
    let end = ["wait, layouts", "marks", "close"];
    let before = [&["targets", "state", "wait, layouts", "marks", "mesh"][..], &["wait", "mesh", "mesh"], &end].concat();
    let behind = [&["targets", "wait, layouts", "marks", "state", "mesh"][..], &["wait", "mesh", "mesh"], &end].concat();
    let alone = [&["targets", "wait, layouts", "marks", "state", "mesh", "state"][..], &["wait", "state", "mesh", "mesh", "state"], &end].concat();
    let Some(usual) = order_of_meshes("order") else { return };
    assert_eq!(usual, before, "another maker's card");
    let rx_7000 = if crate::panels::on_wine() { &before } else { &behind };
    for (card, want) in [(Radeon::Rdna2, &before), (Radeon::Rdna3, rx_7000), (Radeon::Later, &before)] {
        TEST_RADEON.set(Some(card));
        let order = order_of_meshes("order-amd");
        TEST_RADEON.set(None);
        assert_eq!(order.as_ref(), Some(want), "{card:?}");
    }
    TEST_INTEL.set(Some(Intel::Other));
    let order = order_of_meshes("order-intel");
    TEST_INTEL.set(None);
    assert_eq!(order, Some(alone), "one of Intel's");
}

/// The picture is the same with the pipeline behind the barriers, and so is their number; no plain pipeline is there to take its place.
#[test]
fn an_rx_7000_draws_the_same_with_its_mesh_pipelines_behind_the_barriers() {
    use super::super::card::{Radeon, TEST_RADEON};
    let Some(usual) = meshes("meshes", 0x61, None, 0) else { return };
    TEST_RADEON.set(Some(Radeon::Rdna3));
    let behind = meshes("meshes-behind", 0x61, None, 0);
    TEST_RADEON.set(None);
    let behind = behind.expect("as before");
    assert_eq!((&behind.picture, behind.lists, behind.barriers), (&rows_of_meshes(), 1, usual.barriers));
    assert!(behind.stays.iter().all(|stays| !stays), "nothing has to take its place");
}

/// Direct3D says what a card does with up to 65,535 groups. A mesh draw of more is cut to that, and the log says so.
#[test]
fn a_mesh_draw_of_more_groups_than_a_card_may_be_given_is_cut_and_said() {
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some((mut d, _)) = before_meshes("groups", 0x61, Some(list)) else { return };
    of_row(&mut d, 0);
    // SAFETY: as above.
    unsafe {
        for count in [1, 65_534, 65_535] {
            d.rec.draw(Work::Groups { count });
        }
        assert!(d.r.whys.lock().unwrap().is_empty(), "{}", d.r.line());
        for count in [65_536, u32::MAX] {
            d.rec.draw(Work::Groups { count });
        }
        d.rec.end();
    }
    let drawn: Vec<String> = all.lock().unwrap().iter().filter(|said| said.starts_with("mesh")).cloned().collect();
    assert_eq!(drawn, [1, 65_534, 65_535, 65_535, 65_535].map(|count| format!("mesh {count} 1 1")));
    let whys: Vec<(String, u64)> = d.r.whys.lock().unwrap().iter().map(|(why, n)| (why.clone(), *n)).collect();
    assert_eq!(whys, [("a mesh draw of more than 65,535 groups is cut to that".to_owned(), 2)]);
}

/// A long list goes on in the next one, in the same order and in front of the same list of the engine's; nothing of the picture is another.
#[test]
fn a_long_list_is_cut_on_intels_newer_cards() {
    use super::super::card::{Intel, TEST_INTEL};
    assert_eq!([None, Some(Intel::First), Some(Intel::Other)].map(|card| list_cut_for(None, card)), [0, 0, 256]);
    assert_eq!([None, Some(Intel::Other)].map(|card| [list_cut_for(Some(0), card), list_cut_for(Some(64), card)]), [[0, 64]; 2]);
    // (Our own loops over structures and copies are cut on all of Intel's.)
    assert_eq!([None, Some(Intel::First), Some(Intel::Other)].map(|card| work_cut_for(None, card)), [0, 256, 256]);
    assert_eq!([0, 64].map(|asked| work_cut_for(Some(asked), Some(Intel::First))), [0, 64]);
    const MORE: usize = 100;
    let Some(whole) = meshes("whole", 0x61, None, MORE) else { return };
    assert_eq!((&whole.picture, whole.lists), (&rows_of_meshes(), 1), "on another card nothing is cut");
    TEST_INTEL.set(Some(Intel::Other));
    let cut = meshes("cut", 0x61, None, MORE);
    TEST_INTEL.set(None);
    let cut = cut.expect("as before");
    assert_eq!(cut.picture, whole.picture);
    // (108 mesh draws of four and most with a pipeline of twelve less four, as each puts its own in place behind a barrier; sixteen or fewer in a list.)
    assert!((3..=9).contains(&cut.lists), "{} lists", cut.lists);
    assert_eq!(meshes("short", 0x61, Some(24), 0).expect("as before").picture, whole.picture);
}

/// The plants a car throws up in a field wait for each other on an RX 7000, and on no other card; other mesh draws wait nowhere.
#[test]
fn plants_thrown_up_are_drawn_one_after_the_other_on_an_rx_7000() {
    use super::super::card::{Radeon, TEST_RADEON};
    const PLANTS: u64 = 0xb092_3317_5cb8_6373;
    let Some(usual) = meshes("plants", PLANTS, None, 0) else { return };
    for (card, hash, more) in [(Radeon::Rdna3, PLANTS, true), (Radeon::Rdna3, 0x61, false), (Radeon::Rdna2, PLANTS, false), (Radeon::Later, PLANTS, false)] {
        TEST_RADEON.set(Some(card));
        let drawn = meshes("plants-in-turn", hash, None, 0);
        TEST_RADEON.set(None);
        let drawn = drawn.expect("as before");
        assert_eq!(drawn.picture, usual.picture);
        // (Eight draws. In front of the first, the ones behind the dispatch, the copy and the wait there is a barrier in any case.)
        assert_eq!(drawn.barriers - usual.barriers, if more { 4 } else { 0 }, "{card:?} {hash:x}");
    }
}

/// The engine's objects of textures and buffers.
impl Desk {
    fn texture(&mut self, format: u8, flags: u32, mips: u8, rows: bool, address: u64) -> (usize, usize, [u32; 14]) {
        let shape = [3, 0, 0, 0, 8, 0, 8, 1 | u32::from(mips) << 16, u32::from(format), 1, 0, 0, flags, 0u32];
        let api = if rows { api::buffer(address, 65536) } else { api::plain(shape, address) };
        let o = self.m.take(0x90);
        put(o + 0xe, if rows { 0x100u16 } else { 0 });
        put(o + 0x10, 0x980 | if rows { 1u16 << 3 } else { 0 });
        put(o + 0x12, 1u16);
        put(o + 0x20, api);
        put(o + 0x38, [8u16, 8, 1]);
        put(o + 0x3e, [1u8, format]);
        put(o + 0x42, mips);
        (o, api, shape)
    }
    /// A view of such an object to draw into it, as the engine's device writes it.
    fn onto(&mut self, texture: usize, object: usize, depth: bool, words: Option<[u32; 6]>) -> usize {
        let (record, v) = (self.m.take(128), self.m.take(0x28));
        // SAFETY: the room there is for one.
        unsafe { super::super::targets::write(record as u64, depth, object, words.as_ref()) };
        put(v + 8, texture);
        put(v + 0x20, record);
        v
    }
    fn bytes_object(&mut self, address: u64, count: u32, stride: u16) -> usize {
        let api = api::buffer(address, 65536);
        let o = self.m.take(0x40);
        // (Its bytes begin 16 behind the resource's.)
        put(o + 0x10, 0x40u16);
        put(o + 0x14, 16u32);
        put(o + 8, count);
        put(o + 0xc, stride);
        put(o + 0x20, api);
        put(o + 0x38, address + 16);
        o
    }
    /// One end of a copy: its object (or bytes of the processor's), the two words behind it, its box and subresource.
    fn end(&mut self, kind: i32, object: usize, words: [u64; 2], area: [u32; 6], part: u32) -> usize {
        let e = self.m.take(0x40);
        put(e, kind);
        put(e + 8, object);
        put(e + 0x10, words);
        put(e + 0x20, area);
        put(e + 0x38, part);
        e
    }
    fn copy(&mut self, to: usize, from: usize) {
        // SAFETY: ends as the engine describes them; the context's thread.
        unsafe { self.rec.copy(to, from) };
    }
    fn memory(&mut self, address: u64, count: usize) -> Vec<u32> {
        self.rec.end();
        let (buffer, at) = self.r.space.place(address).expect("memory");
        self.gpu.read_buffer(buffer, at, 4 * count as u64).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }
}

/// Clears, copies of every kind and queries.
#[test]
fn clears_copies_and_queries_do_what_the_engine_asks() {
    let sources = [("vs_6_0", PLACES.to_owned()), ("ps_6_6", format!("{FINDS}{COLOURS}")), ("cs_6_0", READS_PICTURE.to_owned())];
    let code: Vec<_> = sources.iter().map_while(|(profile, source)| compiled(profile, source)).collect();
    let Ok([places, colours, picture]) = <[Vec<u8>; 3]>::try_from(code) else { return };
    let a = u32::from(TABLE_A);
    let programs = [
        (0x51, 1, 0, Data { words: vec![[0, u32::from(CONSTANTS), FROM_CONSTANTS, 1]], ..Data::of(VERTEX) }.written(), places),
        (0x52, 2, 0, Data { words: vec![[0, a, TABLE, 0]], roots: [vec![], vec![252, 253], vec![]], ..Data::of(PIXEL) }.written(), colours),
        (0x54, 3, 0, Data { srvs: vec![[0, a, 0, 2]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written(), picture),
    ];
    // (Tested against the depth, which has a stencil here.)
    let mut tested = drawing(19, 0x52, false);
    tested.parts.iter_mut().filter(|p| p.0 == 16).for_each(|p| p.1 = words(&[20]));
    let objects = [tested, Object { programs: vec![(5, 0x54)], parts: vec![] }];
    let Some(mut d) = Desk::new("copies", &programs, &objects) else { return };
    const FAR: u64 = 0x7_0000_0000;
    d.r.space.hold(FAR, 6 << 20).expect("memory");

    let (colour, colour_api, colour_shape) = d.texture(28, TARGET, 1, false, 0);
    let (depth, depth_api, _) = d.texture(20, DEPTH, 1, false, 0);
    let (other, other_api, other_shape) = d.texture(28, 0, 2, false, 0x9_0000_0000);
    let (rows, ..) = d.texture(28, 0, 2, true, FAR + 65536);
    // The values the engine keeps for clears: the third of its tracker.
    let tracker = d.m.take(0x200);
    put(tracker + 0x80, 2u16);
    put(tracker + 0x84 + 0xc0, [0.2f32, 0.4, 0.6, 1.0]);
    let of_depth = d.m.take(0x200);
    put(of_depth + 0x84, 0.5f32);
    put(of_depth + 0x88, 7u8);
    let trackers = d.m.of([tracker, of_depth]);
    put(d.r.engine.trackers, trackers);
    put(depth + 0x12, 2u16);
    let (onto, deep) = (d.onto(colour, colour_api, false, None), d.onto(depth, depth_api, true, None));
    // (A view through which both planes are only tested.)
    let kept = d.onto(depth, depth_api, true, Some([20, 3, 3, 0, 0, 0]));
    d.set(at::TARGETS, [onto, 0]);
    d.set(at::TARGET_COUNT, 2u32);
    d.set(at::DEPTH, deep);
    // SAFETY: the context's thread, as all below.
    unsafe { d.rec.clear(3, true, true) };
    assert_eq!(d.count(|c| &c.clears), 1);
    // Through that one nothing is cleared: neither the depth nor the stencil the draws below are tested against.
    put(of_depth + 0x84, 1f32);
    put(of_depth + 0x88, 1u8);
    d.set(at::DEPTH, kept);
    d.raise(engine::TARGETS);
    // SAFETY: as above.
    unsafe { d.rec.clear(0, true, true) };
    assert_eq!((d.count(|c| &c.clears), d.count(|c| &c.kept)), (2, 1));
    d.set(at::DEPTH, deep);
    d.raise(engine::TARGETS);

    // The answers of the draws in front of and behind that depth, by a query object of the engine's: its answers' buffer, its heap, its
    // count and kind (how many pixels), its places with three of them in use.
    let q = d.m.take(0x70);
    let answers = api::buffer(FAR, 65536);
    let used = d.m.take(0x38);
    put(used + 0x30, 3u32);
    put(q + 8, 16u32);
    put(q + 0x40, used);
    put(q + 0x58, 0x77usize);
    put(q + 0x60, answers);
    let made = d.m.take(0x40);
    put(made + 0x1d, 0x80u8);
    put(made + 0x38, 1usize);
    let of_draws = d.layout(1, &[], &[], &[(1, 0)]);
    let layout = d.m.take(0x90);
    put(layout + 0x30, of_draws);
    put(layout + 0x50, [TABLE_A, 0xff, 0xff, 0xff]);
    put(layout + 0x56, [CONSTANTS, 2]);
    d.set(at::LAYOUT, layout);
    d.set(at::PIPELINE, made);
    d.set(at::TOPOLOGY, engine::RECTANGLES);
    d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 8.0, 0.0, 1.0]);
    d.set(at::TARGET_COUNT, 1u32);
    d.write(HIGH, &[-1f32, 1.0, -1.0, -1.0, 1.0, 1.0].map(f32::to_bits));
    let corners = d.m.take(0x40);
    put(corners + 0x38, HIGH);
    put(corners + 8, 48u32);
    put(corners + 0xc, 1u16);
    d.set(at::VERTEX, [corners, corners]);
    d.set(at::VERTEX_COUNT, 2u32);
    d.set(at::VERTEX_PLACE, [8u64, 0]);
    d.arena_words(0x40, &[0]);
    d.constants(1, ARENA + 0x40, 16);
    // SAFETY: as above.
    unsafe {
        for (i, z, rows) in [(0, 0.6f32, 8), (1, 0.4, 8), (2, 0.7, 3)] {
            d.set(Pipe::Graphics.values().1, [0u32, z.to_bits()]);
            d.set(at::SCISSOR, [0i32, 0, 8, rows]);
            d.rec.begin_query(q, i);
            d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 });
            d.rec.end_query(q, i);
            assert_eq!(get::<u32>(d.ctx + at::SEGMENT_ROOM), i + 100);
        }
        d.rec.resolve_queries(q);
    }
    assert_eq!(d.memory(FAR, 6), [24, 0, 0, 0, 64, 0], "{}", d.r.line());

    // Rows of the processor's into the target, all of it and a part.
    let first: Vec<u32> = (0..64).map(|i| 0xff00_0000 | i).collect();
    let from = d.end(1, first.as_ptr() as usize, [0, 32], [0; 6], 0);
    let to = d.end(0, colour, [0; 2], [0, 0, 0, 8, 8, 1], 0);
    d.copy(to, from);
    let patch = [0xff00_0001u32, 0xff00_0002, 0xff00_0003, 0xff00_0004];
    let (to, from) = (d.end(0, colour, [0; 2], [6, 2, 0, 8, 4, 1], 0), d.end(1, patch.as_ptr() as usize, [0, 8], [0; 6], 0));
    d.copy(to, from);
    let mut want = first.clone();
    (want[22], want[23], want[30], want[31]) = (patch[0], patch[1], patch[2], patch[3]);

    // One level of it into a texture of the files' kind (ours from then on), and a part of that beside.
    let (to, from) = (d.end(0, other, [0; 2], [0; 6], 0), d.end(0, colour, [0; 2], [0; 6], 0));
    d.copy(to, from);
    let (to, from) = (d.end(0, other, [0; 2], [1, 5, 0, 0, 0, 0], 0), d.end(0, colour, [0; 2], [4, 1, 0, 8, 3, 1], 0));
    d.copy(to, from);
    let mut there = want.clone();
    (0..2).for_each(|y| (0..4).for_each(|x| there[(5 + y) * 8 + 1 + x] = want[(1 + y) * 8 + 4 + x]));
    // Its second level from rows, then all of its levels into rows.
    let small: Vec<u32> = (0..16).map(|i| 0xff77_0000 | i).collect();
    let (to, from) = (d.end(0, other, [0; 2], [0, 0, 0, 4, 4, 1], 1), d.end(1, small.as_ptr() as usize, [0, 16], [0; 6], 0));
    d.copy(to, from);
    let (to, from) = (d.end(0, rows, [0; 2], [0; 6], u32::MAX), d.end(0, other, [0; 2], [0; 6], u32::MAX));
    d.copy(to, from);
    let said = d.memory(FAR + 65536, 2048);
    let read = |from: usize, side: usize| -> Vec<u32> { (0..side).flat_map(|y| said[from + 64 * y..from + 64 * y + side].to_vec()).collect() };
    assert_eq!(read(0, 8), there);
    assert_eq!(read(1024, 4), small);
    // From rows into the target; a program reads it there and in the other one.
    let (to, from) = (d.end(0, colour, [0; 2], [0; 6], 0), d.end(0, rows, [0; 2], [0; 6], 0));
    d.copy(to, from);
    d.r.views.own(40, colour_api, &colour_shape, None, false);
    d.r.views.own(41, other_api, &other_shape, None, false);
    let of_dispatches = d.layout(1, &[(6, 0)], &[], &[]);
    let p = d.m.take(0x130);
    put(p + 0xe8, of_dispatches);
    put(p + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
    put(p + 0x112, [ROOT_UAV, 1]);
    put(p + 0x120, 2usize);
    d.set(at::PROGRAM, p);
    d.set(Pipe::Compute.values().3, RESULTS);
    for slot in [40, 41] {
        d.bind(0, 6, d.record(slot));
        d.raise(engine::table_bits(0));
        // SAFETY: as above.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
        assert_eq!(d.results(64), there, "slot {slot}");
    }
    // Between two textures alike, whole.
    let (twin, twin_api, twin_shape) = d.texture(28, TARGET, 1, false, 0);
    let (to, from) = (d.end(0, twin, [0; 2], [0; 6], u32::MAX), d.end(0, colour, [0; 2], [0; 6], u32::MAX));
    d.copy(to, from);
    d.r.views.own(42, twin_api, &twin_shape, None, false);
    d.bind(0, 6, d.record(42));
    d.raise(engine::table_bits(0));
    // SAFETY: as above.
    unsafe { d.rec.dispatch([1, 1, 1], None) };
    assert_eq!(d.results(64), there);

    // Bytes: of the processor's, few and many; between buffers, as many as said and as many as both have; one item of the engine's.
    let many: Vec<u32> = (0..5u32 << 18).map(|i| i.wrapping_mul(0x9e37_79b9)).collect();
    let (one, two) = (d.bytes_object(FAR + (1 << 17), 1 << 20, 4), d.bytes_object(HIGH + 0x1000, 8, 4));
    let (to, from) = (d.end(0, one, [0; 2], [0; 6], 0), d.end(1, many.as_ptr() as usize, [many.len() as u64 * 4, 0], [0; 6], 0));
    d.copy(to, from);
    let (to, from) = (d.end(0, one, [4, 0], [0; 6], 0), d.end(1, patch.as_ptr() as usize, [16, 0], [0; 6], 0));
    d.copy(to, from);
    let mut there = many.clone();
    there[1..5].copy_from_slice(&patch);
    assert!(d.memory(FAR + (1 << 17) + 16, many.len()) == there, "many bytes");
    for (words, bytes, count) in [([8u64, 0u64], [16u64, u64::MAX], 6), ([0, 0], [400, 8], 2)] {
        let (to, from) = (d.end(0, two, words, [0; 6], 0), d.end(0, one, bytes, [0; 6], 0));
        d.copy(to, from);
        let (to, from) = (HIGH + 0x1010 + words[0], (bytes[0] / 4) as usize);
        assert_eq!(d.memory(to, count), there[from..from + count]);
    }
    let item = d.m.take(0x58);
    put(item + 0x24, 12u32);
    put(item + 0x30, one);
    put(item + 0x50, RESULTS + 0x100);
    // SAFETY: as above.
    unsafe { d.rec.copy_item(item) };
    assert_eq!(d.memory(RESULTS + 0x100, 3), there[..3]);
    (0..=8).for_each(|_| d.r.frame());
    assert_eq!(d.count(|c| &c.copies), 13, "{}", d.r.line());
    d.rec.segment();
    d.quiet();
}

/// A vertex buffer where nobody has put any memory: the draw is told of one with nothing in it, in its place among the others, and not of so many bytes
/// from address 0 on.
#[test]
fn a_vertex_buffer_without_memory_has_no_bytes() {
    let Some(mut d) = Desk::new("nowhere", &[], &[]) else { return };
    let of = |d: &mut Desk, address: u64| d.bytes_object(address, 10, 12);
    let (good, lost) = (of(&mut d, HIGH), of(&mut d, super::super::space::SPAN));
    d.set(at::VERTEX, [good, lost, good]);
    d.set(at::VERTEX_COUNT, 3u32);
    d.set(at::VERTEX_PLACE, [12u64, 12, 0x18 << 32 | 12]);
    // SAFETY: the context is the test's own, and this is its thread. Nothing is drawn with what is set.
    unsafe {
        assert!(d.rec.begin());
        let list = d.rec.list();
        d.rec.vertex_buffers(&list);
        // (With none bound the list keeps the ones it has, and so do the books.)
        d.set(at::VERTEX_COUNT, 0u32);
        d.rec.vertex_buffers(&list);
    }
    let views: Vec<_> = d.rec.vertices.iter().map(|v| (v.BufferLocation, v.SizeInBytes, v.StrideInBytes)).collect();
    // (16: `Desk::bytes_object` makes objects whose bytes begin that far behind their resource.)
    let at = d.r.space.va(HIGH + 16);
    assert!(at != 0);
    assert_eq!(views, [(at, 120, 12), (0, 0, 0), (at + 0x18, 96, 12)]);
    assert_eq!(d.r.whys.lock().unwrap().get("a vertex buffer without memory"), Some(&1));
}

/// Frames of a loading screen go by while another thread fills a list: what that may read stays until the card is through with it.
#[test]
fn what_is_given_back_waits_for_lists_that_are_older() {
    let Some(d) = Desk::new("older", &[], &[]) else { return };
    const FAR: u64 = 0x7_0000_0000;
    const BYTES: u64 = 1 << 16;
    let r = &d.r;
    r.space.hold(FAR, BYTES).expect("memory");
    let open = r.lists.open(false).expect("a list");
    r.space.let_go(FAR, BYTES);
    let before = r.ends.all();
    (0..40).for_each(|_| r.frame());
    assert!(r.space.backed(FAR, BYTES), "memory went while there was a list that may read it");
    assert_eq!(r.ends.all(), before + 40);
    r.lists.waste(open);
    (0..8).for_each(|_| r.frame());
    assert!(!r.space.backed(FAR, BYTES), "it never goes");
    d.quiet();
}

/// The engine copies into a texture that came with a file: what it does not copy into stays. One it only copies out of stays the file's.
#[test]
fn a_texture_of_the_files_keeps_what_is_not_copied_over() {
    use super::super::handles::Loaded;
    let Some(mut d) = Desk::new("taken", &[], &[]) else { return };
    let files = d.r.views.files.clone();
    let port = files.clone();
    const FAR: u64 = 0x7_0000_0000;
    d.r.space.hold(FAR, 1 << 20).expect("memory");
    // (Row by row, as the title's own memory has it: 64 texels of four bytes and what fills a row of 256.)
    let shape = [3, 0, 0, 0, 8, 0, 8, 1 | 1 << 16, 28, 1, 0, 1, 0, 0u32];
    let texels: Vec<u32> = (0..64 * 8).map(|i| if i % 64 < 8 { 0xff00_0000 | i } else { 0 }).collect();
    let handle = port.hand_out_loaded(&Loaded { desc: shape, memory: texels.as_ptr() as usize, size: 4 * texels.len() as u64, row_prefix_len: 64 });
    files.settle();
    // (The engine's object at that name does not say how it lies in memory.)
    let (object, api, _) = d.texture(28, 0, 1, false, handle);
    let mut desc = [0u32; 16];
    (desc[0], desc[1], desc[2], desc[5], desc[10], desc[11]) = (28, 4, 0x1688, 1, handle as u32, (handle >> 32) as u32);
    d.r.views.describe(60, &Says::Placed { unordered: false, resource: shape, desc });
    let before = d.r.views.shown(60).expect("the file's");

    let (rows, ..) = d.texture(28, 0, 1, true, FAR);
    let into_rows = |d: &mut Desk| {
        let (to, from) = (d.end(0, rows, [0; 2], [0; 6], 0), d.end(0, object, [0; 2], [0; 6], 0));
        d.copy(to, from);
        let said = d.memory(FAR, 512);
        (0..8).flat_map(|y| said[64 * y..64 * y + 8].to_vec()).collect::<Vec<u32>>()
    };
    let mut want: Vec<u32> = (0..8).flat_map(|y| texels[64 * y..64 * y + 8].to_vec()).collect();
    assert_eq!(into_rows(&mut d), want);
    assert!(d.r.textures.get(api).is_none() && d.r.views.shown(60) == Some(before));

    let patch = [1u32, 2, 3, 4];
    let (to, from) = (d.end(0, object, [0; 2], [2, 3, 0, 4, 5, 1], 0), d.end(1, patch.as_ptr() as usize, [0, 8], [0; 6], 0));
    d.copy(to, from);
    (want[26], want[27], want[34], want[35]) = (1, 2, 3, 4);
    assert_eq!(into_rows(&mut d), want);
    // (Views of the handle find it by that from now on.)
    assert_eq!((d.r.textures.get(api).is_some(), d.r.textures.copied_at(handle)), (true, Some(api)));
    d.rec.segment();
    d.quiet();
}

/// What the card writes into a texture that the title lays out in plain rows is in the title's memory when the list has run, where its processor
/// reads it; so is a level of any texture for an item of the engine's.
#[test]
fn the_titles_processor_finds_what_the_card_wrote() {
    use windows::Win32::System::Memory::*;
    let Some(mut d) = Desk::new("in place", &[], &[]) else { return };
    // SAFETY: memory of our own, given back below.
    let own = unsafe { VirtualAlloc(None, 4 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
    assert_ne!(own, 0);
    // Eight rows of eight texels, so many bytes apart.
    let rows = |at: u64, pitch: u64| -> Vec<u32> {
        // SAFETY: inside that memory.
        (0..64).map(|i| unsafe { ((at + i / 8 * pitch + i % 8 * 4) as *const u32).read_volatile() }).collect()
    };
    let place = own + (1 << 20);
    let (plain, _, mut shape) = d.texture(28, TARGET, 1, false, place);
    shape[11] = 0x100;
    let api = api::plain(shape, place);
    put(plain + 0x20, api);
    let (other, ..) = d.texture(28, TARGET, 2, false, 0x9_0000_0000);
    let copied = |d: &Desk| d.r.textures.counts.rows.load(Relaxed);
    // The frame's end, on the context's thread.
    let frame = |d: &mut Desk| {
        // SAFETY: as above.
        unsafe { d.rec.rows_in_place() };
        d.rec.end();
    };
    // A buffer of the card's lay there and is gone, but its memory is not yet.
    assert_eq!(d.r.space.hold(place, 64), Ok(false), "nothing was shown there before");
    d.r.space.let_go(place, 64);
    // Cleared.
    let tracker = d.m.take(0x200);
    put(tracker + 0x84, [0f32, 1.0, 0.0, 1.0]);
    let trackers = d.m.of([tracker]);
    put(d.r.engine.trackers, trackers);
    let onto = d.onto(plain, api, false, None);
    d.set(at::TARGETS, [onto, 0]);
    d.set(at::TARGET_COUNT, 1u32);
    // SAFETY: the context's thread, as all below.
    unsafe { d.rec.clear(1, false, false) };
    d.rec.end();
    assert_eq!(copied(&d), 0, "it goes there at the frame's end");
    frame(&mut d);
    assert_eq!(copied(&d), 0, "the card has memory of its own there");
    // (Nobody writes the texture again: it goes there as soon as it can.)
    for _ in 0..8 {
        d.r.space.frame();
        frame(&mut d);
    }
    assert_eq!((rows(place, 256), copied(&d)), (vec![0xff00_ff00; 64], 1), "{}", d.r.line());
    // Copied into.
    let first: Vec<u32> = (0..64).map(|i| 0xff00_0000 | i).collect();
    let (to, from) = (d.end(0, plain, [0; 2], [0, 0, 0, 8, 8, 1], 0), d.end(1, first.as_ptr() as usize, [0, 32], [0; 6], 0));
    // (Twice in two lists: once is enough for both.)
    d.copy(to, from);
    d.rec.end();
    d.copy(to, from);
    frame(&mut d);
    assert_eq!((rows(place, 256), copied(&d)), (first.clone(), 2));
    // Only read: nothing is carried.
    let (to, from) = (d.end(0, other, [0; 2], [0; 6], 0), d.end(0, plain, [0; 2], [0; 6], 0));
    d.copy(to, from);
    frame(&mut d);
    assert_eq!(copied(&d), 2);
    // An item over a texture in tiles: its second level, four by four, in rows of 512 bytes. (What it had before stays the title's.)
    let small: Vec<u32> = (0..16).map(|i| 0xff77_0000 | i).collect();
    let (to, from) = (d.end(0, other, [0; 2], [0, 0, 0, 4, 4, 1], 1), d.end(1, small.as_ptr() as usize, [0, 16], [0; 6], 0));
    d.copy(to, from);
    let (item, block) = (d.m.take(0x60), own + (2 << 20) + 16);
    put(item + 0x18, block.next_multiple_of(512));
    put(item + 0x24, 2048u32);
    put(item + 0x30, other);
    put(item + 0x40, [1u32, 0]);
    put(item + 0x50, block);
    put(item + 0x58, 512u32);
    // SAFETY: as above.
    unsafe { d.rec.copy_item(item) };
    d.rec.end();
    let read = rows(block.next_multiple_of(512), 512);
    assert_eq!((0..4).flat_map(|y| read[8 * y..8 * y + 4].to_vec()).collect::<Vec<_>>(), small);
    assert_eq!(copied(&d), 3);
    // One nothing was drawn into so far leaves what is there.
    let (never, ..) = d.texture(28, TARGET, 1, false, 0x9_1000_0000);
    put(item + 0x30, never);
    put(item + 0x40, [0u32, 0]);
    // SAFETY: as above.
    unsafe { d.rec.copy_item(item) };
    d.rec.end();
    assert_eq!((rows(block.next_multiple_of(512), 512), copied(&d)), (read, 3));
    // A buffer of the card's in the same 64 KiB as those rows lies in the title's memory, for as long as the engine has the texture.
    let beside = place + (12 << 10);
    assert_eq!(d.r.space.hold(beside, 64), Ok(false));
    d.r.space.let_go(beside, 64);
    d.r.textures.let_go(api, place);
    assert_eq!(d.r.space.hold(beside, 64), Ok(true));
    d.rec.segment();
    d.quiet();
    drop(d);
    // SAFETY: our own allocation, which nothing uses any more.
    unsafe { VirtualFree(own as *mut _, 0, MEM_RELEASE) }.expect("freed");
}

/// The phone's photo is an item of the engine's. Where targets rest packed (AMD's cards), its level alone is unpacked for the copy, and packed again.
#[test]
fn a_photo_is_unpacked_before_the_processor_reads_it() {
    use windows::Win32::System::Memory::*;
    for near in [false, true] {
        let mut card = super::super::layouts::tests::Follower::new();
        let Some(gpu) = Gpu::get() else { return };
        let Some(mut d) = Desk::with(gpu, "a photo", &[], &[], near, Some(card.list.clone())) else { return };
        // SAFETY: memory of our own, given back below.
        let own = unsafe { VirtualAlloc(None, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
        assert_ne!(own, 0);
        let (photo, api, shape) = d.texture(28, TARGET, 2, false, 0x9_0000_0000);
        let t = d.r.textures.of(api, &shape).expect("a target");
        assert_eq!(t.near, near);
        card.has_new("photo", &t);
        let item = d.m.take(0x60);
        put(item + 0x18, (own + 16).next_multiple_of(512));
        put(item + 0x24, 2048u32);
        put(item + 0x30, photo);
        put(item + 0x40, [1u32, 0]);
        put(item + 0x50, own + 16);
        put(item + 0x58, 512u32);
        // SAFETY: the context's thread, a list that only writes down what it is told, and an item as the engine's.
        unsafe { d.rec.copy_item(item) };
        d.rec.end();
        assert_eq!(d.r.textures.counts.rows.load(Relaxed), 1, "{}", d.r.line());
        card.follow();
        assert_eq!(card.wrong, Vec::<String>::new(), "near: {near}");
        let [packed, open] = [D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON, D3D12_BARRIER_LAYOUT_COMMON].map(|l| l.0 as u64);
        assert_eq!(card.lies("photo"), [if near { packed } else { open }; 2]);
        let turns = |calls: &[String]| {
            let (level, opens, closes) = ("photo [[1, 1], [0, 1], [0, 1]]", format!("/{packed:x} -> "), format!("/{open:x}"));
            calls.iter().filter(|c| c.contains(level)).map(|c| c.contains(&opens) && c.ends_with(&closes)).collect::<Vec<_>>()
        };
        let once = if near { vec![true, false] } else { Vec::new() };
        assert_eq!(turns(&card.calls), once, "near: {near}: {:?}", card.calls);

        // And where the engine copies the level into a texture of rows.
        const FAR: u64 = 0x7_0000_0000;
        d.r.space.hold(FAR, 1 << 20).expect("memory");
        card.calls.clear();
        // SAFETY: the context's thread, as above.
        assert!(unsafe { d.rec.begin() });
        let (rows, ..) = d.texture(28, 0, 2, true, FAR);
        let (to, from) = (d.end(0, rows, [0; 2], [0; 6], 1), d.end(0, photo, [0; 2], [0; 6], 1));
        d.copy(to, from);
        d.rec.end();
        card.follow();
        assert_eq!((card.wrong.len(), turns(&card.calls)), (0, once), "near: {near}: {:?}", card.calls);
        assert_eq!(card.lies("photo"), [if near { packed } else { open }; 2]);
        d.quiet();
        drop(d);
        // SAFETY: our own allocation, which nothing uses any more.
        unsafe { VirtualFree(own as *mut _, 0, MEM_RELEASE) }.expect("freed");
    }
}

/// As the photo: an old picture that leaves a full card for the PC's memory is unpacked for the way.
#[test]
fn an_old_picture_is_unpacked_before_it_leaves_the_card() {
    use super::super::{asleep::Beds, card, stale};
    for near in [false, true] {
        let mut follows = super::super::layouts::tests::Follower::new();
        let Some(gpu) = Gpu::get() else { return };
        let Some(mut d) = Desk::with(gpu, "asleep, unpacked", &[], &[], near, Some(follows.list.clone())) else { return };
        let shape = |width: u32, height: u32| [3, 0, 0, 0, width, 0, height, 1 | 1 << 16, 87, 1, 0, 0, TARGET, 0];
        let now = 10 * stale::OLD;
        let frame: Vec<_> = (0..8).map(|n| d.r.textures.of(0xa000 + n, &shape(1280, 720)).expect("a texture")).collect();
        frame.iter().for_each(|t| t.used.was(now));
        let old = d.r.textures.of(0xb000, &shape(2560, 1440)).expect("a texture");
        follows.has_new("old", &old);
        old.used.was(now - stale::OLD);
        card::TEST_SHORT.set(Some((true, 8 << 30)));
        // SAFETY: the test's context, with nothing open; all that is copied lives on.
        unsafe { Beds::default().frame_at(&mut d.rec, now) };
        card::TEST_SHORT.set(None);
        follows.follow();
        assert_eq!(follows.wrong, Vec::<String>::new(), "near: {near}");
        assert_eq!(follows.calls.iter().filter(|c| c.contains("old all")).count(), if near { 2 } else { 0 }, "near: {near}: {:?}", follows.calls);
        assert_eq!(old.used.last(), now - stale::OLD, "it is only read");
        d.quiet();
    }
}

#[path = "device_tests.rs"]
mod device;

#[path = "hooks_tests.rs"]
mod hooks;

#[path = "sheet_tests.rs"]
mod sheet;

#[path = "structures_tests.rs"]
mod structures;

#[path = "estimate_tests.rs"]
mod estimate;
#[path = "smooth_hook_tests.rs"]
mod smooth;

/// The rows of a texture that `LEONIDA_NATIVE_RENDER_ROWS_ASKED` leaves are copied neither at the frame's end nor by a list that puts them in place
/// itself; they are again once the game asks for its processor's view; and what is said of an object goes when it is freed or made anew.
#[test]
fn rows_that_are_left_are_not_copied_until_the_game_asks() {
    use super::super::resources::Hears;
    use super::super::rows_asked::tests as asked;
    use windows::Win32::System::Memory::*;
    let Some(mut d) = Desk::new("rows asked", &[], &[]) else { return };
    // SAFETY: memory of our own, which stays.
    let place = unsafe { VirtualAlloc(None, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
    assert_ne!(place, 0);
    let (_, _, mut shape) = d.texture(28, TARGET, 1, false, place);
    shape[11] = 0x100;
    let api = api::plain(shape, place);
    let t = d.r.textures.of(api, &shape).expect("a texture");
    assert!(t.in_place.is_some());
    // (Another in the same memory, written before.)
    let api_before = api::plain(shape, place);
    let before = d.r.textures.of(api_before, &shape).expect("a texture");
    asked::arm();
    asked::mark(api, place);
    asked::mark(api_before, place);
    let copied = |d: &Desk| d.r.textures.counts.rows.load(Relaxed);

    // The frame's end: nothing to do, so no list is begun.
    d.r.textures.wrote(vec![before, t.clone()]);
    // SAFETY: the context's thread, as all below.
    unsafe { d.rec.rows_in_place() };
    assert!(d.rec.open.is_none());
    assert_eq!(copied(&d), 0);
    // A list that puts them in place itself (an asynchronous one does at its end).
    // SAFETY: as above.
    assert!(unsafe { d.rec.begin() });
    let list = d.rec.list();
    d.rec.put_in_place(&list, &t);
    d.rec.end();
    assert_eq!(copied(&d), 0);
    // The game asks for the view of either: the one written last is put among those the next frame's end carries, before what was written since,
    // which may lie in the same memory, and not twice.
    assert!(d.r.textures.written().is_empty());
    let (_, _, mut later) = d.texture(28, TARGET, 1, false, place + (128 << 10));
    later[11] = 0x100;
    let since = d.r.textures.of(api::plain(later, place + (128 << 10)), &later).expect("a texture");
    d.r.textures.wrote(vec![since.clone()]);
    asked::asked_for(&d.r.textures, api_before, place);
    d.r.textures.wrote_before(t.clone());
    let order: Vec<_> = d.r.textures.written().iter().map(|t| t.id).collect();
    assert_eq!(order, [t.id, since.id]);
    d.r.textures.wrote(vec![t.clone()]);
    // SAFETY: as above.
    unsafe { d.rec.rows_in_place() };
    d.rec.end();
    assert_eq!(copied(&d), 1, "{}", d.r.line());

    // Freed, or another made at its place.
    let other = api::plain(shape, place + (64 << 10));
    asked::mark(other, place + (64 << 10));
    d.r.views.gone(other, place + (64 << 10), true);
    assert!(!asked::marked(other));
    asked::mark(other, place + (64 << 10));
    d.r.views.made(other, place + (64 << 10), true);
    assert!(!asked::marked(other));
}

/// What the reference costs that a call to [`Recorder::list`] took: with and without.
#[test]
#[ignore = "takes its time, for its numbers"]
fn what_a_list_costs_that_is_counted() {
    let Some(mut d) = Desk::new("counted", &[], &[]) else { return };
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    for round in 0..3 {
        for counted in [true, false] {
            d.rec.counts_lists = counted;
            let began = std::time::Instant::now();
            for _ in 0..1_000_000 {
                std::hint::black_box(&*d.rec.list());
            }
            println!("{round}: counted {counted}: {:.1} ns", began.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

/// What a dispatch costs that has all it needs already, with the constants of its program looked up again and kept.
#[test]
#[ignore = "takes its time, for its numbers"]
fn what_constants_cost_that_are_looked_up_again() {
    let code = "cbuffer A : register(b128, space1) { uint4 a; }; cbuffer B : register(b129, space1) { uint4 b; }; RWByteAddressBuffer o : register(u4, space1);
        [numthreads(1, 1, 1)] void main() { o.Store(0, a.x + b.x); }";
    let Some(code) = compiled("cs_6_6", code) else { return };
    let data = Data {
        stage: COMPUTE,
        roots: [vec![128, 129], vec![], vec![ROOT_UAV]],
        cbvs: vec![[128, u32::from(TABLE_A), 0], [129, u32::from(TABLE_A), 1]],
        ..Data::default()
    };
    let object = Object { programs: vec![(5, 0xc0de)], parts: vec![] };
    let Some(mut d) = Desk::new("constants kept", &[(0xc0de, 3, 0, data.written(), code)], &[object]) else { return };
    let table = d.layout(2, &[], &[], &[(1, 0), (2, 1)]);
    let program = d.m.take(0x130);
    [0xffu8, 0xff, TABLE_A, 0xff].iter().enumerate().for_each(|(i, s)| put(program + 0x108 + i, *s));
    put(program + 0xe8 + 16, table);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.set(Pipe::Compute.values().3, RESULTS);
    // (One where the card takes it, one between two multiples of 256.)
    d.constants(1, ARENA + 0x100, 16);
    d.constants(2, ARENA + 0x250, 16);
    for round in 0..3 {
        for kept in [false, true] {
            d.rec.keeps_constants = kept;
            // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
            unsafe { d.rec.dispatch([1, 1, 1], None) };
            let began = std::time::Instant::now();
            for _ in 0..20_000 {
                // SAFETY: as above.
                unsafe { d.rec.dispatch([1, 1, 1], None) };
            }
            println!("{round}: kept {kept}: {:.0} ns a dispatch", began.elapsed().as_secs_f64() * 1e9 / 20_000.0);
            d.rec.end();
        }
    }
}

/// A stream of calls as the game makes them, made up by the numbers its log has: a material's table of lasting records that is another one for six calls of ten,
/// a table of the call's own with constants and views of buffers in memory of the frame, programs that take turns every few calls, half of them with a run of
/// 15 views. (A call here: what a mesh and a pixel program want together, as the finished programs have it on the average.)
struct Stream {
    d: Desk,
    /// What the engine writes into its context before each call, and the bits it raises.
    calls: Vec<(Vec<(usize, usize)>, u64)>,
    /// What a program that reads all of it finds ([`EVERYTHING`]).
    finds: Vec<[u32; 14]>,
}

/// A program that reads whatever such a call binds, and writes it where the call's number says.
const EVERYTHING: &str = "
    cbuffer W : register(b0) { uint4 w[2]; };
    cbuffer A : register(b128, space1) { uint4 a; };
    cbuffer B : register(b129, space1) { uint4 b; };
    ByteAddressBuffer r0 : register(t128, space1);
    ByteAddressBuffer r1 : register(t129, space1);
    ByteAddressBuffer r2 : register(t130, space1);
    Buffer<float4> t0 : register(t0, space2);
    Buffer<float4> t1 : register(t1, space2);
    Buffer<float4> t2 : register(t2, space2);
    RWByteAddressBuffer o : register(u4, space1);
    uint shift(uint n) { return (w[1].x >> 2 * n & 3) * 4; }
    uint typed(uint word) { Buffer<float4> v = ResourceDescriptorHeap[word & 0xfffffff]; return asuint(v[0].x); }
#ifdef RUN
    Buffer<float4> run[15] : register(t3, space2);
#endif
    [numthreads(1, 1, 1)] void main() {
        uint at = w[0].x % 1024 * 64, sum = 0;
#ifdef RUN
        [unroll] for (uint i = 0; i < 15; i++) sum = sum * 31 + asuint(run[i][0].x);
#endif
        o.Store4(at, uint4(a.x, b.x, r0.Load(shift(0)), r1.Load(shift(1))));
        o.Store4(at + 16, uint4(r2.Load(shift(2)), asuint(t0[0].x), asuint(t1[0].x), asuint(t2[0].x)));
        o.Store4(at + 32, uint4(sum, raw(entry(w[0].z, 16), 0), raw(entry(w[0].w, 2), 0), typed(entry(w[0].z, 3))));
        o.Store2(at + 48, uint2(typed(entry(w[0].w, 4)), raw(entry(w[0].w, 0), 0)));
    }";

impl Stream {
    const PROGRAMS: usize = 256;
    const MATERIALS: usize = 3000;
    /// Entries of the material's table, and of the call's own.
    const LASTING: u32 = 17;
    const OWN: u32 = 5;

    /// `code`: of the program of this number.
    fn new(code: impl Fn(usize) -> Vec<u8>) -> Option<Stream> {
        let (a, b) = (u32::from(TABLE_A), u32::from(TABLE_B));
        let data = |k: usize| {
            let constants = u32::from(CONSTANTS);
            let mut srvs = vec![[0, b, 4, 10], [1, a, 0, 10], [2, a, 1, 10]];
            if k % 2 == 0 {
                // (The last of them is the call's own, now and then.)
                srvs.extend((3..17).map(|n| [n, a, n - 1, 10]));
                srvs.push(if k % 16 == 0 { [17, b, 4, 10] } else { [17, a, 2, 10] });
            }
            Data {
                stage: COMPUTE,
                words: vec![
                    [0, constants, FROM_CONSTANTS, 0],
                    [1, constants, FROM_CONSTANTS, 1],
                    [2, a, TABLE, 0],
                    [3, b, TABLE, 0],
                    [4, 0, SHIFTS, 0],
                    [5, constants, FROM_CONSTANTS, 2],
                ],
                roots: [vec![128, 129], vec![128, 129, 130, 252, 253], vec![ROOT_UAV]],
                cbvs: vec![[128, b, 0], [129, b, 1]],
                raw_srvs: vec![[128, b, 2, 0], [129, b, 3, 0], [130, a, 16, 0]],
                bundle: if k % 2 == 0 { 15 } else { 0 },
                srvs,
                flags: (k % 4 / 2) as u32,
                ..Data::default()
            }
        };
        let hash = |k: usize| 0xc0de + k as u64;
        let programs: Vec<_> = (0..Self::PROGRAMS).map(|k| (hash(k), 3, 0, data(k).written(), code(k))).collect();
        let objects: Vec<_> = (0..Self::PROGRAMS).map(|k| Object { programs: vec![(5, hash(k))], parts: vec![] }).collect();
        let mut d = Desk::new("stream", &programs, &objects)?;
        let mut seed = 0x9e37_79b9u64;
        let mut random = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        // The engine's objects lie about in its memory, and so do the records.
        let object = |d: &mut Desk, field: usize, record: usize| {
            let at = d.m.take(0x40);
            put(at + field, record);
            at
        };
        let numbers = |address: u64, count: u32| [2u32, 1, 0x1688, 0, (address / 16) as u32, 0, count, 0, 0, 0];
        let whole = Name::of(api::buffer(HIGH, 1 << 16));
        // Every word there is says where it lies.
        let there = |address: u64| if address >= HIGH { (address - HIGH) / 4 + 1 } else { (address - ARENA) / 4 + 100_001 } as f32;
        d.write(HIGH, &(0..12 << 10).map(|i| there(HIGH + 4 * i).to_bits()).collect::<Vec<_>>());
        d.arena_words(0, &(0..1 << 18).map(|i| there(ARENA + 4 * i).to_bits()).collect::<Vec<_>>());
        let lasting: Vec<(usize, u32)> = (0..Self::MATERIALS * 6)
            .map(|k| k * 7927 % (Self::MATERIALS * 6))
            .map(|k| {
                let place = (17 * k + random(17)) as u32;
                let (at, more) = (16 * random(3000) as u64, 4 * random(4) as u64);
                let raw = [39u32, 1, 0x1688, 0, ((at + more) / 4) as u32, 0, 16, 0, 1, 0];
                let (at, desc) = if k % 6 == 5 { (at + more, &raw) } else { (at, &numbers(at, 8)) };
                put(d.record(place), super::super::records::of_object(false, whole, Some(desc), place).expect("a record"));
                // SAFETY: the record just written.
                unsafe { d.r.views.record(place, d.record(place) as u64) };
                let record = d.record(place);
                (object(&mut d, engine::VIEW_RECORD, record), there(HIGH + at).to_bits())
            })
            .collect();
        // (Some of what a material shows, others show too.)
        let shows: Vec<[usize; Self::LASTING as usize]> = (0..Self::MATERIALS)
            .map(|of| std::array::from_fn(|e| if e == 16 { of * 6 + 5 } else if e < 6 { of * 6 + e % 5 } else { random(Self::MATERIALS) * 6 + e % 5 }))
            .collect();
        let (shader, constant) = (3usize, 3usize);
        let lines: Vec<(u32, u32)> = (0..Self::LASTING).map(|e| (shader as u32 + 2 * e, e)).collect();
        let table_a = d.layout(Self::LASTING as u16, &lines, &[], &[]);
        let own_views = [60u32, 62, 64];
        let table_b = d.layout(Self::OWN as u16, &[(own_views[0], 2), (own_views[1], 3), (own_views[2], 4)], &[], &[(constant as u32, 0), (constant as u32 + 1, 1)]);
        let programs: Vec<usize> = (0..Self::PROGRAMS)
            .map(|k| {
                let program = d.m.take(0x130);
                put(program + 0x108, [0xffu8, 0xff, TABLE_A, TABLE_B]);
                put(program + 0xe8 + 16, table_a);
                put(program + 0xe8 + 24, table_b);
                put(program + 0x10e, [CONSTANTS, 4]);
                put(program + 0x112, [ROOT_UAV, 1]);
                put(program + 0x120, k + 1);
                program
            })
            .collect();
        d.set(Pipe::Compute.values().3, RESULTS);
        let arena = Name::of(api::buffer(ARENA, 1 << 20));
        let (mut calls, mut finds) = (Vec::new(), Vec::new());
        let (mut program, mut material, mut own) = (0, [0u32; Self::LASTING as usize], [0u32; Self::OWN as usize]);
        for n in 0..8192usize {
            let (mut puts, mut bits) = (Vec::new(), engine::table_bits(3));
            if n == 0 || random(4) == 0 {
                program = random(Self::PROGRAMS);
            }
            puts.push((at::PROGRAM, programs[program]));
            if n == 0 || random(10) < 6 {
                bits |= engine::table_bits(2);
                // (As a pass has them: a few, again and again.)
                let of = (n / 512 * 64 + random(64)) % Self::MATERIALS;
                for e in 0..Self::LASTING as usize {
                    let k = shows[of][e];
                    puts.push((at::SHADER + 8 * (shader + 2 * e), lasting[k].0));
                    material[e] = lasting[k].1;
                }
            }
            // What is made for the call: constants on 256 bytes, bytes in the frame's memory, and numbers that need a slot of their own for one call of two.
            let place = |k: usize| 256 * (((n * 5 + k) % 4000) as u64);
            for k in 0..2 {
                own[k] = there(ARENA + place(k)).to_bits();
                let record = d.m.of(constant_record(ARENA + place(k), 208));
                puts.push((at::CONSTANT + 8 * (constant + k), object(&mut d, engine::CONSTANT_RECORD, record)));
            }
            for (k, slot) in own_views.iter().enumerate() {
                let desc = if k < 2 { [39u32, 1, 0x1688, 0, (place(2 + k) / 4) as u32, 0, 32, 0, 1, 0] } else { numbers(place(4), 8) };
                if k == 2 && n != 0 && random(2) == 0 {
                    continue;
                }
                own[2 + k] = there(ARENA + place(2 + k)).to_bits();
                let record = d.m.of(super::super::records::of_object(false, arena, Some(&desc), super::super::records::NOWHERE).expect("a record"));
                puts.push((at::SHADER + 8 * *slot as usize, object(&mut d, engine::VIEW_RECORD, record)));
            }
            puts.push((Pipe::Compute.values().1, n));
            calls.push((puts, bits));
            let run = material[2..16].iter().chain([if program % 16 == 0 { &own[4] } else { &material[2] }]).fold(0u32, |sum, v| sum.wrapping_mul(31).wrapping_add(*v));
            let run = if program % 2 == 0 { run } else { 0 };
            finds.push([own[0], own[1], own[2], own[3], material[16], own[4], material[0], material[1], run, material[16], own[2], material[3], own[4], own[0]]);
        }
        d.write(HIGH + 0xf000, &[1, 1, 1]);
        Some(Stream { d, calls, finds })
    }

    /// The engine sets call `n` up.
    fn set(&self, n: usize) {
        let (puts, bits) = &self.calls[n % self.calls.len()];
        puts.iter().for_each(|&(place, value)| self.d.set(place, value));
        self.d.raise(*bits);
    }

    /// The list goes nowhere, and a frame ends.
    fn over(&mut self) {
        self.d.rec.worked = false;
        self.d.rec.end();
        self.d.r.frame();
    }
}

/// This thread on one of the processor's fast cores, before most others.
fn on_a_fast_core() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
    // (What kind of core this runs on: 0x40 is a fast one, where there are two kinds.)
    let kind = || std::arch::x86_64::__cpuid_count(0x1a, 0).eax >> 24;
    // SAFETY: this thread's own settings.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        for core in (2..64).step_by(2) {
            if SetThreadAffinityMask(GetCurrentThread(), 1 << core) != 0 && matches!(kind(), 0 | 0x40) {
                return println!("on processor {core}, of kind {:#x}", kind());
            }
        }
    }
    println!("no fast core is to be had");
}

fn middle(mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    all[all.len() / 2]
}

/// Every call of the stream reads what the engine had bound for it: its own views and those that last, alone, in runs and by the tables' words.
#[test]
fn a_stream_of_calls_reads_what_was_bound_for_each() {
    let codes: Option<Vec<Vec<u8>>> = (0..4)
        .map(|k| {
            let (run, raw) = (if k % 2 == 0 { "#define RUN" } else { "" }, if k / 2 == 1 { "packed_raw" } else { "plain_raw" });
            compiled("cs_6_6", &format!("{run}\n#define raw {raw}\n{FINDS}{EVERYTHING}"))
        })
        .collect();
    let Some(mut s) = codes.and_then(|codes| Stream::new(|k| codes[k % 4].clone())) else { return };
    for round in 0..8 {
        for n in 0..1024 {
            s.set(1024 * round + n);
            // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
            unsafe { s.d.rec.dispatch([1, 1, 1], None) };
        }
        let found = s.d.results(1024 * 16);
        for (n, found) in found.chunks(16).enumerate() {
            assert_eq!(found[..14], s.finds[1024 * round + n], "call {n} of round {round}");
        }
        s.d.r.frame();
    }
    println!("{}", s.d.r.line());
    s.d.rec.segment();
    s.d.quiet();
}

/// What a call of such a stream costs, all of it and by its parts, in nanoseconds: the middle of many rounds.
#[test]
#[ignore = "takes its time, for its numbers"]
fn what_a_stream_of_draws_costs() {
    const ROUND: usize = 512;
    let Some(code) = compiled("cs_6_6", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.Store(0, 0); }") else { return };
    let Some(mut s) = Stream::new(|_| code.clone()) else { return };
    on_a_fast_core();
    let rounds: usize = std::env::var("LEONIDA_TEST_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
    let (mut whole, mut parts) = (Vec::new(), vec![Vec::new(); 8]);
    // SAFETY: the processor's clock.
    let now = || unsafe {
        // (Behind all that came before it.)
        std::arch::x86_64::_mm_lfence();
        std::arch::x86_64::_rdtsc()
    };
    let (since, ticks) = (Instant::now(), now());
    let mut kinds = HashMap::new();
    for round in 0..rounds {
        // SAFETY (all below): the context is as the engine leaves it before a dispatch, and this is its thread.
        assert!(unsafe { s.d.rec.begin() });
        let mut spent = 0;
        for n in 0..ROUND {
            s.set(round * ROUND + n);
            let began = now();
            unsafe { s.d.rec.dispatch([0; 3], Some(HIGH + 0xf000)) };
            spent += now() - began;
        }
        whole.push(spent as f64 / ROUND as f64);
        s.over();
        // The same calls by their parts: a stage that wants only one kind of thing, one after the other.
        assert!(unsafe { s.d.rec.begin() });
        let mut spent = [0u64; 8];
        for n in 0..ROUND {
            s.set(round * ROUND + n);
            let mut last = now();
            let part = |spent: &mut u64, last: &mut u64| {
                *spent += now() - *last;
                *last = now();
            };
            part(&mut spent[7], &mut last);
            unsafe {
                let rec = &mut s.d.rec;
                let pipe = Pipe::Compute;
                assert!(rec.begin());
                let (bits, _) = rec.raised(pipe);
                rec.note_tables(1, bits);
                rec.barriers();
                let program: usize = peek(rec.ctx + at::PROGRAM);
                let made = rec.program_of(get::<usize>(program + 0x120)).and_then(|p| rec.r.programs.ready(p, false)).expect("a program");
                let made = &*std::ptr::from_ref(made);
                part(&mut spent[0], &mut last);
                let roots = pipe.roots(rec.ctx).expect("a layout");
                (0..4).for_each(|i| rec.table(pipe, 1, i, &roots));
                part(&mut spent[1], &mut last);
                let list = rec.list();
                let whole = &made.plan.stages[0];
                // (The pipeline is put in place, with nothing to bind.)
                if rec.state != made.state().expect("made").as_raw() as usize {
                    rec.state = made.state().expect("made").as_raw() as usize;
                    made.set(&list);
                }
                let signature = made.signature.as_ref().expect("made");
                if rec.sets[1].signature != signature.as_raw() as usize {
                    rec.sets[1].anew(signature.as_raw() as usize);
                    list.SetComputeRootSignature(signature);
                }
                part(&mut spent[2], &mut last);
                let kinds = kinds.entry(std::ptr::from_ref(made) as usize).or_insert_with(|| by_kinds(whole));
                last = now();
                for (k, only) in kinds.iter().enumerate() {
                    rec.stage(&list, pipe, 1, &roots, &made.plan, 0, only, 0);
                    part(&mut spent[3 + k], &mut last);
                }
                rec.worked = true;
            }
        }
        for (all, spent) in parts.iter_mut().zip(spent) {
            all.push(spent as f64 / ROUND as f64);
        }
        s.over();
    }
    let per = since.elapsed().as_nanos() as f64 / (now() - ticks) as f64;
    let ns = |all: &mut Vec<f64>| middle(std::mem::take(all)) * per;
    let empty = ns(&mut parts[7]);
    let named = ["begin, program", "tables", "pipeline", "raw and constants", "runs", "words"];
    let parts: Vec<String> = named.iter().zip(&mut parts).map(|(name, all)| format!("{name} {:.0}", ns(all) - empty)).collect();
    let best = whole.iter().copied().fold(f64::MAX, f64::min) * per - empty;
    println!("a call {:.0} ns, at the best {best:.0}; by parts: {} (the clock itself {empty:.0})", ns(&mut whole) - empty, parts.join(", "));
    println!("{}", s.d.r.line());
    s.d.rec.segment();
    assert!(s.d.r.whys.lock().unwrap().is_empty(), "{}", s.d.r.line());
}

/// The stage with nothing but its constants and raw views, with nothing but its runs, and with nothing but its words.
fn by_kinds(whole: &StagePlan) -> [StagePlan; 3] {
    let none = StagePlan { words: None, cbvs: Vec::new(), raw_srvs: Vec::new(), root_srvs: Vec::new(), root_uavs: Vec::new(), srvs: Vec::new(), uavs: Vec::new(), samplers: Vec::new(), ..whole.clone() };
    let mut kinds = [
        StagePlan { cbvs: whole.cbvs.clone(), raw_srvs: whole.raw_srvs.clone(), root_uavs: whole.root_uavs.clone(), ..none.clone() },
        StagePlan { srvs: whole.srvs.clone(), uavs: whole.uavs.clone(), ..none.clone() },
        StagePlan { words: whole.words.clone(), ..none },
    ];
    kinds.iter_mut().for_each(StagePlan::arrange);
    kinds
}

/// What the driver takes for the root constants of a call by how many of them are set, and for a table, a view and a pipeline.
#[test]
#[ignore = "takes its time, for its numbers"]
fn what_the_driver_takes_for_each_setting() {
    let Some(code) = compiled("cs_6_6", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.Store(0, 0); }") else { return };
    let Some(mut s) = Stream::new(|_| code.clone()) else { return };
    on_a_fast_core();
    // SAFETY: the context's thread; settings of the root signature in place, each of its parameter's kind.
    unsafe {
        s.set(0);
        s.d.rec.dispatch([0; 3], Some(HIGH + 0xf000));
        let list = s.d.rec.list();
        let program: usize = peek(s.d.rec.ctx + at::PROGRAM);
        let made = s.d.rec.program_of(get::<usize>(program + 0x120)).and_then(|p| s.d.r.programs.ready(p, false)).expect("a program");
        let plan = &made.plan.stages[0];
        let (words, view, table) = (plan.asks.words_at.into(), plan.cbvs[0].param, plan.srvs[0].param);
        let va = s.d.r.nothing.va;
        for round in 0..3 {
            let time = |what: &str, f: &dyn Fn(u32)| {
                let began = Instant::now();
                (0..20_000).for_each(f);
                println!("{round}: {what}: {:.1} ns", began.elapsed().as_nanos() as f64 / 2e4);
            };
            for (n, from) in [(8, 0), (4, 0), (2, 2), (1, 0)] {
                time(&format!("{n} root constants"), &|i| list.SetComputeRoot32BitConstants(words, n, [i; 8].as_ptr().cast(), from));
            }
            time("a root view", &|i| list.SetComputeRootConstantBufferView(view, va + 256 * u64::from(i % 64)));
            time("a table", &|i| list.SetComputeRootDescriptorTable(table, s.d.rec.heap.card(i % 4096)));
            time("eight root constants and a dispatch", &|i| {
                list.SetComputeRoot32BitConstants(words, 8, [i; 8].as_ptr().cast(), 0);
                list.Dispatch(1, 1, 1);
            });
            time("three root constants and a dispatch", &|i| {
                list.SetComputeRoot32BitConstants(words, 3, [i; 8].as_ptr().cast(), 1);
                list.Dispatch(1, 1, 1);
            });
        }
    }
    s.over();
}

/// A picture that is over with is copied and leaves the card, all by itself. (The copy once counted as something done with it: it was copied time and
/// again, and never left.)
#[test]
fn an_old_picture_goes_to_sleep_by_itself() {
    use super::super::{asleep::Beds, card, stale};
    let Some(mut d) = Desk::new("asleep", &[], &[]) else { return };
    let shape = |width: u32, height: u32| [3, 0, 0, 0, width, 0, height, 1 | 1 << 16, 87, 1, 0, 0, TARGET, 0];
    let now = 10 * stale::OLD;
    let frame: Vec<_> = (0..8).map(|n| d.r.textures.of(0xa000 + n, &shape(1280, 720)).expect("a texture")).collect();
    frame.iter().for_each(|t| t.used.was(now));
    let old = d.r.textures.of(0xb000, &shape(2560, 1440)).expect("a texture");
    old.used.was(now - stale::OLD);
    let mut beds = Beds::default();
    // SAFETY: the test's context, with nothing open; all that is copied lives on.
    let mut frames = |d: &mut Desk, n: usize| (0..n).for_each(|_| unsafe { beds.frame_at(&mut d.rec, now) });
    card::TEST_SHORT.set(Some((false, 8 << 30)));
    frames(&mut d, 2);
    assert!(d.r.textures.line().contains("; 0 old pictures with "), "there is room");
    card::TEST_SHORT.set(Some((true, 8 << 30)));
    let slow = d.r.lists.open(false).expect("a list");
    frames(&mut d, 1);
    assert_eq!(old.used.last(), now - stale::OLD, "it is only read");
    frames(&mut d, 100);
    assert!(d.r.textures.get(0xb000).is_some(), "until the card is through with the copy, however many frames go by");
    d.r.lists.waste(slow);
    frames(&mut d, 1);
    card::TEST_SHORT.set(None);
    assert!(d.r.textures.get(0xb000).is_none());
    assert!(d.r.textures.line().contains("; 1 old pictures with "), "{}", d.r.textures.line());
    assert!(frame.iter().enumerate().all(|(n, t)| d.r.textures.get(0xa000 + n).is_some_and(|its| Arc::ptr_eq(&its, t))), "the frame's own stay");
    d.results(1);
    d.quiet();
}

const OWN_CORNERS: &str = "
    ByteAddressBuffer corners : register(t3, space1);
    float4 main(uint n : SV_VertexID) : SV_Position { return float4(asfloat(corners.Load2(8 * n)), 0.5, 1); }";
const ALL_RED: &str = "float4 main() : SV_Target { return float4(1, 0, 0, 1); }";

/// A list a vertex program reads itself, in the title's own memory: the draw reads a copy near the card, of what lies there when the card comes to
/// the draw.
#[test]
fn a_vertex_programs_list_in_the_titles_memory_comes_near_the_card() {
    let code: Vec<_> = [("vs_6_0", OWN_CORNERS), ("ps_6_0", ALL_RED)].iter().map_while(|(profile, source)| compiled(profile, source)).collect();
    let Ok([corners, red]) = <[Vec<u8>; 2]>::try_from(code) else { return };
    let programs = [
        (0x51, 1, 0, Data { roots: [vec![], vec![ROOT_SRV], vec![]], ..Data::of(VERTEX) }.written(), corners),
        (0x52, 2, 0, Data::of(PIXEL).written(), red),
    ];
    let mut plain = drawing(3, 0x52, false);
    plain.parts.iter_mut().filter(|p| p.0 == 12).for_each(|p| p.1 = words(&[0]));
    let Some(mut d) = Desk::new("a list near", &programs, &[plain]) else { return };
    const FAR: u64 = 0x7_0000_0000;
    d.r.space.hold(FAR, 1 << 20).expect("memory");
    crate::system::pieces::open_with(&d.gpu.device).expect("pieces of memory");
    let piece = crate::system::pieces::new(1 << 20, 0).expect("a piece of memory") as u64;
    let theirs = piece + 0x210;
    // SAFETY: the piece is ours and is large enough.
    let write = |at: [f32; 6]| at.iter().enumerate().for_each(|(i, v)| unsafe { ((theirs as usize + 4 * i) as *mut f32).write_volatile(*v) });
    d.r.space.show(theirs, 24, Wants::Buffer).expect("shown");

    let (colour, colour_api, _) = d.texture(28, TARGET, 1, false, 0);
    let (depth, depth_api, _) = d.texture(40, DEPTH, 1, false, 0);
    let (rows, ..) = d.texture(28, 0, 1, true, FAR);
    let (onto, deep) = (d.onto(colour, colour_api, false, None), d.onto(depth, depth_api, true, None));
    d.set(at::TARGETS, onto);
    d.set(at::TARGET_COUNT, 1u32);
    d.set(at::DEPTH, deep);
    d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 8.0, 0.0, 1.0]);
    d.set(at::SCISSOR, [0i32, 0, 8, 8]);
    let made = d.m.take(0x40);
    put(made + 0x1d, 0x80u8);
    put(made + 0x38, 1usize);
    let layout = d.m.take(0x90);
    put(layout + 0x50, [0xffu8; 4]);
    put(layout + 0x58, [ROOT_SRV, 1]);
    d.set(at::LAYOUT, layout);
    d.set(at::PIPELINE, made);
    d.set(at::TOPOLOGY, 4u8);
    d.set(Pipe::Graphics.values().2, theirs);
    // Nothing to be seen while the draw is recorded; a triangle over all of it when the card is there.
    write([5.0; 6]);
    // SAFETY: the context is as the engine leaves it before a draw, and this is its thread.
    unsafe { d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 }) };
    let set = &d.rec.sets[0];
    let there = d.r.space.va(theirs);
    let given: Vec<u64> = (0..64).filter(|p| set.valid >> p & 1 != 0).map(|p| set.values[p]).collect();
    assert!(there != 0 && !given.contains(&there), "read where it is: {there:#x} in {given:#x?}");
    write([-1.0, 1.0, 3.0, 1.0, -1.0, -3.0]);
    let (to, from) = (d.end(0, rows, [0; 2], [0; 6], 0), d.end(0, colour, [0; 2], [0; 6], 0));
    d.copy(to, from);
    let said = d.memory(FAR, 512);
    assert_eq!((0..8).flat_map(|y| said[64 * y..64 * y + 8].to_vec()).collect::<Vec<u32>>(), [RED; 64], "{}", d.r.line());
    d.quiet();
}

/// Where the converter sends an offset out of all bounds there are noughts too on Intel's cards: the card copies them from there. Every other has memory there.
#[test]
fn what_nobody_bound_is_nought_wherever_a_program_looks_on_intels_cards() {
    use super::card::TEST_INTEL;
    let Some(gpu) = Gpu::get() else { return };
    if super::card::intel().is_none() {
        let nothing = super::nothing(&gpu.device).expect("a buffer");
        assert_eq!((nothing.bytes, nothing.cpu != 0), (super::NOTHING, true));
    }
    TEST_INTEL.set(Some(super::Intel::Second));
    let nothing = super::nothing(&gpu.device).expect("a buffer");
    TEST_INTEL.set(None);
    assert_eq!((nothing.bytes, nothing.va != 0), (super::REACH, true));
    for at in [0, 0x0fff_fffc, 0x7fff_ffc0, 0xffff_fff0] {
        assert_eq!(gpu.read_buffer(&nothing.resource, at, 16), [0; 16], "{at:#x}");
    }
    assert_eq!(gpu.complaints(), Vec::<String>::new());
}

/// Where the engine has its calls of what rays hit, and those of a second kind.
const HIT_CALLS: u64 = HIGH + 0x1000;
const MORE_CALLS: u64 = HIGH + 0x2000;
/// What the log says where nobody bound what was hit.
const NOT_KNOWN: &str = "calls made of what rays hit, and what was hit is not known";
/// And the rays that hit each of eight materials, for either.
const HIT_COUNTS: u64 = HIGH + 0x3000;
const MORE_COUNTS: u64 = HIGH + 0x4000;

/// A desk with the program that makes calls of what rays hit, one that is called, the one the engine runs behind the first, and any other: their objects. Three calls are bound; the second kind's place is as the
/// engine has it where it counts one kind of ray, a view of no buffer.
fn desk_of_hits(told: Option<ID3D12GraphicsCommandList7>) -> Option<(Desk, [usize; 4])> {
    const MAKES: u64 = 0x8dd8_d739_047f_e557;
    const CALLED: u64 = 0xc0de;
    const BESIDE: u64 = 0xcc6c_9f45_e334_afb7;
    const OTHER: u64 = 0x07e4;
    let code = compiled("cs_6_6", "RWByteAddressBuffer o : register(u4, space1); [numthreads(1, 1, 1)] void main() { o.InterlockedAdd(0, 1); }")?;
    let data = || Data { stage: COMPUTE, roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::default() }.written();
    let objects = [MAKES, CALLED, BESIDE, OTHER].map(|hash| Object { programs: vec![(5, hash)], parts: vec![] });
    let programs = [MAKES, CALLED, BESIDE, OTHER].map(|hash| (hash, 3, 0, data(), code.clone()));
    let name = if told.is_some() { "calls-of-hits-told" } else { "calls-of-hits" };
    let mut d = Desk::with(Gpu::get()?, name, &programs, &objects, false, told)?;
    let layout = d.layout(7, &[(2, 1), (4, 0)], &[(2, 4), (3, 6)], &[]);
    let all = [1usize, 2, 3, 4].map(|object| {
        let program = d.m.take(0x130);
        if object == 1 {
            put(program + 0xe8, layout);
        }
        put(program + 0x108, [if object == 1 { TABLE_B } else { 0xff }, 0xff, 0xff, 0xff]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, object);
        program
    });
    let first = shows(&mut d, Name::of(api::buffer(HIT_CALLS, 96)));
    let empty = shows(&mut d, Name::default());
    d.bind(1, 2, first);
    d.bind(1, 3, empty);
    d.set(Pipe::Compute.values().3, RESULTS);
    Some((d, all))
}

/// The record of a view of a whole buffer that programs write.
fn shows(d: &mut Desk, buffer: Name) -> usize {
    use super::super::records;
    d.m.of(records::of_object(true, buffer, None, records::NOWHERE).expect("a record"))
}

/// The calls the engine's program makes of what rays hit are held to the limits, where its table of views has them, before the next one takes its groups from
/// there; and that one is recorded as if nothing had been between.
#[test]
fn calls_made_of_hits_are_cut_before_they_are_made() {
    let Some((mut d, [makes, called, ..])) = desk_of_hits(None) else { return };
    let second = shows(&mut d, Name::of(api::buffer(MORE_CALLS, 64)));
    let made = |d: &mut Desk, calls: [[u32; 3]; 3], more: [[u32; 3]; 2], call: u64| {
        for (at, calls) in [(HIT_CALLS, &calls[..]), (MORE_CALLS, &more[..])] {
            let words: Vec<u32> = calls.iter().flat_map(|&[x, y, z]| [x, y, z, 1, 2, 3, 4, 5]).collect();
            d.write(at, &words);
        }
        d.write(RESULTS, &[0]);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe {
            d.set(at::PROGRAM, makes);
            d.raise(engine::table_bits(0));
            d.rec.dispatch([1, 1, 1], None);
            d.set(at::PROGRAM, called);
            d.rec.dispatch([0; 3], Some(call));
        }
        d.results(1)[0] - 1
    };
    let (honest, wrong, none) = ([[5, 2, 1], [3, 7, 1], [0, 9, 1]], [[5, 2, 1], [3, 7, 7], [0, 9, 1]], [[0; 3]; 2]);
    assert_eq!(made(&mut d, honest, none, HIT_CALLS), 10);
    assert_eq!(made(&mut d, honest, none, HIT_CALLS + 32), 21);
    // (Not one of its seven parts too many: it asked for 147 and can have 21.)
    assert_eq!(made(&mut d, wrong, none, HIT_CALLS + 32), 21);
    assert_eq!(made(&mut d, wrong, none, HIT_CALLS), 10);
    // What lies where no second table is shown is not looked at; where one is, it is held like the first.
    assert_eq!(made(&mut d, honest, [[1, 1, 1], [2, 3, 4]], MORE_CALLS + 32), 24);
    d.bind(1, 3, second);
    assert_eq!(made(&mut d, honest, [[1, 1, 1], [2, 3, 1]], MORE_CALLS + 32), 6);
    assert_eq!(made(&mut d, honest, [[1, 1, 1], [2, 3, 4]], MORE_CALLS + 32), 6);
    assert!(!d.r.line().contains("not looked at"), "{}", d.r.line());
    // The log has it within two frames, and the program when it is called the next time.
    d.r.frame();
    d.r.frame();
    assert!(d.r.hits.asks());
    d.set(at::PROGRAM, called);
    // SAFETY: as above.
    unsafe { d.rec.dispatch([0; 3], Some(HIT_CALLS + 32)) };
    assert!(!d.r.hits.asks() && d.r.line().contains("; 9 tables of calls made of what rays hit looked at, 3 of them cut, 0 of them of other materials than were hit,"), "{}", d.r.line());
    d.rec.segment();
    // (Nobody bound what was hit: nine tables, each told of.)
    assert_eq!(d.r.whys.lock().unwrap().remove(NOT_KNOWN), Some(9));
    d.quiet();
}

/// No call asks for more than was hit, as the engine's table of views and its constants have it: each table by its own counts. Where those are not there the
/// limits by time are all there is, and that is told of.
#[test]
fn calls_made_of_hits_are_held_to_what_was_hit() {
    let Some((mut d, [makes, called, ..])) = desk_of_hits(None) else { return };
    let second = shows(&mut d, Name::of(api::buffer(MORE_CALLS, 32)));
    d.bind(1, 3, second);
    let counts = |d: &mut Desk, buffer: Name| d.m.of(super::super::records::of_object(false, buffer, None, super::super::records::NOWHERE).expect("a record"));
    // 65 rays on one material and one on another: three groups along x at 32 rays each, two materials. Of the second kind one ray on one.
    d.write(HIT_COUNTS, &[0, 65, 0, 1, 0, 0, 0, 0]);
    d.write(MORE_COUNTS, &[0, 0, 0, 0, 0, 0, 0, 1]);
    d.set(Pipe::Compute.values().1, [3u32, 32, 1, 8]);
    let mut runs = |known: bool, calls: [[u32; 3]; 3], more: [u32; 3]| -> [u32; 2] {
        for (slot, at) in [(2, HIT_COUNTS), (4, MORE_COUNTS)] {
            let place = counts(&mut d, if known { Name::of(api::buffer(at, 32)) } else { Name::default() });
            d.bind(0, slot, place);
        }
        [HIT_CALLS, MORE_CALLS].map(|call| {
            for (at, calls) in [(HIT_CALLS, &calls[..]), (MORE_CALLS, &[more][..])] {
                d.write(at, &calls.iter().flat_map(|&[x, y, z]| [x, y, z, 1, 2, 3, 4, 5]).collect::<Vec<u32>>());
            }
            d.write(RESULTS, &[0]);
            // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
            unsafe {
                d.set(at::PROGRAM, makes);
                d.raise(engine::table_bits(0));
                d.rec.dispatch([1, 1, 1], None);
                d.set(at::PROGRAM, called);
                d.rec.dispatch([0; 3], Some(call));
            }
            d.results(1)[0] - 1
        })
    };
    let (honest, one) = ([[3, 1, 1], [1, 1, 1], [0, 0, 1]], [1, 1, 1]);
    assert_eq!(runs(true, honest, one), [3, 1]);
    // (A y of another frame; more groups than any rays fill; and the second kind by its own counts.)
    assert_eq!(runs(true, [[3, 200, 1], [1, 1, 1], [0, 0, 1]], [1, 7, 1]), [6, 1]);
    assert_eq!(runs(true, [[90, 1, 1], [1, 1, 1], [0, 0, 1]], [3, 2, 1]), [3, 1]);
    // Without the counts all that is within the time.
    assert_eq!(runs(false, [[3, 200, 1], [1, 1, 1], [0, 0, 1]], [1, 7, 1]), [600, 7]);
    assert_eq!(d.r.whys.lock().unwrap().remove(NOT_KNOWN), Some(4), "two tables of two dispatches");
    d.rec.segment();
    d.quiet();
}

/// The calls are held behind a wait for the program that made them, and what takes its groups from them waits for that: whatever the engine records in between,
/// and whether it asks for waits or not. Where it does as in every frame that was seen no wait is ours. What was hit is counted beside the program that makes
/// the calls, and nothing but the one program that touches none of it runs beside what holds them.
#[test]
fn a_cut_stands_between_two_waits() {
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some((mut d, [makes, called, beside, other])) = desk_of_hits(Some(list)) else { return };
    let second = shows(&mut d, Name::of(api::buffer(MORE_CALLS, 64)));
    let empty = shows(&mut d, Name::default());
    let counted = [HIT_COUNTS, MORE_COUNTS].map(|at| d.m.of(super::super::records::of_object(false, Name::of(api::buffer(at, 32)), None, super::super::records::NOWHERE).expect("a record")));
    let nothing = d.m.of(super::super::records::of_object(false, Name::default(), None, super::super::records::NOWHERE).expect("a record"));
    let alone = |d: &Desk| {
        let line = d.r.line();
        line.split("than were hit, with ").nth(1).map_or(0, |rest| rest.split(' ').next().unwrap().parse::<u64>().unwrap())
    };
    // How many tables, whether what was hit is known; what the engine does; what stands in the list; and how many of its waits only we asked for.
    #[rustfmt::skip]
    let orders: [(usize, bool, &str, &str, u64); 13] = [
        (1, true, "makes wait beside wait call", "makes ours wait ours beside wait call", 0),
        (2, true, "makes wait beside wait call", "makes ours ours wait ours ours beside wait call", 0),
        (1, false, "makes wait beside wait call", "makes wait ours beside wait call", 0),
        // A wait is missing, in front of it, behind it, or both.
        (1, true, "makes beside wait call", "makes ours wait ours beside wait call", 1),
        (1, true, "makes wait beside call", "makes ours wait ours beside wait call", 1),
        (1, true, "makes beside call", "makes ours wait ours beside wait call", 2),
        // Another program comes there, or none at all.
        (1, true, "makes wait other wait call", "makes ours wait ours wait other wait call", 1),
        (1, true, "makes wait other wait beside wait call", "makes ours wait ours wait other wait beside wait call", 1),
        (1, true, "makes wait call", "makes ours wait ours wait call", 1),
        (1, true, "makes call", "makes ours wait ours wait call", 2),
        // Something that is no dispatch.
        (1, true, "makes wait anything wait call", "makes ours wait ours wait call", 0),
        // Two runs, one behind the other.
        (1, true, "makes wait makes wait beside wait call", "makes ours wait ours wait makes ours wait ours beside wait call", 1),
        (1, true, "makes makes call", "makes ours wait ours wait makes ours wait ours wait call", 4),
    ];
    let mut runs = |tables: usize, known: bool, steps: &str| -> (String, u64) {
        d.bind(1, 3, if tables == 2 { second } else { empty });
        for (slot, place) in [2, 4].into_iter().zip(counted) {
            d.bind(0, slot, if known { place } else { nothing });
        }
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe {
            // (What the last order left is over.)
            assert!(d.rec.begin());
            all.lock().unwrap().clear();
            let before = alone(&d);
            for step in steps.split(' ') {
                let (program, groups, from) = match step {
                    // (The engine's barriers lie in the inbox until the next piece of work.)
                    "wait" => {
                        d.rec.inbox.put([super::Said::Memory]);
                        continue;
                    }
                    "anything" => {
                        assert!(d.rec.begin());
                        continue;
                    }
                    "makes" => (makes, [3, 1, 1], None),
                    "beside" => (beside, [4, 1, 1], None),
                    "other" => (other, [5, 1, 1], None),
                    "call" => (called, [0; 3], Some(HIT_CALLS)),
                    _ => unreachable!("{step}"),
                };
                d.set(at::PROGRAM, program);
                d.raise(engine::table_bits(0));
                d.rec.dispatch(groups, from);
            }
            let told = all.lock().unwrap();
            let named = told.iter().filter_map(|s| match s.as_str() {
                "dispatch 1 1 1" => Some("ours"),
                "dispatch 3 1 1" => Some("makes"),
                "dispatch 4 1 1" => Some("beside"),
                "dispatch 5 1 1" => Some("other"),
                s if s.starts_with("barriers") => Some("wait"),
                s if s.starts_with("indirect") => Some("call"),
                _ => None,
            });
            let work: Vec<&str> = named.skip_while(|s| *s != "makes").collect();
            (work.join(" "), alone(&d) - before)
        }
    };
    for (tables, known, steps, wanted, ours) in orders {
        // (Other tests of this process turn on what records something of its own behind every dispatch, for a while. Then there are more waits, never fewer.)
        let mut last = Default::default();
        let exact = (0..200).any(|_| {
            last = runs(tables, known, steps);
            let work: Vec<&str> = last.0.split(' ').collect();
            let holds = work.iter().rposition(|s| *s == "ours").expect("what holds them");
            assert!(work[..holds].iter().rev().find(|s| **s != "ours") == Some(&"wait"), "{steps}: no wait in front: {work:?}");
            assert!(work[holds..].contains(&"wait"), "{steps}: no wait behind: {work:?}");
            let is = (last.0.as_str(), last.1) == (wanted, ours);
            if !is {
                std::thread::sleep(Duration::from_millis(20));
            }
            is
        });
        assert!(exact, "{tables} tables, known {known}, {steps}: {last:?}, not {:?}", (wanted, ours));
    }
    // A list that ends right behind the program: they are held in it, and the list's end waits.
    all.lock().unwrap().clear();
    // SAFETY: as above.
    unsafe {
        d.set(at::PROGRAM, makes);
        d.raise(engine::table_bits(0));
        d.rec.dispatch([3, 1, 1], None);
    }
    d.rec.segment();
    let told: Vec<String> = all.lock().unwrap().iter().map(|s| s.split(' ').take(2).collect::<Vec<_>>().join(" ")).filter(|s| s.starts_with("dispatch") || s.starts_with("barriers")).collect();
    let short: Vec<&str> = told.iter().map(|s| if s.starts_with("barriers") { "wait" } else { s }).skip_while(|s| *s != "dispatch 3").collect();
    assert!(short.starts_with(&["dispatch 3", "dispatch 1", "wait", "dispatch 1", "wait"]), "{short:?}");
}

/// The second table is passed over in silence only where the engine left its place empty. What is there and cannot be looked at is told of, as it is of the first;
/// and the first is held all the same.
#[test]
fn a_second_table_that_is_gone_is_told_of() {
    const NOT_LOOKED_AT: &str = "calls made of what rays hit that are not looked at";
    let (all, list) = super::super::noted::tests::told(false, Duration::ZERO);
    let Some((mut d, [makes, ..])) = desk_of_hits(Some(list)) else { return };
    let gone = Name::of(api::buffer(MORE_CALLS, 64));
    let gone = Name { turn: gone.turn.wrapping_add(1), ..gone };
    let places = [
        ("empty", Name::default(), false, 1),
        ("two calls", Name::of(api::buffer(MORE_CALLS, 64)), false, 2),
        ("a buffer that is gone", gone, true, 1),
        ("an address of nought", Name::of(api::buffer(0, 64)), true, 1),
        ("where nothing was ever put", Name::of(api::buffer(HIGH + (1 << 34), 64)), true, 1),
        ("beside the memory", Name::of(api::buffer(HIGH + (1 << 20), 64)), true, 1),
        ("too many calls", Name::of(api::buffer(MORE_CALLS, 1025 * 32)), true, 1),
    ];
    let mut before = 0;
    for (what, buffer, told_of, held) in places {
        let place = shows(&mut d, buffer);
        d.bind(1, 3, place);
        all.lock().unwrap().clear();
        // SAFETY: as in the tests above.
        unsafe {
            d.set(at::PROGRAM, makes);
            d.raise(engine::table_bits(0));
            d.rec.dispatch([3, 1, 1], None);
            // (They are held in front of whatever comes next.)
            assert!(d.rec.begin());
        }
        let said = d.r.whys.lock().unwrap().get(NOT_LOOKED_AT).copied().unwrap_or(0);
        assert_eq!((said - before, all.lock().unwrap().iter().filter(|s| *s == "dispatch 1 1 1").count()), (u64::from(told_of), held), "{what}");
        before = said;
    }
    d.rec.segment();
}

/// The plan of a program that names the first entry of a table by its number.
fn names_one_entry() -> (super::super::plan::Plan, StagePlan) {
    use super::super::plan::ranges;
    let entries = vec![(TABLE_A, 0)];
    let plan = Plan { slot_ranges: ranges(&entries), slot_entries: entries, system: None, stages: Vec::new(), dwords: 0, inputs: false };
    let stage = StagePlan {
        stage: super::super::desc::Stage::Compute,
        words: None,
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_cbvs: Vec::new(),
        cbvs: Vec::new(),
        raw_srvs: Vec::new(),
        structures: Vec::new(),
        pool: None,
        srvs: Vec::new(),
        uavs: Vec::new(),
        samplers: Vec::new(),
        halves: Vec::new(),
        half_ranges: Vec::new(),
        asks: Default::default(),
    };
    (plan, stage)
}

/// Something comes for a lasting slot while a list is open. A call that names the slot itself has it from then on, by a copy in the list's own heap, and not by what was copied
/// before; a dispatch that waits for it has what it waited for. The next list finds it in the slot.
#[test]
fn what_comes_while_a_list_is_open_is_bound_from_a_copy() {
    use super::super::files_tiles::{self as tiles, tests as painted};
    use super::super::plan::Reads;
    let Some(mut d) = Desk::new("comes", &[], &[]) else { return };
    let files = d.r.views.files.clone();
    let shape = painted::described(3, 256, 256, 1, 1, 28);
    let (mut texels, _) = painted::painted(&tiles::layout(&shape).expect("a layout"), 3);
    let address = texels.as_ptr() as u64;
    let layout = d.layout(4, &[], &[], &[]);
    let roots = Roots::at([TABLE_A, 0xff, 0xff, 0xff]);
    let (plan, stage) = names_one_entry();
    let views = [0u32, 1].map(|e| Ask { entry: e, at: e as u16, slot: TABLE_A, how: Ask::SHIFT });
    let reads = Reads::of(2, &views);
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    // A ready table at place 60 for draws, and one put together of the same two places for dispatches.
    let lasting = |place: u32| Cell { record: d.record(place) as u64, slot: place, lasting: true, ..EMPTY };
    let cells = vec![lasting(60), lasting(61)];
    let bind = |d: &mut Desk| {
        for n in [0, 1] {
            d.rec.tables[n][0] = Table { layout, run: 60, stamp: 1 << 40 | 60, ..Default::default() };
        }
        d.rec.tables[1][1] = Table { layout, run: NONE, cells: cells.clone(), stamp: 5, ..Default::default() };
    };
    bind(&mut d);
    // What the run names, and what the words of the three tables name for the entry.
    let bound = |d: &mut Desk| {
        // SAFETY: tables of lasting records, on the context's thread.
        unsafe {
            let (run, shifts) = d.rec.run(0, &roots, 2, &views, Some(&reads));
            assert_eq!(shifts, 0);
            let words = [(0, 0), (1, 0), (1, 1)].map(|(n, i)| {
                let at = d.rec.words(n, i, TABLE_A, false, &plan, 0, &stage);
                let word = d.gpu.read_buffer(&d.r.views.tables.resource, at, 4);
                (at == Views::table(60, false), u32::from_le_bytes(word.try_into().unwrap()))
            });
            (run, words)
        }
    };
    let own = (60, [(true, 60), (true, 60), (false, 60)]);
    assert_eq!(bound(&mut d), own);
    let mut desc = [0; 16];
    (desc[0], desc[1], desc[2], desc[5], desc[10], desc[11]) = (28, 4, 0x1688, 1, address as u32, (address >> 32) as u32);
    d.r.views.describe(60, &Says::Placed { unordered: false, resource: shape, desc });
    assert!(d.r.views.is_coming(60));
    // The dispatch waits for it, and has it: not what the same table's words named before.
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            files.settle();
        });
        // SAFETY: as above.
        let at = unsafe { d.rec.words(1, 1, TABLE_A, false, &plan, 0, &stage) };
        let (run, words) = bound(&mut d);
        let word = d.gpu.read_buffer(&d.r.views.tables.resource, at, 4);
        assert_eq!(word, words[2].1.to_le_bytes(), "it was not waited for");
        assert!(!d.r.views.is_coming(60) && d.rec.heap.is_behind(60));
        let copy = words[0].1;
        assert!(copy > SYSTEM && words == [(false, copy); 3], "{words:?}");
        assert!(run > SYSTEM && run != copy);
    });
    let first = bound(&mut d);
    let made = d.rec.tally.came;
    assert_eq!((bound(&mut d), made, d.rec.tally.came), (first, 1, 1), "one copy for all of them");
    // Another one comes, and neither a record nor a table changed.
    texels.fill(0x7f);
    files.memory_written(address);
    files.settle();
    let second = bound(&mut d);
    assert!(second.0 != first.0 && second.0 > SYSTEM && second.1[0].1 != first.1[0].1, "{first:?} {second:?}");
    assert_eq!((second.1, d.rec.tally.came), ([second.1[0]; 3], 2));
    // A view alone.
    // SAFETY: as above.
    let slot = unsafe { d.rec.slot_of(1, 0, 0) };
    assert_eq!((slot, d.rec.newest(slot), d.rec.newest(61)), (60, second.1[0].1, 61));
    // The next list has a heap with all of it.
    let before = d.rec.heap.clone();
    next_frame(&mut d);
    assert!(!Arc::ptr_eq(&before, &d.rec.heap) && before.is_behind(60) && !d.rec.heap.is_behind(60));
    bind(&mut d);
    assert_eq!(bound(&mut d), own);
    d.quiet();
}

/// Eight texels of the first level of a picture of 128x72 with seven, and four of the fourth.
const READS_SMALL: &str = "
    Texture2D<uint> picture : register(t0, space2);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(1, 1, 1)] void main() {
        for (uint i = 0; i < 8; i++) o.Store(4 * i, picture.Load(int3(i * 17, i * 10, 0)));
        for (uint j = 0; j < 4; j++) o.Store(32 + 4 * j, picture.Load(int3(j * 5, j * 2, 3))); }";

/// A small picture that the title writes again and again in memory of its own, in place 60, and a program that reads it. Nobody brings it to the card but who calls the files' threads.
struct SmallPicture {
    shape: [u32; 14],
    memory: Vec<u8>,
    program: usize,
}

impl SmallPicture {
    fn new(name: &str) -> Option<(Desk, SmallPicture)> {
        let code = compiled("cs_6_0", READS_SMALL)?;
        let data = Data { srvs: vec![[0, u32::from(TABLE_A), 0, 2]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written();
        let mut d = Desk::new(name, &[(0x54, 3, 0, data, code)], &[Object { programs: vec![(5, 0x54)], parts: vec![] }])?;
        let shape = super::super::files_tiles::tests::described(3, 128, 72, 1, 7, 42);
        let memory = vec![0; super::super::files_tiles::layout(&shape).expect("a layout").size as usize];
        let table = d.layout(1, &[(6, 0)], &[], &[]);
        let program = d.m.take(0x130);
        put(program + 0xe8, table);
        put(program + 0x108, [TABLE_A, 0xff, 0xff, 0xff]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, 1usize);
        d.set(at::PROGRAM, program);
        let p = SmallPicture { shape, memory, program };
        p.shown(&d, 60);
        d.r.views.files.settle();
        Some((d, p))
    }
    fn address(&self) -> u64 {
        self.memory.as_ptr() as u64
    }
    fn shown(&self, d: &Desk, place: u32) {
        let (mut desc, at) = ([0; 16], self.address());
        (desc[0], desc[1], desc[2], desc[5], desc[10], desc[11]) = (42, 4, 0x1688, 7, at as u32, (at >> 32) as u32);
        d.r.views.describe(place, &Says::Placed { unordered: false, resource: self.shape, desc });
    }
    fn painted(&self, n: u32) -> (Vec<u8>, std::collections::BTreeMap<(u32, u32), Vec<u8>>) {
        use super::super::files_tiles::{layout, tests::painted};
        painted(&layout(&self.shape).unwrap(), n)
    }
    /// The title writes it for the `n`th time, and says so.
    fn write(&mut self, d: &Desk, n: u32) {
        let now = self.painted(n).0;
        self.memory.copy_from_slice(&now);
        d.r.views.files.memory_written(self.address());
    }
    /// What the program finds in the `n`th.
    fn holds(&self, n: u32) -> Vec<u32> {
        let parts = self.painted(n).1;
        let texel = |level: u32, x: usize, y: usize| {
            let at = 4 * (y * (128 >> level) + x);
            u32::from_le_bytes(parts[&(level, 0)][at..at + 4].try_into().unwrap())
        };
        (0..8).map(|i| texel(0, i * 17, i * 10)).chain((0..4).map(|j| texel(3, j * 5, j * 2))).collect()
    }
    /// The open list reads what place 60 shows, and puts what it finds at `to`.
    fn reads(&self, d: &mut Desk, to: u64) {
        let record = d.record(60);
        self.reads_record(d, record, to);
    }
    fn reads_record(&self, d: &mut Desk, record: usize, to: u64) {
        d.set(at::PROGRAM, self.program);
        d.set(Pipe::Compute.values().3, to);
        d.bind(0, 6, record);
        d.raise(engine::table_bits(0));
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch([1, 1, 1], None) };
    }
    /// The same by a view that the engine wrote for this dispatch alone.
    fn reads_by_its_own_view(&self, d: &mut Desk, to: u64) {
        use super::super::records;
        let object = api::plain(self.shape, self.address());
        let record = records::of_object(false, Name::of(object), Some(&[42, 4, 0x1688, 0, 0, 7, 0, 0, 0, 0]), 0).expect("a record");
        let record = d.m.of(record);
        self.reads_record(d, record, to);
    }
    /// What a list of its own reads.
    fn read(&self, d: &mut Desk) -> Vec<u32> {
        self.reads(d, RESULTS);
        d.results(12)
    }
    /// The title has written it so often that it is one it keeps writing.
    fn is_kept_written(&self, d: &Desk) {
        (0..super::super::files_card::small::KEEPS).for_each(|_| d.r.views.files.memory_written(self.address()));
    }
    /// The first who wants to take it along finds no texture for it. There are some after this.
    fn is_wanted(&mut self, d: &mut Desk, n: u32) {
        self.is_kept_written(d);
        self.write(d, n);
        // SAFETY: the context's thread.
        assert!(unsafe { d.rec.begin() });
        d.rec.bring(60, false);
        assert_eq!(d.r.views.files.small_counts(), [0, 0, 0, 1]);
        d.r.views.files.settle();
    }
}

/// How often somebody waited for a texture so far, and how often in vain.
fn waits(d: &Desk) -> [u64; 2] {
    d.r.views.waited_so_far()
}

/// A dispatch reads a small picture that the title has just written and that nobody has brought to the card: it finds that very write, and waits for nobody. Its rows are laid out once,
/// however many lists read it.
#[test]
fn a_list_takes_the_small_picture_it_reads_along() {
    let Some((mut d, mut p)) = SmallPicture::new("along") else { return };
    p.write(&d, 1);
    d.r.views.files.settle();
    assert_eq!(p.read(&mut d), p.holds(1));
    p.is_wanted(&mut d, 2);
    assert_eq!((p.read(&mut d), waits(&d)), (p.holds(2), [0, 0]));
    for n in 3..6 {
        p.write(&d, n);
        assert!(d.r.views.is_coming(60));
        assert_eq!([p.read(&mut d), p.read(&mut d)], [p.holds(n), p.holds(n)], "write {n}");
    }
    assert_eq!((waits(&d), d.r.views.files.small_counts()), ([0, 0], [6, 3, 3, 1]));
    // It comes as it always did, and is read from its slot then.
    d.r.views.files.settle();
    assert_eq!((p.read(&mut d), d.r.views.files.small_counts()[0]), (p.holds(5), 6));
    // None of the textures of a list is another one's before those lists are through. Then nobody has them, though no other list was begun.
    let free = |d: &Desk| d.r.views.files.small_textures(60);
    let different = d.r.views.kept_along().into_iter().collect::<std::collections::HashSet<_>>().len();
    assert_eq!((different, free(&d)), (6, (32, 26)));
    let frames = |d: &Desk| (0..=super::super::views::FRAMES).for_each(|_| d.r.frame());
    frames(&d);
    assert_eq!((d.r.views.kept_along().len(), free(&d)), (0, (32, 32)));
    // A list may be open for many frames. What it took is its own until then, and until the card is through with it from there on.
    p.write(&d, 6);
    p.reads(&mut d, RESULTS);
    frames(&d);
    assert_eq!(free(&d), (32, 31));
    assert_eq!((d.results(12), d.r.views.kept_along().len(), free(&d)), (p.holds(6), 1, (32, 31)));
    frames(&d);
    assert_eq!(free(&d), (32, 32));
    d.quiet();
}

/// In one list: two dispatches without a write between them read the same texture, and one behind a write finds that.
#[test]
fn a_write_between_two_dispatches_of_a_list_is_seen_by_the_second() {
    let Some((mut d, mut p)) = SmallPicture::new("between") else { return };
    p.is_wanted(&mut d, 1);
    d.rec.end();
    let lists = d.ran.lock().unwrap().tokens.len();
    p.write(&d, 2);
    p.reads(&mut d, RESULTS);
    p.reads(&mut d, RESULTS + 64);
    assert_eq!(d.r.views.files.small_counts(), [1, 1, 1, 1]);
    p.write(&d, 3);
    p.reads(&mut d, RESULTS + 128);
    let got = d.results(48);
    assert_eq!([&got[..12], &got[16..28], &got[32..44]], [&p.holds(2)[..], &p.holds(2), &p.holds(3)]);
    assert_eq!((waits(&d), d.r.views.files.small_counts(), d.ran.lock().unwrap().tokens.len()), ([0, 0], [2, 2, 2, 1], lists + 1));
    d.quiet();
}

/// Who reads the picture by a view that the engine wrote for this one draw does not wait either, and finds the last write. In one list he has the texture that those have who read it
/// from a lasting slot. Where no texture is free he waits for it as before.
#[test]
fn a_view_of_one_draw_takes_the_picture_along_too() {
    let Some((mut d, mut p)) = SmallPicture::new("one draw") else { return };
    let files = d.r.views.files.clone();
    p.is_kept_written(&d);
    p.write(&d, 1);
    std::thread::scope(|s| {
        let brings = s.spawn(|| {
            let since = Instant::now();
            while !files.somebody_waits() {
                assert!(since.elapsed() < Duration::from_secs(20), "nobody waits");
                std::thread::yield_now();
            }
            files.settle();
        });
        p.reads_by_its_own_view(&mut d, RESULTS);
        brings.join().expect("he brings it");
    });
    assert_eq!((d.results(12), files.small_counts()), (p.holds(1), [0, 0, 0, 1]), "there was no texture yet");
    // Nobody brings it from here on.
    for n in 2..4 {
        p.write(&d, n);
        p.reads_by_its_own_view(&mut d, RESULTS);
        p.reads(&mut d, RESULTS + 64);
        p.reads_by_its_own_view(&mut d, RESULTS + 128);
        let got = d.results(48);
        assert_eq!([&got[..12], &got[16..28], &got[32..44]], [&p.holds(n)[..]; 3], "write {n}");
    }
    assert_eq!(files.small_counts(), [2, 2, 2, 1], "one texture for each list");
    // Once it is there it is read from where it is.
    files.settle();
    p.reads_by_its_own_view(&mut d, RESULTS);
    assert_eq!((d.results(12), files.small_counts()), (p.holds(3), [2, 2, 2, 1]));
    d.quiet();
}

/// A list finds the picture as one before it did, or a newer one, and never an older: though an older one has come to the slot meanwhile, though somebody has waited in vain for it,
/// and also for work that waits for nothing.
#[test]
fn no_list_finds_an_older_picture_than_one_before_it() {
    let Some((mut d, mut p)) = SmallPicture::new("never older") else { return };
    let files = d.r.views.files.clone();
    p.write(&d, 1);
    files.settle();
    p.is_wanted(&mut d, 2);
    // The third is laid out for the slot when the title writes the fourth.
    p.write(&d, 3);
    files.lay_one();
    p.write(&d, 4);
    assert_eq!(p.read(&mut d), p.holds(4));
    files.once();
    assert!(d.r.views.is_coming(60), "the fourth is on its way");
    assert_eq!(p.read(&mut d), p.holds(4), "the third has come to the slot");
    // Somebody waits in vain, and nobody waits for it after that.
    d.r.views.bring(60, None);
    assert!(!d.r.views.is_coming(60) && waits(&d) == [0, 1]);
    assert_eq!(p.read(&mut d), p.holds(4));
    // Draws wait for nothing. They find the picture in a ready table, and in one that is put together.
    let (plan, stage) = names_one_entry();
    let cells = vec![Cell { record: d.record(60) as u64, slot: 60, lasting: true, ..EMPTY }];
    let layout = d.layout(4, &[], &[], &[]);
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    d.rec.tables[0][0] = Table { layout, run: 60, stamp: 1 << 40 | 60, ..Default::default() };
    d.rec.tables[0][1] = Table { layout, run: NONE, cells: cells.clone(), stamp: 5, ..Default::default() };
    let taken = files.small_counts()[0];
    let words = [0, 1].map(|i| {
        // SAFETY: tables of lasting records, on the context's thread.
        let at = unsafe { d.rec.words(0, i, TABLE_A, false, &plan, 0, &stage) };
        u32::from_le_bytes(d.gpu.read_buffer(&d.r.views.tables.resource, at, 4).try_into().unwrap())
    });
    assert!(words[0] > SYSTEM && words[0] == words[1], "{words:?}");
    assert_eq!((files.small_counts()[0], waits(&d)), (taken + 1, [0, 1]), "one for both");
    // A dispatch behind them takes the next write along. A draw behind that, with the same table, finds what the dispatch did.
    p.write(&d, 5);
    d.rec.bring(60, true);
    let newest = d.rec.newest(60);
    // SAFETY: as above.
    let at = unsafe { d.rec.words(0, 1, TABLE_A, false, &plan, 0, &stage) };
    let word = u32::from_le_bytes(d.gpu.read_buffer(&d.r.views.tables.resource, at, 4).try_into().unwrap());
    assert!(newest != words[1] && word == newest, "{words:?}, {newest}, {word}");
    d.rec.end();
    // In a list where nothing was before it, the draw with the table that is put together takes the picture along itself.
    // SAFETY: as above.
    assert!(unsafe { d.rec.begin() });
    d.rec.tables[0][1] = Table { layout, run: NONE, cells: cells.clone(), stamp: 6, ..Default::default() };
    let taken = files.small_counts()[0];
    // SAFETY: as above.
    unsafe { d.rec.words(0, 1, TABLE_A, false, &plan, 0, &stage) };
    assert_eq!((files.small_counts()[0], waits(&d)), (taken + 1, [0, 1]));
    // In the next frame the slot itself shows what had come until then. A draw with a ready table, which names that slot, takes what is written after that along.
    files.settle();
    next_frame(&mut d);
    assert!(!d.rec.heap.is_behind(60));
    d.rec.tables[0][0] = Table { layout, run: 60, stamp: 1 << 40 | 60, ..Default::default() };
    p.write(&d, 6);
    // SAFETY: as above.
    let at = unsafe { d.rec.words(0, 0, TABLE_A, false, &plan, 0, &stage) };
    assert_eq!((at == Views::table(60, false), files.small_counts()[0], waits(&d)), (false, taken + 2, [0, 1]));
    d.rec.end();
    files.settle();
    assert_eq!(p.read(&mut d), p.holds(6));
    d.quiet();
}

/// What a slot showed before is not taken along for what it shows now.
#[test]
fn only_the_picture_a_slot_shows_now_is_taken_along() {
    let Some((mut d, mut p)) = SmallPicture::new("another") else { return };
    let files = d.r.views.files.clone();
    p.is_wanted(&mut d, 1);
    p.write(&d, 2);
    assert_eq!(p.read(&mut d), p.holds(2));
    // A large one of the title's in its place, which it writes as well.
    let large = super::super::files_tiles::tests::described(3, 256, 256, 1, 1, 42);
    let memory = vec![7u8; super::super::files_tiles::layout(&large).unwrap().size as usize];
    let at = memory.as_ptr() as u64;
    let mut desc = [0; 16];
    (desc[0], desc[1], desc[2], desc[5], desc[10], desc[11]) = (42, 4, 0x1688, 1, at as u32, (at >> 32) as u32);
    d.r.views.describe(60, &Says::Placed { unordered: false, resource: large, desc });
    files.settle();
    files.memory_written(at);
    p.write(&d, 3);
    assert!(d.r.views.is_coming(60) && d.r.views.to_take_along(60).is_none());
    files.settle();
    // And back again.
    p.shown(&d, 60);
    p.write(&d, 4);
    assert_eq!(p.read(&mut d), p.holds(4));
    // A view of it that is written while it is on its way is no reason to wait.
    p.write(&d, 5);
    p.shown(&d, 60);
    assert!(d.r.views.is_coming(60));
    assert_eq!((p.read(&mut d), waits(&d)), (p.holds(5), [0, 0]));
    d.quiet();
}

/// On Intel's cards no mesh pipeline may be in place when something is recorded behind it ([`mesh_rest`]). A mesh draw looks its views up while that of the one before still stands there:
/// what the list takes along then comes behind a plain pipeline.
#[test]
fn no_mesh_pipeline_stands_in_front_of_what_a_list_takes_along() {
    use super::super::card::{Intel, TEST_INTEL};
    TEST_INTEL.set(Some(Intel::First));
    let made = SmallPicture::new("behind a mesh");
    TEST_INTEL.set(None);
    let Some((mut d, mut p)) = made else { return };
    assert!(d.r.mesh_rest.is_some());
    p.is_wanted(&mut d, 1);
    d.rec.mesh = true;
    d.rec.bring(60, false);
    assert!(d.rec.mesh, "nothing was recorded");
    p.write(&d, 2);
    d.rec.bring(60, false);
    assert!(!d.rec.mesh && d.rec.newest(60) > SYSTEM);
    d.rec.mesh = true;
    d.rec.bring(60, false);
    assert!(d.rec.mesh, "the list has it already");
    d.rec.mesh = false;
    d.rec.end();
    d.quiet();
}

/// A table filled from the same numbers as in the frame before is left as it is. It is filled again when one of them is another, when somebody else had it
/// opened, and for another number of groups.
#[test]
fn a_table_that_stands_is_not_filled_again() {
    use super::super::records;
    const FILLS: u64 = 0x0560_ac64_6b35_8460;
    const SOURCE: &str = "RWTexture3D<float4> o : register(u0, space2); RWByteAddressBuffer ran : register(u4, space1);
        [numthreads(8, 8, 8)] void main(uint3 p : SV_DispatchThreadID) { if (all(p == 0)) ran.InterlockedAdd(0, 1); o[p] = 1; }";
    let Some(code) = compiled("cs_6_6", SOURCE) else { return };
    let data = Data { uavs: vec![[0, 1, 0, 4]], roots: [vec![], vec![], vec![ROOT_UAV]], ..Data::of(COMPUTE) }.written();
    let Some(mut d) = Desk::new("stands", &[(FILLS, 3, 0, data, code)], &[Object { programs: vec![(5, FILLS)], parts: vec![] }]) else { return };
    let volume = api::plain([4, 0, 0, 0, 8, 0, 8, 8 | 1 << 16, 10, 1, 0, 0, UNORDERED, 0], 0);
    put(d.record(40), records::of_object(true, Name::of(volume), Some(&[10, 8, 0, 0, 8, 0, 0, 0, 0, 0]), 0).expect("a record"));
    // SAFETY: the record written above.
    unsafe { d.r.views.record(40, d.record(40) as u64) };
    d.rec.first_use(volume, [0xffff; 3], true);
    let none = d.layout(1, &[], &[], &[]);
    let table = d.layout(2, &[], &[(4, 0)], &[(3, 1)]);
    let program = d.m.take(0x130);
    put(program + 0xe8, [none, table]);
    put(program + 0x108, [0u8, 1, 0xff, 0xff]);
    put(program + 0x112, [ROOT_UAV, 1]);
    put(program + 0x120, 1usize);
    d.set(at::PROGRAM, program);
    d.bind(1, 4, d.record(40));
    // (In 64 KiB that are wholly theirs, for the card is shown no less than that. Of a small block in the heap, the pages beside it may be nobody's.)
    let numbers = d.m.take(2 << 16).next_multiple_of(1 << 16);
    d.constants(3, numbers as u64, 0xa90);
    d.set(Pipe::Compute.values().3, RESULTS);
    d.write(RESULTS, &[0]);
    let whole = [u32::MAX, 0, 0, 0, 0, 0];
    let ran = |d: &mut Desk, groups: [u32; 3]| {
        d.raise(engine::table_bits(0) | engine::table_bits(1));
        d.rec.texture_barrier([6, 3], volume, whole);
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { d.rec.dispatch(groups, None) };
        d.rec.texture_barrier([3, 6], volume, whole);
        let ran = d.results(1)[0];
        d.r.frame();
        ran
    };
    assert_eq!([(); 3].map(|()| ran(&mut d, [1, 1, 1])), [1; 3]);
    put(numbers + 0x724, 33u32);
    assert_eq!([(); 2].map(|()| ran(&mut d, [1, 1, 1])), [2; 2]);
    // (Of these bytes the program reads none.)
    put(numbers + 0x100, 7u32);
    put(numbers + 0x728, 7u32);
    assert_eq!(ran(&mut d, [1, 1, 1]), 2);
    // SAFETY: the context's thread.
    assert!(unsafe { d.rec.begin() });
    d.rec.texture_barrier([6, 3], volume, whole);
    d.rec.texture_barrier([3, 6], volume, whole);
    assert_eq!([(); 2].map(|()| ran(&mut d, [1, 1, 1])), [3; 2]);
    assert_eq!([[1, 1, 2], [1, 1, 2], [1, 1, 1]].map(|groups| ran(&mut d, groups)), [4, 4, 5]);
    d.rec.segment();
    assert_eq!(d.count(|c| &c.stand), 6);
    assert!(d.r.line().contains("; 6 tables stood"), "{}", d.r.line());
    d.quiet();
}
