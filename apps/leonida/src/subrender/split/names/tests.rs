//! A model of the title's recording: contexts, passes that bind by name and
//! draw, the two table fills. A phase recorded in pieces on as many threads is
//! compared with the same phase recorded whole: every draw's table, what its
//! constants say, the draw state and the shared tables, in order.

use std::cell::{Cell, UnsafeCell};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

use super::super::{ends_at, one_at_a_time};
use super::*;

/// `LEONIDA_PHASE_SPLIT_NAMES`, for [`with_the_waits_off_the_pieces_go_through_and_what_is_wrong_is_counted`].
static WAITS: AtomicBool = AtomicBool::new(true);

pub(super) fn waits() -> bool {
    WAITS.load(Relaxed)
}

// The title's side.

/// Bytes of upload memory a context has here, and how many contexts.
const ROOM: usize = 1 << 20;
const CONTEXTS: usize = 6;
/// The card has this memory somewhere else than the processor.
const FURTHER: usize = 0x20_0000_0000;

fn arena() -> usize {
    static ARENA: OnceLock<usize> = OnceLock::new();
    *ARENA.get_or_init(|| {
        let memory = vec![0u64; ROOM * CONTEXTS / 8 + 32].leak();
        (memory.as_mut_ptr() as usize).next_multiple_of(256)
    })
}

/// In a context, words of this model's: which one it is, and how much of its
/// upload memory is used.
const WHICH_AT: usize = 0x8;
const USED_AT: usize = 0x10;

fn word(at: usize) -> *mut usize {
    at as *mut usize
}

extern "system" fn take(context: usize, bytes: u32, alignment: u32) -> usize {
    // SAFETY: a context of this model's, on the thread that records in it.
    unsafe {
        let used = word(context + USED_AT).read().next_multiple_of(alignment as usize);
        assert!(used + bytes as usize <= ROOM, "a context's upload memory is used up");
        word(context + USED_AT).write(used + bytes as usize);
        arena() + word(context + WHICH_AT).read() * ROOM + used
    }
}

/// A context's own view under a name, and where in it the descriptor's address is.
fn own_view(context: usize, name: usize) -> (usize, usize) {
    if name < SRVS {
        (context + 0x3_21A0 + name * 32, VIEW_BYTES_AT)
    } else if is_written(name) {
        (context + 0x4_07A0 + (name - SRVS) * 32, VIEW_BYTES_AT)
    } else {
        (context + 0x7440 + (name - SRVS - UAVS) * 64, CONSTANTS_BYTES_AT)
    }
}

/// Where the descriptors of a context's own views are.
fn descriptors(which: usize) -> usize {
    static ALL: OnceLock<usize> = OnceLock::new();
    *ALL.get_or_init(|| vec![[0u64; 4]; NAMES * CONTEXTS].leak().as_mut_ptr() as usize) + which * NAMES * 32
}

/// Binds `len` bytes from `from`, uploaded, as `name`.
///
/// # Safety
/// `context` is one of this model's, on the thread that records in it.
unsafe fn upload(context: usize, name: usize, from: *const u8, len: usize, stride: u64) -> usize {
    // SAFETY: by contract.
    unsafe {
        let at = take(context, len as u32, 16);
        std::ptr::copy_nonoverlapping(from, at as *mut u8, len);
        let bytes = descriptors(word(context + WHICH_AT).read()) + name * 32;
        let records = (len as u64).div_ceil(stride);
        (bytes as *mut [u64; 4]).write([(at + FURTHER) as u64 | stride << 48, 0x2403C << 32 | records, 0, 0]);
        let (view, to) = own_view(context, name);
        word(view + to).write(bytes);
        slot(context, name).write(view);
        if let Some(len) = length_at(context, name) {
            len.write(0);
        }
        at
    }
}

extern "system" fn constants(context: usize, number: u32, bytes: *const u8, len: usize) -> usize {
    // SAFETY: as `upload`.
    unsafe {
        let changed = word(context + NAMES_CHANGED_AT);
        changed.write(changed.read() | 0x1000 << (number & 3));
        upload(context, SRVS + UAVS + (number >> 2) as usize, bytes, len, 16)
    }
}

extern "system" fn note(_: usize, _: u32, _: usize) {}

pub(in crate::subrender::split) fn uploads() -> Option<&'static Uploads> {
    static UPLOADS: OnceLock<Uploads> = OnceLock::new();
    Some(UPLOADS.get_or_init(|| Uploads { cpu: arena(), card: arena() + FURTHER, len: ROOM * CONTEXTS, take, constants, note }))
}

/// In a context of this model's: the viewport of the thread that records in it.
const VIEWPORT_AT: usize = 0x3_0000;

pub(in crate::subrender::split) fn viewport() -> usize {
    match CONTEXT.get() {
        0 => 0,
        context => context + VIEWPORT_AT,
    }
}

pub(in crate::subrender::split) fn thread_block() -> usize {
    0
}

/// In a context of this model's: the constants of the thread that records in it, each
/// block a kibibyte behind the one before or two, and its word of what changed; and the
/// one block that was sent last.
const OWN_AT: usize = 0x3_1000;
const OWN_CHANGED_AT: usize = OWN_AT + 0x1000;
const SENT_AT: usize = OWN_AT + 0x1020;
/// The block a program sets values of, and how many.
const OWN_BLOCK: usize = 4;
const OWN_WORDS: usize = 8;

pub(in crate::subrender::split) fn own_elements() -> Vec<found::Element> {
    let context = CONTEXT.get();
    if context == 0 {
        return Vec::new();
    }
    let mut at = context + OWN_AT;
    let blocks = constants::BLOCKS.iter().map(|&(array, len, _)| {
        at += len;
        found::Element { array, at: at - len, len }
    });
    blocks.chain([found::Element { array: constants::CHANGED, at: context + OWN_CHANGED_AT, len: 4 }]).collect()
}
/// Where the thread that records in `context` has [`OWN_BLOCK`].
fn own_block(context: usize) -> *mut u32 {
    (context + OWN_AT + constants::BLOCKS[..OWN_BLOCK].iter().map(|b| b.1).sum::<usize>()) as *mut u32
}

/// # Safety
/// `context` is one of this model's, on the thread that records in it.
unsafe fn viewport_words(context: usize, to: &mut [u64; VIEWPORT]) {
    // SAFETY: by contract.
    unsafe { std::ptr::copy_nonoverlapping((context + VIEWPORT_AT) as *const u64, to.as_mut_ptr(), VIEWPORT) };
}

/// A context of the title's.
struct Context {
    memory: Box<[UnsafeCell<u64>]>,
    which: usize,
}

// SAFETY: as the title's: one thread records in it, others read a name.
unsafe impl Sync for Context {}

impl Context {
    fn new(which: usize) -> Self {
        Self { memory: (0..CONTEXT_LEN / 8 + 8).map(|_| UnsafeCell::new(0)).collect(), which }
    }

    fn at(&self) -> usize {
        (self.memory.as_ptr() as usize).next_multiple_of(64)
    }

    /// As a task finds it.
    fn cleared(&self) {
        // SAFETY: nobody records in it.
        unsafe {
            std::ptr::write_bytes(self.at() as *mut u8, 0, CONTEXT_LEN);
            word(self.at() + WHICH_AT).write(self.which);
        }
    }

    /// As it is once its task is done: another's, and so is its upload memory.
    fn reused(&self) {
        // SAFETY: as above.
        unsafe {
            std::ptr::write_bytes(self.at() as *mut u8, 0xDD, CONTEXT_LEN);
            std::ptr::write_bytes((arena() + self.which * ROOM) as *mut u8, 0xDD, 0x1_0000);
            std::ptr::write_bytes(descriptors(self.which) as *mut u8, 0xDD, NAMES * 32);
        }
    }
}

