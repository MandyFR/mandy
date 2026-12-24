//! What is bound by name: each piece of a split phase reads what the whole
//! phase reads there.
//!
//! The title's passes bind textures, buffers and constants by name into their
//! thread's context, where a later pass may read what an earlier one bound. A
//! piece has a context of its own, in which nothing is bound that the passes
//! before it bound in theirs. A name it lacks would be read as nothing: a black
//! mirror, a light without its shadow.
//!
//! **What a piece reads.** A piece begins with every name marked [`unbound`].
//! What its own passes bind takes the mark's place. The title reads the names
//! at two places only, where it fills a descriptor table from them: each draw's
//! and dispatch's ([`table_read`]) and a global block's ([`block_first`]); every
//! other touch of them is a comparison ahead of a store. Right before the fill,
//! each name of the table that still has the mark is given what the nearest
//! earlier piece that bound it left there ([`resolve`]), "nothing" included. So
//! the table is filled with what the whole phase's would hold: the same address
//! for a view the title keeps, the same bytes for a view or constants made in
//! the other piece's memory, which are copied into this piece's ([`give`]).
//!
//! **When it is there.** An earlier piece may still be recording. Its value is
//! the one the whole phase has only once it binds the name no more. For that
//! the phase is looked at in steps (`super::steps`): at each step's end the
//! names that changed are noted ([`look`]), in whole phases and in pieces, for
//! good. A reader waits until the earlier pieces are past the last step any
//! frame so far had the name bound in, and then reads what was noted at the end
//! of the piece's last step, never the context while its thread writes it: within
//! a step a pass may bind something else and put back what was there, which no
//! step's end shows. A name no earlier step was ever seen to
//! bind, and which the whole phase was never seen to read as nothing there, is
//! waited for until every earlier piece has ended: then what is there is
//! certain.
//!
//! **Looked at again afterwards.** Every piece's names are kept as they are at
//! its end. When the frame's pieces are all recorded, everything that was given
//! is compared with them ([`Phase::frame_ended`]). One that differs (a pass
//! bound a name later than it ever had) is counted and named in the log, the
//! phase stays whole for [`AGAIN`] frames and longer each time, and the step is
//! known from then on.
//!
//! **The draw state and the world matrix.** A pass that needs either sets it; most
//! put back what they found. So at a cut they are what the last pass left, which
//! is there only once the piece before has all but ended, and nearly always
//! nobody asks. A later piece begins with a mark in them too: a value the title
//! never has in the fields of the draw state every pass sets ([`INHERITED`]), and
//! in the thread's viewport a world matrix that is said not to be the identity
//! ([`mark_world`]). The title reads those fields in one place, where it applies
//! them to its list for a draw, and that matrix in one place, where it makes the
//! composites anew: there, and only for what is read, the mark is replaced by what
//! the pieces before left ([`state_applied`], [`world_read`]).
//!
//! What else of a context a pass may find as another left it ([`STATE`],
//! [`tables_of`], the rest of the viewport) a piece begins with. All of it is
//! compared like the names. (`super::found` says what else of a context differs
//! at a cut.)

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

use super::constants;
use super::found;
use super::held::{self, Why};
use super::steps::{self, Here, PIECES};

/// Where a context keeps what is bound by name, an address each: views that
/// are read, views that are written, constants. One array behind the other.
const SRV_AT: usize = 0x40;
const UAV_AT: usize = 0x39C0;
const CBV_AT: usize = 0x5540;
const END_AT: usize = 0x6200;
/// How many names each has.
const SRVS: usize = (UAV_AT - SRV_AT) / 8;
const UAVS: usize = (CBV_AT - UAV_AT) / 8;
const CBVS: usize = (END_AT - CBV_AT) / 8;
pub(super) const NAMES: usize = SRVS + UAVS + CBVS;
const WORDS: usize = NAMES.div_ceil(64);

/// A length beside each view that is read and each constant (16 bits): not 0
/// where the name still has the address of the title's own bytes, which the
/// fill uploads at its first read.
const SRV_LENGTHS_AT: usize = 0x6200;
const CBV_LENGTHS_AT: usize = 0x70C0;

/// Where the part of a context lies that the title passes to its table fill.
const FILL_AT: usize = 0x1_2780;
/// The views and constants a context has of its own lie inside it, below this:
/// constants at +0x7440, views that are read at +0x321a0, written at +0x407a0.
pub(super) const CONTEXT_LEN: usize = 0x4_7A00;
/// In a view, where the address of its descriptor's bytes is: one that is read
/// or written, constants.
const VIEW_BYTES_AT: usize = 0x18;
const CONSTANTS_BYTES_AT: usize = 0x38;
/// The shared tables bound, by kind, and the words that say what changed.
const TABLES_AT: usize = 0x3_2160;
const TABLES: usize = 4;
pub(super) const NAMES_CHANGED_AT: usize = 0x20;
const TABLE_CHANGED: u64 = 0x1011;

/// A viewport of the title's, in words of eight bytes: matrices, and what is made
/// of them.
const VIEWPORT: usize = super::VIEWPORT_SIZE / 8;

/// Frames the whole phase is looked at before it is split, and again after a
/// piece was given what the whole phase would not have had.
pub(super) const LEARN: u32 = 120;
const AGAIN: u32 = 30;
const AGAIN_MOST: u32 = 3_840;

/// `LEONIDA_PHASE_SPLIT_NAMES=0`: a name is given as it last stood in the earlier
/// pieces, waited for no more than until the first has begun, and what turns out
/// wrong is only counted. It says what the waits cost; the picture may be wrong.
#[cfg(not(test))]
fn waits() -> bool {
    static WAITS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WAITS.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PHASE_SPLIT_NAMES"))
}
#[cfg(test)]
use tests::waits;

/// A piece's own first microseconds: what it needs in them is waited for ahead
/// of its start ([`Phase::early`]).
const EARLY_US: u64 = 1_000;

/// The most bytes copied for one name, and for all a piece leaves at its end.
const MOST_BYTES: usize = 64 << 10;
const MOST_KEPT: usize = 256 << 10;

// The mark, and the views made for a piece.

/// A view as far as the title's fills read one, with its descriptor.
#[repr(C, align(64))]
struct View {
    words: [usize; 8],
    bytes: [u64; 4],
}

impl View {
    const fn new() -> Self {
        Self { words: [0; 8], bytes: [0; 4] }
    }
}

/// How many views a piece may be given that are copies of another's.
const VIEWS: usize = 512;

struct Views(std::cell::UnsafeCell<[View; VIEWS]>);

// SAFETY: a piece's views are written by the thread that records it alone, each
// once (`Kept::views_used`), and read by others only through a name of that
// piece, under its lock, or by the title on that same thread; reused only once
// every piece of the frame before is done.
unsafe impl Sync for Views {}
static VIEWS_OF: [[Views; PIECES]; 2] =
    [const { [const { Views(std::cell::UnsafeCell::new([const { View::new() }; VIEWS])) }; PIECES] }; 2];

/// What stands under a name nothing was bound to in this piece: the address of
/// a view of nothing, so that a fill that met it would read zeros.
fn unbound() -> usize {
    static AT: AtomicUsize = AtomicUsize::new(0);
    let at = AT.load(Ordering::Acquire);
    if at != 0 {
        return at;
    }
    let made = Box::into_raw(Box::new(View::new()));
    // SAFETY: made above, seen by nobody yet.
    unsafe {
        let bytes = (&raw const (*made).bytes) as usize;
        (*made).words[VIEW_BYTES_AT / 8] = bytes;
        (*made).words[CONSTANTS_BYTES_AT / 8] = bytes;
    }
    // Another thread may have made one meanwhile: that one is it.
    match AT.compare_exchange(0, made as usize, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => made as usize,
        Err(other) => {
            // SAFETY: as above.
            drop(unsafe { Box::from_raw(made) });
            other
        }
    }
}

/// Whether `at` is a view made for a piece.
fn is_made(at: usize) -> bool {
    let from = VIEWS_OF.as_ptr() as usize;
    (from..from + size_of_val(&VIEWS_OF)).contains(&at)
}

/// The memory a task's uploads go to, and the title's ways to it.
#[derive(Clone, Copy)]
pub(super) struct Uploads {
    /// Where it lies for the processor and for the card, and how long it is.
    pub(super) cpu: usize,
    pub(super) card: usize,
    pub(super) len: usize,
    /// `fn(context, bytes, alignment) -> address`.
    pub(super) take: extern "system" fn(usize, u32, u32) -> usize,
    /// `fn(context, name's number, bytes, length) -> address`: constants
    /// uploaded and bound.
    pub(super) constants: extern "system" fn(usize, u32, *const u8, usize) -> usize,
    /// `fn(context, name's number, address)`: what the title notes behind it.
    pub(super) note: extern "system" fn(usize, u32, usize),
}

impl Uploads {
    /// Where in this memory `len` bytes at the card's address `at` lie.
    fn holds(&self, at: usize, len: usize) -> Option<usize> {
        at.checked_sub(self.card).filter(|&from| from < self.len && from + len <= self.len)
    }
}

// What is bound under a name.

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    /// Nothing was bound in this piece.
    Unbound,
    Nothing,
    /// A view the title keeps.
    View(usize),
    /// The title's own bytes, not uploaded yet.
    Bytes { at: usize, len: u16 },
    /// A view of the context's own: its descriptor, and what it shows if that is
    /// in the memory a task's uploads go to.
    Made { bytes: [u64; 4], shows: Option<Vec<u8>> },
}