/// A view the title keeps: number `n` of many.
fn title_view(n: usize) -> usize {
    static ALL: OnceLock<Vec<View>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let mut all: Vec<View> = (0..512).map(|n| View { words: [0; 8], bytes: [0x7000_0000 + n * 0x100, n, !n, 7] }).collect();
        for view in &mut all {
            let bytes = view.bytes.as_ptr() as usize;
            view.words[VIEW_BYTES_AT / 8] = bytes;
            view.words[CONSTANTS_BYTES_AT / 8] = bytes;
        }
        all
    });
    &raw const all[n] as usize
}

/// The title's own bytes, `n` of many.
fn title_bytes(n: usize) -> &'static [u8] {
    static ALL: OnceLock<Vec<u8>> = OnceLock::new();
    &ALL.get_or_init(|| (0..64 * 256usize).map(|i| (i / 256 * 31 + i % 256) as u8).collect())[n * 256..][..256]
}

/// What the card finds in one entry of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Nothing,
    View([u64; 4]),
    /// The bytes shown, and as what they are read.
    Shows(Vec<u8>, u64),
    /// A view that is written: where.
    Written([u64; 4]),
}

/// The title's fill of a table from its names (`counts` as `serve` has them).
///
/// # Safety
/// As `upload`; `layout` as long as `counts` says.
unsafe fn fill(context: usize, layout: usize, counts: [usize; 3]) -> Vec<Entry> {
    let mut out = Vec::new();
    // SAFETY: by contract.
    unsafe {
        each_name(layout, counts, |name| {
            let len = length_at(context, name).map_or(0, |len| len.read());
            if len != 0 {
                upload(context, name, slot(context, name).read() as *const u8, len.into(), if name < SRVS { 4 } else { 16 });
            }
            let at = slot(context, name).read();
            if at == 0 {
                out.push(Entry::Nothing);
                return;
            }
            let bytes = descriptor(name, at);
            let (from, len) = shown(&bytes);
            out.push(match uploads().unwrap().holds(from, len.max(1)) {
                Some(_) if is_written(name) => Entry::Written(bytes),
                Some(from) => Entry::Shows(std::slice::from_raw_parts((arena() + from) as *const u8, len).to_vec(), bytes[1]),
                None => Entry::View(bytes),
            });
        });
    }
    out
}

/// A table's layout, and how many entries it has of each kind.
fn layout(names: &[usize]) -> (Vec<u32>, [usize; 3]) {
    let of = |from: usize, many: usize| names.iter().filter(move |n| (from..from + many).contains(*n)).map(move |n| (n - from) as u32);
    let kinds: [Vec<u32>; 3] = [of(0, SRVS).collect(), of(SRVS, UAVS).collect(), of(SRVS + UAVS, CBVS).collect()];
    let counts = kinds.each_ref().map(Vec::len);
    let mut words = vec![0u32; 6];
    words[2] = u32::from_le_bytes([0, 0, 0, counts[0] as u8]);
    words[3] = u32::from_le_bytes([0, counts[1] as u8, 0, counts[2] as u8]);
    // (The bits above the name say where in the table the entry goes.)
    words.extend(kinds.concat().iter().enumerate().map(|(i, n)| n | (i as u32) << 16));
    (words, counts)
}

// The phase.

/// Something a pass does.
#[derive(Clone, Debug)]
enum Op {
    Bind(usize, usize),
    Unbind(usize),
    /// Constants, or bytes for a view, uploaded: what they say changes from frame
    /// to frame. A view that is written is one of memory taken for it.
    Upload(usize, u8),
    /// The title's own bytes, uploaded at the first read.
    Bytes(usize, usize),
    /// A draw: its table's names.
    Draw(Vec<usize>),
    /// Binds a global block, whose function binds some names and whose table
    /// takes others.
    Block(usize),
    /// Stores a field of the draw state.
    State(usize, u8),
    /// Binds a shared table of a kind.
    Table(usize, usize),
    /// Writes a word of the thread's viewport that is not its world matrix's.
    Viewport(usize, u8),
    /// Sets a world matrix of the pass's own; or the identity, unless the viewport
    /// says that it has it.
    World(u8),
    Identity,
    /// Makes the composites of the viewport anew, of its world matrix.
    Composites,
    /// Sets a field of the draw state for a draw, and puts back what was there.
    StateForADraw(usize, u8, Vec<usize>),
    /// Holds the thread up, for so many microseconds.
    Pause(u64),
    /// Sets one of the constants the thread keeps, if it is not that; what it says with
    /// the frame's number in it, or without.
    Constant(usize, u32, bool),
    /// A draw that reads them: the block is sent if it changed.
    Constants,
}

/// A pass, in the frames whose number leaves `rest` by `every`.
#[derive(Clone, Debug)]
struct Pass {
    ops: Vec<Op>,
    every: u32,
    rest: u32,
}

impl Pass {
    fn always(op: Op) -> Self {
        Self { ops: vec![op], every: 1, rest: 0 }
    }
}

/// The passes of each step.
type Program = Vec<Vec<Pass>>;

/// The names in use: a few of each kind, the ends of the arrays among them.
fn some_names() -> Vec<usize> {
    let of = |from: usize, many: usize, n: usize| (0..n).map(move |i| from + (1 + i) * 37 % many).chain([from, from + many - 1]);
    of(0, SRVS, 24).chain(of(SRVS, UAVS, 6)).chain(of(SRVS + UAVS, CBVS, 12)).collect()
}

fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

const MODEL_BLOCKS: usize = 4;

/// A phase like the title's: names bound, bound anew, taken away, and read behind
/// where they were bound; with `sometimes`, some passes in some frames only.
fn program(phase: u8, seed: u64, sometimes: bool) -> Program {
    let names = some_names();
    let seed = &mut (seed | 1);
    let of = |seed: &mut u64, n: usize| (rng(seed) % n as u64) as usize;
    let uploaded = |name: usize| !(SRVS..SRVS + UAVS).contains(&name);
    (0..steps::steps_of(phase))
        .map(|_| {
            (0..1 + of(seed, 3))
                .map(|_| {
                    let every = if sometimes && of(seed, 4) == 0 { 2 + of(seed, 3) as u32 } else { 1 };
                    let ops = (0..2 + of(seed, 7))
                        .map(|_| {
                            let name = names[of(seed, names.len())];
                            match of(seed, 20) {
                                0..=3 => Op::Bind(name, of(seed, 512)),
                                4 => Op::Unbind(name),
                                5 | 6 => Op::Upload(name, of(seed, 256) as u8),
                                7 if uploaded(name) => Op::Bytes(name, of(seed, 64)),
                                8 => Op::Block(of(seed, MODEL_BLOCKS)),
                                9 if of(seed, 2) == 0 => {
                                    let names = (0..2).map(|_| names[of(seed, names.len())]).collect();
                                    Op::StateForADraw(STENCIL_VALUE + of(seed, 4), of(seed, 5) as u8, names)
                                }
                                9 => Op::State(of(seed, FIELDS - 2), of(seed, 5) as u8),
                                10 if of(seed, 3) == 0 => Op::Table(of(seed, TABLES), of(seed, 3)),
                                11 if phase == 0 => match of(seed, 9) {
                                    0 => Op::Viewport(of(seed, VIEWPORT), of(seed, 3) as u8),
                                    1 | 2 => Op::World(of(seed, 5) as u8),
                                    3..=5 => Op::Identity,
                                    _ => Op::Composites,
                                },
                                _ => Op::Draw((0..1 + of(seed, 6)).map(|_| names[of(seed, names.len())]).collect()),
                            }
                        })
                        .collect();
                    Pass { ops, every, rest: of(seed, every as usize) as u32 }
                })
                .collect()
        })
        .collect()
}