fn mix(hash: u64, word: u64) -> u64 {
    (hash.rotate_left(23) ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn hash_of(bytes: &[u8]) -> u64 {
    bytes.chunks(8).fold(bytes.len() as u64, |hash, eight| {
        let mut word = [0u8; 8];
        word[..eight.len()].copy_from_slice(eight);
        mix(hash, u64::from_le_bytes(word))
    })
}

/// [`Value::Unbound`], as [`Value::says`] has it: no address, no hash.
const SAYS_UNBOUND: u64 = 1;
/// The addresses' upper half is the system's: a hash is told by it.
const HASHED: u64 = 1 << 63;

impl Value {
    /// One number for what it is, the same in every piece that has it.
    fn says(&self) -> u64 {
        match self {
            Self::Unbound => SAYS_UNBOUND,
            Self::Nothing => 0,
            Self::View(at) => *at as u64,
            Self::Bytes { at, len } => mix(u64::from(*len), *at as u64) | HASHED,
            // Where the bytes are does not count, what they are does, and as what they are read.
            Self::Made { bytes, shows: Some(shows) } => mix(mix(hash_of(shows), bytes[1]), bytes[0] >> 48) | HASHED,
            Self::Made { bytes, shows: None } => bytes.iter().fold(7, |hash, &word| mix(hash, word)) | HASHED,
        }
    }
}

/// Where a descriptor shows bytes: the card's address, and how many.
fn shown(bytes: &[u64; 4]) -> (usize, usize) {
    let stride = (bytes[0] >> 48) as usize & 0x3FFF;
    let records = bytes[1] as u32 as usize;
    ((bytes[0] & 0xFFFF_FFFF_FFFF) as usize, records.saturating_mul(stride.max(1)))
}

fn slot(context: usize, name: usize) -> *mut usize {
    (context + SRV_AT + name * 8) as *mut usize
}

/// Whether `name` is of a view that is written.
fn is_written(name: usize) -> bool {
    (SRVS..SRVS + UAVS).contains(&name)
}

/// The length beside `name`; a view that is written has none.
fn length_at(context: usize, name: usize) -> Option<*mut u16> {
    match name {
        n if n < SRVS => Some((context + SRV_LENGTHS_AT + n * 2) as *mut u16),
        n if n >= SRVS + UAVS => Some((context + CBV_LENGTHS_AT + (n - SRVS - UAVS) * 2) as *mut u16),
        _ => None,
    }
}

/// Whether the view at `at` is one of the context's own (or made for a piece),
/// which changes with it.
fn is_own(context: usize, at: usize) -> bool {
    (context..context + CONTEXT_LEN).contains(&at) || is_made(at)
}

/// The descriptor of the view at `at`, which stands under `name`.
///
/// # Safety
/// `at` is a live view: a context's own ([`is_own`]), or one a fill just read.
unsafe fn descriptor(name: usize, at: usize) -> [u64; 4] {
    let to = if name < SRVS + UAVS { VIEW_BYTES_AT } else { CONSTANTS_BYTES_AT };
    // SAFETY: by contract; as the title's fill reads it.
    unsafe {
        let bytes = ((at + to) as *const usize).read();
        if bytes == 0 { [0; 4] } else { (bytes as *const [u64; 4]).read_unaligned() }
    }
}

/// What the view at `at` under `name` shows, in one word: another view of the same
/// memory (its part, its format) is another.
///
/// # Safety
/// As [`descriptor`].
unsafe fn view_word(name: usize, at: usize) -> u64 {
    // SAFETY: by contract.
    unsafe { descriptor(name, at) }.iter().fold(7, |hash, &word| mix(hash, word))
}

/// [`view_word`] of the view that stands under `name` (0: there is none, or the
/// title's own bytes).
///
/// # Safety
/// `context` is this thread's; what stands under the name was just bound or read.
unsafe fn word_under(context: usize, name: usize) -> u64 {
    // SAFETY: by contract.
    unsafe {
        let at = slot(context, name).read();
        let bytes = length_at(context, name).is_some_and(|len| len.read() != 0);
        if at == 0 || at == unbound() || bytes { 0 } else { view_word(name, at) }
    }
}

/// What stands under `name` in the context at `context`; with `uploads`, the
/// bytes a view of its own shows too, if it is read. (What is written stays where
/// it is.)
///
/// # Safety
/// `context` is live (or a test's memory as long), and so is the memory its
/// views show: the task that records in it has not ended.
unsafe fn value_at(context: usize, name: usize, uploads: Option<&Uploads>) -> Value {
    // SAFETY: by contract.
    unsafe {
        let len = length_at(context, name).map_or(0, |len| len.read());
        value_of(context, name, (slot(context, name).read(), len), uploads)
    }
}

/// What the address `at` with the length `len` beside it is, that stands or stood
/// under `name` in the context at `context`.
///
/// # Safety
/// As [`value_at`]; a view of the context's own shows what it showed then.
unsafe fn value_of(context: usize, name: usize, (at, len): (usize, u16), uploads: Option<&Uploads>) -> Value {
    if at == 0 {
        return Value::Nothing;
    }
    if at == unbound() {
        return Value::Unbound;
    }
    if len != 0 {
        return Value::Bytes { at, len };
    }
    if !is_own(context, at) {
        return Value::View(at);
    }
    // SAFETY: by contract.
    unsafe {
        let bytes = descriptor(name, at);
        let (from, len) = shown(&bytes);
        let shows = uploads
            .filter(|_| !is_written(name) && len != 0 && len <= MOST_BYTES)
            .and_then(|u| u.holds(from, len).map(|from| u.cpu + from))
            .map(|from| std::slice::from_raw_parts(from as *const u8, len).to_vec());
        Value::Made { bytes, shows }
    }
}

// The pieces of the frame.

/// What a piece was given.
#[derive(Clone, Copy, Debug)]
struct Given {
    name: u16,
    /// What it is ([`Value::says`]), and what the title's own bytes are once
    /// the fill has uploaded them.
    says: u64,
    uploaded: u64,
    /// What stands under the name since, and what that view shows ([`view_word`]).
    /// (Of the context's own: another when the piece binds its own. Of the
    /// title's: another if it was made anew behind the same address.)
    stands: usize,
    word: u64,
}

/// One piece of a phase, this frame: written by the thread that records it,
/// read by those that record later ones and by the render thread at the end.
struct Kept {
    /// Its context while it records.
    context: usize,
    ended: bool,
    /// Its names as last looked at, and those that are the context's own with
    /// what they show ([`view_word`]).
    seen: [usize; NAMES],
    own: Vec<(u16, u64)>,
    /// Its names at its end: what stands there, what it is, and those of the
    /// context's own whole.
    at_end: [usize; NAMES],
    /// The lengths beside its names, as last looked at or at its end.
    lengths: [u16; NAMES],
    says: [u64; NAMES],
    made: Vec<(u16, Value)>,
    /// What it was given; from `just` on, for the fill under way.
    given: Vec<Given>,
    just: usize,
    views_used: usize,
    /// What it began with (the first piece and the whole phase: had behind the
    /// prologue), and what it has at its last step, or had at its end.
    state: [[u64; FIELDS]; 2],
    tables: [[usize; TABLES]; 2],
    viewport: [[u64; VIEWPORT]; 2],
    /// Where its thread's viewport was behind the prologue.
    viewport_at: usize,
    /// What it was given of the draw state (which field, and what), and of the
    /// world matrix.
    state_given: Vec<(usize, u64)>,
    world_given: Option<Box<[u64; VIEWPORT]>>,
}

impl Kept {
    const fn new() -> Self {
        Self {
            context: 0,
            ended: false,
            seen: [0; NAMES],
            own: Vec::new(),
            at_end: [0; NAMES],
            lengths: [0; NAMES],
            says: [0; NAMES],
            made: Vec::new(),
            given: Vec::new(),
            just: 0,
            views_used: 0,
            state: [[0; FIELDS]; 2],
            tables: [[0; TABLES]; 2],
            viewport: [[0; VIEWPORT]; 2],
            viewport_at: 0,
            state_given: Vec::new(),
            world_given: None,
        }
    }

    fn cleared(&mut self) {
        (self.context, self.ended) = (0, false);
        self.own.clear();
        self.made.clear();
        self.given.clear();
        self.state_given.clear();
        self.world_given = None;
        (self.just, self.views_used) = (0, 0);
    }

    /// What stands under `name` in this piece now, or stood at its end; `None`
    /// if it has not begun.
    ///
    /// # Safety
    /// Under the piece's lock: [`end`] takes it before the context goes.
    unsafe fn value(&self, name: usize, uploads: Option<&Uploads>) -> Option<Value> {
        if !self.ended {
            // As last looked at, not as it is this moment: a pass may bind something
            // for a draw and put back what was there, and no step's end shows it.
            // SAFETY: by contract.
            return (self.context != 0).then(|| unsafe { value_of(self.context, name, (self.seen[name], self.lengths[name]), uploads) });
        }
        Some(match (self.at_end[name], self.lengths[name]) {
            (0, _) => Value::Nothing,
            (at, _) if at == unbound() => Value::Unbound,
            (at, len) if len != 0 => Value::Bytes { at, len },
            (at, _) => self.made.iter().find(|m| usize::from(m.0) == name).map_or(Value::View(at), |m| m.1.clone()),
        })
    }

    /// It left the phase without coming to its cut: who waits for it finds
    /// nothing.
    fn lost(&mut self) {
        (self.says, self.at_end, self.lengths) = ([0; NAMES], [0; NAMES], [0; NAMES]);
        (self.context, self.ended) = (0, true);
    }
}

static KEPT: [[Mutex<Kept>; PIECES]; 2] = [const { [const { Mutex::new(Kept::new()) }; PIECES] }; 2];

fn kept(phase: u8, piece: u8) -> MutexGuard<'static, Kept> {
    KEPT[usize::from(phase)][usize::from(piece)].lock().unwrap_or_else(|e| e.into_inner())
}

// What is known of a phase.

type Bits = [AtomicU64; WORDS];

fn has(bits: &Bits, name: usize) -> bool {
    bits[name / 64].load(Relaxed) & 1 << (name % 64) != 0
}

fn add(bits: &Bits, name: usize) {
    if !has(bits, name) {
        bits[name / 64].fetch_or(1 << (name % 64), Relaxed);
    }
}

/// Adds `bit` to `word`, written only if it is not there.
fn set(word: &AtomicU64, bit: u64) {
    if word.load(Relaxed) & bit == 0 {
        word.fetch_or(bit, Relaxed);
    }
}

/// Why a phase stays whole by what is known here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Whole {
    /// Looked at first.
    Learning,
    /// Looked at again after something was given wrong.
    Again,
    /// The task has a second context, for async compute, whose names are not
    /// looked at.
    Async,
    /// The draw state at a cut is one a piece cannot begin with.
    State,
}

/// What is known of one phase's names, from every frame so far.
pub(super) struct Phase {
    /// The steps in which what stands under a name changed; a shared table; the
    /// viewport but for its world matrix; that; and a field of the draw state.
    bound: [AtomicU64; NAMES],
    tables: [AtomicU64; TABLES],
    viewport: AtomicU64,
    world: AtomicU64,
    states: [AtomicU64; FIELDS],
    /// By the piece a step is in where there are the most: read as nothing there
    /// by the whole phase.
    nothing: [Bits; PIECES],
    /// By cut (0: none): the draw state there and whether it was seen; which
    /// fields, shared tables and (the bit behind theirs) the viewport were not as
    /// behind the phase's prologue; which fields were not as the frame before; and
    /// which words of the viewport moved (a bit each).
    state: [[AtomicU64; FIELDS]; PIECES],
    state_seen: [AtomicBool; PIECES],
    state_moves: [AtomicU32; PIECES],
    state_varies: [AtomicU32; PIECES],
    tables_move: [AtomicU32; PIECES],
    viewport_moves: [[AtomicU64; 4]; PIECES],
    /// The steps each global block is bound in.
    blocks: [AtomicU64; BLOCKS],
    /// By piece: the steps it needs in its first [`EARLY_US`], in the frame
    /// before and so far in this one.
    early: [AtomicU64; PIECES],
    early_now: [AtomicU64; PIECES],
    /// Frames still to be looked at whole, how many the next time something is
    /// given wrong, and whether something was.
    left: AtomicU32,
    again: AtomicU32,
    corrected: AtomicBool,
    ran_whole: AtomicBool,
    saw_async: AtomicBool,
    lost: AtomicBool,
    /// For the log, by [`Count`]; and the microseconds waited by name.
    counts: [AtomicU64; 8],
    waits: [AtomicU32; NAMES],
    /// The step a name was last waited for in.
    waited_in: [AtomicU8; NAMES],
    /// By piece, what a name was when it was last given; and how often since the
    /// last line it was that again, and how often another.
    last: [[AtomicU64; NAMES]; PIECES],
    again_same: [[AtomicU32; 2]; NAMES],
}

#[derive(Clone, Copy)]
enum Count {
    Given,
    Waited,
    WaitedUs,
    Wrong,
    WrongState,
    ByReference,
    /// Fields of the draw state a draw read, and world matrices the title read,
    /// that the piece had not set.
    States,
    Worlds,
}

/// The title's global blocks.
pub(super) const BLOCKS: usize = 62;

pub(super) static PHASES: [Phase; 2] = [const { Phase::new() }; 2];

fn phase_of(here: &Here) -> &'static Phase {
    &PHASES[usize::from(here.phase)]
}

/// What a frame's pieces were given and the whole phase would not have had.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Wrong {
    names: Vec<u16>,
    state: Vec<&'static str>,
}

impl Phase {
    const fn new() -> Self {
        Self {
            bound: [const { AtomicU64::new(0) }; NAMES],
            tables: [const { AtomicU64::new(0) }; TABLES],
            viewport: AtomicU64::new(0),
            world: AtomicU64::new(0),
            states: [const { AtomicU64::new(0) }; FIELDS],
            nothing: [const { [const { AtomicU64::new(0) }; WORDS] }; PIECES],
            state: [const { [const { AtomicU64::new(0) }; FIELDS] }; PIECES],
            state_seen: [const { AtomicBool::new(false) }; PIECES],
            state_moves: [const { AtomicU32::new(0) }; PIECES],
            state_varies: [const { AtomicU32::new(0) }; PIECES],
            tables_move: [const { AtomicU32::new(0) }; PIECES],
            viewport_moves: [const { [const { AtomicU64::new(0) }; 4] }; PIECES],
            blocks: [const { AtomicU64::new(0) }; BLOCKS],
            early: [const { AtomicU64::new(0) }; PIECES],
            early_now: [const { AtomicU64::new(0) }; PIECES],
            left: AtomicU32::new(LEARN),
            again: AtomicU32::new(AGAIN),
            corrected: AtomicBool::new(false),
            ran_whole: AtomicBool::new(false),
            saw_async: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            counts: [const { AtomicU64::new(0) }; 8],
            waits: [const { AtomicU32::new(0) }; NAMES],
            waited_in: [const { AtomicU8::new(0) }; NAMES],
            last: [const { [const { AtomicU64::new(0) }; NAMES] }; PIECES],
            again_same: [const { [const { AtomicU32::new(0) }; 2] }; NAMES],
        }
    }

    fn count(&self, what: Count, n: u64) {
        self.counts[what as usize].fetch_add(n, Relaxed);
    }

    /// A piece went without what it needs: the phase is looked at again.
    pub(super) fn lost_one(&self) {
        self.lost.store(true, Relaxed);
    }

    /// Why the phase may not be split at `cuts` (as [`steps::cut_of`] numbers
    /// them).
    pub(super) fn stays_whole(&self, phase: u8, cuts: impl IntoIterator<Item = usize>) -> Option<Whole> {
        if self.saw_async.load(Relaxed) {
            return Some(Whole::Async);
        }
        if self.left.load(Relaxed) != 0 {
            return Some(if self.corrected.load(Relaxed) { Whole::Again } else { Whole::Learning });
        }
        cuts.into_iter().any(|cut| self.state_moves[cut].load(Relaxed) & asked_of(phase) & !SETTABLE != 0).then_some(Whole::State)
    }

    /// The steps `piece` needs done in its first moments, as the frame before
    /// had it.
    pub(super) fn early(&self, piece: u8) -> u64 {
        self.early[usize::from(piece)].load(Relaxed)
    }

    #[cfg(test)]
    pub(super) fn early_for_a_test(&self) -> &[AtomicU64; PIECES] {
        &self.early
    }

    /// The render thread begins a frame with `pieces` of the phase, none of
    /// them begun.
    pub(super) fn frame_started(&self, phase: u8, pieces: u8) {
        for piece in 0..pieces {
            kept(phase, piece).cleared();
        }
        for (early, now) in self.early.iter().zip(&self.early_now) {
            early.store(now.swap(0, Relaxed), Relaxed);
        }
    }

    /// A frame's render phases are recorded, this one in `pieces` (less than 2:
    /// whole, or it was not there): what was given is compared with what the
    /// earlier pieces left.
    pub(super) fn frame_ended(&self, phase: u8, pieces: u8, name: &str) {
        if self.ran_whole.swap(false, Relaxed) {
            let left = self.left.load(Relaxed);
            self.left.store(left.saturating_sub(1), Relaxed);
            if left == 1
                && let Some(found) = found::says(phase)
            {
                tracing::info!("phase split: {name}: not as at its start, of its context and thread, and not given to a piece: {found}");
            }
        }
        if pieces < 2 {
            return;
        }
        let wrong = Self::compared(phase, pieces);
        let lost = self.lost.swap(false, Relaxed);
        if wrong == Wrong::default() && !lost {
            return;
        }
        self.count(Count::Wrong, wrong.names.len() as u64);
        self.count(Count::WrongState, wrong.state.len() as u64);
        if !waits() {
            return;
        }
        let again = self.again.load(Relaxed);
        self.again.store((again * 2).min(AGAIN_MOST), Relaxed);
        self.left.store(again, Relaxed);
        self.corrected.store(true, Relaxed);
        let names: Vec<String> = wrong.names.iter().take(12).map(|&n| format!("{}{}", called(n.into()), id_words(n.into()))).collect();
        tracing::warn!(
            "phase split: {name}: a piece went by what an earlier one changed afterwards: {} names ({}), {} fields of the draw state \
             ({}){}; whole for {again} frames, and waited for from now on",
            wrong.names.len(),
            names.join(" "),
            wrong.state.len(),
            wrong.state.join(", "),
            if lost { "; or an earlier one left without its names" } else { "" },
        );
    }

    fn compared(phase: u8, pieces: u8) -> Wrong {
        let all: Vec<_> = (0..pieces).map(|piece| kept(phase, piece)).collect();
        let mut wrong = Wrong::default();
        // What the whole phase has at the cut looked at: of the draw state, and the
        // viewport whose world matrix it is.
        let mut truth = (all[0].state[1], &all[0].viewport[1]);
        for piece in 1..usize::from(pieces) {
            let (before, me) = (&all[..piece], &all[piece]);
            for given in &me.given {
                let name = usize::from(given.name);
                // The nearest earlier piece that has something, or nothing, there.
                let right = before.iter().rev().find(|k| k.says[name] != SAYS_UNBOUND).is_some_and(|k| {
                    let uploaded = k.given.iter().find(|g| g.name == given.name && k.says[name] == g.says).map(|g| g.uploaded);
                    [Some(k.says[name]), uploaded].into_iter().flatten().any(|says| says == given.says || says == given.uploaded)
                });
                // A view of the title's that is no more what it was when it was given. (Read by a fill of
                // this frame: it is still there.)
                // SAFETY: as said.
                let anew = given.says != 0 && given.says & HASHED == 0 && unsafe { view_word(name, given.stands) } != given.word;
                if (!right || anew) && !wrong.names.contains(&given.name) {
                    wrong.names.push(given.name);
                }
            }
            let cut = &before[piece - 1];
            for (i, field) in STATE.iter().enumerate() {
                // (What it had a mark for: only if it was asked for.)
                let had = me.state[0][i];
                let right = Some(had) == mark_of(i) || had == truth.0[i];
                let given = me.state_given.iter().all(|&(of, given)| of != i || given == truth.0[i]);
                if asked_of(phase) & 1 << i != 0 && !(right && given) && !wrong.state.contains(&field.name) {
                    wrong.state.push(field.name);
                }
                if Some(me.state[1][i]) != mark_of(i) {
                    truth.0[i] = me.state[1][i];
                }
            }
            // (Phase 11's own function gives each thread a viewport of its own at the cut.)
            let viewport = phase == 0 && differ(&me.viewport[0], &cut.viewport[1], Part::Rest);
            let world = me.world_given.as_ref().is_some_and(|given| differ(given, truth.1, Part::World));
            if !world_marked(&me.viewport[1]) {
                truth.1 = &me.viewport[1];
            }
            for (called, differs) in [("shared tables", me.tables[0] != cut.tables[1]), ("viewport", viewport), ("world matrix", world)] {
                if differs && !wrong.state.contains(&called) {
                    wrong.state.push(called);
                }
            }
        }
        wrong
    }