/// What is recorded: a draw's table, the draw state the card has for it, the shared
/// tables bound and the viewport but for its world matrix; composites, by the world
/// matrix they are made of; or a block's table.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Recorded {
    Draw(Vec<Entry>, Vec<u64>, [usize; TABLES], Vec<u64>),
    Composites(Vec<u64>),
    Constants(Vec<u32>),
    Block(usize, Vec<Entry>),
}

/// The frame's global blocks: written by the first to bind each.
struct Blocks {
    written: [AtomicBool; MODEL_BLOCKS],
    tables: [Mutex<Vec<Entry>>; MODEL_BLOCKS],
}

impl Blocks {
    fn new() -> Self {
        Self { written: [const { AtomicBool::new(false) }; MODEL_BLOCKS], tables: [const { Mutex::new(Vec::new()) }; MODEL_BLOCKS] }
    }
}

/// What holds a thread up, anywhere: by a number of its own.
struct Delays(u64);

impl Delays {
    fn some(&mut self) {
        match rng(&mut self.0) % 32 {
            0 => std::thread::sleep(std::time::Duration::from_micros(1)),
            1..=3 => std::thread::yield_now(),
            n @ 4..=9 => (0..n * 30).for_each(|_| std::hint::spin_loop()),
            _ => {}
        }
    }
}

struct Thread<'a> {
    context: usize,
    blocks: &'a Blocks,
    frame: u32,
    delays: Option<Delays>,
    /// What the title applied to its list: the key of the pipeline, and the stencil value.
    applied: Cell<[u64; 5]>,
    out: Vec<Recorded>,
}

/// The name the constants of a world matrix are bound under, by what sets one; no
/// other pass binds it.
const WORLD_NAME: usize = SRVS + UAVS + 200;

/// A viewport's world matrix in this model: rows whose last word is 0, as any the
/// title sets, and what it makes of it.
fn world_of(n: u64) -> [u64; VIEWPORT] {
    let mut words = [0; VIEWPORT];
    for (w, word) in words.iter_mut().enumerate().filter(|(w, _)| WORLD_BITS[*w] == u64::MAX) {
        *word = if w < 8 && w % 2 == 1 { n } else { n << 32 | (w as u64) << 8 };
    }
    words
}

impl Thread<'_> {
    /// As the title ahead of a draw: what changed of the draw state is applied to
    /// the list. A pipeline that is set needs no key; every third pipeline has
    /// stencil, every fifth blends by the factor. A state is looked up by its number,
    /// which must be one the title made; the blend state whatever the pipeline, for
    /// whether the factor applied is the context's (of every other state) or none.
    /// What the card has then: `None` for what it does not look at.
    ///
    /// # Safety
    /// As [`Thread::run`].
    unsafe fn draw_state(&self, names: &[usize]) -> Vec<u64> {
        const NOT_LOOKED_AT: u64 = u64::MAX;
        let context = self.context;
        let of = names.iter().sum::<usize>();
        let (set, has_stencil, by_factor) = (of % 4 == 0, of % 3 == 0, of % 5 == 1);
        // SAFETY: by contract.
        unsafe {
            let field = |i: usize| field(context, STATE[i].at, STATE[i].len);
            let looked_up = |i: usize| {
                let number = field(i);
                assert_ne!(Some(number), mark_of(i), "the title looks up a {} it never made", STATE[i].name);
                number
            };
            word(context + PIPELINE_AT).write(usize::from(set));
            let changed = (context + STATE_CHANGED_AT) as *mut u64;
            let changes = changed.replace(0);
            let apply = |changes: u64| {
                let mut applied = self.applied.get();
                if changes & KEY_CHANGES != 0 && !set {
                    [applied[0], applied[1], applied[2]] = [DEPTH_STATE, BLEND_STATE, RASTER_STATE].map(looked_up);
                }
                word(context + APPLIED_PIPELINE_AT).write(4 | usize::from(has_stencil) | usize::from(by_factor) << 1);
                // (That another pipeline is applied it finds on the way.)
                if (changes | 1 << 22) & 0x4050_0000 != 0 {
                    applied[4] = if looked_up(BLEND_STATE) % 2 == 1 { field(0) } else { 1 };
                    ((context + STATE[BLEND_STATE].at + APPLIED) as *mut u16).write(field(BLEND_STATE) as u16);
                }
                if changes & STENCIL_CHANGE != 0 {
                    applied[3] = field(STENCIL_VALUE);
                    // (As the title: this one's applied copy is the function's own to write.)
                    ((context + STATE[STENCIL_VALUE].at + APPLIED) as *mut u32).write(applied[3] as u32);
                }
                self.applied.set(applied);
                0
            };
            // (Another pipeline is a change by itself.)
            let changes = changes | 0x1_0000;
            match steps::here().filter(|here| here.from != 0) {
                Some(here) => state_applied(&here, context, changes, apply, |at| Takes { stencil: at & 1 != 0, factor: at & 2 != 0 }),
                None => apply(changes),
            };
            let [depth, blend, raster, stencil, factor] = self.applied.get();
            let key = if set { [NOT_LOOKED_AT; 3] } else { [depth, blend, raster] };
            let rest = (0..FIELDS - 2).filter(|&i| mark_of(i).is_none()).map(field);
            let taken = [(has_stencil, stencil), (by_factor, factor)].map(|(is, value)| if is { value } else { NOT_LOOKED_AT });
            rest.chain(key).chain(taken).collect()
        }
    }

    /// # Safety
    /// As [`Thread::run`].
    unsafe fn draw(&mut self, names: &[usize]) {
        let context = self.context;
        // SAFETY: by contract.
        unsafe {
            let mut read = names.to_vec();
            if names.iter().sum::<usize>() % 5 == 0 {
                read.push(WORLD_NAME);
            }
            let (layout, counts) = layout(&read);
            let given = table_read(context + FILL_AT, layout.as_ptr() as usize);
            let table = fill(context, layout.as_ptr() as usize, counts);
            if given {
                table_filled();
            }
            let state = self.draw_state(names);
            let mut seen = [0; VIEWPORT];
            viewport_words(context, &mut seen);
            let rest = seen.iter().enumerate().map(|(w, word)| word & Part::Rest.of(w)).collect();
            self.out.push(Recorded::Draw(table, state, tables_of(context), rest));
        }
    }

    /// # Safety
    /// As [`Thread::run`].
    unsafe fn set_world(&self, n: u64, identity: bool) {
        let at = self.context + VIEWPORT_AT;
        // SAFETY: by contract.
        unsafe {
            for (w, word) in world_of(n).into_iter().enumerate().filter(|(w, _)| WORLD_BITS[*w] == u64::MAX) {
                ((at + w * 8) as *mut u64).write(word);
            }
            ((at + IS_IDENTITY_AT) as *mut u8).write(identity.into());
            // (A draw reads it by name: what set one bound it.)
            let bytes = [n as u8; 64];
            upload(self.context, WORLD_NAME, bytes.as_ptr(), bytes.len(), 16);
        }
    }

    fn run(&mut self, op: &Op) {
        let context = self.context;
        if let Some(delays) = &mut self.delays {
            delays.some();
        }
        // SAFETY: this model's own memory, on the thread that records in the context.
        unsafe {
            match op {
                Op::Bind(name, n) => self.bind(*name, title_view(*n)),
                Op::Unbind(name) => self.bind(*name, 0),
                // (The same place in every context: what stands for the whole phase's is told by it.)
                Op::Upload(name, n) if is_written(*name) => {
                    let (view, to) = own_view(context, *name);
                    let bytes = descriptors(word(context + WHICH_AT).read()) + name * 32;
                    (bytes as *mut [u64; 4]).write([(arena() + FURTHER + usize::from(*n / 64) * 16) as u64, 16, self.frame.into(), u64::from(*n % 64)]);
                    word(view + to).write(bytes);
                    slot(context, *name).write(view);
                }
                Op::Upload(name, n) => {
                    let bytes: Vec<u8> = (0..64u32).map(|i| (i + self.frame * 7) as u8 ^ n).collect();
                    upload(context, *name, bytes.as_ptr(), bytes.len(), if *name < SRVS { 4 } else { 16 });
                }
                Op::Bytes(name, n) => {
                    slot(context, *name).write(title_bytes(*n).as_ptr() as usize);
                    length_at(context, *name).unwrap().write(64);
                }
                Op::Draw(names) => self.draw(names),
                Op::StateForADraw(i, value, names) => {
                    let before = state_of(context);
                    let mut to = before;
                    to[*i] = u64::from(*value);
                    set_state(context, &to);
                    self.draw(names);
                    let mut to = state_of(context);
                    to[*i] = before[*i];
                    set_state(context, &to);
                }
                // (1: the identity's.)
                Op::World(n) => self.set_world(2 + u64::from(*n) + u64::from(self.frame) * 8, false),
                Op::Identity => {
                    if ((context + VIEWPORT_AT + IS_IDENTITY_AT) as *const u8).read() == 0 {
                        self.set_world(1, true);
                    }
                }
                Op::Composites => {
                    if let Some(here) = steps::here().filter(|here| here.from != 0) {
                        world_read(&here, context + VIEWPORT_AT);
                    }
                    let mut seen = [0; VIEWPORT];
                    viewport_words(context, &mut seen);
                    // (The byte is not the matrix.)
                    self.out.push(Recorded::Composites((0..VIEWPORT).filter(|&w| WORLD_BITS[w] == u64::MAX).map(|w| seen[w]).collect()));
                }
                Op::Block(block) => self.block(*block),
                Op::State(field, value) => {
                    let mut state = state_of(context);
                    state[*field] = u64::from(*value);
                    set_state(context, &state);
                }
                Op::Pause(us) if self.delays.is_some() => std::thread::sleep(std::time::Duration::from_micros(*us)),
                Op::Pause(_) => {}
                Op::Constant(i, value, moves) => {
                    let (to, value) = (own_block(context).add(*i), value + if *moves { self.frame << 8 } else { 0 });
                    if to.read() != value {
                        to.write(value);
                        *((context + OWN_CHANGED_AT) as *mut u32) |= constants::BLOCKS[OWN_BLOCK].2;
                    }
                }
                Op::Constants => {
                    let (changed, sent) = ((context + OWN_CHANGED_AT) as *mut u32, (context + SENT_AT) as *mut u32);
                    if changed.read() & constants::BLOCKS[OWN_BLOCK].2 != 0 {
                        std::ptr::copy_nonoverlapping(own_block(context), sent, OWN_WORDS);
                        changed.write(0);
                    }
                    self.out.push(Recorded::Constants((0..OWN_WORDS).map(|i| sent.add(i).read()).collect()));
                }
                Op::Viewport(at, n) => {
                    let word = word(context + VIEWPORT_AT + at * 8).cast::<u64>();
                    let to = 0x9000 + u64::from(*n) + u64::from(self.frame);
                    word.write(word.read() & WORLD_BITS[*at] | to & Part::Rest.of(*at));
                }
                // (The title has two of each, taken in turn.)
                Op::Table(k, n) => word(context + TABLES_AT + k * 8).write(0x5000 + n * 64 + (self.frame as usize & 1) * 8),
            }
        }
    }

    /// As the title does: compared first, stored if it differs.
    ///
    /// # Safety
    /// As [`Thread::run`].
    unsafe fn bind(&self, name: usize, view: usize) {
        // SAFETY: by contract.
        unsafe {
            if slot(self.context, name).read() != view {
                slot(self.context, name).write(view);
                if let Some(len) = length_at(self.context, name) {
                    len.write(0);
                }
            }
        }
    }

    /// As `crate::hooks` and the title do.
    ///
    /// # Safety
    /// As [`Thread::run`].
    unsafe fn block(&mut self, block: usize) {
        let names = some_names();
        let takes: Vec<usize> = (0..5).map(|i| names[(block * 11 + i * 7) % names.len()]).collect();
        let (layout, counts) = layout(&takes);
        let layout = layout.as_ptr() as usize;
        let blocks = self.blocks;
        let written = || blocks.written[block].load(Ordering::Acquire);
        let here = steps::here();
        // SAFETY: by contract.
        unsafe {
            if let Some(here) = &here {
                block_turn(here, block, false, written);
                if here.from != 0 && !written() {
                    block_first(here, layout, false);
                }
            }
            let mut table = blocks.tables[block].lock().unwrap();
            if !written() {
                self.bind(takes[0], title_view(block + 40));
                self.bind(takes[1], title_view(block + 50));
                *table = fill(self.context, layout, counts);
                if let Some(here) = here.filter(|here| here.whole) {
                    block_filled(&here, layout);
                }
                blocks.written[block].store(true, Ordering::Release);
            }
            self.out.push(Recorded::Block(block, table.clone()));
        }
    }
}