    /// For the line in the log, over `frames` split frames: of the names waited
    /// for longest, the place behind which each is bound last ahead of where it was
    /// read, that place, and how often it was then what it had been the frame before.
    pub(super) fn says(&self, phase: u8, frames: f64) -> String {
        let [given, waited, waited_us, wrong, state, by_reference, states, worlds] = self.counts.each_ref().map(|n| n.swap(0, Relaxed));
        let mut longest: Vec<(u32, usize)> =
            self.waits.iter().enumerate().map(|(name, us)| (us.swap(0, Relaxed), name)).filter(|w| w.0 != 0).collect();
        longest.sort_unstable_by(|a, b| b.cmp(a));
        let per = |n: u64| n as f64 / frames.max(1.0);
        let longest: Vec<String> = longest
            .iter()
            .take(8)
            .map(|&(us, name)| {
                let read = self.waited_in[name].load(Relaxed);
                let (cut, _) = steps::bounds(phase, PIECES as u8);
                let from = cut.into_iter().rfind(|&cut| cut <= read).unwrap_or(0);
                let bound = (self.bound[name].load(Relaxed) & steps::before(from)).checked_ilog2().unwrap_or(0) as u8;
                let ms = per(us.into()) / 1e3;
                let [same, other] = self.again_same[name].each_ref().map(|n| n.load(Relaxed));
                format!(
                    "{}{} {ms:.2} from {:x} in {:x}, as the frame before {same} of {}",
                    called(name),
                    id_words(name),
                    steps::place_of(phase, bound),
                    steps::place_of(phase, read),
                    same + other
                )
            })
            .collect();
        self.again_same.iter().flatten().for_each(|n| n.store(0, Relaxed));
        format!(
            "{:.1} names given, {:.2} waited for, {:.2} ms ({}); {:.2} fields of the draw state and {:.2} world matrices given; wrong: \
             {wrong} names, {state} fields of the draw state; {by_reference} by reference",
            per(given),
            per(waited),
            per(waited_us) / 1e3,
            if longest.is_empty() { "none".to_string() } else { longest.join(", ") },
            per(states),
            per(worlds),
        )
    }

    /// What of a context is not at a cut as at the phase's start, for the log.
    pub(super) fn state_says(&self) -> String {
        let mut out = Vec::new();
        for cut in 1..PIECES {
            let (moves, tables) = (self.state_moves[cut].load(Relaxed), self.tables_move[cut].load(Relaxed));
            let varies = self.state_varies[cut].load(Relaxed);
            for (i, field) in STATE.iter().enumerate().filter(|(i, _)| moves & 1 << i != 0) {
                let varies = if varies & 1 << i != 0 { " (varies)" } else { "" };
                out.push(format!("{} {:#x}{varies} at cut {cut}", field.name, self.state[cut][i].load(Relaxed)));
            }
            out.extend((0..TABLES).filter(|k| tables & 1 << k != 0).map(|k| format!("shared table {k} at cut {cut}")));
            if tables & 1 << TABLES != 0 {
                let words = &self.viewport_moves[cut];
                let at = (0..VIEWPORT).filter(|w| words[w / 64].load(Relaxed) & 1 << (w % 64) != 0).map(|w| format!(" +{:#x}", w * 8));
                out.push(format!("viewport at cut {cut}:{}", at.collect::<String>()));
            }
        }
        if out.is_empty() { "as at the start".into() } else { out.join(", ") }
    }
}

// The draw state.

/// A field of a context's draw state: where, how long, and how the title says
/// that it changed.
struct Field {
    name: &'static str,
    at: usize,
    len: usize,
    set: Set,
}

/// How a field is set, as the title does it at `title+0x13c0543..0x13c07da` and
/// `title+0x15b6e3e`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Set {
    /// This bit of the word of changes says whether it differs from the one
    /// last applied to the list, which lies [`APPLIED`] further.
    Compared(u32),
    /// This bit is set whenever it is stored.
    Stored(u32),
    /// Not one a pass sets by itself: looked at only.
    Not,
}

const APPLIED: usize = 0x80;
const STATE_CHANGED_AT: usize = 0x1_2520;
const FIELDS: usize = 11;
/// The fields of a context's draw state looked at at a cut, eight bytes at
/// most each.
const STATE: [Field; FIELDS] = [
    Field { name: "blend factor", at: 0x1_2310, len: 8, set: Set::Compared(26) },
    Field { name: "blend factor (2)", at: 0x1_2318, len: 8, set: Set::Compared(26) },
    Field { name: "+0x12350", at: 0x1_2350, len: 8, set: Set::Compared(28) },
    Field { name: "+0x12358", at: 0x1_2358, len: 8, set: Set::Compared(28) },
    Field { name: "sample mask", at: 0x1_2360, len: 8, set: Set::Stored(21) },
    Field { name: "stencil value", at: 0x1_2368, len: 4, set: Set::Compared(25) },
    Field { name: "depth state", at: 0x1_236C, len: 1, set: Set::Compared(19) },
    Field { name: "blend state", at: 0x1_236E, len: 2, set: Set::Compared(20) },
    Field { name: "raster state", at: 0x1_2378, len: 2, set: Set::Stored(21) },
    Field { name: "transitions tracked", at: 0x1_220C, len: 1, set: Set::Not },
    Field { name: "render targets open", at: 0x1_237C, len: 1, set: Set::Not },
];
/// The ones a piece can begin with, a bit each.
const SETTABLE: u32 = {
    let (mut bits, mut i) = (0, 0);
    while i < FIELDS {
        if !matches!(STATE[i].set, Set::Not) {
            bits |= 1 << i;
        }
        i += 1;
    }
    bits
};

const STENCIL_VALUE: usize = 5;
pub(super) const STENCIL_VALUE_AT: usize = STATE[STENCIL_VALUE].at;
const DEPTH_STATE: usize = 6;
const BLEND_STATE: usize = 7;
const RASTER_STATE: usize = 8;
/// The fields a later piece begins with a mark in, and the mark: the numbers of
/// states the title makes (it uses 0x1ff itself for "none applied") and a stencil
/// value, which has eight bits. A pass that keeps one of them to put it back keeps
/// the mark (`super::STENCIL_LOADS` are the two that would not).
const INHERITED: [(usize, u64); 4] = [(STENCIL_VALUE, 0xFEFE_FEFE), (DEPTH_STATE, 0xFE), (BLEND_STATE, 0xFEFE), (RASTER_STATE, 0xFEFE)];

fn mark_of(i: usize) -> Option<u64> {
    INHERITED.iter().find(|of| of.0 == i).map(|of| of.1)
}

/// The changes the title applies to its list ahead of a draw (`title+0x32520`):
/// those that make it look for a pipeline by the depth, blend and raster state,
/// if none is set at [`PIPELINE_AT`]; the stencil value's; and the blend state's.
///
/// That one it looks up by its number a second time (`title+0x3332d`), for whether it
/// takes the context's blend factor, with a pipeline set or without, and for other
/// changes too, among them some it finds itself on the way.
const KEY_CHANGES: u64 = 0x80FD_0000;
const STENCIL_CHANGE: u64 = 1 << 25;
const BLEND_CHANGE: u64 = 1 << 20;
/// The title's number for no blend state, where it keeps the one applied.
const NO_BLEND_STATE: u64 = 0x1FF;
const PIPELINE_AT: usize = 0x1_2330;
/// The pipeline applied to the list, as the title was given it.
const APPLIED_PIPELINE_AT: usize = 0x3_2148;

/// The fields a later piece of `phase` must begin with. Phase 11's second one
/// begins between the title's opening of render targets and its closing them,
/// which says so in the last field; its first piece closes them itself.
const fn asked_of(phase: u8) -> u32 {
    if phase == 1 { !(1 << (FIELDS - 1)) } else { u32::MAX }
}

/// # Safety
/// `context` is live (or a test's memory as long).
unsafe fn field(context: usize, at: usize, len: usize) -> u64 {
    let mut value = 0u64;
    // SAFETY: by contract; at most the eight bytes of the value.
    unsafe { std::ptr::copy_nonoverlapping((context + at) as *const u8, (&raw mut value).cast(), len) };
    value
}

/// # Safety
/// As [`field`].
unsafe fn state_of(context: usize) -> [u64; FIELDS] {
    // SAFETY: by contract.
    std::array::from_fn(|i| unsafe { field(context, STATE[i].at, STATE[i].len) })
}

/// Gives the context the draw state `to`, as the title's passes set it.
///
/// # Safety
/// As [`field`].
unsafe fn set_state(context: usize, to: &[u64; FIELDS]) {
    // SAFETY: by contract.
    unsafe {
        let changed = (context + STATE_CHANGED_AT) as *mut u64;
        for (f, value) in STATE.iter().zip(to) {
            if f.set == Set::Not || field(context, f.at, f.len) == *value {
                continue;
            }
            std::ptr::copy_nonoverlapping((&raw const *value).cast::<u8>(), (context + f.at) as *mut u8, f.len);
            match f.set {
                Set::Stored(bit) => changed.write(changed.read() | 1 << bit),
                Set::Compared(bit) => {
                    // (A bit may stand for two of our fields.)
                    let differs = |f: &Field| f.set == Set::Compared(bit) && field(context, f.at, f.len) != field(context, f.at + APPLIED, f.len);
                    changed.write(changed.read() & !(1 << bit) | u64::from(STATE.iter().any(differs)) << bit);
                }
                Set::Not => {}
            }
        }
    }
}