/// Records what `here` has of `program`; without it all of it, unseen. `seed`: of
/// the delays (0: none).
fn record(program: &Program, here: Option<Here>, context: &Context, blocks: &Blocks, frame: u32, seed: u64) -> Vec<Recorded> {
    context.cleared();
    let delays = (seed != 0).then_some(Delays(seed));
    let mut thread = Thread { context: context.at(), blocks, frame, delays, applied: Cell::new([0; 5]), out: Vec::new() };
    // (On a new list nothing is applied yet: all of it changed.)
    // SAFETY: the context is this thread's.
    unsafe { ((thread.context + STATE_CHANGED_AT) as *mut u64).write(u64::MAX) };
    if let Some(here) = here {
        steps::begin(here);
        // SAFETY: the context is this thread's until `left`.
        unsafe { begin(&here, thread.context) };
    }
    // What the phase before left on this thread, and nothing sent on the new list.
    // SAFETY: as above.
    unsafe {
        for i in 0..OWN_WORDS {
            own_block(thread.context).add(i).write(0xBAD0_0000 + frame * 16 + i as u32 + (seed as u32 & 0xFF00));
            ((thread.context + SENT_AT) as *mut u32).add(i).write(0xDEAD);
        }
        ((thread.context + OWN_CHANGED_AT) as *mut u32).write(0);
    }
    // The prologue, which every piece runs: it draws nothing.
    thread.run(&Op::Bind(some_names()[3], 9));
    thread.run(&Op::Upload(some_names()[4], 200));
    thread.run(&Op::Identity);
    let (phase, from) = here.map_or((0, 0), |here| (here.phase, usize::from(here.from)));
    match here {
        Some(here) if from != 0 => {
            // SAFETY: as above.
            unsafe { start_empty(&here) };
        }
        Some(here) => prologue_ended(&here),
        None => {}
    }
    for (step, passes) in program.iter().enumerate().skip(from) {
        if step > from && ends_at(phase, step as u8) {
            break;
        }
        for op in passes.iter().filter(|p| frame % p.every == p.rest).flat_map(|p| &p.ops) {
            thread.run(op);
        }
    }
    if let Some(here) = here {
        left(&here, here.is_last());
        steps::left(&here);
        steps::forget();
        context.reused();
    }
    thread.out
}

/// The phase's knowledge as at the start of the process.
fn forget(phase: u8) -> &'static Phase {
    let p = &PHASES[usize::from(phase)];
    let zero = |words: &[AtomicU64]| words.iter().for_each(|w| w.store(0, Relaxed));
    for words in [&p.bound[..], &p.tables, &p.blocks, &p.early, &p.early_now, &p.counts, &p.states, std::slice::from_ref(&p.viewport), std::slice::from_ref(&p.world)] {
        zero(words);
    }
    constants::forget(phase);
    p.nothing.iter().for_each(|bits| zero(bits));
    p.state.iter().for_each(|state| zero(state));
    p.viewport_moves.iter().for_each(|words| zero(words));
    p.last.iter().for_each(|names| zero(names));
    p.again_same.iter().flatten().for_each(|n| n.store(0, Relaxed));
    p.state_seen.iter().for_each(|seen| seen.store(false, Relaxed));
    p.state_moves.iter().chain(&p.state_varies).chain(&p.tables_move).chain(&p.waits).for_each(|bits| bits.store(0, Relaxed));
    p.left.store(LEARN, Relaxed);
    p.again.store(AGAIN, Relaxed);
    for flag in [&p.corrected, &p.ran_whole, &p.saw_async, &p.lost] {
        flag.store(false, Relaxed);
    }
    p
}