/// The shared tables bound in a context.
///
/// # Safety
/// As [`field`].
unsafe fn tables_of(context: usize) -> [usize; TABLES] {
    // SAFETY: by contract.
    std::array::from_fn(|k| unsafe { ((context + TABLES_AT + k * 8) as *const usize).read() })
}

// The viewport.

/// The bytes of a viewport that are its world matrix and what is made of it, as
/// `title+0x4e3d470` and `0x4e3d5c0` write them; and the byte that says that it is
/// the identity, by which a pass that needs that one does not set it again.
const WORLD: [(usize, usize); 6] = [(0, 0x40), (0x100, 0x140), (0x240, 0x280), (0x340, 0x380), (0x470, 0x490), (0x510, 0x550)];
const IS_IDENTITY_AT: usize = 0x715;
/// In a later piece's viewport, until it sets a world matrix of its own: the last
/// words of three of its rows, 0 in any other, next to nothing in this one.
const WORLD_MARKS: [(usize, u32); 3] = [(0x0C, 0x0B1D), (0x1C, 0x0CA7), (0x2C, 0x0D09)];

/// The bits of each word that are the world matrix's.
const WORLD_BITS: [u64; VIEWPORT] = {
    let (mut bits, mut i) = ([0; VIEWPORT], 0);
    while i < WORLD.len() {
        let mut at = WORLD[i].0 / 8;
        while at < WORLD[i].1 / 8 {
            bits[at] = u64::MAX;
            at += 1;
        }
        i += 1;
    }
    bits[IS_IDENTITY_AT / 8] = 0xFF << (IS_IDENTITY_AT % 8 * 8);
    bits
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    World,
    Rest,
}

impl Part {
    fn of(self, word: usize) -> u64 {
        if self == Self::World { WORLD_BITS[word] } else { !WORLD_BITS[word] }
    }
}

/// The words of `part` in which two viewports differ.
fn differing<'a>(a: &'a [u64; VIEWPORT], b: &'a [u64; VIEWPORT], part: Part) -> impl Iterator<Item = usize> + 'a {
    (0..VIEWPORT).filter(move |&w| (a[w] ^ b[w]) & part.of(w) != 0)
}

fn differ(a: &[u64; VIEWPORT], b: &[u64; VIEWPORT], part: Part) -> bool {
    differing(a, b, part).next().is_some()
}

/// Whether the world matrix in `viewport` is the mark of one not set.
fn world_marked(viewport: &[u64; VIEWPORT]) -> bool {
    WORLD_MARKS.iter().all(|&(at, mark)| (viewport[at / 8] >> (at % 8 * 8)) as u32 == mark)
}

/// Leaves the viewport at `at` without a world matrix: a pass that needs the
/// identity sets it.
///
/// # Safety
/// `at` is a viewport this thread alone uses.
unsafe fn mark_world(at: usize) {
    // SAFETY: by contract.
    unsafe {
        for (of, mark) in WORLD_MARKS {
            ((at + of) as *mut u32).write(mark);
        }
        ((at + IS_IDENTITY_AT) as *mut u8).write(0);
    }
}

/// Gives the viewport at `at` the `part` of `from`.
///
/// # Safety
/// As [`mark_world`].
unsafe fn give_viewport(at: usize, from: &[u64; VIEWPORT], part: Part) {
    for (w, &from) in from.iter().enumerate() {
        // SAFETY: by contract: its words.
        unsafe {
            let word = (at as *mut u64).add(w);
            word.write(word.read() & !part.of(w) | from & part.of(w));
        }
    }
}

// What the threads do.

thread_local! {
    /// The task's context, while a phase that is looked at is recorded.
    static CONTEXT: Cell<usize> = const { Cell::new(0) };
    /// Its draw state began with marks.
    static INHERITS: Cell<bool> = const { Cell::new(false) };
}

/// The viewport of this thread, whose words its passes write (all 0: none).
///
/// # Safety
/// On a thread that records a task of the title's.
unsafe fn viewport_now(to: &mut [u64; VIEWPORT]) {
    match super::viewport() {
        0 => to.fill(0),
        // SAFETY: by contract: a live viewport.
        at => unsafe { std::ptr::copy_nonoverlapping(at as *const u64, to.as_mut_ptr(), VIEWPORT) },
    }
}

/// # Safety
/// `context` is live: the three arrays, one behind the other.
unsafe fn names_now(context: usize, to: &mut [usize; NAMES], lengths: &mut [u16; NAMES]) {
    // SAFETY: by contract.
    unsafe {
        std::ptr::copy_nonoverlapping(slot(context, 0), to.as_mut_ptr(), NAMES);
        lengths_now(context, lengths);
    }
}

/// The lengths beside the names (0 for a view that is written: it has none).
///
/// # Safety
/// As [`names_now`].
unsafe fn lengths_now(context: usize, to: &mut [u16; NAMES]) {
    for (at, from, many) in [(SRV_LENGTHS_AT, 0, SRVS), (CBV_LENGTHS_AT, SRVS + UAVS, CBVS)] {
        // SAFETY: by contract.
        unsafe { std::ptr::copy_nonoverlapping((context + at) as *const u16, to[from..from + many].as_mut_ptr(), many) };
    }
}

/// This thread begins to record `here` in `context`.
///
/// # Safety
/// `context` is the task's (0: none), live until [`left`].
pub(super) unsafe fn begin(here: &Here, context: usize) {
    CONTEXT.set(context);
    INHERITS.set(false);
    if here.from != 0 {
        // Its names are marked where it begins ([`start_empty`]).
        return;
    }
    let mut me = kept(here.phase, here.piece);
    if here.whole {
        me.cleared();
        phase_of(here).ran_whole.store(true, Relaxed);
    }
    if context != 0 {
        // SAFETY: by contract.
        unsafe {
            let me = &mut *me;
            names_now(context, &mut me.seen, &mut me.lengths);
            me.tables[1] = tables_of(context);
        }
    }
    me.context = context;
}

/// Whether `context` is the one this thread's task records in.
pub(super) fn records_in(context: usize) -> bool {
    CONTEXT.get() == context
}

/// The task has a second context beside the one its names are looked at in.
pub(super) fn saw_async(phase: u8) {
    PHASES[usize::from(phase)].saw_async.store(true, Relaxed);
}

/// The prologue is behind this thread, in the first piece or the whole phase.
pub(super) fn prologue_ended(here: &Here) {
    let context = CONTEXT.get();
    if context == 0 {
        return;
    }
    let mut me = kept(here.phase, here.piece);
    // SAFETY: this thread's live context, viewport and block.
    unsafe {
        me.state[0] = state_of(context);
        me.tables[0] = tables_of(context);
        viewport_now(&mut me.viewport[0]);
        me.viewport[1] = me.viewport[0];
        me.viewport_at = super::viewport();
        me.state[1] = me.state[0];
        if here.whole {
            found::start(here.phase, context, super::thread_block(), &super::own_elements());
        }
    }
}

/// A later piece is where it begins, behind the phase's prologue. What the
/// prologue bound the first piece's prologue bound too, and what became of it
/// there is asked for like the rest: every name gets the mark, and so do the draw
/// state every pass sets and the world matrix.
///
/// # Safety
/// The thread's context is live, its list begun.
pub(super) unsafe fn start_empty(here: &Here) {
    let context = CONTEXT.get();
    let phase = phase_of(here);
    let cut = steps::cut_of(here.phase, here.from);
    let mark = unbound();
    // SAFETY: by contract.
    unsafe {
        for name in 0..NAMES {
            slot(context, name).write(mark);
        }
        for (at, many) in [(SRV_LENGTHS_AT, SRVS), (CBV_LENGTHS_AT, CBVS)] {
            std::ptr::write_bytes((context + at) as *mut u16, 0, many);
        }
        // The other fields of the draw state: what is there as the prologue left it here
        // too stays; what is always the same there is set; the rest is the piece's before
        // this one.
        let (moves, varies) = (phase.state_moves[cut].load(Relaxed), phase.state_varies[cut].load(Relaxed));
        let mut to = state_of(context);
        for i in (0..FIELDS).filter(|&i| moves & 1 << i != 0 && mark_of(i).is_none()) {
            to[i] = if varies & 1 << i == 0 {
                phase.state[cut][i].load(Relaxed)
            } else {
                before(here, phase.states[i].load(Relaxed), Why::State(i as u16), |piece| piece.state[1][i])
            };
        }
        INHERITED.iter().for_each(|&(i, mark)| to[i] = mark);
        set_state(context, &to);
        INHERITS.set(true);
        let moves = phase.tables_move[cut].load(Relaxed);
        for k in (0..TABLES).filter(|k| moves & 1 << k != 0) {
            let table = before(here, phase.tables[k].load(Relaxed), Why::Table(k as u16), |piece| piece.tables[1][k]);
            ((context + TABLES_AT + k * 8) as *mut usize).write(table);
            let changed = (context + NAMES_CHANGED_AT) as *mut u64;
            changed.write(changed.read() | TABLE_CHANGED << k);
        }
        // (Phase 11's own function sets its viewport anew at the cut.)
        let own = super::viewport();
        if here.phase == 0 && own != 0 {
            if moves & 1 << TABLES != 0 {
                // (Its last step's: it changes in none behind the ones waited for.)
                let words = before(here, phase.viewport.load(Relaxed), Why::Viewport, |piece| Box::new(piece.viewport[1]));
                give_viewport(own, &words, Part::Rest);
                super::set_viewport(own);
            }
            mark_world(own);
        }
        constants::given(here.phase, cut, context, &super::own_elements());
    }
    let mut me = kept(here.phase, here.piece);
    // SAFETY: by contract.
    unsafe {
        me.state = [state_of(context); 2];
        me.tables = [tables_of(context); 2];
        viewport_now(&mut me.viewport[0]);
        me.viewport[1] = me.viewport[0];
        let me = &mut *me;
        names_now(context, &mut me.seen, &mut me.lengths);
    }
    me.context = context;
}