/// A run of frames of `program`.
struct Frames<'a> {
    phase: u8,
    program: &'a Program,
    contexts: Vec<Context>,
    frame: u32,
}

impl<'a> Frames<'a> {
    fn new(phase: u8, program: &'a Program) -> Self {
        Self { phase, program, contexts: (0..CONTEXTS).map(Context::new).collect(), frame: 0 }
    }

    fn unseen(&self) -> Vec<Recorded> {
        record(self.program, None, &self.contexts[CONTEXTS - 1], &Blocks::new(), self.frame, 0)
    }

    /// One whole frame, looked at.
    fn whole(&mut self) {
        let here = Here::of(self.phase, 0, 1);
        let recorded = record(self.program, Some(here), &self.contexts[0], &Blocks::new(), self.frame, 0);
        assert_eq!(recorded, self.unseen(), "looking at a phase changes nothing of it");
        PHASES[usize::from(self.phase)].frame_ended(self.phase, 0, "test");
        self.frame += 1;
    }

    /// One frame in `pieces` on as many threads: whether it was as the whole one,
    /// and how much was given wrong.
    fn pieces(&mut self, pieces: u8, seed: u64) -> (bool, u64) {
        let known = &PHASES[usize::from(self.phase)];
        known.frame_started(self.phase, pieces);
        steps::frame_started(self.phase);
        let blocks = Blocks::new();
        let recorded: Vec<Recorded> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..pieces)
                .map(|piece| {
                    let (blocks, context, program, frame) = (&blocks, &self.contexts[usize::from(piece)], self.program, self.frame);
                    let here = Here::of(self.phase, piece, pieces);
                    let seed = (seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(u32::from(piece) * 7) | 1;
                    s.spawn(move || {
                        // (They begin in any order.)
                        Delays(seed.rotate_left(9)).some();
                        record(program, Some(here), context, blocks, frame, seed)
                    })
                })
                .collect();
            threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        known.frame_ended(self.phase, pieces, "test");
        let wrong = known.counts[Count::Wrong as usize].swap(0, Relaxed) + known.counts[Count::WrongState as usize].swap(0, Relaxed);
        let whole = self.unseen();
        let same = recorded == whole;
        if !same {
            let at = recorded.iter().zip(&whole).position(|(piece, whole)| piece != whole);
            let short = |of: &Recorded| match of {
                Recorded::Draw(table, state, tables, _) => format!("{table:?} state {state:x?} tables {tables:x?}").chars().take(900).collect(),
                other => format!("{other:x?}"),
            };
            println!("frame {} differs at {at:?} of {}: {:?}", self.frame, whole.len(), at.map(|at| [short(&recorded[at]), short(&whole[at])]));
        }
        self.frame += 1;
        (same, wrong)
    }
}

/// The cuts of `phase` in `pieces`, by their numbers.
fn cuts(phase: u8, pieces: u8) -> Vec<usize> {
    let (bounds, n) = steps::bounds(phase, pieces);
    bounds[1..n].iter().map(|&step| steps::cut_of(phase, step)).collect()
}

/// Phases of `programs` kinds in every way they are split, in as many orders of
/// the threads as `orders` says for five pieces: each as the whole phase.
fn in_every_order(programs: &[(u64, bool)], orders: u64) {
    // Lighting in five to two pieces, phase 11 in two.
    for (phase, pieces, orders) in [(0, 5, orders), (0, 4, orders / 3), (0, 3, orders / 3), (0, 2, orders / 3), (1, 2, orders / 3)] {
        for &(seed, sometimes) in programs {
            let known = forget(phase);
            let program = program(phase, seed * 0x1234_5677 + u64::from(phase), sometimes);
            let mut frames = Frames::new(phase, &program);
            (0..LEARN).for_each(|_| frames.whole());
            assert_eq!(known.stays_whole(phase, cuts(phase, pieces)), None);
            for n in 0..orders {
                let (same, wrong) = frames.pieces(pieces, seed * 1000 + n);
                let given_up = steps::GIVEN_UP.load(Relaxed);
                assert!(same && wrong == 0, "phase {phase} in {pieces}, program {seed}, frame {n}: same {same}, wrong {wrong}, waits given up {given_up}");
            }
            assert!(known.counts[Count::Given as usize].load(Relaxed) > orders, "the pieces did ask for names");
        }
    }
}

#[test]
fn a_phase_in_pieces_records_what_the_whole_phase_does_whatever_the_threads_do() {
    let _one = one_at_a_time();
    // (5000 binds a shared table for a moment, which a later piece read in one order of a hundred.)
    in_every_order(&[(3, false), (77, true), (1234, true), (5000, false)], 400);
}

/// The same for longer: 60 phases, 72 000 orders.
#[test]
#[ignore = "takes minutes"]
fn sixty_phases_in_pieces_record_what_the_whole_ones_do() {
    let _one = one_at_a_time();
    let programs: Vec<(u64, bool)> = (0..60).map(|n| (5000 + n * 17, n % 3 != 0)).collect();
    in_every_order(&programs, 600);
}

#[test]
fn a_pass_never_seen_before_is_waited_for_or_seen_to_have_been_missed() {
    let _one = one_at_a_time();
    let known = forget(0);
    let name = some_names()[7];
    // Bound early for good; and, late, by the second piece, in one frame of eighty.
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    program[2].push(Pass::always(Op::Bind(name, 1)));
    program[29].push(Pass::always(Op::Pause(2_000)));
    program[30].push(Pass { ops: vec![Op::Bind(name, 2)], every: 80, rest: 40 });
    program[36].push(Pass::always(Op::Draw(vec![name])));
    let mut frames = Frames::new(0, &program);
    // The whole phase is looked at while that pass is away.
    (0..40).for_each(|_| frames.whole());
    known.left.store(0, Relaxed);
    let (mut missed, mut n) = (0, 0u64);
    while missed == 0 && n < 100 {
        frames.frame = 40;
        let (same, wrong) = frames.pieces(4, n);
        assert_eq!(same, wrong == 0, "a wrong picture is always seen: frame {n}");
        missed += wrong;
        n += 1;
        if missed == 0 {
            // It came in time: as if it had not been seen.
            known.bound[name].store(1 << 2, Relaxed);
        }
    }
    assert!(missed > 0, "the reader is ahead of a pass it does not know");
    assert_eq!(known.stays_whole(0, cuts(0, 4)), Some(Whole::Again));
    assert_ne!(known.bound[name].load(Relaxed) & 1 << 30, 0, "from now on it is waited for");
    (0..AGAIN).for_each(|_| frames.whole());
    assert_eq!(known.stays_whole(0, cuts(0, 4)), None);
    for n in 0..50 {
        frames.frame = 40;
        assert_eq!(frames.pieces(4, 7000 + n), (true, 0));
    }
}

#[test]
fn without_the_wait_for_a_names_last_binding_some_order_goes_wrong() {
    let _one = one_at_a_time();
    let known = forget(0);
    let program = program(0, 5 * 0x1234_5677, false);
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    let mut wrong = 0;
    for n in 0..60 {
        // What is known of the steps is taken away: nothing is waited for.
        known.bound.iter().for_each(|steps| steps.store(0, Relaxed));
        known.nothing.iter().flatten().for_each(|word| word.store(u64::MAX, Relaxed));
        let (same, seen) = frames.pieces(4, n);
        assert!(same || seen != 0, "a wrong picture is always seen");
        wrong += u32::from(!same);
    }
    assert!(wrong > 10, "{wrong} of 60");
}

#[test]
fn with_the_waits_off_the_pieces_go_through_and_what_is_wrong_is_counted() {
    let _one = one_at_a_time();
    let known = forget(0);
    let program = program(0, 9 * 0x1234_5677, true);
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    WAITS.store(false, Relaxed);
    let mut wrong = 0;
    for n in 0..60 {
        let (same, seen) = frames.pieces(4, n);
        assert!(same || seen != 0, "a wrong picture is always seen");
        wrong += u32::from(!same);
    }
    WAITS.store(true, Relaxed);
    assert!(wrong > 10, "{wrong} of 60");
    assert_eq!(known.stays_whole(0, cuts(0, 4)), None, "it is for measuring");
}

#[test]
fn what_a_pass_binds_for_a_moment_is_read_by_no_other_piece() {
    let _one = one_at_a_time();
    let known = forget(0);
    // (Two the prologue leaves alone.)
    let (view, bytes, table) = (some_names()[2], some_names()[6], 1);
    // Bound early for good; then, in every later step of the first pieces, something else for a moment.
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    let last = [Op::Bind(view, 3), Op::Bytes(bytes, 5), Op::Table(table, 1)];
    let other = [Op::Unbind(view), Op::Bind(bytes, 4), Op::Table(table, 2)];
    program[2].extend(last.iter().cloned().map(Pass::always));
    let later = usize::from(steps::CUT_C);
    for step in &mut program[3..later] {
        let ops = other.iter().chain([&Op::Pause(20)]).chain(&last).cloned().collect();
        step.push(Pass { ops, every: 1, rest: 0 });
    }
    program[later].push(Pass::always(Op::Draw(vec![view, bytes])));
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    assert_eq!(known.stays_whole(0, cuts(0, 4)), None);
    // No step's end shows it. (The title's own bytes are uploaded where they are read.)
    assert_eq!(known.bound[view].load(Relaxed), 1 << 2);
    assert_eq!(known.bound[bytes].load(Relaxed), 1 << 2 | 1 << later);
    for n in 0..400 {
        assert_eq!(frames.pieces(4, n), (true, 0), "frame {n}");
    }
}

/// The marks are asked for by what reads them, and by that alone: a phase whose
/// passes set the draw state and the world matrix to the very end of each piece.
#[test]
fn a_piece_does_not_wait_for_a_state_that_no_draw_of_its_own_reads() {
    let _one = one_at_a_time();
    let known = forget(0);
    held::forget();
    let (own, other) = (some_names()[2], some_names()[6]);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    for (n, step) in program.iter_mut().enumerate().skip(2) {
        let n = (n % 5) as u8;
        // Each step ends with another state and another matrix than it began with.
        let mut ops: Vec<Op> = [DEPTH_STATE, BLEND_STATE, RASTER_STATE, STENCIL_VALUE].map(|i| Op::State(i, 1 + n)).into();
        ops.extend([Op::Identity, Op::Composites, Op::Bind(own, 3), Op::Draw(vec![own]), Op::World(n), Op::Composites]);
        step.push(Pass { ops, every: 1, rest: 0 });
    }
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    for n in 0..200 {
        assert_eq!(frames.pieces(4, n), (true, 0), "frame {n}");
    }
    let taken = |of: Count| known.counts[of as usize].swap(0, Relaxed);
    assert_eq!((taken(Count::States), taken(Count::Worlds)), (0, 0), "nobody asks");
    let held = held::says(0, 200.0, called_why);
    assert!(!["state", "stencil", "matrix", "viewport"].iter().any(|what| held.contains(what)), "{held}");
    // The same, but one step of the last piece draws with what it finds, all of it.
    let later = usize::from(steps::CUT_C);
    let names = (0..).map(|n| vec![own, other, some_names()[n]]).find(|names| names.iter().sum::<usize>() % 12 == 3).unwrap();
    program[later] = vec![Pass::always(Op::Bind(own, 3)), Pass::always(Op::Draw(names)), Pass::always(Op::Composites)];
    let known = forget(0);
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    for n in 0..200 {
        assert_eq!(frames.pieces(4, n), (true, 0), "frame {n}");
    }
    let taken = |of: Count| known.counts[of as usize].swap(0, Relaxed);
    assert_eq!((taken(Count::States), taken(Count::Worlds)), (200 * 4, 200));
}

/// A draw with a pipeline of its own needs no blend state, but the title looks up the
/// one there is all the same: it finds one, and nobody waits for the right one unless
/// the pipeline blends by the factor that comes of it.
#[test]
fn a_draw_with_its_own_pipeline_finds_a_blend_state_and_waits_for_none() {
    let _one = one_at_a_time();
    let own = some_names()[2];
    let of = |rest: usize| (0..).map(|n| vec![own, some_names()[n]]).find(|names| names.iter().sum::<usize>() % 60 == rest).unwrap();
    // (20: a pipeline set, neither stencil nor factor; 16: a pipeline set, the factor.)
    for (names, asks) in [(of(20), 0), (of(16), 1)] {
        let known = forget(0);
        held::forget();
        let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
        for (n, step) in program.iter_mut().enumerate().skip(2) {
            // The factor is the same everywhere; the state that takes it or not is set to the end of each piece.
            step.extend([Op::State(0, 9), Op::Bind(own, 3), Op::State(BLEND_STATE, 1 + (n % 4) as u8)].map(Pass::always));
        }
        let later = usize::from(steps::CUT_C);
        program[later] = vec![Pass::always(Op::Bind(own, 3)), Pass::always(Op::Draw(names))];
        let mut frames = Frames::new(0, &program);
        (0..LEARN).for_each(|_| frames.whole());
        for pieces in [5, 4, 3] {
            (0..60).for_each(|n| assert_eq!(frames.pieces(pieces, n), (true, 0), "frame {n} in {pieces}"));
        }
        assert_eq!(known.counts[Count::States as usize].swap(0, Relaxed), asks * 180);
        assert_eq!(held::says(0, 180.0, called_why).contains("blend state"), asks != 0);
    }
}

/// The viewport behind the prologue says that it has the identity; the first piece
/// leaves another matrix, and the last wants the identity. The whole phase sets it
/// there, and so must the piece, by whose own viewport nothing is to be done.
#[test]
fn a_world_matrix_is_not_taken_for_the_identity() {
    let _one = one_at_a_time();
    forget(0);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    let read = some_names().into_iter().find(|name| name % 5 == 0).unwrap();
    program[2].push(Pass::always(Op::World(3)));
    program[usize::from(steps::CUT_C)].extend([Op::Identity, Op::Composites, Op::Draw(vec![read])].map(Pass::always));
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    (0..100).for_each(|n| assert_eq!(frames.pieces(4, n), (true, 0), "frame {n}"));
    let mut words = [7; VIEWPORT];
    let at = (&raw mut words) as usize;
    // SAFETY: this test's own words.
    unsafe {
        ((at + IS_IDENTITY_AT) as *mut u8).write(1);
        let before = words;
        assert!(!world_marked(&words));
        mark_world(at);
        let marked = (at as *const [u64; VIEWPORT]).read();
        assert!(world_marked(&marked) && ((at + IS_IDENTITY_AT) as *const u8).read() == 0);
        assert!(!differ(&marked, &before, Part::Rest), "nothing else is touched");
        give_viewport(at, &before, Part::World);
        assert_eq!((at as *const [u64; VIEWPORT]).read(), before);
    }
    // The two parts are all of it, and share nothing.
    assert!((0..VIEWPORT).all(|w| Part::World.of(w) ^ Part::Rest.of(w) == u64::MAX));
}