/// What `of` finds in the piece before `here`, once that one has begun and the
/// steps ahead of `here` in which it changes (`steps`) are done.
fn before<T>(here: &Here, steps_of: u64, why: Why, of: impl FnOnce(&Kept) -> T) -> T {
    let piece = here.piece - 1;
    // (It has begun once its first step is done, with what the one before it ended with.)
    needs(here, steps_of & steps::before(here.from) | steps::first_of_piece(here, piece), why);
    of(&kept(here.phase, piece))
}

/// What the pieces before `here` left of something they begin with a mark in, or
/// the prologue if none set it: `of` finds it in one, `None` where it has the mark.
/// Each is waited for until it sets it no more, in `steps_of`.
fn inherited<T>(here: &Here, steps_of: u64, why: Why, of: impl Fn(&Kept) -> Option<T>) -> Option<T> {
    for piece in (0..here.piece).rev() {
        // (One that no frame saw set it has it from the one before, the first at least
        // from the prologue.)
        let set = steps_of & steps::of_piece(here, piece) | u64::from(piece == 0);
        if set == 0 {
            continue;
        }
        early(here, set, why);
        steps::wait(here, set, why);
        if let Some(found) = of(&kept(here.phase, piece)) {
            return Some(found);
        }
    }
    None
}

/// What a pipeline takes of the list's state.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Takes {
    pub(super) stencil: bool,
    pub(super) factor: bool,
}

/// The title is about to apply the draw state of `context` to its list, of which
/// `changes` say what changed since it last did (`apply`, its own function for it,
/// which reads no other). What this piece did not set itself and is read now it has
/// from the pieces before.
///
/// Two things the title reads whether or not the draw takes them. The stencil value
/// is applied for every list anew: here only once the pipeline in use has stencil
/// (`takes`). And the blend state is looked up by its number for its blend factor even
/// where a pipeline is set, which has its own: so that the title finds a state there,
/// it has the one the phase had at the cut the last time meanwhile; and if the pipeline
/// does blend by the factor, the right one, and the factor is applied anew.
///
/// # Safety
/// The arguments of that function, on the piece's thread.
pub(super) unsafe fn state_applied(
    here: &Here,
    context: usize,
    changes: u64,
    apply: impl Fn(u64) -> u64,
    takes: impl Fn(usize) -> Takes,
) -> u64 {
    if !INHERITS.get() || context != CONTEXT.get() {
        return apply(changes);
    }
    // SAFETY: by contract: this thread's live context.
    let marked = |i: usize| unsafe { Some(field(context, STATE[i].at, STATE[i].len)) == mark_of(i) };
    // SAFETY: as above.
    let word = |at: usize| unsafe { ((context + at) as *const usize).read() };
    let by_key = word(PIPELINE_AT) == 0;
    let give_key = || {
        for i in [DEPTH_STATE, BLEND_STATE, RASTER_STATE].into_iter().filter(|&i| marked(i)) {
            // SAFETY: as above.
            unsafe { give_state(here, context, i) };
        }
    };
    if by_key && changes & KEY_CHANGES != 0 {
        give_key();
    }
    // (That none is there now does not say that none comes: a pass may have one to put back.)
    let (stencil, blend) = (marked(STENCIL_VALUE), marked(BLEND_STATE));
    if !stencil && !blend {
        return apply(changes);
    }
    let f = &STATE[BLEND_STATE];
    if blend {
        // SAFETY: as above.
        unsafe { put(context, f.at, f.len, phase_of(here).state[steps::cut_of(here.phase, here.from)][BLEND_STATE].load(Relaxed)) };
    }
    // SAFETY: as above.
    let mark_again = || unsafe { put(context, f.at, f.len, mark_of(BLEND_STATE).unwrap_or_default()) };
    let applied = apply(if stencil { changes & !STENCIL_CHANGE } else { changes });
    let takes = match word(APPLIED_PIPELINE_AT) {
        0 => Takes::default(),
        pipeline => takes(pipeline),
    };
    let mut again = 0;
    if stencil && takes.stencil {
        // SAFETY: as above.
        unsafe { give_state(here, context, STENCIL_VALUE) };
        again |= STENCIL_CHANGE;
    }
    let right = blend && takes.factor;
    if right {
        mark_again();
        if by_key {
            give_key();
        } else {
            // SAFETY: as above.
            unsafe { give_state(here, context, BLEND_STATE) };
        }
        again |= BLEND_CHANGE;
    }
    if again != 0 {
        apply(again);
    }
    if blend && !right {
        mark_again();
        // SAFETY: as above. (What was applied is none of the phase's: whatever a pass sets next is a change.)
        unsafe { put(context, f.at + APPLIED, f.len, NO_BLEND_STATE) };
    }
    applied
}

/// Writes the `len` bytes of `value` at `at` in `context`.
///
/// # Safety
/// `context` is this thread's; `at` is a field of its draw state that long, eight at most.
unsafe fn put(context: usize, at: usize, len: usize, value: u64) {
    // SAFETY: by contract.
    unsafe { std::ptr::copy_nonoverlapping((&raw const value).cast::<u8>(), (context + at) as *mut u8, len) };
}

/// Puts what the pieces before left in field `i` in the place of its mark.
///
/// # Safety
/// `context` is this thread's.
unsafe fn give_state(here: &Here, context: usize, i: usize) {
    let phase = phase_of(here);
    let left = |piece: &Kept| Some(piece.state[1][i]).filter(|&value| Some(value) != mark_of(i));
    let value = inherited(here, phase.states[i].load(Relaxed), Why::State(i as u16), left).unwrap_or_else(|| {
        phase.lost_one();
        phase.state[steps::cut_of(here.phase, here.from)][i].load(Relaxed)
    });
    // SAFETY: by contract.
    unsafe { put(context, STATE[i].at, STATE[i].len, value) };
    let mut me = kept(here.phase, here.piece);
    // (No change of the piece's own: a later one asks further back.)
    me.state[1][i] = value;
    me.state_given.push((i, value));
    phase.count(Count::States, 1);
}

/// The title is about to make the composites of the viewport at `at` anew, of its
/// world matrix and the others: one that has a mark there gets the matrix the
/// pieces before left.
///
/// # Safety
/// `at` is a live viewport of this thread's.
pub(super) unsafe fn world_read(here: &Here, at: usize) {
    // SAFETY: by contract.
    let words = || unsafe { Box::new((at as *const [u64; VIEWPORT]).read_unaligned()) };
    if here.phase != 0 || !world_marked(&words()) {
        return;
    }
    let phase = phase_of(here);
    let left = |piece: &Kept| (!world_marked(&piece.viewport[1])).then(|| Box::new(piece.viewport[1]));
    let Some(from) = inherited(here, phase.world.load(Relaxed), Why::World, left) else {
        phase.lost_one();
        return;
    };
    // SAFETY: by contract.
    unsafe { give_viewport(at, &from, Part::World) };
    let mut me = kept(here.phase, here.piece);
    if at == super::viewport() {
        me.viewport[1] = *words();
    }
    me.world_given = Some(from);
    phase.count(Count::Worlds, 1);
}

/// What `why` says, for the log.
pub(super) fn called_why(why: Why) -> String {
    match why {
        Why::Name(name) => format!("{}{}", called(name.into()), id_words(name.into())),
        Why::Block(block) => format!("its turn at block {block}"),
        Why::Memory => "the title's own memory".into(),
        Why::State(i) => STATE.get(usize::from(i)).map_or("the draw state", |field| field.name).into(),
        Why::World => "the world matrix".into(),
        Why::Viewport => "the viewport".into(),
        Why::Table(kind) => format!("shared table {kind}"),
        Why::Thread => "a thread".into(),
    }
}

/// What was bound since [`start_empty`] is what the title binds at the cut
/// itself, by its own functions: given, and compared like the rest.
///
/// # Safety
/// As [`start_empty`].
pub(super) unsafe fn bound_at_the_cut(here: &Here, uploads: Option<&Uploads>) {
    let context = CONTEXT.get();
    let mut me = kept(here.phase, here.piece);
    let me = &mut *me;
    for name in 0..NAMES {
        // SAFETY: by contract.
        unsafe {
            let now = slot(context, name).read();
            if now != me.seen[name] {
                let says = value_at(context, name, uploads).says();
                me.seen[name] = now;
                me.lengths[name] = length_at(context, name).map_or(0, |len| len.read());
                let word = word_under(context, name);
                me.given.push(Given { name: name as u16, says, uploaded: says, stands: now, word });
            }
        }
    }
    me.just = me.given.len();
}

/// This thread is at the end of `here.step`: which names changed in it. (In the
/// last piece it is nobody's to know.)
pub(super) fn look(here: &Here) {
    let context = CONTEXT.get();
    if context == 0 || !here.whole && here.is_last() {
        return;
    }
    let phase = phase_of(here);
    let bit = 1u64 << here.step;
    let mut me = kept(here.phase, here.piece);
    let me = &mut *me;
    // SAFETY: this thread's live context; its own views are inside it or made for this piece.
    unsafe {
        let now = std::slice::from_raw_parts(slot(context, 0), NAMES);
        for (k, (seen, now)) in me.seen.chunks_mut(8).zip(now.chunks(8)).enumerate() {
            if seen == now {
                continue;
            }
            for (i, (seen, &now)) in seen.iter_mut().zip(now).enumerate().filter(|(_, (seen, now))| **seen != **now) {
                *seen = now;
                let name = k * 8 + i;
                set(&phase.bound[name], bit);
                if is_own(context, now) && length_at(context, name).is_none_or(|len| len.read() == 0) {
                    note_own(&mut me.own, name, now);
                }
            }
        }
        // The same address with another length.
        let mut lengths = [0; NAMES];
        lengths_now(context, &mut lengths);
        if lengths != me.lengths {
            for (name, _) in lengths.iter().zip(&me.lengths).enumerate().filter(|(_, (now, seen))| now != seen) {
                set(&phase.bound[name], bit);
            }
            me.lengths = lengths;
        }
        // The same view with something else in it.
        for (name, word) in &mut me.own {
            let at = me.seen[usize::from(*name)];
            if is_own(context, at) {
                let now = view_word((*name).into(), at);
                if now != *word {
                    *word = now;
                    set(&phase.bound[usize::from(*name)], bit);
                }
            }
        }
        let now = tables_of(context);
        for k in (0..TABLES).filter(|&k| now[k] != me.tables[1][k]) {
            set(&phase.tables[k], bit);
        }
        me.tables[1] = now;
        let now = state_of(context);
        for i in (0..FIELDS).filter(|&i| now[i] != me.state[1][i]) {
            set(&phase.states[i], bit);
        }
        me.state[1] = now;
        let mut now = [0; VIEWPORT];
        viewport_now(&mut now);
        for (steps, part) in [(&phase.viewport, Part::Rest), (&phase.world, Part::World)] {
            if differ(&now, &me.viewport[1], part) {
                set(steps, bit);
            }
        }
        me.viewport[1] = now;
    }
}