/// Every value the title may have for these is another than the mark, and a mark
/// fits its field.
/// The values the thread keeps for its shaders: a draw reads some that no pass of its
/// piece set, and some that one did, to what another phase had left there or not.
#[test]
fn a_piece_begins_with_the_constants_the_phase_has_at_its_cut() {
    let _one = one_at_a_time();
    let known = forget(0);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    program[2].extend((0..OWN_WORDS).map(|i| Pass::always(Op::Constant(i, 10 + i as u32, false))));
    let [a1, a2, b, c] = [steps::CUT_A1, steps::CUT_A2, steps::CUT_B, steps::CUT_C].map(usize::from);
    program[a1].extend([Op::Constants, Op::Constant(1, 50, false), Op::Constants].map(Pass::always));
    program[a2 + 1].extend([Op::Constant(1, 11, false), Op::Constant(2, 60, false), Op::Constants].map(Pass::always));
    // One that changes in every frame, set again by the piece that reads it.
    program[a2 + 2].push(Pass::always(Op::Constant(3, 1, true)));
    program[b].extend([Op::Constant(3, 7, false), Op::Constants].map(Pass::always));
    program[c + 1].push(Pass::always(Op::Constants));
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    assert_eq!(known.stays_whole(0, cuts(0, 5)), None);
    constants::says(0);
    for pieces in [5, 4, 3, 2] {
        (0..60).for_each(|n| assert_eq!(frames.pieces(pieces, n), (true, 0), "frame {n} in {pieces}"));
    }
    // It is said where one was not as in the frame before, and of that one alone.
    let line = constants::says(0);
    assert!(line.contains("cut 3: 1 of 901 words, in 240 times 8fcdeb0+0xc 240") && line.matches("cut").count() == 1, "{line}");
    assert_eq!(constants::says(0), "all");
}

/// Without that, a draw sends what another phase left on the thread.
#[test]
fn a_piece_not_given_them_draws_with_another_phases_constants() {
    let _one = one_at_a_time();
    forget(0);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    // (Late, so that every other piece has begun.)
    program[2].push(Pass::always(Op::Pause(30_000)));
    program[2].extend((0..OWN_WORDS).map(|i| Pass::always(Op::Constant(i, 10 + i as u32, false))));
    program[usize::from(steps::CUT_C)].extend([Op::Constant(1, 50, false), Op::Constants].map(Pass::always));
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    constants::forget(0);
    assert!(!frames.pieces(5, 1).0, "nothing was there to give");
    // Each piece passes on what it was given: from cut to cut in a frame each.
    (2..6).for_each(|n| {
        frames.pieces(5, n);
    });
    assert!(frames.pieces(5, 6).0, "it was left there since");
}

#[test]
fn the_marks_are_no_values_of_the_titles() {
    for (i, mark) in INHERITED {
        let field = &STATE[i];
        assert!(matches!(field.set, Set::Compared(_) | Set::Stored(_)), "{}", field.name);
        assert!(field.len == 8 || mark < 1 << (field.len * 8), "{}", field.name);
        assert_ne!(mark, 0x1FF, "the title's own for none applied");
        assert_ne!(mark, 0xFF, "as above");
    }
    assert_eq!(INHERITED.map(|(i, _)| STATE[i].name), ["stencil value", "depth state", "blend state", "raster state"]);
}

#[test]
fn another_view_of_the_same_memory_is_bound_anew() {
    let _one = one_at_a_time();
    let known = forget(0);
    let name = SRVS + 3;
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    for (step, n) in [(2, 1), (9, 2)] {
        program[step].push(Pass::always(Op::Upload(name, n)));
        program[step].push(Pass::always(Op::Draw(vec![name])));
    }
    program[36].push(Pass::always(Op::Draw(vec![name])));
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    assert_eq!(known.bound[name].load(Relaxed), 1 << 2 | 1 << 9);
    for n in 0..200 {
        assert_eq!(frames.pieces(4, n), (true, 0), "frame {n}");
    }
}

#[test]
fn the_line_says_how_often_a_name_is_what_it_was_the_frame_before() {
    let _one = one_at_a_time();
    let known = forget(0);
    let (view, constants) = (some_names()[2], WORLD_NAME);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    // Late in the first piece, so that the second waits; what the constants say changes with the frame.
    let first_cut = usize::from(steps::CUT_A2);
    program[first_cut - 1].extend([Op::Pause(2_000), Op::Bind(view, 3), Op::Upload(constants, 5)].map(Pass::always));
    program[first_cut].push(Pass::always(Op::Draw(vec![view, constants])));
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    (0..5).for_each(|n| assert_eq!(frames.pieces(4, n), (true, 0)));
    let line = known.says(0, 5.0);
    // (The first of the five has nothing before it.)
    assert!(line.contains("as the frame before 4 of 5"), "{line}");
    assert!(!known.says(0, 1.0).contains("4 of 5"), "each line is about its own time");
}

#[test]
fn a_view_made_anew_behind_its_address_is_seen() {
    let _one = one_at_a_time();
    let known = forget(0);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    program[2].push(Pass::always(Op::Bind(5, 11)));
    program[2].push(Pass::always(Op::Bind(6, 12)));
    program[36].push(Pass::always(Op::Draw(vec![5, 6])));
    let mut frames = Frames::new(0, &program);
    known.left.store(0, Relaxed);
    assert_eq!(frames.pieces(4, 1), (true, 0));
    let bytes = descriptor_of_title_view(12);
    // SAFETY: this test's alone: every test that records holds the lock.
    unsafe {
        known.frame_started(0, 4);
        kept(0, 1).says[5] = SAYS_UNBOUND;
        let mut me = kept(0, 2);
        for (name, n) in [(5, 11), (6, 12)] {
            let word = view_word(name.into(), title_view(n));
            me.given.push(Given { name, says: title_view(n) as u64, uploaded: title_view(n) as u64, stands: title_view(n), word });
        }
        drop(me);
        for piece in 0..4 {
            let mut k = kept(0, piece);
            k.says[5] = title_view(11) as u64;
            k.says[6] = title_view(12) as u64;
        }
        assert_eq!(Phase::compared(0, 4).names, [0u16; 0]);
        let before = bytes.read();
        bytes.write(before + 0x100);
        assert_eq!(Phase::compared(0, 4).names, [6]);
        bytes.write(before);
    }
}

fn descriptor_of_title_view(n: usize) -> *mut u64 {
    // SAFETY: a view of this model's.
    unsafe { ((title_view(n) + VIEW_BYTES_AT) as *const usize).read() as *mut u64 }
}

#[test]
fn a_block_is_not_written_by_a_piece_ahead_of_the_one_that_writes_it_in_the_whole_phase() {
    let _one = one_at_a_time();
    let known = forget(0);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    // As the title's block 1: bound in the first piece, and first of all in the last. (`Thread::block`: its names.)
    let table: Vec<usize> = (0..5).map(|i| some_names()[(11 + i * 7) % some_names().len()]).collect();
    for (step, name) in [(3, table[2]), (3, table[3]), (30, table[4])] {
        program[step].push(Pass::always(Op::Bind(name, step * 5 + name % 7)));
    }
    program[4].push(Pass::always(Op::Pause(1_000)));
    program[4].push(Pass::always(Op::Block(1)));
    program[49].push(Pass::always(Op::Block(1)));
    program[50].push(Pass::always(Op::Draw(table.clone())));
    let mut frames = Frames::new(0, &program);
    (0..LEARN).for_each(|_| frames.whole());
    for n in 0..60 {
        assert_eq!(frames.pieces(4, n), (true, 0));
    }
    // Without its turn the last piece writes it in some order, from what is bound later on.
    let mut wrong = 0;
    for n in 0..60 {
        known.blocks[1].store(0, Relaxed);
        // (The names its function binds would be waited for too.)
        for name in &table[..2] {
            known.bound[*name].store(0, Relaxed);
            known.nothing.iter().for_each(|bits| add(bits, *name));
        }
        wrong += u32::from(!frames.pieces(4, n).0);
    }
    assert!(wrong > 5, "{wrong} of 60");
}

#[test]
fn a_name_nobody_was_seen_to_bind_is_waited_for_until_it_is_certain() {
    let _one = one_at_a_time();
    let known = forget(0);
    let mut program: Program = vec![Vec::new(); STEPS_IN_LIGHTING];
    let name = some_names()[9];
    program[33].push(Pass::always(Op::Bind(name, 77)));
    program[36].push(Pass::always(Op::Draw(vec![name])));
    let mut frames = Frames::new(0, &program);
    known.left.store(0, Relaxed);
    for n in 0..200 {
        // Nothing is known: neither where it is bound nor that it is not.
        known.bound[name].store(0, Relaxed);
        assert_eq!(frames.pieces(4, n), (true, 0));
    }
    // Nothing is there: certain once, and known from then on.
    let mut program = program.clone();
    program[33].clear();
    let mut frames = Frames::new(0, &program);
    known.bound[name].store(0, Relaxed);
    assert_eq!(frames.pieces(4, 1), (true, 0));
    assert!(has(&known.nothing[steps::stretch_of(0, steps::CUT_B)], name));
}

const STEPS_IN_LIGHTING: usize = 64;

#[test]
fn a_piece_that_leaves_without_its_names_ends_the_split_for_a_while() {
    let _one = one_at_a_time();
    let known = forget(0);
    known.left.store(0, Relaxed);
    known.frame_started(0, 2);
    steps::frame_started(0);
    let contexts = [Context::new(0), Context::new(1)];
    contexts.iter().for_each(Context::cleared);
    let (first, second) = (Here::of(0, 0, 2), Here::of(0, 1, 2));
    std::thread::scope(|s| {
        s.spawn(|| {
            // Out of the phase ahead of its cut.
            steps::begin(first);
            // SAFETY: this thread's context.
            unsafe { begin(&first, contexts[0].at()) };
            left(&first, false);
            steps::left(&first);
            steps::forget();
        });
        s.spawn(|| {
            steps::begin(second);
            let (table, _) = layout(&[some_names()[1]]);
            // SAFETY: as above.
            unsafe {
                begin(&second, contexts[1].at());
                start_empty(&second);
                assert!(table_read(contexts[1].at() + FILL_AT, table.as_ptr() as usize), "nobody waits for ever");
                assert_eq!(slot(contexts[1].at(), some_names()[1]).read(), 0);
            }
            left(&second, true);
            steps::left(&second);
            steps::forget();
        });
    });
    known.frame_ended(0, 2, "test");
    assert_eq!(known.stays_whole(0, [3]), Some(Whole::Again));
    // Longer each time.
    assert_eq!((known.left.load(Relaxed), known.again.load(Relaxed)), (AGAIN, AGAIN * 2));
}

#[test]
fn the_phase_is_looked_at_first_and_stays_whole_where_it_cannot_be_split() {
    let _one = one_at_a_time();
    forget(0);
    let known = forget(1);
    assert_eq!(known.stays_whole(1, [1]), Some(Whole::Learning));
    known.frame_ended(1, 0, "test");
    assert_eq!(known.left.load(Relaxed), LEARN, "a frame without the phase does not count");
    for _ in 0..LEARN {
        known.ran_whole.store(true, Relaxed);
        known.frame_ended(1, 0, "test");
    }
    assert_eq!(known.stays_whole(1, [1]), None);
    // Render targets open at the cut: phase 11's are, lighting's are not to be.
    let field = |name: &str| 1u32 << STATE.iter().position(|f| f.name == name).unwrap();
    known.state_moves[1].store(field("render targets open") | field("blend state"), Relaxed);
    assert_eq!(known.stays_whole(1, [1]), None);
    assert_eq!(PHASES[0].stays_whole(0, []), Some(Whole::Learning));
    PHASES[0].left.store(0, Relaxed);
    PHASES[0].state_moves[1].store(field("render targets open"), Relaxed);
    assert_eq!(PHASES[0].stays_whole(0, [1]), Some(Whole::State));
    forget(0);
    known.state_moves[1].store(field("transitions tracked"), Relaxed);
    assert_eq!(known.stays_whole(1, [1]), Some(Whole::State));
    known.state_moves[1].store(0, Relaxed);
    saw_async(1);
    assert_eq!(known.stays_whole(1, [1]), Some(Whole::Async));
    forget(1);
}

#[test]
fn the_draw_state_is_set_as_the_title_sets_it() {
    let context = Context::new(0);
    context.cleared();
    let at = context.at();
    // SAFETY: the test's own memory.
    unsafe {
        let changed = || word(at + STATE_CHANGED_AT).read();
        let mut to = [0u64; FIELDS];
        assert_eq!(state_of(at), to);
        set_state(at, &to);
        assert_eq!(changed(), 0, "nothing changed");
        for (i, f) in STATE.iter().enumerate() {
            to[i] = 1 + i as u64;
            set_state(at, &to);
            let bit = match f.set {
                Set::Compared(bit) | Set::Stored(bit) => 1 << bit,
                Set::Not => {
                    assert_eq!(field(at, f.at, f.len), 0, "{} is not one to set", f.name);
                    to[i] = 0;
                    continue;
                }
            };
            assert_eq!(field(at, f.at, f.len), to[i], "{}", f.name);
            assert_ne!(changed() & bit, 0, "{}", f.name);
        }
        assert_eq!(state_of(at), to);
        // What stands between the shorter ones is left alone.
        assert_eq!(((at + 0x1_236D) as *const u8).read(), 0);
        // As last applied to the list: no change any more.
        let stencil = STATE.iter().position(|f| f.name == "stencil value").unwrap();
        ((at + STATE[stencil].at + APPLIED) as *mut u32).write(99);
        to[stencil] = 99;
        set_state(at, &to);
        assert_eq!(changed() & 1 << 25, 0);
        // Two halves behind one bit: it stays while one differs.
        to[0] = 0;
        set_state(at, &to);
        assert_ne!(changed() & 1 << 26, 0);
        to[1] = 0;
        set_state(at, &to);
        assert_eq!(changed() & 1 << 26, 0);
    }
}

#[test]
fn what_is_too_long_to_copy_is_shown_where_it_is_and_counted() {
    assert_eq!(shown(&[4 << 48 | 0x1234, 7 | 5 << 32, 0, 0]), (0x1234, 28));
    let _one = one_at_a_time();
    let known = forget(0);
    known.frame_started(0, 2);
    steps::frame_started(0);
    let context = Context::new(2);
    context.cleared();
    let value = Value::Made { bytes: [(arena() + FURTHER) as u64 | 4 << 48, MOST_BYTES as u64 / 4 + 1, 0, 0], shows: None };
    // SAFETY: the test's own memory.
    unsafe {
        give(&Here::of(0, 1, 2), context.at(), 5, &value, uploads());
        assert_eq!(value_at(context.at(), 5, uploads()), value);
    }
    assert_eq!(known.counts[Count::ByReference as usize].swap(0, Relaxed), 1);
}

#[test]
fn the_arrays_are_where_the_title_clears_them() {
    assert_eq!((SRVS, UAVS, CBVS), (1840, 880, 408));
    assert_eq!((called(1839), called(1840), called(NAMES - 1)), ("t1839".into(), "u0".into(), "b407".into()));
    // The mark reads as a view of nothing.
    // SAFETY: the mark's own memory.
    unsafe {
        assert_eq!(descriptor(3, unbound()), [0; 4]);
        assert_eq!(descriptor(SRVS + UAVS, unbound()), [0; 4]);
    }
}