/// # Safety
/// `at` is a view of a live context's own that stands under `name`.
unsafe fn note_own(own: &mut Vec<(u16, u64)>, name: usize, at: usize) {
    // SAFETY: by contract.
    let word = unsafe { view_word(name, at) };
    match own.iter_mut().find(|o| usize::from(o.0) == name) {
        Some(known) => known.1 = word,
        None => own.push((name as u16, word)),
    }
}

/// This thread is at a cut of its phase, whether it ends there or not (behind
/// [`look`]): the draw state is what a piece that begins there begins with.
pub(super) fn at_cut(here: &Here, cut: usize) {
    let context = CONTEXT.get();
    if context == 0 {
        return;
    }
    let phase = phase_of(here);
    // SAFETY: this thread's live context.
    let state = unsafe { state_of(context) };
    if here.from == 0 {
        // (A later piece does not know the phase's start.)
        let me = kept(here.phase, here.piece);
        let moves = (0..FIELDS).filter(|&i| state[i] != me.state[0][i]).fold(0, |bits, i| bits | 1 << i);
        let tables = (0..TABLES).filter(|&k| me.tables[1][k] != me.tables[0][k]).fold(0, |bits, k| bits | 1 << k);
        let mut viewport = 0;
        for word in differing(&me.viewport[1], &me.viewport[0], Part::Rest) {
            phase.viewport_moves[cut][word / 64].fetch_or(1 << (word % 64), Relaxed);
            viewport = 1 << TABLES;
        }
        // (Another viewport is the thread's here: what is in it counts, whole.)
        if super::viewport() != me.viewport_at {
            phase.viewport_moves[cut][3].fetch_or(1 << 63, Relaxed);
            viewport = 1 << TABLES;
        }
        phase.state_moves[cut].fetch_or(moves, Relaxed);
        phase.tables_move[cut].fetch_or(tables | viewport, Relaxed);
    }
    let own = super::own_elements();
    // SAFETY: this thread's elements.
    unsafe { constants::leaves(here.phase, cut, &own) };
    if here.whole {
        // SAFETY: as above; and this thread's block.
        unsafe { found::at_cut(here.phase, cut, context, super::thread_block(), &own) };
    }
    let seen = phase.state_seen[cut].swap(true, Relaxed);
    for (i, (to, value)) in phase.state[cut].iter().zip(state).enumerate() {
        // (A piece that set none of its own may have the mark still, which is no state.)
        if mark_of(i) != Some(value) && to.swap(value, Relaxed) != value && seen {
            phase.state_varies[cut].fetch_or(1 << i, Relaxed);
        }
    }
}

/// This thread's piece is at its end: its names are kept as they are, before the
/// title clears them.
///
/// # Safety
/// On the piece's thread, its context live.
pub(super) unsafe fn end(here: &Here, uploads: Option<&Uploads>) {
    let context = CONTEXT.get();
    let mut me = kept(here.phase, here.piece);
    let me = &mut *me;
    if context == 0 {
        me.lost();
        phase_of(here).lost.store(true, Relaxed);
        return;
    }
    let mut room = MOST_KEPT;
    for name in 0..NAMES {
        // SAFETY: by contract.
        unsafe {
            let at = slot(context, name).read();
            let len = length_at(context, name).map_or(0, |len| len.read());
            let own = at != 0 && len == 0 && is_own(context, at);
            let value = value_at(context, name, uploads.filter(|_| own && room > 0));
            (me.at_end[name], me.lengths[name], me.says[name]) = (at, len, value.says());
            if own {
                if let Value::Made { shows: Some(shows), .. } = &value {
                    room = room.saturating_sub(shows.len());
                }
                me.made.push((name as u16, value));
            }
        }
    }
    // What it was given and has not bound itself since is what it was given.
    for given in &me.given {
        let (name, at) = (usize::from(given.name), given.stands);
        // SAFETY: by contract: a view that stands there is live.
        if me.at_end[name] == at && (!is_own(context, at) || unsafe { view_word(name, at) } == given.word) {
            me.says[name] = given.says;
        }
    }
    // SAFETY: by contract.
    unsafe {
        me.state[1] = state_of(context);
        me.tables[1] = tables_of(context);
        viewport_now(&mut me.viewport[1]);
    }
    // (Its context is another task's from here on.)
    (me.context, me.ended) = (0, true);
}

/// This thread is done with `here`, however it came to it. `last`: no piece is
/// behind it.
pub(super) fn left(here: &Here, last: bool) {
    CONTEXT.set(0);
    INHERITS.set(false);
    let mut me = kept(here.phase, here.piece);
    if here.whole || last {
        me.context = 0;
        me.ended = true;
    } else if !me.ended {
        me.lost();
        phase_of(here).lost.store(true, Relaxed);
    }
}

/// What the pieces before `here` left under `name`: from the nearest that bound
/// it, waited for until it binds it no more. `inside`: this thread must not wait;
/// what it had to wait for is then as it is now, and the frame counts as lost.
fn resolve(here: &Here, name: usize, uploads: Option<&Uploads>, inside: bool) -> Value {
    let phase = phase_of(here);
    let started = super::now_us();
    let mut waited = false;
    // Nothing, where the whole phase was never seen to find nothing: that is
    // certain only once every earlier piece has ended.
    let nothing = &phase.nothing[steps::stretch_of(here.phase, here.step)];
    let mut found = Value::Nothing;
    for certain in [false, true] {
        found = Value::Nothing;
        for piece in (0..here.piece).rev() {
            let its = steps::of_piece(here, piece);
            let bound = match (certain, piece) {
                (_, 0) if !waits() => 1,
                _ if !waits() => 0,
                (true, _) => its,
                // (Before its prologue the first piece has no context to read.)
                (_, 0) => phase.bound[name].load(Relaxed) & its | 1,
                _ => phase.bound[name].load(Relaxed) & its,
            };
            if !inside {
                early(here, bound, Why::Name(name as u16));
                waited |= steps::wait(here, bound, Why::Name(name as u16));
            } else if !steps::done(here.phase, bound) {
                phase.lost_one();
            }
            // SAFETY: under its lock.
            match unsafe { kept(here.phase, piece).value(name, uploads) } {
                Some(Value::Unbound) | None => {}
                Some(value) => {
                    found = value;
                    break;
                }
            }
        }
        if found != Value::Nothing || has(nothing, name) {
            break;
        }
    }
    if found == Value::Nothing {
        add(nothing, name);
    }
    if waited {
        let us = super::now_us().saturating_sub(started);
        phase.count(Count::Waited, 1);
        phase.count(Count::WaitedUs, us);
        phase.waits[name].fetch_add(us.min(1 << 20) as u32, Relaxed);
        phase.waited_in[name].store(here.step, Relaxed);
    }
    found
}

/// `here` needs `steps`, for `why`: if in its first moments, it is not started
/// before they are done in the next frame.
fn early(here: &Here, steps: u64, why: Why) {
    if steps::worked_us() < EARLY_US {
        held::early(here.phase, steps, why);
        phase_of(here).early_now[usize::from(here.piece)].fetch_or(steps, Relaxed);
    }
}

/// `here` needs those of `steps` that are ahead of it done, for something else
/// than a name.
pub(super) fn needs(here: &Here, steps: u64, why: Why) {
    let earlier = steps & steps::before(here.from);
    if earlier != 0 {
        early(here, earlier, why);
        steps::wait(here, earlier, why);
    }
}

/// Binds `value` under `name` in this thread's context.
///
/// # Safety
/// On the piece's thread, its context live, in front of a fill of the title's.
unsafe fn give(here: &Here, context: usize, name: usize, value: &Value, uploads: Option<&Uploads>) {
    let mut length = 0;
    let stands = match value {
        Value::Unbound | Value::Nothing => 0,
        Value::View(at) => *at,
        Value::Bytes { at, len } => {
            length = *len;
            *at
        }
        Value::Made { shows: Some(shows), .. } if name >= SRVS + UAVS && uploads.is_some() => {
            // Constants: as the title uploads and binds them. That they changed
            // is not to be marked: the fill is under way.
            let (u, number) = (uploads.unwrap(), ((name - SRVS - UAVS) as u32) << 2);
            let changed = (context + NAMES_CHANGED_AT) as *mut u64;
            // SAFETY: by contract.
            unsafe {
                let before = changed.read();
                let at = (u.constants)(context, number, shows.as_ptr(), shows.len());
                (u.note)(context, number, at);
                changed.write(before);
                if let Some(len) = length_at(context, name) {
                    len.write(0);
                }
            }
            return;
        }
        Value::Made { bytes, shows } => {
            let mut bytes = *bytes;
            if let (Some(shows), Some(u)) = (shows, uploads) {
                // SAFETY: by contract: memory of this task's own, as long as asked.
                unsafe {
                    let at = (u.take)(context, shows.len() as u32, 256);
                    std::ptr::copy_nonoverlapping(shows.as_ptr(), at as *mut u8, shows.len());
                    bytes[0] = bytes[0] & !0xFFFF_FFFF_FFFF | (at - u.cpu + u.card) as u64;
                }
            } else if !is_written(name) && uploads.is_some_and(|u| u.holds(shown(&bytes).0, 1).is_some()) {
                // Too long to copy: the other piece's memory, whose lists go ahead of this one's.
                phase_of(here).count(Count::ByReference, 1);
            }
            let used = {
                let mut me = kept(here.phase, here.piece);
                me.views_used += 1;
                (me.views_used - 1).min(VIEWS - 1)
            };
            // SAFETY: this piece's own views, which this thread alone writes.
            unsafe {
                let view = VIEWS_OF[usize::from(here.phase)][usize::from(here.piece)].0.get().cast::<View>().add(used);
                (*view).bytes = bytes;
                let at = (&raw const (*view).bytes) as usize;
                (*view).words[VIEW_BYTES_AT / 8] = at;
                (*view).words[CONSTANTS_BYTES_AT / 8] = at;
                view as usize
            }
        }
    };
    // SAFETY: by contract.
    unsafe {
        slot(context, name).write(stands);
        if let Some(len) = length_at(context, name) {
            len.write(length);
        }
    }
}

/// Each name that `layout` takes from a context. Its entries are a word each
/// from +0x18 on (the name in the low 11 bits): as many as `counts` says of views
/// that are read, views that are written and constants.
///
/// # Safety
/// `layout` is one of the title's table layouts (or a test's memory as long).
unsafe fn each_name(layout: usize, counts: [usize; 3], mut each: impl FnMut(usize)) {
    let mut entry = layout + 0x18;
    for (count, (most, first)) in counts.into_iter().zip([(SRVS, 0), (UAVS, SRVS), (CBVS, SRVS + UAVS)]) {
        for _ in 0..count {
            // SAFETY: by contract; a name is looked up inside its array.
            let name = unsafe { (entry as *const u32).read() } as usize & 0x7FF;
            if name < most {
                each(first + name);
            }
            entry += 4;
        }
    }
}

/// Looks at what this thread is about to read by `layout`; in a later piece,
/// each name with the mark is given what it is in the whole phase. Whether one
/// was.
///
/// # Safety
/// As [`table_read`].
unsafe fn serve(here: &Here, context: usize, layout: usize, counts: [usize; 3], inside: bool) -> bool {
    let phase = phase_of(here);
    let mark = unbound();
    let mut any = false;
    loop {
        let (mut asked, mut n) = ([0u16; 32], 0);
        // SAFETY: by contract.
        unsafe {
            each_name(layout, counts, |name| match slot(context, name).read() {
                0 if here.whole => add(&phase.nothing[steps::stretch_of(here.phase, here.step)], name),
                at if at == mark && n < asked.len() && !asked[..n].contains(&(name as u16)) => {
                    asked[n] = name as u16;
                    n += 1;
                }
                _ => {}
            });
        }
        if n == 0 {
            return any;
        }
        any = true;
        let uploads = super::uploads();
        for &name in &asked[..n] {
            // (No lock is held: the pieces waited for take their own.)
            let value = resolve(here, name.into(), uploads, inside);
            // SAFETY: by contract.
            unsafe { give(here, context, name.into(), &value, uploads) };
            let says = value.says();
            let before = phase.last[usize::from(here.piece)][usize::from(name)].swap(says, Relaxed);
            phase.again_same[usize::from(name)][usize::from(before != says)].fetch_add(1, Relaxed);
            kept(here.phase, here.piece).given.push(Given { name, says, uploaded: says, stands: 0, word: 0 });
        }
        phase.count(Count::Given, n as u64);
    }
}

/// The title is about to fill a draw's or dispatch's table by `layout` from the
/// context whose part at `fill` it is given (`title+0x4d9efd0`). Whether
/// [`table_filled`] has something to do behind it.
///
/// # Safety
/// The arguments of that function.
pub(crate) unsafe fn table_read(fill: usize, layout: usize) -> bool {
    let Some(here) = steps::here() else { return false };
    let context = fill.wrapping_sub(FILL_AT);
    if context != CONTEXT.get() || context == 0 || layout == 0 {
        return false;
    }
    // SAFETY: by contract: bytes of the layout.
    let byte = |at: usize| usize::from(unsafe { ((layout + at) as *const u8).read() });
    // SAFETY: by contract.
    unsafe { serve(&here, context, layout, [byte(0xB), byte(0xD), byte(0xF)], false) }
}

/// The title filled the table: what it made of what was given (it uploads its
/// own bytes there) is no change of the piece's.
pub(crate) fn table_filled() {
    let Some(here) = steps::here() else { return };
    let context = CONTEXT.get();
    if context == 0 {
        return;
    }
    let mut me = kept(here.phase, here.piece);
    let me = &mut *me;
    for given in &mut me.given[me.just..] {
        let name = usize::from(given.name);
        // SAFETY: this thread's live context.
        unsafe {
            let now = slot(context, name).read();
            given.stands = now;
            me.seen[name] = now;
            me.lengths[name] = length_at(context, name).map_or(0, |len| len.read());
            given.word = word_under(context, name);
            if is_own(context, now) {
                note_own(&mut me.own, name, now);
                if length_at(context, name).is_none_or(|len| len.read() == 0) {
                    given.uploaded = value_at(context, name, super::uploads()).says();
                }
            }
        }
    }
    me.just = me.given.len();
}

/// How many entries a global block's table takes of each kind, by its layout.
///
/// # Safety
/// `layout` is a block's.
unsafe fn block_counts(layout: usize) -> [usize; 3] {
    // SAFETY: by contract: bytes of the layout.
    let byte = |at: usize| usize::from(unsafe { ((layout + at) as *const u8).read() });
    [byte(0xA) + byte(0xB), byte(0xC) + byte(0xD), byte(0xF)]
}

/// This thread is about to be the frame's first to fill a global block's shared
/// table by `layout` from its context: the names the table takes are there
/// first. (What the block's own function binds among them it binds over it.)
/// `inside`: as [`resolve`].
///
/// # Safety
/// `layout` is 0 or the block's.
pub(super) unsafe fn block_first(here: &Here, layout: usize, inside: bool) {
    let context = CONTEXT.get();
    if context == 0 || layout == 0 {
        return;
    }
    // SAFETY: by contract.
    if unsafe { serve(here, context, layout, block_counts(layout), inside) } {
        table_filled();
    }
}

/// The whole phase filled a block's shared table by `layout`: what it read as
/// nothing is noted.
///
/// # Safety
/// As [`block_first`].
pub(super) unsafe fn block_filled(here: &Here, layout: usize) {
    let context = CONTEXT.get();
    if context == 0 || layout == 0 {
        return;
    }
    let nothing = &phase_of(here).nothing[steps::stretch_of(here.phase, here.step)];
    // SAFETY: by contract.
    unsafe {
        each_name(layout, block_counts(layout), |name| {
            if slot(context, name).read() == 0 {
                add(nothing, name);
            }
        });
    }
}

/// This thread binds global block `block`; `written` says whether its shared
/// table is written this frame. A later piece that finds it is not waits for the
/// steps ahead of it that bind the block, one after the other until one has
/// written it: so the table is written from the context it is written from in
/// the whole phase, and what the block's function binds by name stays out of the
/// middle of this piece. `inside`: as [`resolve`].
pub(super) fn block_turn(here: &Here, block: usize, inside: bool, written: impl Fn() -> bool) {
    let phase = phase_of(here);
    let Some(steps_of) = phase.blocks.get(block) else { return };
    let mut earlier = steps_of.load(Relaxed) & steps::before(here.from);
    while earlier != 0 && !written() {
        let first = earlier & earlier.wrapping_neg();
        if !inside {
            needs(here, first, Why::Block(block as u16));
        } else if !steps::done(here.phase, first) {
            phase.lost_one();
            break;
        }
        earlier &= !first;
    }
    set(steps_of, 1 << here.step);
}

// For the log.

/// A name for the log: the kind as a shader has it, the number.
fn called(name: usize) -> String {
    match name {
        n if n < SRVS => format!("t{n}"),
        n if n < SRVS + UAVS => format!("u{}", n - SRVS),
        n => format!("b{}", n - SRVS - UAVS),
    }
}

/// Where the title keeps the numbers of the names its lighting and phase 11
/// bind (a name's number is given when the title starts): offsets in the image.
const ID_WORDS: [(usize, usize); 12] = [
    (0x763_B900, 0x763_BA00),
    (0x765_8A00, 0x765_8B00),
    (0x766_6700, 0x766_7800),
    (0x7B9_A300, 0x7B9_A500),
    (0x840_6000, 0x840_6500),
    (0x849_B300, 0x849_B500),
    (0x84D_CB00, 0x84D_CF00),
    (0x852_7B00, 0x852_7D00),
    (0x856_2600, 0x856_2700),
    (0x876_9C00, 0x877_0000),
    (0x8D4_1D00, 0x8D4_2300),
    (0x9E6_F100, 0x9E6_F200),
];

/// For the log: the title's words that hold the number of `name`, by which its
/// binding is found in the title's code. Empty without the title.
fn id_words(name: usize) -> String {
    let Some(base) = super::image() else { return String::new() };
    let name = match name {
        n if n < SRVS => n,
        n if n < SRVS + UAVS => n - SRVS,
        n => n - SRVS - UAVS,
    };
    let mut at = Vec::new();
    for (from, to) in ID_WORDS {
        for rva in (from..to).step_by(2) {
            // SAFETY: the title's data, in the image the places are of.
            let word = unsafe { ((base + rva) as *const u16).read_volatile() };
            if word != 0 && usize::from(word >> 2) == name {
                at.push(format!("{rva:x}"));
            }
        }
    }
    at.truncate(3);
    if at.is_empty() { String::new() } else { format!("({})", at.join(",")) }
}

#[cfg(test)]
pub(super) mod tests;
