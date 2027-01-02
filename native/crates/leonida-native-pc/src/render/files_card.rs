//! The card's side of the files' textures (`docs/PC_RENDER.md`, "The files' textures"): memory for them, the textures ([`Tex`]), room in which the
//! processor lays their rows out ([`Card::lay`]), and the queue that copies those ([`Worker`]).
//!
//! Nobody writes to such a texture once it can be seen. So it lies in the layout COMMON for good: the copying queue writes it there and every
//! program reads it there, without a barrier. Its memory is a stretch of a heap, in steps of 4 KiB for small textures and of 64 KiB for all
//! others. A stretch is looked for from the first heap on, so that the last ones run empty and can go. When much of the heaps is free and none is
//! empty, the textures of the emptiest move into the others ([`Card::choose`]): a texture is the same one wherever it lies ([`Tex`], [`Made`]).

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use leonida_native_formats::texture::Layout;
use windows::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory4};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentThreadId, SetEvent, WaitForMultipleObjects, WaitForSingleObject};
use windows::core::{Interface, Owned};

use super::brought::Way;
use super::asked;
use super::decode::{self, family, members, pc_format, typeless};
use super::files::Name;
use super::files_spares::{self as spares, Place, Shape, Spares};
use super::files_tiles::{self as tiles, Key, Read, Rows};
use super::gdeflate_loader::{self as gdeflate, Came, Loader, Supply};
use super::limit;
use super::ours::{self, Kind};
use super::queues::Queue;
use super::slow::{self, On};
use super::space::buffer_desc;
use super::stood::{self, Aside};
use super::strayed::ByTurns;
use crate::d3d::err;

#[path = "small.rs"]
pub(super) mod small;

/// Steps in which memory is dealt out: to textures whose finest level is small, and to all others.
const STEP: [u64; 2] = [4 << 10, 64 << 10];
/// Bytes of a heap for either. (A larger texture gets one of its own size.)
const HEAP: [u64; 2] = [4 << 20, 16 << 20];
/// Free stretches this long count as room for textures to come ([`Card::room_in_heaps`]): one of 1024x1024 texels goes into the second, a small one into
/// the first. Shorter ones stay empty for want of a texture that fits.
const USABLE: [u64; 2] = [64 << 10, 3 << 19];
/// A heap with nothing in it stays so long.
const KEPT: Duration = Duration::from_secs(5);
/// Textures that move at a time, and their bytes; the same when the card is short of memory. (The next go as soon as the card is through with those.
/// What the engine stands still for waits behind them: 256 with 48 MiB at a time were ten milliseconds of it.)
const MOVES: [(usize, u64); 2] = [(48, 8 << 20), (96, 16 << 20)];
/// A heap that is not empty after so long is used again, and left alone for a while.
const STUBBORN: Duration = Duration::from_secs(3);
const REST: Duration = Duration::from_secs(20);
/// Windows moved so much out of the card, and there is so much room for so long: the textures are laid into new heaps ([`Card::fetch_back`]). What that
/// came to is looked at so long after it.
const OUTSIDE: u64 = 192 << 20;
const ROOM: u64 = 384 << 20;
const STEADY: Duration = Duration::from_secs(10);
/// From the end of one such move of all textures to the next there is so much time at the least.
const APART: Duration = Duration::from_secs(300);
/// Whether that counts where nobody says. Not before somebody has driven with it on a card that is too full, and without.
const LATER_BY_ITSELF: bool = false;
/// The card is short of memory when Windows lets us have less than so much more.
const SHORT: u64 = 768 << 20;
/// A card with little memory is all but full with so much left. What is free in the heaps then is memory Windows takes from somebody else, so it is looked for more
/// often ([`TIDY`]), the large heaps go first, and more of a kind may become empty at a time where a quarter of them is free.
const FULL: u64 = 256 << 20;
const CLOSING: [usize; 3] = [1, 3, 6];
/// Textures beside the card come back when there is room for them and so much more.
const COMFORT: i64 = 512 << 20;
/// Rows are laid out in buffers of so many bytes, of which there are so many while the card is busy with some.
const CHUNK: u64 = 16 << 20;
const CHUNKS: usize = 16;
/// Buffers for rows that nobody has used for a while go, but for these.
const CHUNKS_KEPT: usize = 2;
/// More than those stay for so long after they were last wanted. (While one plays something is always loaded: a pause would never come.)
const CHUNK_RESTS: Duration = Duration::from_secs(30);

/// `LEONIDA_NATIVE_ROWS_GO=0`: buffers a rush needed go only once nobody has laid out rows for a while ([`KEPT`]).
fn rows_go() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_ROWS_GO"))
}
/// Textures nobody sees yet get a list of their own when finer levels with at least so many bytes are before them ([`Card::ahead`]).
const AHEAD: u64 = 4 << 20;
/// Bytes of one buffer of rows kept for the RAM-VRAM cache (GPU-visible system memory). A snapshot of more than half of that has one of its own size. (One
/// small snapshot that stays keeps the whole of it: with 16 MiB what outlived a rush held several times its own bytes.)
const SNAPSHOT_CHUNK: u64 = 4 << 20;
/// Windows takes whole pages of so many bytes for one of its own size.
const WHOLE_PAGES: u64 = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64;
/// Snapshot chunks nobody has anything in go back to Windows a few at a time ([`GIVE_AT_ONCE`]), so far apart. (Windows takes 0.15 ms for each MiB, and
/// nobody else gets to the card's memory meanwhile: 3 GiB at once were two frames of 190 and 245 ms.) Until then they are there for the next snapshot.
pub(super) const GIVE_EVERY: Duration = Duration::from_millis(25);
/// So many bytes of them go back at a time, and what the last of them has over that. (Nobody waits longer for it than that takes.)
const GIVE_AT_ONCE: u64 = 16 << 20;
/// So many heaps of textures go back at a time.
const GONE_AT_ONCE: usize = 2;
/// What went back so lately still counts as the snapshots': Windows does not say at once that it is free.
const GIVEN_LATELY: Duration = Duration::from_secs(1);
/// Why a snapshot could not be made room for: the limit is reached, not the card or the PC.
pub(super) const SNAPSHOT_FULL: &str = "snapshot budget exhausted";
/// Bytes of rows the card gets in one go, and textures.
const AT_ONCE: u64 = 16 << 20;
const MANY: usize = 256;
/// So many lists are on their way at most; what comes meanwhile goes into the next one together. (Some drivers are through with no more than about 200
/// lists a second, however little is in them: with one for each texture thousands wait there, and textures come many seconds late.)
const FLYING: usize = 3;
/// The same where each list costs by all that is open to the card, whatever is in it ([`crate::system::pieces::later`]).
const FLYING_WHERE_DEAR: usize = 1;
/// `LEONIDA_NATIVE_FILES_LISTS=<1..16>`: as many as that instead.
fn flying() -> usize {
    static ASKED: OnceLock<Option<usize>> = OnceLock::new();
    let asked = ASKED.get_or_init(|| lists_asked(std::env::var("LEONIDA_NATIVE_FILES_LISTS").ok().as_deref()));
    asked.unwrap_or(if crate::system::pieces::later() { FLYING_WHERE_DEAR } else { FLYING })
}
fn lists_asked(said: Option<&str>) -> Option<usize> {
    said?.trim().parse().ok().filter(|n| (1..=16).contains(n))
}
/// Where the card wants a level's rows to begin.
const PLACEMENT: u64 = D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT as u64;
const PITCH: u32 = D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;
// Origin: NOTICE.md.
const NEW_TEXTURE_BUDGET: Duration = Duration::from_millis(4);
/// That spreads a burst, as when the camera turns, over a few frames. It must not hold back a stream that goes on: whoever drives fast wants some 2,900 textures
/// a second, more than frames of 44 ms let go. What waits keeps its rows in the [`CHUNKS`], and when those are full neither the threads that read the
/// files nor those that bring what a frame waits for get on. So nothing waits for that longer than this, however long frames take ([`NewTextures::relieve`]).
const HELD_MOST: Duration = Duration::from_millis(100);
/// From then on frames may spend so many times as much, and at least so long, until they needed no more than their share for [`QUIET`].
const RELIEF_TIMES: u32 = 8;
const RELIEF_AT_LEAST: Duration = Duration::from_millis(32);
const QUIET: Duration = Duration::from_millis(500);

/// `LEONIDA_NATIVE_FILES_NEW_RELIEF=0`: it waits for as many frames as it takes.
fn relieves() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_FILES_NEW_RELIEF"))
}

fn new_texture_budget() -> Option<Duration> {
    static BUDGET: OnceLock<Option<Duration>> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let value = std::env::var("LEONIDA_NATIVE_FILES_NEW_MS").unwrap_or_default();
        let value = value.trim();
        if value.eq_ignore_ascii_case("off") {
            return None;
        }
        match value.parse::<u64>() {
            Ok(0) => None,
            Ok(ms) => Some(Duration::from_millis(ms)),
            Err(_) => Some(NEW_TEXTURE_BUDGET),
        }
    })
}

/// How long the worker sleeps when there is nothing to do, and how often it tidies up.
const NAP: Duration = Duration::from_millis(100);
const TIDY: Duration = Duration::from_millis(250);
/// The same where the card is all but full ([`FULL`]). (No more heaps go at a time: [`GONE_AT_ONCE`].)
const TIDY_FULL: Duration = Duration::from_millis(60);

/// So many heaps of a kind may become empty at a time, where `free` bytes of `all` in them are nobody's.
fn closing_at_once(short: bool, full: bool, free: u64, all: u64) -> usize {
    CLOSING[if full && free >= all / 4 { 2 } else { usize::from(short) }]
}

/// Whether a card with `used` of `room` bytes counts as all but full for its heaps: one with little memory.
fn all_but_full(small: bool, used: u64, room: u64) -> bool {
    small && used + FULL > room
}

/// `LEONIDA_NATIVE_FILES_HEAPS_HURRY=0`: they go at the pace of a card that is only short of memory.
fn heaps_hurry() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_FILES_HEAPS_HURRY"))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_NATIVE_SIZES_KNOWN=0`: the driver is asked for a texture's bytes each time one is made.
fn sizes_known() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_SIZES_KNOWN"))
}

/// What the driver said about the memory of textures by their description, for the next ones of the same: few shapes come again and again. A description
/// is compared whole. (Origin: NOTICE.md.)
#[derive(Default)]
struct Sizes {
    known: std::sync::RwLock<std::collections::HashMap<(Shape, bool), (D3D12_RESOURCE_DESC1, usize, u64)>>,
    asked: AtomicU64,
}

/// So many shapes are kept at most.
const SHAPES: usize = 2048;

impl Sizes {
    /// The kind of heap (in [`STEP`]) `d` goes to, its bytes, and the description to make it by. `small`: steps of 4 KiB may do. Nobody waits for a
    /// lock here, and the driver is asked under none.
    fn of(
        &self,
        d: &D3D12_RESOURCE_DESC1,
        small: bool,
        keeps: bool,
        ask: impl Fn(&D3D12_RESOURCE_DESC1) -> D3D12_RESOURCE_ALLOCATION_INFO,
    ) -> (usize, u64, D3D12_RESOURCE_DESC1) {
        let aligned = |kind: usize| D3D12_RESOURCE_DESC1 { Alignment: if kind == 0 { STEP[0] } else { 0 }, ..*d };
        let shape = (spares::shape(d), small);
        if keeps
            && let Ok(known) = self.known.try_read()
            && let Some(&(whole, kind, bytes)) = known.get(&shape)
            && whole == *d
        {
            return (kind, bytes, aligned(kind));
        }
        self.asked.fetch_add(1, Relaxed);
        let little = small.then(|| ask(&aligned(0))).filter(|i| i.Alignment == STEP[0] && i.SizeInBytes < HEAP[0]);
        let (kind, bytes) = little.map_or_else(|| (1, ask(&aligned(1)).SizeInBytes), |i| (0, i.SizeInBytes));
        if keeps
            && bytes != 0
            && bytes != u64::MAX
            && let Ok(mut known) = self.known.try_write()
            && known.len() < SHAPES
        {
            known.insert(shape, (*d, kind, bytes));
        }
        (kind, bytes, aligned(kind))
    }
}

/// What nobody has of a heap (or of other things in a row), in stretches that do not touch.
#[derive(Default)]
pub(super) struct Stretches {
    free: BTreeMap<u64, u64>,
    /// The same by their length, and where they begin: there can be thousands.
    by_length: BTreeSet<(u64, u64)>,
}

impl Stretches {
    pub(super) fn of(bytes: u64) -> Stretches {
        Stretches::between(0, bytes)
    }

    pub(super) fn between(at: u64, bytes: u64) -> Stretches {
        Stretches { free: BTreeMap::from([(at, bytes)]), by_length: BTreeSet::from([(bytes, at)]) }
    }

    /// The shortest one that is long enough, or its beginning.
    pub(super) fn take(&mut self, bytes: u64) -> Option<u64> {
        let &(len, at) = self.by_length.range((bytes, 0)..).next()?;
        self.without(at);
        if len > bytes {
            self.with(at + bytes, len - bytes);
        }
        Some(at)
    }

    pub(super) fn give(&mut self, at: u64, bytes: u64) {
        let (mut at, mut len) = (at, bytes);
        if let Some((&before, &its)) = self.free.range(..at).next_back()
            && before + its == at
        {
            self.without(before);
            (at, len) = (before, its + len);
        }
        if let Some(its) = self.without(at + len) {
            len += its;
        }
        self.with(at, len);
    }

    fn with(&mut self, at: u64, len: u64) {
        self.free.insert(at, len);
        self.by_length.insert((len, at));
    }

    fn without(&mut self, at: u64) -> Option<u64> {
        let len = self.free.remove(&at)?;
        self.by_length.remove(&(len, at));
        Some(len)
    }

    /// The bytes in stretches of `least` or more.
    fn in_long_ones(&self, least: u64) -> u64 {
        self.by_length.range((least, 0)..).map(|&(len, _)| len).sum()
    }

    #[cfg(test)]
    fn longest(&self) -> u64 {
        self.by_length.last().map_or(0, |&(len, _)| len)
    }

    #[cfg(test)]
    pub(super) fn all(&self) -> Vec<(u64, u64)> {
        self.free.iter().map(|(&at, &len)| (at, len)).collect()
    }

    /// The shortest free stretch with room for `bytes` at an offset that is a multiple of `align`.
    fn take_aligned(&mut self, bytes: u64, align: u64) -> Option<u64> {
        let (len, at) = *self.by_length.range((bytes, 0)..).find(|&(len, at)| {
            let start = at.next_multiple_of(align);
            start.checked_add(bytes).is_some_and(|end| end <= at + len) && *len >= bytes
        })?;
        let start = at.next_multiple_of(align);
        self.without(at);
        if start > at {
            self.with(at, start - at);
        }
        let end = start + bytes;
        if end < at + len {
            self.with(end, at + len - end);
        }
        Some(start)
    }
}

/// Whether a heap of `heap` bytes is to become empty for want of room: one on the card (`Some(false)`), or one beside it, for there is room again
/// (`Some(true)`). `left`: see [`Card::left`].
fn turns(wanted: bool, left: i64, comfort: i64, heap: u64) -> Option<bool> {
    if left == i64::MAX {
        None
    } else if left >= comfort + heap as i64 {
        Some(true)
    } else {
        (wanted && left < 0).then_some(false)
    }
}

/// Whether the card has room for textures to begin to move back into it, and for those that do to go on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ForBack {
    begin: bool,
    go_on: bool,
}

impl ForBack {
    /// `beside`: a new heap lies beside the card once that is near its limit ([`limit::left`]), and a texture that moves there has gained nothing.
    fn of(used: u64, room: u64, beside: bool, stops: bool) -> ForBack {
        let on_card = !stops || !beside || limit::left_for_files([used, room]) >= HEAP[1] as i64;
        ForBack { begin: used + ROOM <= room && on_card, go_on: !stops || used + HEAP[1] <= room && on_card }
    }
}

/// Whether the textures come back that Windows moved out ([`Card::fetch_back`]), and whether they stop for want of room.
fn comes_back(asked: Option<&str>, intel: bool) -> (bool, bool) {
    match asked.map(str::trim) {
        Some("0" | "off" | "false" | "no") => (false, false),
        Some("whole") => (true, false),
        Some("1" | "on" | "true" | "yes") => (true, true),
        _ => (!intel, true),
    }
}

/// Whether the textures may begin to come back at all ([`Card::fetch_back`]): always, or later with `LEONIDA_NATIVE_FETCH_BACK_CALM=1`. (Not by itself before
/// somebody has driven with it: where Windows moves them out once more soon after, the game is slow until the time is over.)
#[derive(Clone, Copy, Default)]
struct MayBack {
    /// It is asked for.
    calm: bool,
    /// The card was full since they last began to, or since the start: only then has Windows moved out what is drawn.
    was_full: bool,
    /// When they last all had. (Not when they stopped for want of room: what is outside then is no less wanted.)
    ended: Option<Instant>,
}

impl MayBack {
    fn asked() -> MayBack {
        const SWITCH: &str = "LEONIDA_NATIVE_FETCH_BACK_CALM";
        let calm = if std::env::var_os(SWITCH).is_none() { LATER_BY_ITSELF } else { leonida_native_core::switch::on(SWITCH) };
        if calm {
            tracing::info!("PC renderer: textures Windows moved out of the card's memory come back only after the card was full, and not within {} s after they last all had ({SWITCH})", APART.as_secs());
        }
        MayBack { calm, ..MayBack::default() }
    }

    fn look(&mut self, used: u64, room: u64) -> bool {
        if !self.calm {
            return true;
        }
        self.was_full |= used + ROOM > room;
        self.was_full && self.ended.is_none_or(|at| at.elapsed() >= APART)
    }
}

/// What comes after `now` in [`Card::fetch_back`], and how much is left outside as it is; nothing: it stays as it is. (origin: NOTICE.md)
fn back_step(now: Back, stayed: u64, outside: u64, has: ForBack, may: bool) -> Option<(Back, u64)> {
    let wanted = outside >= stayed + OUTSIDE && has.begin && may;
    Some(match now {
        Back::No if wanted => (Back::Wanted(Instant::now()), stayed),
        Back::No => (Back::No, stayed.min(outside)),
        Back::Wanted(_) if !wanted => (Back::No, stayed),
        Back::Wanted(since) if since.elapsed() >= STEADY => (Back::Moving(Instant::now(), outside), stayed),
        // (What is outside still is no less wanted than before.)
        Back::Moving(..) if !has.go_on => (Back::No, stayed),
        Back::Over(at, _) if at.elapsed() >= STEADY => (Back::No, outside),
        _ => return None,
    })
}

struct Heap {
    heap: ID3D12Heap,
    bytes: u64,
    used: u64,
    stretches: Stretches,
    /// What lies in it, by where it begins.
    of: BTreeMap<u64, Weak<Tex>>,
    /// Nobody has anything of it since then.
    empty: Option<Instant>,
    /// It is to become empty, since then: nothing new goes into it.
    closing: Option<Instant>,
    /// That came to nothing, then.
    rests: Option<Instant>,
    /// It is ordinary memory, which the card reads over the bus ([`limit`]).
    beside: bool,
    born: Instant,
    /// Its memory is there when [`Card::resident`] has come so far.
    ready: u64,
}

impl Heap {
    /// Whether it goes, if nobody has anything of it. `spare`: one more may still stay for what comes next while the card is `short`. (There an empty heap
    /// went at once, the next texture needed one again a moment later, and Windows had to put something away for that. (origin: NOTICE.md))
    fn goes(&mut self, short: bool, spare: &mut bool) -> bool {
        let Some(empty) = self.empty else { return false };
        if empty.elapsed() >= KEPT {
            return true;
        }
        if !short {
            return self.closing.is_some();
        }
        if self.beside || !std::mem::take(spare) {
            return true;
        }
        self.closing = None;
        false
    }
}

/// Why a texture gets another place than it has.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Moves {
    /// So that there are fewer heaps: only into those others are in already.
    Together,
    /// Its heap is in the wrong memory, or is to be another one: no older than so if that is said.
    Away(Option<Instant>),
}

/// How far the textures are with new heaps for those Windows moved out ([`Card::fetch_back`]).
#[derive(Clone, Copy, Default)]
enum Back {
    /// Nothing to do, or not since when there is.
    #[default]
    No,
    Wanted(Instant),
    /// Heaps from before are to become empty. So much was outside.
    Moving(Instant, u64),
    /// All did, then.
    Over(Instant, u64),
}

/// Where a texture lies. Its memory goes back when the last who holds this lets go: whoever shows the resource, or has it in a list, does.
pub(super) struct Made {
    card: Arc<Card>,
    pub(super) resource: ID3D12Resource,
    place: Place,
    shape: Shape,
}

/// What nobody has any more of a texture.
struct Grave {
    resource: ID3D12Resource,
    place: Place,
    shape: Shape,
}

/// Whether what this names is held by nobody else. (Whoever did not go through [`Made`] would go on showing it, with another's picture in it.)
fn alone(resource: &ID3D12Resource) -> bool {
    let at = resource.as_raw();
    // SAFETY: a live object, whose table begins with these; it is counted up and down again.
    unsafe {
        let table = &**at.cast::<*const windows::core::IUnknown_Vtbl>();
        (table.AddRef)(at);
        (table.Release)(at) == 1
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        // (Letting go of many takes a while: the worker does, the resource first.)
        lock(&self.card.graves).push(Grave { resource: self.resource.clone(), place: self.place, shape: self.shape });
    }
}

enum Stand {
    New,
    There(Arc<Made>),
    /// The card would not.
    Failed,
}

/// A texture of the files' on the card, with the levels from one on.
pub(super) struct Tex {
    me: Weak<Tex>,
    card: Arc<Card>,
    desc: D3D12_RESOURCE_DESC1,
    casts: Vec<DXGI_FORMAT>,
    /// Bytes of its finest level.
    finest: u64,
    /// The file's level that is its first one, the first of the file's that is filled, and how many it has.
    pub(super) base: u32,
    pub(super) held: u32,
    pub(super) levels: u32,
    made: Mutex<Stand>,
    /// The card has been told what to fill it with.
    filled: AtomicBool,
    /// An upload into it failed: it must not be shown, copied into, or kept as a snapshot source.
    failed: AtomicBool,
    /// Handles that have shown it. (Some do not any more.)
    pub(super) by: Mutex<Vec<u64>>,
    /// Levels that DirectStorage brings, until they are there ([`gdeflate`]).
    stored: Mutex<Option<Supply>>,
}

impl Tex {
    /// For the levels of `key` from `first` on. The card is asked for it when somebody needs it.
    pub(super) fn new(card: &Arc<Card>, key: &Key, layout: &Layout, first: u32) -> Arc<Tex> {
        let l = &layout.desc;
        let held = first.min(l.mips - 1);
        let top = |n: u32| (n >> held).max(1);
        // (Some cards want whole blocks in the first level.)
        let broken = l.block > 1 && (!top(l.width).is_multiple_of(l.block) || !top(l.height).is_multiple_of(l.block));
        let base = if broken && !card.broken_blocks { 0 } else { held };
        let format = pc_format(key[8]);
        let casts = if typeless(format) { Vec::new() } else { members(format).filter(|&m| m != format).map(|m| DXGI_FORMAT(m as i32)).collect() };
        let depth = if tiles::volume(layout) { (l.depth >> base).max(1) } else { l.depth.max(1) };
        let desc = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION(key[0] as i32),
            Width: u64::from((l.width >> base).max(1)),
            Height: (l.height >> base).max(1),
            DepthOrArraySize: depth as u16,
            MipLevels: (l.mips - base) as u16,
            Format: DXGI_FORMAT(format as i32),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            ..Default::default()
        };
        let finest = Rows::of(layout, base, 1).bytes();
        Arc::new_cyclic(|me| Tex {
            me: me.clone(),
            card: card.clone(),
            desc,
            casts,
            finest,
            base,
            held,
            levels: l.mips - base,
            stored: Mutex::default(),
            made: Mutex::new(Stand::New),
            filled: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            by: Mutex::default(),
        })
    }

    pub(super) fn failed(&self) -> bool {
        self.failed.load(Relaxed)
    }

    /// The card was sent what is in it.
    pub(super) fn is_filled(&self) -> bool {
        self.filled.load(Relaxed) && self.bytes() > 0
    }

    pub(super) fn mark_failed(&self) {
        self.failed.store(true, Relaxed);
    }

    /// Where it lies now; it is made if it was not. `None`: the card would not, or an upload into it failed.
    pub(super) fn there(&self) -> Option<Arc<Made>> {
        self.there_paced(None).ok().flatten()
    }

    /// An error leaves a new texture untouched for a later frame.
    fn there_paced(&self, mut pace: Option<&mut NewTextures>) -> Result<Option<Arc<Made>>, ()> {
        if self.failed() {
            return Ok(None);
        }
        let mut made = lock(&self.made);
        if self.failed() {
            return Ok(None);
        }
        if let Stand::New = *made {
            if let Some(pace) = pace.as_deref_mut() {
                pace.refresh();
            }
            let created = self.make(None, pace)?;
            *made = created.map_or(Stand::Failed, Stand::There);
        }
        Ok(if let Stand::There(m) = &*made { Some(m.clone()) } else { None })
    }

    /// Bytes of its memory (0 while it has none, or after its upload failed).
    pub(super) fn bytes(&self) -> u64 {
        if self.failed() {
            return 0;
        }
        if let Stand::There(m) = &*lock(&self.made) { m.place.bytes } else { 0 }
    }

    /// An error means this creation can wait. `moves`: it lies somewhere already.
    fn make(&self, moves: Option<Moves>, pace: Option<&mut NewTextures>) -> Result<Option<Arc<Made>>, ()> {
        let began = Instant::now();
        let shape = spares::shape(&self.desc);
        let made = if !matches!(moves, Some(Moves::Away(Some(_))))
            && let Some((resource, place)) = self.card.again(&shape, &self.me)
        {
            Some(Made { card: self.card.clone(), resource, place, shape })
        } else {
            if pace.as_ref().is_some_and(|p| p.full()) {
                return Err(());
            }
            self.placed(shape, moves, pace).map_err(|why| self.card.failed(&format!("a texture of a file's: {why}"))).ok().flatten()
        };
        let c = &self.card.counts;
        c.making.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Making, began);
        if let Some(m) = &made {
            c.made.fetch_add(1, Relaxed);
            c.alive.fetch_add(1, Relaxed);
            c.alive_bytes.fetch_add(m.place.bytes, Relaxed);
        }
        Ok(made.map(Arc::new))
    }

    /// None: it only moves together with others, and there is no room for it.
    fn placed(&self, shape: Shape, moves: Option<Moves>, pace: Option<&mut NewTextures>) -> Result<Option<Made>, String> {
        let device = &self.card.device;
        let (kind, bytes, desc) =
            self.card
                .sizes
                .of(&self.desc, self.finest <= STEP[1], sizes_known(), |desc| {
                    // SAFETY: a plain query.
                    unsafe { device.GetResourceAllocationInfo2(0, 1, desc, None) }
                });
        if bytes == u64::MAX {
            return Err(format!("{:?}: no texture of a card's", self.desc));
        }
        let Some((heap, place)) = self.card.take(kind, bytes, &self.me, moves)? else { return Ok(None) };
        let mut made: Option<ID3D12Resource> = None;
        let casts = (!self.casts.is_empty()).then_some(&self.casts[..]);
        // SAFETY: a stretch of a heap of ours that nobody else has; the description and the list live for the call.
        let began = pace.as_ref().map(|_| Instant::now());
        let created = unsafe { device.CreatePlacedResource2(&heap, place.at, &desc, D3D12_BARRIER_LAYOUT_COMMON, None, casts, &mut made) };
        if let Some((pace, began)) = pace.zip(began) {
            pace.spent += began.elapsed();
        }
        match (created, made) {
            (Ok(()), Some(resource)) => Ok(Some(Made { card: self.card.clone(), resource, place, shape })),
            (created, _) => {
                self.card.give(place);
                Err(format!("{:?}: {created:?}", self.desc))
            }
        }
    }

    /// The number the card has for a level (the file's) of a slice.
    fn part(&self, level: u32, slice: u32) -> Option<u32> {
        let own = level.checked_sub(self.base).filter(|&l| l < self.levels)?;
        let slices = if self.desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(self.desc.DepthOrArraySize) };
        (slice < slices).then_some(own + slice * self.levels)
    }

    /// A view's words (`None`: of all there is) with the levels as this texture has them. `None`: the card has no such view of it.
    pub(super) fn view(&self, words: Option<&[u32; 10]>) -> Option<[u32; 10]> {
        let (dimension, depth) = (self.desc.Dimension, u32::from(self.desc.DepthOrArraySize));
        let volume = dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        let own = self.desc.Format.0 as u32;
        let mut w = words.copied().unwrap_or_else(|| {
            let mut w = [0u32; 10];
            (w[2], w[5]) = (D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, u32::MAX);
            w[1] = match dimension {
                D3D12_RESOURCE_DIMENSION_TEXTURE1D => 2,
                D3D12_RESOURCE_DIMENSION_TEXTURE3D => 8,
                _ => 4,
            };
            if depth > 1 && !volume {
                (w[1], w[7]) = (w[1] + 1, depth);
            }
            w
        });
        // (A view with other dimensions than the texture's takes the card down.)
        let clamp = match (dimension, w[1]) {
            (D3D12_RESOURCE_DIMENSION_TEXTURE1D, 2) | (D3D12_RESOURCE_DIMENSION_TEXTURE3D, 8) => 6,
            (D3D12_RESOURCE_DIMENSION_TEXTURE1D, 3) => 8,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 4) => 7,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 5) => 9,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 9) if depth >= 6 => 6,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 10) if depth >= 6 => 8,
            _ => return None,
        };
        let asked = match pc_format(w[0]) {
            0 => own,
            f => f,
        };
        w[0] = (!typeless(asked) && family(asked) == family(own)).then_some(asked)?;
        let (first, count) = (w[4], w[5]);
        let begin = first.max(self.held).saturating_sub(self.base).min(self.levels - 1);
        if count != u32::MAX {
            w[5] = first.saturating_add(count).saturating_sub(self.base).saturating_sub(begin).clamp(1, self.levels - begin);
        }
        w[4] = begin;
        w[clamp] = (f32::from_bits(w[clamp]) - self.base as f32).max(0.0).to_bits();
        decode::part(&w, false, self.levels, depth, volume)?;
        Some(w)
    }
}

/// A buffer rows are laid out in: ordinary memory the card can read.
pub(super) struct Chunk {
    resource: ID3D12Resource,
    cpu: usize,
    bytes: u64,
    /// When rows were begun in it last.
    taken: Mutex<Instant>,
}

#[derive(Default)]
struct Room {
    /// (Whoever has rows in one holds it: one only this list holds is free.)
    all: Vec<Arc<Chunk>>,
    /// The one rows are laid out in just now, and how much of it is taken.
    now: Option<(Arc<Chunk>, u64)>,
    used: Option<Instant>,
}

/// Rows for some levels and slices of a texture, kept until the card has copied them.
#[derive(Clone)]
pub(super) struct Upload {
    chunk: Arc<Chunk>,
    parts: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
    bytes: u64,
    /// Snapshot ranges used by these parts: held until the fence is through, even if the cache drops the snapshot meanwhile.
    #[allow(dead_code)]
    blocks: Vec<Arc<SnapshotBlock>>,
}

/// One mapped GPU-visible chunk of rows kept for the RAM-VRAM cache; blocks are dealt out of these.
struct PoolChunk {
    chunk: Arc<Chunk>,
    free: Stretches,
    used: u64,
}

#[derive(Default)]
struct PoolState {
    chunks: BTreeMap<u64, PoolChunk>,
    bytes: u64,
    /// Bytes of the chunks somebody has something in. (Asked for with the books held that everybody who draws needs: not worked out anew each time.)
    held: u64,
    reserved: u64,
    limit: u64,
    /// What went back to Windows, and when ([`GIVEN_LATELY`]).
    given: VecDeque<(Instant, u64)>,
}

impl PoolState {
    /// Takes chunks out that nobody has anything in, the oldest first, as long as `more` wants another: it is told the bytes of those before it.
    fn empty(&mut self, more: impl Fn(u64) -> bool) -> Vec<Arc<Chunk>> {
        let mut taken = 0;
        let nobodys = self.chunks.iter().filter(|(_, c)| c.used == 0 && Arc::strong_count(&c.chunk) == 1);
        let empty: Vec<u64> = nobodys
            .take_while(|(_, c)| {
                let wants = more(taken);
                taken += c.chunk.bytes;
                wants
            })
            .map(|(&id, _)| id)
            .collect();
        let gone: Vec<Arc<Chunk>> = empty.into_iter().filter_map(|id| self.chunks.remove(&id)).map(|c| c.chunk).collect();
        let bytes: u64 = gone.iter().map(|c| c.bytes).sum();
        if bytes > 0 {
            self.bytes = self.bytes.saturating_sub(bytes);
            self.given.push_back((Instant::now(), bytes));
        }
        gone
    }
}

/// What came of making room for a snapshot.
enum MadeRoom {
    /// Empty chunks went back: there may be enough now.
    Made,
    /// There are no empty ones.
    NoneEmpty,
    /// The limit fell far below what lies there. That goes back at its pace ([`GIVE_EVERY`]): nothing new is made until then.
    Over,
}

/// Persistent system-memory buffers the card can read directly, where texture snapshots live.
#[derive(Default)]
struct SnapshotPool {
    state: Mutex<PoolState>,
    next: AtomicU64,
}

/// A range of one snapshot chunk, owned by the snapshot that holds it.
pub(super) struct SnapshotBlock {
    pool: Arc<SnapshotPool>,
    chunk_id: u64,
    chunk: Arc<Chunk>,
    offset: u64,
    bytes: u64,
}

impl SnapshotBlock {
    fn chunk(&self) -> &Arc<Chunk> {
        &self.chunk
    }
    fn offset(&self) -> u64 {
        self.offset
    }
}

impl Drop for SnapshotBlock {
    fn drop(&mut self) {
        let state = &mut *lock(&self.pool.state);
        if let Some(c) = state.chunks.get_mut(&self.chunk_id) {
            c.free.give(self.offset, self.bytes);
            c.used = c.used.saturating_sub(self.bytes);
            if c.used == 0 {
                state.held = state.held.saturating_sub(c.chunk.bytes);
            }
        }
    }
}

/// Detiled rows of one level of one slice, in a GPU-visible snapshot block.
#[derive(Clone)]
pub(super) struct HostPiece {
    pub(super) level: u32,
    pub(super) slice: u32,
    pub(super) block: Arc<SnapshotBlock>,
    /// Where the rows begin in the block.
    pub(super) at: u64,
    /// Bytes of the rows without padding.
    pub(super) bytes: u64,
    /// Bytes of the rows with pitch padding, as the copy queue moves them.
    pub(super) padded: u64,
    /// The same rows where the copy queue reads or writes them, with their place in the chunk.
    pub(super) footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

/// All rows of a whole texture kept in system memory the card reads directly.
pub(super) struct HostSnapshot {
    pub(super) pieces: Vec<HostPiece>,
    pub(super) bytes: u64,
}

impl HostSnapshot {
    fn check(layout: &Layout, first: u32, pieces: &[HostPiece]) -> Option<u64> {
        let mips = layout.desc.mips;
        let slices = tiles::slices(layout);
        let expected = mips.saturating_sub(first).saturating_mul(slices);
        if first >= mips || pieces.len() as u32 != expected {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut bytes = 0u64;
        for p in pieces {
            if p.level < first || p.level >= mips || p.slice >= slices || !seen.insert((p.level, p.slice)) {
                return None;
            }
            let r = Rows::of(layout, p.level, PITCH);
            let compact = u64::from(r.row) * u64::from(r.rows) * u64::from(r.depth);
            if p.bytes != compact || p.at > p.block.bytes || p.at.checked_add(r.bytes())? > p.block.bytes {
                return None;
            }
            bytes += compact;
        }
        (seen.len() as u32 == expected).then_some(bytes)
    }

    /// A snapshot of all pieces from level `first` on, or nothing if any piece is missing, repeated or out of its block.
    pub(super) fn new(layout: &Layout, first: u32, pieces: Vec<HostPiece>) -> Option<HostSnapshot> {
        let bytes = Self::check(layout, first, &pieces)?;
        Some(HostSnapshot { pieces, bytes })
    }

    pub(super) fn fits(&self, layout: &Layout, first: u32) -> bool {
        Self::check(layout, first, &self.pieces).is_some()
    }

    /// The part of it that a smaller size of the same picture is: the levels from `first` on, in the memory they lie in.
    pub(super) fn from(&self, layout: &Layout, first: u32) -> Option<HostSnapshot> {
        HostSnapshot::new(layout, first, self.pieces.iter().filter(|p| p.level >= first).cloned().collect())
    }
}

/// A texture that left the card and whose rows are to be copied into its GPU-visible RAM snapshot.
pub(super) struct Capture {
    pub(super) name: Name,
    pub(super) key: Key,
    pub(super) tex: Arc<Tex>,
    pub(super) snap: HostSnapshot,
    pub(super) held_bytes: u64,
    /// Coarse seconds when the texture left VRAM: its TTL starts then, not when the copy ends.
    pub(super) tick: u64,
}

/// The finished copy, or why the snapshot could not be kept.
pub(super) struct Captured {
    pub(super) name: Name,
    pub(super) key: Key,
    pub(super) snap: Option<HostSnapshot>,
    pub(super) why: Option<String>,
    pub(super) held_bytes: u64,
    pub(super) tick: u64,
}

/// A texture to be filled, for a handle that shows it when it is.
pub(super) struct Job {
    pub(super) handle: u64,
    pub(super) into: Arc<Tex>,
    pub(super) uploads: Vec<Upload>,
    /// Levels it has in common with an older one: that, and the parts (its, ours).
    pub(super) kept: Option<(Arc<Tex>, Vec<(u32, u32)>)>,
    /// When its first bytes were there.
    pub(super) since: Instant,
}

impl Job {
    /// Of rows for the card.
    fn bytes(&self) -> u64 {
        self.uploads.iter().map(|u| u.bytes).sum()
    }

    /// Whether it writes to its texture. (Or it only waits until another has.)
    fn fills(&self) -> bool {
        self.kept.is_some() || !self.uploads.is_empty()
    }
}

/// Textures that are to be filled: those somebody stands still for ([`Card::first`]), and the rest, behind them.
#[derive(Default)]
struct Jobs {
    first: VecDeque<Job>,
    rest: VecDeque<Job>,
    /// A paced list can return jobs to the front. Promotion retries after it has returned them.
    recording: bool,
}

impl Jobs {
    fn none(&self) -> bool {
        self.first.is_empty() && self.rest.is_empty()
    }
}

struct Event(HANDLE);
// SAFETY: an event's handle, which any thread may use.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Event, String> {
        // SAFETY: a plain creation.
        unsafe { CreateEventW(None, false, false, None) }.map(Event).map_err(err("an event"))
    }
}

#[derive(Default)]
pub(super) struct Counts {
    made: AtomicU64,
    /// Those of them that are one let go before ([`Card::again`]).
    again: AtomicU64,
    /// Microseconds.
    making: AtomicU64,
    failed: AtomicU32,
    alive: AtomicU64,
    alive_bytes: AtomicU64,
    lists: AtomicU64,
    /// Lists that went before finer levels which had been asked for earlier.
    ahead: AtomicU64,
    /// Lists that ended before a texture which builds on one of theirs ([`Card::barriers`]).
    cut: AtomicU64,
    uploaded: AtomicU64,
    parts: AtomicU64,
    parts_kept: AtomicU64,
    /// Times somebody had to wait for room to lay rows out in.
    waits: AtomicU64,
    /// Times something had waited too long for a frame with time for new textures ([`NewTextures::relieve`]).
    relieved: AtomicU64,
    read_back: AtomicU64,
    /// Textures that moved, their bytes, and heaps that were to become empty: did, did not.
    moved: AtomicU64,
    moved_bytes: AtomicU64,
    emptied: AtomicU64,
    stubborn: AtomicU64,
    /// Heaps made; how long that took whoever needed one, in microseconds, and the longest since the last line.
    heaps: AtomicU64,
    heaps_took: AtomicU64,
    heaps_most: AtomicU64,
    /// Lists that had to wait until a heap had its memory; how long, in microseconds, and the longest since the last line.
    memory_waits: AtomicU64,
    memory_waited: AtomicU64,
    memory_waited_most: AtomicU64,
    /// Those of them that took [`LONG`] or more; the log's line has them once there is one.
    memory_long: AtomicU64,
}

/// See the module.
pub(super) struct Card {
    device: ID3D12Device10,
    queue: Queue,
    fence: ID3D12Fence,
    /// The fence's last value. (Held while a list is sent: the values go up in the lists' order.)
    sent: Mutex<u64>,
    /// Textures in blocks may begin with a level that ends within one.
    broken_blocks: bool,
    sizes: Sizes,
    heaps: Mutex<[Vec<Option<Heap>>; 2]>,
    /// How far Windows is with the memory of new heaps, and the last value it was asked for.
    resident: ID3D12Fence,
    asked: Mutex<u64>,
    /// One heap that became empty stays for a moment on a full card ([`Heap::goes`]; `LEONIDA_NATIVE_HEAP_STAYS=0`: none does).
    one_stays: AtomicBool,
    /// Heaps are made without memory ([`Card::new_heap`]; `LEONIDA_NATIVE_HEAPS_LATER=0`: with it, and whoever makes one stands for that).
    heaps_later: AtomicBool,
    /// Somebody makes a heap of this kind, without holding `heaps`: who finds no room either waits for that one. (Written while `heaps` is held.)
    making: [AtomicBool; 2],
    heap_made: Condvar,
    /// A closed list waits for a heap's memory, and gives its rows back once it was sent ([`Self::execute`]).
    held_back: AtomicBool,
    /// How many threads wait for room for rows.
    starved: AtomicU32,
    graves: Mutex<Vec<Grave>>,
    /// Textures let go that the next of their shape may have. (Never locked together with the heaps.)
    spares: Mutex<Spares<ID3D12Resource>>,
    /// Whether there are any (`LEONIDA_NATIVE_FILES_AGAIN=0`: each texture is made anew).
    keeps_spares: bool,
    /// Textures that are to lie elsewhere.
    moves: Mutex<VecDeque<(Weak<Tex>, Moves)>>,
    /// Windows lets us have little more than we have.
    short: AtomicBool,
    /// It is all but full ([`all_but_full`]).
    full: AtomicBool,
    /// Wine/vkd3d-proton: keep empty texture heaps allocated for stretch reuse and skip heap compaction moves.
    keep_heaps: AtomicBool,
    /// What Windows moved out comes back, and how much of it did not the last time.
    back: Mutex<(Back, u64)>,
    may_back: Mutex<MayBack>,
    /// What is left until textures go beside the card ([`limit::left`]), less what was made since that was looked at.
    left: AtomicI64,
    fullness: Mutex<limit::Fullness>,
    room: Mutex<Room>,
    /// Whoever makes another buffer for rows. (Never kept while waiting for the card: the worker may wait for it.)
    widen: Mutex<()>,
    snapshots: Arc<SnapshotPool>,
    jobs: slow::Kept<Jobs>,
    captures: Mutex<VecDeque<Capture>>,
    /// Textures nobody sees yet go before finer levels ([`Card::ahead`]).
    goes_ahead: bool,
    /// Lists for this queue have barriers in them ([`super::card::copy_barriers`]).
    barriers: bool,
    /// How many stand still for a texture just now.
    waited: AtomicU32,
    /// Set when there is something to do; set when the card has come so far.
    woken: [Event; 2],
    adapter: Option<IDXGIAdapter3>,
    failures: Mutex<Vec<String>>,
    pub(super) counts: Counts,
    /// Where textures may come from beside the game's files ([`gdeflate`]; `LEONIDA_NATIVE_GDEFLATE_GB`).
    gdeflate: OnceLock<Arc<Loader>>,
    small: small::Counts,
}

/// Somebody makes a heap that others may find room in.
struct Making<'a>(&'a Card, usize);

impl Making<'_> {
    /// (While the heaps are held.)
    fn one(card: &Card, kind: usize) -> Making<'_> {
        card.making[kind].store(true, Relaxed);
        Making(card, kind)
    }
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        let heaps = lock(&self.0.heaps);
        self.0.making[self.1].store(false, Relaxed);
        drop(heaps);
        self.0.heap_made.notify_all();
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        let (sent, asked) = (*lock(&self.sent), *lock(&self.asked));
        if sent > 0 {
            // SAFETY: our fence; without an event the call returns when it has come so far.
            let _ = unsafe { self.fence.SetEventOnCompletion(sent, HANDLE::default()) };
        }
        if asked > 0 {
            // SAFETY: as above. (No heap goes while Windows still looks for its memory.)
            let _ = unsafe { self.resident.SetEventOnCompletion(asked, HANDLE::default()) };
        }
    }
}

impl Card {
    pub(super) fn new(device: &ID3D12Device) -> Result<Arc<Card>, String> {
        // SAFETY: plain creations and queries.
        unsafe {
            let queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COPY).map_err(err("the files' queue"))?;
            let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS8::default();
            let asked = device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS8, (&raw mut o).cast(), size_of_val(&o) as u32);
            let adapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|f| f.EnumAdapterByLuid(device.GetAdapterLuid())).ok();
            let card = Arc::new(Card {
                gdeflate: OnceLock::new(),
                small: small::Counts::default(),
                queue,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("the files' fence"))?,
                sent: Mutex::new(0),
                broken_blocks: asked.is_ok() && o.UnalignedBlockTexturesSupported.as_bool(),
                sizes: Sizes::default(),
                heaps: Mutex::default(),
                resident: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("the heaps' fence"))?,
                asked: Mutex::new(0),
                one_stays: AtomicBool::new(super::stays_on("LEONIDA_NATIVE_HEAP_STAYS")),
                heaps_later: AtomicBool::new(super::stays_on("LEONIDA_NATIVE_HEAPS_LATER")),
                making: Default::default(),
                heap_made: Condvar::new(),
                held_back: AtomicBool::new(false),
                starved: AtomicU32::new(0),
                graves: Mutex::default(),
                spares: Mutex::default(),
                keeps_spares: super::stays_on("LEONIDA_NATIVE_FILES_AGAIN"),
                moves: Mutex::default(),
                short: AtomicBool::new(false),
                full: AtomicBool::new(false),
                keep_heaps: AtomicBool::new(crate::panels::on_wine()),
                back: Mutex::default(),
                may_back: Mutex::new(MayBack::asked()),
                left: AtomicI64::new(i64::MAX),
                fullness: Mutex::default(),
                room: Mutex::default(),
                snapshots: Arc::new(SnapshotPool::default()),
                jobs: slow::Kept::new("the textures' jobs", None, Jobs::default()),
                captures: Mutex::default(),
                goes_ahead: super::stays_on("LEONIDA_NATIVE_FILES_AHEAD"),
                barriers: super::card::copy_barriers(),
                widen: Mutex::default(),
                waited: AtomicU32::new(0),
                woken: [Event::new()?, Event::new()?],
                adapter,
                failures: Mutex::default(),
                counts: Counts::default(),
                device: device.cast().map_err(err("the device is no ID3D12Device10"))?,
            });
            if let Some(loader) = gdeflate::open(device) {
                _ = card.gdeflate.set(loader);
            }
            Ok(card)
        }
    }

    #[cfg(test)]
    pub(super) fn gdeflate(&self) -> Option<&Arc<Loader>> {
        self.gdeflate.get()
    }

    #[cfg(test)]
    pub(super) fn set_gdeflate(&self, loader: Arc<Loader>) {
        assert!(self.gdeflate.set(loader).is_ok());
    }

    /// Keeps GPU resources of a failed, possibly submitted list alive while the device is still there; a gone device frees them.
    fn retain_if_live<T>(&self, items: Vec<T>) {
        // SAFETY: a plain device query.
        if unsafe { self.device.GetDeviceRemovedReason() }.is_ok() {
            std::mem::forget(items);
        }
    }

    /// Counts what the card would not do, and says the first few.
    fn failed(&self, why: &str) {
        self.counts.failed.fetch_add(1, Relaxed);
        let mut all = lock(&self.failures);
        if all.len() < 12 && !all.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a file's texture");
            all.push(why.to_owned());
        }
    }

    /// A stretch of a heap of this kind for a texture, and the heap. `moves`: it lies somewhere already.
    fn take(&self, kind: usize, bytes: u64, of: &Weak<Tex>, moves: Option<Moves>) -> Result<Option<(ID3D12Heap, Place)>, String> {
        let since = if let Some(Moves::Away(since)) = moves { since } else { None };
        let bytes = bytes.max(1).next_multiple_of(STEP[kind]);
        let size = HEAP[kind].max(bytes);
        // (One of a texture's own size has no room for others.)
        let shared = size == HEAP[kind];
        let mut gives_way = since.is_none() && bytes <= spares::LARGEST;
        let mut heaps = lock(&self.heaps);
        let full = loop {
            // (What is free on the card costs nothing more. What is beside it is for when no more is to be had there.)
            let full = since.is_none() && limit::beside() && self.left.load(Relaxed) < size as i64;
            // (Nothing moves into an empty heap only to leave another one empty, and what is to go beside the card does not stay on it that way.)
            let into_empty = match moves {
                None => true,
                Some(Moves::Together) => false,
                Some(Moves::Away(_)) => !full,
            };
            // (What leaves its heap because the card is over its limit leaves the card: in another heap's hole it would be in the way of the next.)
            let leaves = full && matches!(moves, Some(Moves::Away(None))) && self.left.load(Relaxed) < 0 && limit::ordinary_has(size);
            for beside in [false, true].into_iter().take(1 + usize::from(full)).skip(usize::from(leaves)) {
                for (n, h) in heaps[kind].iter_mut().enumerate() {
                    if let Some(h) = h
                        && h.beside == beside
                        && h.closing.is_none()
                        && (h.used > 0 || into_empty)
                        && since.is_none_or(|s| h.born >= s)
                        && let Some(at) = h.stretches.take(bytes)
                    {
                        h.empty = None;
                        h.used += bytes;
                        h.of.insert(at, of.clone());
                        return Ok(Some((h.heap.clone(), Place { kind, heap: n, at, bytes, ready: h.ready })));
                    }
                }
            }
            if std::mem::take(&mut gives_way) {
                // (What only rests in the heaps goes before there is another.)
                drop(heaps);
                let some = lock(&self.spares).give_way(kind);
                self.let_go(some);
                heaps = lock(&self.heaps);
                continue;
            }
            if moves == Some(Moves::Together) {
                return Ok(None);
            }
            if !shared || !self.making[kind].load(Relaxed) {
                break full;
            }
            heaps = self.heap_made.wait(heaps).unwrap_or_else(PoisonError::into_inner);
        };
        // (Nobody waits for Windows with the heaps in his hands: the others may find room in those there are.)
        let making = shared.then(|| Making::one(self, kind));
        drop(heaps);
        let (heap, beside, ready, born) = self.new_heap(size, full)?;
        let mut stretches = Stretches::of(size);
        let at = stretches.take(bytes).ok_or("a heap too short")?;
        let of = BTreeMap::from([(at, of.clone())]);
        let new = Some(Heap { heap: heap.clone(), bytes: size, used: bytes, stretches, of, empty: None, closing: None, rests: None, beside, born, ready });
        let mut heaps = lock(&self.heaps);
        let n = match heaps[kind].iter().position(Option::is_none) {
            Some(n) => {
                heaps[kind][n] = new;
                n
            }
            None => {
                heaps[kind].push(new);
                heaps[kind].len() - 1
            }
        };
        drop(heaps);
        drop(making);
        Ok(Some((heap, Place { kind, heap: n, at, bytes, ready })))
    }

    /// A new heap: whether it lies beside the card, the value of [`Self::resident`] when its memory is there, and when it was begun.
    fn new_heap(&self, size: u64, full: bool) -> Result<(ID3D12Heap, bool, u64, Instant), String> {
        let born = Instant::now();
        let make = |properties: D3D12_HEAP_PROPERTIES, more: D3D12_HEAP_FLAGS| {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: size,
                Properties: properties,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED | more,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain creation.
            let _call = asked::begins(asked::What::Heap, "textures of the files", size);
            unsafe { self.device.CreateHeap(&desc, &mut heap) }.map(|()| heap)
        };
        let ordinary = (full && limit::ordinary_has(size)).then(|| make(limit::ordinary(), D3D12_HEAP_FLAG_NONE).ok().flatten()).flatten();
        let beside = ordinary.is_some();
        let (heap, ready) = match ordinary {
            Some(heap) => (heap, 0),
            None => {
                let cards = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                // (On a full card Windows puts something away for it first. Only the lists that write into it wait for that. Where that cannot be, it is
                // made as any other. (origin: NOTICE.md))
                let later = || {
                    let heap = make(cards, D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT).ok().flatten()?;
                    self.comes(&heap, size).map(|ready| (heap, ready))
                };
                let made = if self.keep_heaps.load(Relaxed) || !self.heaps_later.load(Relaxed) { None } else { later() };
                let made = match made {
                    Some(made) => made,
                    None => (make(cards, D3D12_HEAP_FLAG_NONE).map_err(err("a heap for textures"))?.ok_or("no heap for textures")?, 0),
                };
                self.left.fetch_sub(size as i64, Relaxed);
                super::card::goes_first(&self.device, &made.0);
                made
            }
        };
        let took = born.elapsed().as_micros() as u64;
        self.counts.heaps.fetch_add(1, Relaxed);
        self.counts.heaps_took.fetch_add(took, Relaxed);
        self.counts.heaps_most.fetch_max(took, Relaxed);
        // (Also one whose memory is still to come: Windows counts it from here on, too.)
        ours::counted(if beside { Kind::Textures } else { Kind::Files }, &heap, size);
        // SAFETY: a live heap. (Named for the record of where the card was when it stopped.)
        let _ = unsafe { heap.SetName(&windows::core::HSTRING::from(format!("textures of the files: heap of {} MiB", size >> 20))) };
        Ok((heap, beside, ready, born))
    }

    /// Windows is to find memory for a heap that has none yet: the value of [`Self::resident`] when it has. `None`: it will not.
    fn comes(&self, heap: &ID3D12Heap, bytes: u64) -> Option<u64> {
        let its = [Some(heap.cast::<ID3D12Pageable>().ok()?)];
        // (The values are signalled in the order they were asked for.)
        let mut asked = lock(&self.asked);
        let call = asked::begins(asked::What::Later, "textures of the files", bytes);
        // SAFETY: a live heap and our fence.
        unsafe { self.device.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &its, &self.resident, *asked + 1) }.ok()?;
        drop(call);
        *asked += 1;
        asked::follows(asked::What::Later, "textures of the files", bytes, &self.resident, *asked);
        Some(*asked)
    }

    /// One of this shape that was let go a moment ago, for `of` from now on.
    fn again(&self, shape: &Shape, of: &Weak<Tex>) -> Option<(ID3D12Resource, Place)> {
        let (resource, place) = lock(&self.spares).take(shape)?;
        if alone(&resource)
            && let Some(Some(h)) = lock(&self.heaps)[place.kind].get_mut(place.heap)
            && h.closing.is_none()
        {
            h.of.insert(place.at, of.clone());
            self.counts.again.fetch_add(1, Relaxed);
            return Some((resource, place));
        }
        self.let_go(vec![(resource, place)]);
        None
    }

    /// Their memory goes back, the resources first.
    fn let_go(&self, some: Vec<(ID3D12Resource, Place)>) {
        for (resource, place) in some {
            super::crash::goes(place.bytes, || format!("a file's texture at {:#x} of heap {} of kind {}", place.at, place.heap, place.kind));
            drop(resource);
            self.give(place);
        }
    }

    /// Nobody has these any more, and no list of the card's: they rest for the next of their shape, or go.
    fn bury(&self, graves: Vec<Grave>) {
        for g in &graves {
            self.counts.alive.fetch_sub(1, Relaxed);
            self.counts.alive_bytes.fetch_sub(g.place.bytes, Relaxed);
        }
        let now = Instant::now();
        let stay: Vec<bool> = if self.keeps_spares && self.moving().is_none() {
            let heaps = lock(&self.heaps);
            let open = |p: &Place| heaps[p.kind].get(p.heap).is_some_and(|h| h.as_ref().is_some_and(|h| !h.beside && h.closing.is_none()));
            graves.iter().map(|g| g.place.bytes <= spares::LARGEST && open(&g.place)).collect()
        } else {
            vec![false; graves.len()]
        };
        let mut gone = Vec::new();
        {
            let mut spares = lock(&self.spares);
            for (g, stays) in graves.into_iter().zip(stay) {
                if stays {
                    spares.put(g.shape, g.resource, g.place, now);
                } else {
                    gone.push((g.resource, g.place));
                }
            }
            gone.extend(spares.over(now, self.short.load(Relaxed)));
        }
        self.let_go(gone);
    }

    /// Nothing rests in heaps that are to become empty.
    fn clear_closing(&self) {
        if lock(&self.spares).len() == 0 {
            return;
        }
        let all = self.moving().is_some();
        let closing: Vec<(usize, usize)> = {
            let heaps = lock(&self.heaps);
            let of = |kind: usize| heaps[kind].iter().enumerate().filter(move |(_, h)| h.as_ref().is_some_and(|h| all || h.closing.is_some())).map(move |(n, _)| (kind, n));
            of(0).chain(of(1)).collect()
        };
        let some = lock(&self.spares).of_heaps(&closing);
        self.let_go(some);
    }

    /// How far Windows is with the heaps' memory. (A card that is gone says it is through with everything.)
    fn came(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.resident.GetCompletedValue() }
    }

    fn give(&self, p: Place) {
        let mut heaps = lock(&self.heaps);
        if let Some(Some(h)) = heaps[p.kind].get_mut(p.heap) {
            h.stretches.give(p.at, p.bytes);
            h.of.remove(&p.at);
            h.used -= p.bytes;
            if h.used == 0 {
                h.empty = Some(Instant::now());
            }
        }
    }

    /// Whether the heap a texture lies in is to become empty.
    fn closes(&self, p: Place) -> bool {
        lock(&self.heaps)[p.kind].get(p.heap).is_some_and(|h| h.as_ref().is_some_and(|h| h.closing.is_some()))
    }

    /// A texture that was to move out of there together with others found no room: its heap goes on as before, and is left alone for a while.
    fn goes_on(&self, p: Place) {
        if let Some(Some(h)) = lock(&self.heaps)[p.kind].get_mut(p.heap)
            && h.closing.is_some()
        {
            (h.closing, h.rests) = (None, Some(Instant::now()));
            self.counts.stubborn.fetch_add(1, Relaxed);
        }
    }

    /// Chooses the emptiest heap of either kind to become empty, if much of the heaps is free and the others have room for what is in it. Then all of
    /// its textures are to move.
    fn choose(&self) {
        if self.keep_heaps.load(Relaxed) {
            return;
        }
        let (short, full) = (self.short.load(Relaxed), self.full.load(Relaxed));
        let since = self.moving();
        let (mut moves, mut busy) = (Vec::new(), false);
        for (kind, heaps) in lock(&self.heaps).iter_mut().enumerate() {
            let (mut all, mut free, mut closing, mut spoken_for) = (0, 0, 0, 0);
            for h in heaps.iter_mut().flatten() {
                if h.closing.is_some_and(|c| c.elapsed() >= STUBBORN) {
                    (h.closing, h.rests) = (None, Some(Instant::now()));
                    self.counts.stubborn.fetch_add(1, Relaxed);
                }
                closing += usize::from(h.closing.is_some());
                // (Nobody gets what is free in it, and what lies in it needs a place.)
                spoken_for += if h.closing.is_some() && !h.beside && h.used > 0 { h.bytes + h.used / 4 } else { 0 };
                if !h.beside && h.used > 0 {
                    all += h.bytes;
                    free += h.bytes - h.used;
                }
            }
            let rested = |h: &Heap| h.closing.is_none() && h.used > 0 && h.rests.is_none_or(|r| r.elapsed() >= REST);
            if let Some(since) = since {
                if closing == 0
                    && let Some(h) = heaps.iter_mut().flatten().filter(|h| !h.beside && h.born < since && rested(h)).min_by_key(|h| h.born)
                {
                    h.closing = Some(Instant::now());
                    closing = 1;
                    moves.extend(h.of.values().map(|t| (t.clone(), Moves::Away(None))));
                }
                busy |= closing > 0;
                continue;
            }
            // (Far over the limit three at a time: Windows does not wait until they have gone one after the other.)
            let far = limit::beside() && self.left.load(Relaxed) < -(limit::FAR as i64);
            if closing < if far { 3 } else { 1 }
                && let Some(from) = turns(limit::beside(), self.left.load(Relaxed), limit::comfort(COMFORT), HEAP[kind])
                && (from || limit::ordinary_has(HEAP[kind]))
                && let Some(h) = heaps.iter_mut().flatten().filter(|h| h.beside == from && rested(h) && h.bytes == HEAP[kind]).min_by_key(|h| h.used)
            {
                h.closing = Some(Instant::now());
                moves.extend(h.of.values().map(|t| (t.clone(), Moves::Away(None))));
                continue;
            }
            if closing >= closing_at_once(short, full, free, all) || free < (2 * HEAP[kind]).max(all / if short { 32 } else { 8 }) {
                continue;
            }
            // (Some is lost where the others have it in short stretches.)
            let eighths = if short { 7 } else { 6 };
            // (Of one with something in it: only what those have free counts here.)
            let left = if full { free.saturating_sub(spoken_for) } else { free };
            let fits = |h: &Heap| h.used <= h.bytes / 8 * eighths && h.used + h.used / 4 + (h.bytes - h.used) <= left;
            if let Some(h) = heaps.iter_mut().flatten().filter(|h| !h.beside && rested(h) && fits(h)).min_by_key(|h| h.used) {
                h.closing = Some(Instant::now());
                moves.extend(h.of.values().map(|t| (t.clone(), Moves::Together)));
            }
        }
        lock(&self.moves).extend(moves);
        if since.is_some() && !busy {
            let mut back = lock(&self.back);
            if let (Back::Moving(_, outside), _) = *back {
                back.0 = Back::Over(Instant::now(), outside);
            }
        }
    }

    /// Since when the textures move out of all heaps there were, if they do.
    fn moving(&self) -> Option<Instant> {
        if let (Back::Moving(since, _), _) = *lock(&self.back) { Some(since) } else { None }
    }

    /// Windows has `outside` bytes of what counts as the card's in ordinary memory ([`super::strayed`], which also takes for that what never was on the card), and we have
    /// `used` of the `room` there is. It does not say which. So when there is room again all textures of the files, which go first, move into new heaps, a few at a time: new memory is the
    /// card's. What stays outside after that is something else, or does not fit: only when more comes to it is it tried again. When the room runs out
    /// meanwhile they stop, and begin again once there is some for as long as the first time. (`LEONIDA_NATIVE_FETCH_BACK=0`: it stays there; `whole`: they
    /// never stop; `1,0`: by turns ([`ByTurns`]). `LEONIDA_NATIVE_FETCH_BACK_CALM=1`: only after the card was full, and not again for [`APART`], for all of it is moved while the game goes on.)
    /// On Intel's cards only if it is asked for (`1`): of 14 whose players sent the log of a lost card 4 had done it, 3 of them were in the
    /// middle of it; none of 9 of other makes had.
    pub(super) fn fetch_back(&self, outside: u64, used: u64, room: u64) {
        /// Whether they move at all, and whether they stop for want of room.
        static ASKED: OnceLock<ByTurns<(bool, bool)>> = OnceLock::new();
        let (moves, stops) = ASKED.get_or_init(|| ByTurns::read("LEONIDA_NATIVE_FETCH_BACK", |said| comes_back(said, super::card::intels()))).now();
        if self.keep_heaps.load(Relaxed) {
            return;
        }
        let mut back = lock(&self.back);
        let (now, stayed) = *back;
        if !moves {
            // (Its turn is over, perhaps in the middle of a move: what has not moved yet stays where it is.)
            back.0 = Back::No;
            return;
        }
        let has = ForBack::of(used, room, limit::beside(), stops);
        let mut may = lock(&self.may_back);
        let Some(next) = back_step(now, stayed, outside, has, may.look(used, room)) else { return };
        match (now, next.0) {
            (Back::Wanted(_), Back::Moving(..)) => {
                may.was_full = false;
                tracing::info!("PC renderer: {} MiB count as lying in the PC's memory instead of the card's, and there is room: the files' textures move into new memory", outside >> 20);
            }
            (Back::Moving(..), Back::No) => {
                may.was_full = true;
                tracing::info!("PC renderer: the files' textures stop moving into new memory: the card has {} of {} MiB in use", used >> 20, room >> 20);
            }
            (Back::Over(at, before), Back::No) => {
                // (The move itself has the card look full: new heaps lie beside the old ones for a while. If it really is, the next look says so.)
                (may.ended, may.was_full) = (Some(at), false);
                tracing::info!("PC renderer: of {} MiB that counted as lying in the PC's memory instead of the card's {} still do", before >> 20, outside >> 20);
            }
            _ => {}
        }
        *back = next;
    }

    /// Some of the textures that are to move.
    fn next_moves(&self) -> Vec<(Arc<Tex>, Moves)> {
        let (most, mut bytes) = MOVES[usize::from(self.short.load(Relaxed))];
        let mut moves = lock(&self.moves);
        let mut some = Vec::new();
        while some.len() < most
            && bytes > 0
            && let Some((t, why)) = moves.pop_front()
        {
            if let Some(t) = t.upgrade() {
                bytes = bytes.saturating_sub(t.bytes());
                some.push((t, why));
            }
        }
        some
    }

    /// Which card it is.
    pub(super) fn luid(&self) -> windows::Win32::Foundation::LUID {
        // SAFETY: a plain question.
        unsafe { self.device.GetAdapterLuid() }
    }

    /// Bytes of the heaps on the card, and how many of them nobody has. (What only rests there ([`Card::again`]) is nobody's.)
    pub(super) fn memory(&self) -> (u64, u64) {
        let (all, free) = self.memory_of(false);
        (all, (free + lock(&self.spares).bytes()).min(all))
    }

    /// The same of those beside it.
    pub(super) fn memory_beside(&self) -> (u64, u64) {
        self.memory_of(true)
    }

    /// Of what nobody has in the heaps on the card, the bytes the next textures can go into: the card counts them as used, but they take nothing more of
    /// it. Not in heaps that are to become empty, for those take nobody in. (origin: NOTICE.md)
    pub(super) fn room_in_heaps(&self) -> u64 {
        if self.moving().is_some() {
            return 0;
        }
        let open = |h: &&Heap| !h.beside && h.closing.is_none();
        lock(&self.heaps).iter().zip(USABLE).map(|(heaps, least)| heaps.iter().flatten().filter(open).map(|h| h.stretches.in_long_ones(least)).sum::<u64>()).sum()
    }

    fn memory_of(&self, beside: bool) -> (u64, u64) {
        let heaps = lock(&self.heaps);
        heaps.iter().flatten().flatten().filter(|h| h.beside == beside).fold((0, 0), |(all, free), h| (all + h.bytes, free + h.bytes - h.used))
    }

    /// What we may have of the card's memory, and what we have.
    pub(super) fn budget(&self) -> Option<(u64, u64)> {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a plain query into our own structure.
        unsafe { self.adapter.as_ref()?.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
        // (Heaps whose memory is still on its way are in there: on an RTX 3090 it had grown by 1 GiB 0.7 ms after a heap of that size was asked for, whose
        // memory came after 30 ms.)
        let (room, used) = (limit::of(super::card::given(info.Budget)?), info.CurrentUsage);
        self.short.store(used + SHORT > room, Relaxed);
        self.full.store(heaps_hurry() && all_but_full(super::card::small(), used, room), Relaxed);
        if !self.keep_heaps.load(Relaxed) {
            lock(&self.fullness).look([used, room]);
        }
        let room = limit::steady(room);
        self.left.store(limit::left_for_files([used, room]), Relaxed);
        Some((room, used))
    }

    fn chunk(&self, bytes: u64, of: Kind) -> Result<Arc<Chunk>, String> {
        // (Ordinary memory in the processor's caches: rows are laid out in no order the other kinds would like.)
        let props = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        let mut cpu = std::ptr::null_mut();
        // SAFETY: a plain creation, mapped for as long as it lives.
        unsafe {
            let desc = buffer_desc(bytes, D3D12_RESOURCE_FLAG_NONE);
            self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).map_err(err("room for rows"))?;
            let resource = made.ok_or("no room for rows")?;
            ours::counted(of, &resource, bytes);
            resource.Map(0, None, Some(&mut cpu)).map_err(err("its mapping"))?;
            Ok(Arc::new(Chunk { resource, cpu: cpu as usize, bytes, taken: Mutex::new(Instant::now()) }))
        }
    }

    /// Room for rows: a buffer and where in it. `patient`: if there is none, it is waited for until the card has done some of its work. (Not by
    /// whoever has something the worker needs for that.)
    fn room(&self, bytes: u64, patient: bool) -> Result<(Arc<Chunk>, u64), String> {
        if bytes > CHUNK / 2 {
            return Ok((self.chunk(bytes, Kind::Copies)?, 0));
        }
        let mut waited = None;
        let mut widening = None;
        loop {
            {
                let mut room = lock(&self.room);
                room.used = Some(Instant::now());
                if let Some((chunk, taken)) = &mut room.now {
                    let at = taken.next_multiple_of(PLACEMENT);
                    if at + bytes <= chunk.bytes {
                        *taken = at + bytes;
                        return Ok((chunk.clone(), at));
                    }
                }
                // (The last one is free as well when nothing in it is left on its way.)
                let last = room.now.take();
                let its = |c: &Arc<Chunk>| 1 + usize::from(last.as_ref().is_some_and(|(l, _)| Arc::ptr_eq(l, c)));
                if let Some(c) = room.all.iter().find(|c| Arc::strong_count(c) == its(c)).cloned() {
                    *lock(&c.taken) = Instant::now();
                    room.now = Some((c.clone(), bytes));
                    return Ok((c, 0));
                }
                // (Only for the card, and only while it has something to do.)
                let widens = room.all.len() < CHUNKS || !patient;
                drop(room);
                if widens || !self.busy() {
                    // One thread makes another, which takes the driver a while, and the others go on in what there is meanwhile. Whoever comes to it second
                    // looks again first.
                    let Some(_one) = &widening else {
                        widening = Some(lock(&self.widen));
                        continue;
                    };
                    let c = self.chunk(CHUNK, Kind::Copies)?;
                    let mut room = lock(&self.room);
                    room.all.push(c.clone());
                    room.now = Some((c.clone(), bytes));
                    return Ok((c, 0));
                }
            }
            widening = None;
            waited.get_or_insert_with(|| {
                self.counts.waits.fetch_add(1, Relaxed);
                self.starves()
            });
            std::thread::sleep(Duration::from_micros(300));
        }
    }

    /// Somebody waits for room for rows. What is held for a later frame has some: until what this gives back goes, nothing is held.
    fn starves(&self) -> Starved<'_> {
        self.starved.fetch_add(1, Relaxed);
        Starved(&self.starved)
    }

    #[cfg(test)]
    pub(super) fn is_waited_for(&self) -> bool {
        self.waited.load(Relaxed) > 0
    }

    /// How far a handle's texture is that is no longer to be laid out. (The jobs are only tried.)
    pub(super) fn way_of(&self, handle: u64) -> Way {
        let Some(jobs) = self.jobs.free() else { return Way::Unknown };
        let (mut before, mut bytes) = (0, 0);
        for job in jobs.first.iter().chain(&jobs.rest) {
            if job.handle == handle {
                return Way::ToSend(before, bytes);
            }
            before += 1;
            bytes += job.bytes();
        }
        Way::InHand
    }

    /// Lists of ours that the card is not through with. `None`: one is being sent just now.
    pub(super) fn on_their_way(&self) -> Option<u64> {
        // SAFETY: a plain query. (A card that is gone says it is through with everything.)
        let through = unsafe { self.fence.GetCompletedValue() };
        slow::free(&self.sent).map(|sent| sent.saturating_sub(through))
    }

    /// Whether the next one waits until Windows has memory for a heap.
    pub(super) fn holds_back(&self) -> bool {
        self.held_back.load(Relaxed)
    }

    /// Whether the card, or the worker, has something of ours to do.
    fn busy(&self) -> bool {
        // SAFETY: a plain query.
        self.held_back.load(Relaxed) || !self.jobs.lock().none() || unsafe { self.fence.GetCompletedValue() } < *lock(&self.sent)
    }

    /// Makes a snapshot of a texture that has left the card, to be filled by the copy queue. `make_room` drops old snapshots
    /// when the snapshot budget is full.
    pub(super) fn capture_snapshot(&self, tex: &Arc<Tex>, layout: &Arc<Layout>, drop_old: &mut dyn FnMut() -> bool) -> Result<HostSnapshot, String> {
        if tex.there().is_none() {
            return Err("not on the card".into());
        }
        let mips = layout.desc.mips;
        let slices = tiles::slices(layout);
        let first = tex.held.min(mips.saturating_sub(1));
        if first >= mips {
            return Err("the texture has no levels to keep".into());
        }
        let mut rows = Vec::new();
        let mut bytes = 0u64;
        for level in first..mips {
            for slice in 0..slices {
                if tex.part(level, slice).is_none() {
                    return Err(format!("no place for level {level}, slice {slice}"));
                }
                let r = Rows::of(layout, level, PITCH);
                let at = bytes.next_multiple_of(PLACEMENT);
                bytes = at + r.bytes();
                rows.push((level, slice, at, r));
            }
        }
        if bytes == 0 {
            return Err("nothing to keep".into());
        }
        let block = self.snapshot_alloc_with(bytes, drop_old)?;
        let format = tex.desc.Format;
        let offset = block.offset();
        let pieces = rows
            .into_iter()
            .map(|(level, slice, at, r)| HostPiece {
                level,
                slice,
                block: block.clone(),
                at,
                bytes: u64::from(r.row) * u64::from(r.rows) * u64::from(r.depth),
                padded: r.bytes(),
                footprint: r.footprint(format, offset + at),
            })
            .collect();
        HostSnapshot::new(layout, first, pieces).ok_or_else(|| "a snapshot that does not fit its texture".into())
    }

    pub(super) fn snapshot_set_limit(&self, bytes: u64) {
        lock(&self.snapshots.state).limit = bytes;
    }

    pub(super) fn snapshot_limit(&self) -> u64 {
        lock(&self.snapshots.state).limit
    }

    /// The bytes of the chunk that is made for so many, and whether that is one of its own size: it looks for an empty one only.
    fn snapshot_chunk_for(bytes: u64) -> (u64, bool) {
        let large = bytes > SNAPSHOT_CHUNK / 2;
        (if large { bytes.next_multiple_of(WHOLE_PAGES) } else { SNAPSHOT_CHUNK }, large)
    }

    /// A range of a persistent snapshot chunk, made on demand.
    fn snapshot_alloc(&self, bytes: u64) -> Result<Arc<SnapshotBlock>, String> {
        let bytes = bytes.max(1);
        let (chunk_bytes, large) = Self::snapshot_chunk_for(bytes);
        let mut guard = lock(&self.snapshots.state);
        let state = &mut *guard;
        let mut found = None;
        for (&id, c) in state.chunks.iter_mut() {
            if (!large || c.used == 0)
                && let Some(at) = c.free.take_aligned(bytes, PLACEMENT)
            {
                if c.used == 0 {
                    state.held += c.chunk.bytes;
                }
                c.used += bytes;
                found = Some((id, at, c.chunk.clone()));
                break;
            }
        }
        if let Some((chunk_id, offset, chunk)) = found {
            return Ok(Arc::new(SnapshotBlock { pool: self.snapshots.clone(), chunk_id, chunk, offset, bytes }));
        }
        if state.bytes.saturating_add(state.reserved).saturating_add(chunk_bytes) > state.limit {
            return Err(SNAPSHOT_FULL.into());
        }
        state.reserved += chunk_bytes;
        drop(guard);
        let chunk = match self.chunk(chunk_bytes, Kind::Snapshots) {
            Ok(c) => c,
            Err(why) => {
                let mut state = lock(&self.snapshots.state);
                state.reserved = state.reserved.saturating_sub(chunk_bytes);
                return Err(why);
            }
        };
        let mut state = lock(&self.snapshots.state);
        state.reserved = state.reserved.saturating_sub(chunk_bytes);
        // The limit may have been lowered while the chunk was being made (the row changes it at once).
        if state.bytes.saturating_add(state.reserved).saturating_add(chunk_bytes) > state.limit {
            return Err(SNAPSHOT_FULL.into());
        }
        let chunk_id = self.snapshots.next.fetch_add(1, Relaxed) + 1;
        let mut free = Stretches::of(chunk.bytes);
        let Some(offset) = free.take_aligned(bytes, PLACEMENT) else {
            return Err("no room in a snapshot chunk".into());
        };
        state.bytes += chunk.bytes;
        state.held += chunk.bytes;
        state.chunks.insert(chunk_id, PoolChunk { chunk: chunk.clone(), free, used: bytes });
        Ok(Arc::new(SnapshotBlock { pool: self.snapshots.clone(), chunk_id, chunk, offset, bytes }))
    }

    /// The same, with room made for it: empty chunks go back, and where there are none `drop_old` drops the oldest snapshot (whether there was one).
    /// While far more lies there than may ([`MadeRoom::Over`]) it is not made, and no old one goes for it.
    fn snapshot_alloc_with(&self, bytes: u64, drop_old: &mut dyn FnMut() -> bool) -> Result<Arc<SnapshotBlock>, String> {
        loop {
            let made = self.snapshot_alloc(bytes);
            if !made.as_ref().is_err_and(|why| why == SNAPSHOT_FULL) || bytes > self.snapshot_limit() {
                return made;
            }
            match self.snapshot_make_room(bytes) {
                MadeRoom::Made => {}
                MadeRoom::NoneEmpty if drop_old() => {}
                MadeRoom::NoneEmpty | MadeRoom::Over => return made,
            }
        }
    }

    /// Gives snapshot chunks back that nobody holds any of any more, [`GIVE_AT_ONCE`] of them, if the last ones went long enough ago ([`GIVE_EVERY`]).
    pub(super) fn snapshot_trim(&self) {
        let gone = {
            let mut state = lock(&self.snapshots.state);
            if state.given.back().is_some_and(|(at, _)| at.elapsed() < GIVE_EVERY) {
                return;
            }
            state.empty(|before| before < GIVE_AT_ONCE)
        };
        drop(gone);
    }

    /// Somebody needs room for a snapshot of so many bytes now: gives such chunks back until there is, as many as it takes itself or [`GIVE_AT_ONCE`].
    fn snapshot_make_room(&self, bytes: u64) -> MadeRoom {
        let its = Self::snapshot_chunk_for(bytes).0;
        let gone = {
            let mut state = lock(&self.snapshots.state);
            let over = (state.bytes + state.reserved + its).saturating_sub(state.limit);
            if over > its.max(GIVE_AT_ONCE) {
                drop(state);
                self.snapshot_trim();
                return MadeRoom::Over;
            }
            state.empty(|before| before < over.max(1))
        };
        if gone.is_empty() { MadeRoom::NoneEmpty } else { MadeRoom::Made }
    }

    /// Gives all such chunks back at once.
    pub(super) fn snapshot_clear(&self) {
        let gone = lock(&self.snapshots.state).empty(|_| true);
        drop(gone);
    }

    /// Bytes of chunks somebody has something in, and bytes that are the snapshots' as Windows counts: all chunks, and those that went back just now.
    pub(super) fn snapshot_holds(&self) -> (u64, u64) {
        let mut state = lock(&self.snapshots.state);
        while state.given.front().is_some_and(|(at, _)| at.elapsed() >= GIVEN_LATELY) {
            state.given.pop_front();
        }
        (state.held, state.bytes + state.given.iter().map(|(_, bytes)| bytes).sum::<u64>())
    }

    /// Bytes of snapshot chunks and bytes dealt out of them.
    pub(super) fn snapshot_stats(&self) -> (u64, u64) {
        let state = lock(&self.snapshots.state);
        (state.bytes, state.chunks.values().map(|c| c.used).sum())
    }

    /// Lays pieces (level, slice) of a read out for `to`, and which of them could be.
    pub(super) fn lay(&self, to: &Tex, read: &Read<'_>, pieces: &[(u32, u32)]) -> Option<(Upload, Vec<(u32, u32)>)> {
        if self.gdeflate.get().is_some()
            && let Some(supply) = gdeflate::offered()
        {
            return self.lay_stored(to, read, pieces, supply);
        }
        let (_, bytes) = Self::places_of(read, pieces);
        let (chunk, chunk_at) = self.room(bytes, true).map_err(|why| self.failed(&why)).ok()?;
        Some(self.lay_at(to, read, pieces, chunk, chunk_at))
    }

    /// Where the rows of these pieces lie one behind the other, and the bytes of all.
    fn places_of(read: &Read<'_>, pieces: &[(u32, u32)]) -> (Vec<(u64, Rows)>, u64) {
        let mut bytes = 0u64;
        let rows = pieces
            .iter()
            .map(|&(level, _)| {
                let r = Rows::of(read.image, level - read.shift, PITCH);
                let at = bytes.next_multiple_of(PLACEMENT);
                bytes = at + r.bytes();
                (at, r)
            })
            .collect();
        (rows, bytes)
    }

    /// The same in a stretch of a buffer that is the caller's alone and has room for them.
    pub(super) fn lay_at(&self, to: &Tex, read: &Read<'_>, pieces: &[(u32, u32)], chunk: Arc<Chunk>, chunk_at: u64) -> (Upload, Vec<(u32, u32)>) {
        let (rows, bytes) = Self::places_of(read, pieces);
        assert!(chunk_at + bytes <= chunk.bytes, "{bytes} bytes of rows at {chunk_at} of {}", chunk.bytes);
        // SAFETY: a stretch of a mapped buffer that is this call's alone.
        let memory = unsafe { std::slice::from_raw_parts_mut((chunk.cpu + chunk_at as usize) as *mut u8, bytes as usize) };
        let laid = read.lay(pieces, &rows, memory);
        let (mut parts, mut done) = (Vec::with_capacity(pieces.len()), Vec::with_capacity(pieces.len()));
        for ((&(level, slice), (from, r)), ok) in pieces.iter().zip(&rows).zip(laid) {
            if ok && let Some(part) = to.part(level, slice) {
                parts.push((part, r.footprint(to.desc.Format, chunk_at + from)));
                done.push((level, slice));
            }
        }
        (Upload { chunk, parts, bytes, blocks: Vec::new() }, done)
    }

    /// The same for pieces that DirectStorage brings: there are no rows, but the bytes count for the budgets as if there were.
    fn lay_stored(&self, to: &Tex, read: &Read<'_>, pieces: &[(u32, u32)], mut supply: Supply) -> Option<(Upload, Vec<(u32, u32)>)> {
        let parts: Option<Vec<_>> = pieces.iter().map(|&(level, slice)| Some((level, to.part(level, slice)?, Rows::of(read.image, level - read.shift, PITCH)))).collect();
        let bytes = supply.takes(parts?.into_iter())?;
        // (A copy of nothing names a buffer all the same.)
        let (chunk, _) = self.room(1, false).map_err(|why| self.failed(&why)).ok()?;
        *lock(&to.stored) = Some(supply);
        gdeflate::taken();
        Some((Upload { chunk, parts: Vec::new(), bytes, blocks: Vec::new() }, pieces.to_vec()))
    }

    /// Fills `to` again from a snapshot in GPU-visible system memory, without reading, detiling or copying rows with the CPU.
    pub(super) fn restore(&self, to: &Tex, snap: &HostSnapshot) -> Result<Vec<Upload>, String> {
        // (All pieces of a snapshot normally lie in one block: one upload, one block to hold.)
        let mut uploads: Vec<Upload> = Vec::with_capacity(1);
        for p in &snap.pieces {
            let part = to.part(p.level, p.slice).ok_or_else(|| format!("no place for {}/{}", p.level, p.slice))?;
            let chunk = p.block.chunk();
            let bytes = p.padded;
            if let Some(u) = uploads.iter_mut().find(|u| Arc::ptr_eq(&u.chunk, chunk) && u.blocks.len() == 1 && Arc::ptr_eq(&u.blocks[0], &p.block)) {
                u.parts.push((part, p.footprint));
                u.bytes += bytes;
            } else if let Some(u) = uploads.iter_mut().find(|u| Arc::ptr_eq(&u.chunk, chunk)) {
                if !u.blocks.iter().any(|b| Arc::ptr_eq(b, &p.block)) {
                    u.blocks.push(p.block.clone());
                }
                u.parts.push((part, p.footprint));
                u.bytes += bytes;
            } else {
                uploads.push(Upload { chunk: chunk.clone(), parts: vec![(part, p.footprint)], bytes, blocks: vec![p.block.clone()] });
            }
        }
        Ok(uploads)
    }

    /// Rows of nothing, for pieces whose bytes never came.
    pub(super) fn blank(&self, to: &Tex, layout: &Layout, pieces: &[(u32, u32)]) -> Option<Upload> {
        let most = pieces.iter().map(|&(level, _)| Rows::of(layout, level, PITCH).bytes()).max()?;
        let (chunk, at) = self.room(most, false).map_err(|why| self.failed(&why)).ok()?;
        // SAFETY: as in `lay`.
        unsafe { std::ptr::write_bytes((chunk.cpu + at as usize) as *mut u8, 0, most as usize) };
        let part = |&(level, slice): &(u32, u32)| Some((to.part(level, slice)?, Rows::of(layout, level, PITCH).footprint(to.desc.Format, at)));
        Some(Upload { chunk, parts: pieces.iter().filter_map(part).collect(), bytes: most, blocks: Vec::new() })
    }

    /// The parts of two textures of one file that hold the same level of the same slice.
    pub(super) fn common(old: &Tex, new: &Tex, level: u32, slice: u32) -> Option<(u32, u32)> {
        (level >= old.held).then(|| Some((old.part(level, slice)?, new.part(level, slice)?))).flatten()
    }

    /// Asks for a texture to be filled. Those of one handle are done in the order they were asked for.
    pub(super) fn send(&self, job: Job) {
        self.jobs.lock().rest.push_back(job);
        self.wake();
    }

    /// Asks for a texture that left the card to be copied into its RAM snapshot.
    pub(super) fn send_capture(&self, capture: Capture) {
        lock(&self.captures).push_back(capture);
        self.wake();
    }

    /// Some snapshot copies for one list.
    fn next_captures(&self) -> Vec<Capture> {
        let mut all = lock(&self.captures);
        let (mut n, mut bytes) = (0, 0u64);
        while n < all.len().min(64) && (n == 0 || bytes < AT_ONCE) {
            bytes += all[n].snap.bytes;
            n += 1;
        }
        all.drain(..n).collect()
    }

    fn captures_empty(&self) -> bool {
        lock(&self.captures).is_empty()
    }

    /// Nobody gets at what is to be sent, until what this returns is gone.
    #[cfg(test)]
    #[track_caller]
    pub(super) fn jobs_held(&self) -> impl Drop + '_ {
        self.jobs.lock()
    }

    pub(super) fn wake(&self) {
        // SAFETY: our event.
        let _ = unsafe { SetEvent(self.woken[0].0) };
    }

    /// Somebody stands still for a texture of one of the handles that `wanted` says: it goes before the rest, with what it builds on (whatever comes
    /// before it for the same handle, and whatever fills a texture it takes levels from, or is). Whether there is such a one that is not on its way yet.
    /// (Nobody knows while another thread is at the jobs: they are only tried.)
    pub(super) fn first(&self, mut wanted: impl FnMut(u64) -> bool) -> bool {
        let found = {
            let Some(mut jobs) = self.jobs.free() else { return false };
            if jobs.recording {
                return false;
            }
            let mut goes = vec![false; jobs.rest.len()];
            let (mut handles, mut textures) = (Vec::new(), Vec::new());
            for (job, goes) in jobs.rest.iter().zip(&mut goes).rev() {
                *goes = handles.contains(&job.handle) || textures.contains(&Arc::as_ptr(&job.into)) || wanted(job.handle);
                if *goes {
                    handles.push(job.handle);
                    textures.push(Arc::as_ptr(&job.into));
                    textures.extend(job.kept.as_ref().map(|(old, _)| Arc::as_ptr(old)));
                }
            }
            if !handles.is_empty() {
                let all = std::mem::take(&mut jobs.rest);
                for (job, goes) in all.into_iter().zip(goes) {
                    if goes { &mut jobs.first } else { &mut jobs.rest }.push_back(job);
                }
            }
            !handles.is_empty() || jobs.first.iter().any(|j| wanted(j.handle))
        };
        if found {
            self.wake();
        }
        found
    }

    /// How many jobs are to go before the rest.
    #[cfg(test)]
    pub(super) fn put_first(&self) -> usize {
        self.jobs.lock().first.len()
    }

    /// Somebody begins to stand still for a texture, until what this returns is gone.
    pub(super) fn waits(&self) -> impl Drop + '_ {
        struct Waits<'a>(&'a AtomicU32);
        impl Drop for Waits<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Relaxed);
            }
        }
        self.waited.fetch_add(1, Relaxed);
        Waits(&self.waited)
    }

    /// Jobs for one list. (Those somebody stands still for have one of their own: it is short.)
    /// Jobs for a list that goes before the next one: textures nobody sees yet. In the lists with finer levels asked for earlier they would be shown only
    /// when the card has copied all of those. None: nothing is gained by it. (`LEONIDA_NATIVE_FILES_AHEAD=0`: there are no such lists.)
    ///
    /// Every handle's jobs stay in their order, and one behind the job that fills its texture. (A finer level's older texture was filled for the same
    /// handle.) Whoever calls this lets [`Card::next`] have its turn in between, so finer levels wait for one such list at the most.
    fn ahead(&self, jobs: &mut VecDeque<Job>) -> Vec<Job> {
        // (Mostly there is no such thing.)
        if !self.goes_ahead || jobs.len() < 2 || jobs.iter().filter(|j| j.kept.is_some()).map(Job::bytes).sum::<u64>() < AHEAD {
            return Vec::new();
        }
        let (mut waiting, mut unfilled) = (HashSet::new(), HashSet::new());
        let (mut bytes, mut before, mut many, mut gains) = (0, 0, 0, false);
        let mut goes = Vec::with_capacity(jobs.len());
        for j in &*jobs {
            if bytes >= AT_ONCE || goes.len() >= jobs.len().min(16 * MANY) || many >= MANY {
                break;
            }
            let go = j.kept.is_none() && !waiting.contains(&j.handle) && !unfilled.contains(&Arc::as_ptr(&j.into));
            if go {
                bytes += j.bytes();
                many += 1;
                gains |= !j.uploads.is_empty() && before >= AHEAD;
            } else {
                before += j.bytes();
                waiting.insert(j.handle);
                unfilled.insert(Arc::as_ptr(&j.into));
            }
            goes.push(go);
        }
        if !gains {
            return Vec::new();
        }
        let (mut list, mut left) = (Vec::new(), 0);
        for go in goes {
            let j = jobs.pop_front().expect("one of those just seen");
            if go {
                list.push(j);
            } else {
                left += 1;
                jobs.push_back(j);
            }
        }
        jobs.rotate_right(left);
        self.counts.ahead.fetch_add(1, Relaxed);
        list
    }

    /// Jobs for the next list, in their order. Without barriers it ends before one that takes levels from a texture the list fills itself: what a list handed
    /// in before has written is there. (One that [`Card::ahead`] chose has no such job.)
    fn next(&self, jobs: &mut VecDeque<Job>) -> Vec<Job> {
        let (mut n, mut bytes) = (0, 0);
        let mut filled = HashSet::new();
        while n < jobs.len().min(MANY) && bytes < AT_ONCE {
            let job = &jobs[n];
            if !self.barriers {
                if job.kept.as_ref().is_some_and(|(old, _)| filled.contains(&Arc::as_ptr(old))) {
                    self.counts.cut.fetch_add(1, Relaxed);
                    break;
                }
                if job.fills() {
                    filled.insert(Arc::as_ptr(&job.into));
                }
            }
            bytes += job.bytes();
            n += 1;
        }
        jobs.drain(..n).collect()
    }

    /// Sends a closed list, and says which value the fence has when it is done. `ready`: what it names has its memory when [`Self::resident`] has come so
    /// far, and it is not sent before. (This thread waits for that and not the queue: a queue with a wait before it that Windows itself has to end is
    /// one more thing to stand still for whoever ends another queue meanwhile. What is laid out goes on, by other threads.) `of`: what the list does, for the log.
    fn execute(&self, own: &ID3D12GraphicsCommandList7, ready: u64, of: &dyn Fn() -> String) -> Result<u64, SubmitError> {
        let list: ID3D12CommandList = own.cast().map_err(|e| SubmitError::Before(err("a list")(e)))?;
        if ready > self.came() {
            let began = Instant::now();
            self.held_back.store(true, Relaxed);
            let waited = self.until_it_comes(ready, told_from(self.counts.memory_long.load(Relaxed)), of);
            self.held_back.store(false, Relaxed);
            // (Part of getting a texture its memory, wherever that is waited for.)
            slow::spent(On::Making, began);
            let took = began.elapsed().as_micros() as u64;
            self.counts.memory_waits.fetch_add(1, Relaxed);
            self.counts.memory_waited.fetch_add(took, Relaxed);
            self.counts.memory_waited_most.fetch_max(took, Relaxed);
            self.counts.memory_long.fetch_add(u64::from(began.elapsed() >= LONG), Relaxed);
            waited.map_err(|e| SubmitError::Before(err("the wait for a heap's memory")(e)))?;
        }
        let mut sent = lock(&self.sent);
        if let Some((fence, value)) = self.gdeflate.get().and_then(|loader| loader.close()) {
            // The list, and with it the signal that says it is done, comes after what DirectStorage was asked for up to here. (If the queue will not
            // wait, this thread does: it is the worker's, and no frame's.)
            // SAFETY: a live fence, which passes this value whether the requests fail or not.
            if fence.is_none_or(|fence| unsafe { self.queue.Wait(fence, value) }.is_err())
                && let Some(loader) = self.gdeflate.get()
            {
                loader.wait(value);
            }
        }
        // SAFETY: a closed list of our own; whoever sends it keeps what it names until the fence has come so far.
        unsafe {
            stood::aside_given(own, Aside::Textures);
            self.queue.ExecuteCommandLists(&[Some(list)]);
            crate::d3d::signal(&self.queue, &self.fence, *sent + 1).map_err(|e| SubmitError::Submitted(err("the files' signal")(e)))?;
        }
        *sent += 1;
        self.counts.lists.fetch_add(1, Relaxed);
        Ok(*sent)
    }

    /// Waits until a heap has its memory. Windows alone ends that, there is no limit, and the sums of it are written once it is over. So one that is `long` says in the log what it
    /// waits for while it still does, and once more how it ended.
    fn until_it_comes(&self, ready: u64, long: Duration, of: &dyn Fn() -> String) -> windows::core::Result<()> {
        let began = Instant::now();
        // SAFETY: an event of this call's alone, which goes with it. (Without one nothing is told.)
        let event = unsafe { CreateEventW(None, false, false, None).map(|event| Owned::new(event)) }.ok();
        let is_long = event.as_ref().is_some_and(|event| {
            // SAFETY: our fence and event. (A card that is gone sets it, too.)
            unsafe { self.resident.SetEventOnCompletion(ready, **event).is_ok() && WaitForSingleObject(**event, long.as_millis() as u32) == WAIT_TIMEOUT }
        });
        if is_long {
            tracing::warn!("{}", self.waits_long(ready, began.elapsed(), &of()));
        }
        // SAFETY: our fence, whose value Windows signals; without an event the call returns when it has come so far, or the card is gone.
        let waited = unsafe { self.resident.SetEventOnCompletion(ready, HANDLE::default()) };
        if is_long {
            // (The fences of a card that is gone say that all has come, and may do so before the device says that it is gone.)
            // SAFETY: a plain question.
            let why = unsafe { self.device.GetDeviceRemovedReason() }.err();
            let how = match &waited {
                _ if why.is_some() || self.came() == u64::MAX => {
                    format!("the card was lost{}, and whether the memory came is not known", why.map_or_else(String::new, |why| format!(" ({why})")))
                }
                Err(why) => format!("Windows broke it off ({why})"),
                Ok(()) => "the memory came, and the list goes to the card".to_owned(),
            };
            tracing::warn!("PC renderer: the wait for a heap's memory, request {ready}, is over after {:.1} s: {how}", began.elapsed().as_secs_f64());
        }
        waited
    }

    /// What the log says of such a wait while it lasts. (Nobody is waited for: who stands in Windows for memory may have the lock.)
    fn waits_long(&self, ready: u64, waited: Duration, of: &str) -> String {
        let of_lock = |it: &Mutex<u64>| slow::free(it).map_or_else(|| "?".to_owned(), |n| n.to_string());
        // SAFETY: a plain query.
        let through = unsafe { self.fence.GetCompletedValue() };
        format!(
            "PC renderer: thread {}, {} has waited {:.1} s for a heap's memory and goes on waiting, without a limit: for a list that {of}. It needs request {ready} to Windows, which has \
             come to {} of {}; the card is through with {through} of {} lists of the files' textures. Until then this thread sends none",
            // SAFETY: a plain question.
            unsafe { GetCurrentThreadId() },
            std::thread::current().name().unwrap_or("without a name"),
            waited.as_secs_f64(),
            self.came(),
            of_lock(&self.asked),
            of_lock(&self.sent)
        )
    }

    fn list(&self) -> Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7), String> {
        // SAFETY: plain creations.
        unsafe {
            let a: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).map_err(err("the files' allocator"))?;
            let l: ID3D12GraphicsCommandList7 = self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &a, None).map_err(err("the files' list"))?;
            ours::recording(&a, &l);
            Ok((a, l))
        }
    }

    /// The rows of a level (the file's) as the card has them, slice after slice without gaps. Waits for the card.
    pub(super) fn read(&self, from: &Tex, layout: &Layout, level: u32) -> Option<Vec<u8>> {
        let read = || -> Result<Vec<u8>, String> {
            let made = from.there().ok_or("no texture")?;
            let texture = &made.resource;
            let r = Rows::of(layout, level, PITCH);
            let step = r.bytes().next_multiple_of(PLACEMENT);
            let slices = tiles::slices(layout);
            let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            let desc = buffer_desc(step * u64::from(slices), D3D12_RESOURCE_FLAG_NONE);
            let mut to: Option<ID3D12Resource> = None;
            // SAFETY: a buffer with room for every slice's rows, read when the list that fills it has run.
            unsafe {
                self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut to).map_err(err("a buffer to read"))?;
                let to = to.ok_or("no buffer to read")?;
                ours::buffer(D3D12_HEAP_TYPE_READBACK, &to, desc.Width);
                let (_allocator, list) = self.list()?;
                stood::aside_begins(&list);
                for slice in 0..slices {
                    let part = from.part(level, slice).ok_or("a level it does not have")?;
                    let rows = r.footprint(from.desc.Format, step * u64::from(slice));
                    list.CopyTextureRegion(&of_rows(&to, rows), 0, 0, 0, &of_part(texture, part), None);
                }
                stood::aside_ends(&list);
                list.Close().map_err(err("a list that reads"))?;
                let value = self.execute(&list, made.place.ready, &|| "reads a texture back".to_owned()).map_err(SubmitError::into_string)?;
                self.fence.SetEventOnCompletion(value, HANDLE::default()).map_err(err("the wait for a read"))?;
                let mut p = std::ptr::null_mut();
                to.Map(0, None, Some(&mut p)).map_err(err("the mapping of a read"))?;
                let mut all = Vec::with_capacity((u64::from(r.row) * u64::from(r.rows * r.depth * slices)) as usize);
                for slice in 0..slices as usize {
                    for row in 0..(r.rows * r.depth) as usize {
                        all.extend_from_slice(std::slice::from_raw_parts(p.cast::<u8>().add(slice * step as usize + row * r.pitch as usize), r.row as usize));
                    }
                }
                self.counts.read_back.fetch_add(1, Relaxed);
                Ok(all)
            }
        };
        read().map_err(|why| self.failed(&format!("read back: {why}"))).ok()
    }

    pub(super) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let (all, free) = self.memory();
        let (beside, _) = self.memory_beside();
        let (heaps, small) = {
            let h = lock(&self.heaps);
            (h[1].iter().flatten().count(), h[0].iter().flatten().count())
        };
        let room = lock(&self.room).all.len();
        let (rest, rest_bytes) = {
            let spares = lock(&self.spares);
            (spares.len(), spares.bytes())
        };
        let (snapshot_bytes, snapshot_used) = self.snapshot_stats();
        let gdeflate = self.gdeflate.get().map_or_else(String::new, |l| format!("; {}", l.line()));
        let cut = if self.barriers { String::new() } else { format!(", {} cut short for want of a barrier", n(&c.cut)) };
        // (Right behind what that line has of the waits for a heap's memory.)
        let gdeflate = if n(&c.memory_long) == 0 { gdeflate } else { format!(", {} of them {} s or more{gdeflate}", n(&c.memory_long), LONG.as_secs()) };
        format!(
            "{} textures there with {} MiB in {heaps} heaps and {small} small ones ({} MiB, {} free); {} made in {:.0} ms ({} failed, {} were one let go before; {rest} rest with {} MiB); {} lists ({} of them before finer levels{cut}) copied {} MiB in {} parts and {} \
             from older textures; {room} buffers for rows, {} waits for room, {} times too much waited for a later frame; {} read back; {} moved with {} MiB, {} heaps emptied so, {} not; {}; \
             GPU-visible snapshots {} MiB ({} MiB used); {} heaps made in {:.1} ms, the longest since the last line {:.1}; {} lists waited for a heap's memory, {:.1} ms, the longest since the last line {:.1}{gdeflate}",
            n(&c.alive),
            n(&c.alive_bytes) >> 20,
            all >> 20,
            free >> 20,
            n(&c.made),
            n(&c.making) as f64 / 1000.0,
            c.failed.load(Relaxed),
            n(&c.again),
            rest_bytes >> 20,
            n(&c.lists),
            n(&c.ahead),
            n(&c.uploaded) >> 20,
            n(&c.parts),
            n(&c.parts_kept),
            n(&c.waits),
            n(&c.relieved),
            n(&c.read_back),
            n(&c.moved),
            n(&c.moved_bytes) >> 20,
            n(&c.emptied),
            n(&c.stubborn),
            outside(beside, super::strayed::bytes()),
            snapshot_bytes >> 20,
            snapshot_used >> 20,
            n(&c.heaps),
            n(&c.heaps_took) as f64 / 1000.0,
            c.heaps_most.swap(0, Relaxed) as f64 / 1000.0,
            n(&c.memory_waits),
            n(&c.memory_waited) as f64 / 1000.0,
            c.memory_waited_most.swap(0, Relaxed) as f64 / 1000.0,
        )
    }
}

fn of_part(texture: &ID3D12Resource, part: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    location(texture, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: part })
}
fn of_rows(buffer: &ID3D12Resource, rows: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> D3D12_TEXTURE_COPY_LOCATION {
    location(buffer, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows })
}
fn location(resource: &ID3D12Resource, kind: D3D12_TEXTURE_COPY_TYPE, what: D3D12_TEXTURE_COPY_LOCATION_0) -> D3D12_TEXTURE_COPY_LOCATION {
    // SAFETY: the interface's own pointer, borrowed for a call during which the caller's lives.
    let borrowed = unsafe { std::mem::transmute::<usize, ManuallyDrop<Option<ID3D12Resource>>>(resource.as_raw() as usize) };
    D3D12_TEXTURE_COPY_LOCATION { pResource: borrowed, Type: kind, Anonymous: what }
}

/// What the card is through with.
pub(super) enum Done {
    Filled(Job),
    /// The job's copies did not complete: its destination must not be shown or kept.
    Failed(Job),
    /// The texture lies elsewhere now: whoever shows it shows that.
    Moved(Arc<Tex>),
    /// A texture that left the card has been copied into its RAM snapshot (or could not be).
    Captured(Captured),
}

/// A list on its way: the fence's value when it is done, what it does, what it was recorded with, and all it names.
struct Flight {
    value: u64,
    jobs: Vec<Job>,
    moves: Vec<Move>,
    captures: Vec<Captured>,
    recorded: Recorded,
    _held: Vec<Arc<Made>>,
}

/// A texture on its way to another place. `copied`: with what is in it; else it has been there since the list was made.
struct Move {
    tex: Arc<Tex>,
    to: Arc<Made>,
    copied: bool,
}

type Recorded = (ID3D12CommandAllocator, ID3D12GraphicsCommandList7);

/// Why a list could not be sent, and whether it may have been submitted before the failure.
enum SubmitError {
    Before(String),
    Submitted(String),
}

impl SubmitError {
    fn into_string(self) -> String {
        match self {
            SubmitError::Before(why) | SubmitError::Submitted(why) => why,
        }
    }
}

/// Why a recorded list is over: before submission its resources may go at once, after submission they must live on while the device does.
enum Failure {
    Before(String),
    Submitted(String, Recorded),
}

impl Failure {
    fn into_parts(self) -> (String, Option<Recorded>) {
        match self {
            Failure::Before(why) => (why, None),
            Failure::Submitted(why, recorded) => (why, Some(recorded)),
        }
    }
}

/// A list that waits so long for a heap's memory is told of in the log ([`Card::until_it_comes`]). Once there were so many of them only one that waits much longer is, but that one always:
/// a full card may have many before one that never ends.
const LONG: Duration = Duration::from_secs(2);
const LONG_TOLD: u64 = 20;
const ENDLESS: Duration = Duration::from_secs(30);

/// From when on a wait is told of, after `before` long ones.
fn told_from(before: u64) -> Duration {
    if before < LONG_TOLD { LONG } else { ENDLESS }
}

/// What a list does that fills these, for the log.
fn filling(jobs: &[Job]) -> String {
    // (Some only wait until another has filled theirs.)
    let fill = || jobs.iter().filter(|job| job.fills());
    let first = fill().next().map_or_else(String::new, |job| format!(", the first {}x{} in format {}", job.into.desc.Width, job.into.desc.Height, job.into.desc.Format.0));
    format!("fills {} textures with {} KiB of rows{first}", fill().count(), jobs.iter().map(Job::bytes).sum::<u64>() >> 10)
}

/// When all of these places have their memory ([`Card::resident`]): with the last of them.
fn last_ready<'a>(all: impl IntoIterator<Item = &'a Place>) -> u64 {
    all.into_iter().map(|p| p.ready).max().unwrap_or(0)
}

/// The same for textures that move, each from one place to another.
fn moves_ready<'a>(all: impl IntoIterator<Item = (&'a Place, &'a Place)>) -> u64 {
    last_ready(all.into_iter().flat_map(|(from, to)| [from, to]))
}

/// What the list copies from now on may be read out of what it copied before.
fn from_what_was_copied(list: &ID3D12GraphicsCommandList7) {
    let b = [D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_COPY,
        SyncAfter: D3D12_BARRIER_SYNC_COPY,
        AccessBefore: D3D12_BARRIER_ACCESS_COPY_DEST,
        AccessAfter: D3D12_BARRIER_ACCESS_COPY_SOURCE,
    }];
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: b.as_ptr() } };
    // SAFETY: one barrier, which lives for the call.
    unsafe { list.Barrier(&[group]) };
}

/// Records the copies of some jobs; `held`: what lists that name it need to live.
fn fill(card: &Card, list: &ID3D12GraphicsCommandList7, jobs: &[Job], held: &mut Vec<Arc<Made>>) {
    let c = &card.counts;
    for job in jobs {
        let Some(into) = job.into.there() else {
            job.into.mark_failed();
            continue;
        };
        let older = match &job.kept {
            Some((old, parts)) => match old.there() {
                Some(made) => Some((made, parts)),
                None => {
                    // A destination built on a texture that failed (or vanished) cannot be complete.
                    job.into.mark_failed();
                    continue;
                }
            },
            None => None,
        };
        // SAFETY: the list names textures and buffers the jobs and `held` hold, which are kept until it has run.
        unsafe {
            if let Some((old, parts)) = older {
                // (The older one may have been filled a moment ago, in this list: not without barriers, see `Card::next`.)
                if card.barriers {
                    from_what_was_copied(list);
                }
                for &(from, to) in parts {
                    list.CopyTextureRegion(&of_part(&into.resource, to), 0, 0, 0, &of_part(&old.resource, from), None);
                }
                c.parts_kept.fetch_add(parts.len() as u64, Relaxed);
                held.push(old);
            }
            for u in &job.uploads {
                for (part, rows) in &u.parts {
                    list.CopyTextureRegion(&of_part(&into.resource, *part), 0, 0, 0, &of_rows(&u.chunk.resource, *rows), None);
                }
                c.parts.fetch_add(u.parts.len() as u64, Relaxed);
                c.uploaded.fetch_add(u.bytes, Relaxed);
            }
        }
        if job.fills() {
            if let Some(loader) = card.gdeflate.get() {
                // (The list goes whatever is in it: it is what waits for them.)
                loader.send(&into.resource, &job.into.stored);
            }
            job.into.filled.store(true, Relaxed);
        }
        held.push(into);
    }
}

/// Records the copies of textures that left the card into their GPU-visible RAM snapshots. (The list writes to no texture: what filled these is in lists
/// handed in before it, so nothing is lost without the barriers.)
fn fill_captures(card: &Card, list: &ID3D12GraphicsCommandList7, captures: &[(Capture, Arc<Made>)], held: &mut Vec<Arc<Made>>) {
    let c = &card.counts;
    for (cap, made) in captures {
        // SAFETY: the list names the texture and its snapshot buffer, both held until the list has run.
        unsafe {
            if card.barriers {
                from_what_was_copied(list);
            }
            let mut parts = 0u64;
            for p in &cap.snap.pieces {
                let Some(part) = cap.tex.part(p.level, p.slice) else { continue };
                list.CopyTextureRegion(&of_rows(&p.block.chunk().resource, p.footprint), 0, 0, 0, &of_part(&made.resource, part), None);
                parts += 1;
            }
            c.parts.fetch_add(parts, Relaxed);
            c.uploaded.fetch_add(cap.snap.bytes, Relaxed);
        }
        held.push(made.clone());
    }
}

/// See [`Card::starves`].
struct Starved<'a>(&'a AtomicU32);

impl Drop for Starved<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

#[derive(Default)]
struct NewTextures {
    frame: u64,
    since: Option<Instant>,
    limit: Duration,
    spent: Duration,
    /// Since when there was always something that waited because its frame had spent enough.
    held: Option<Instant>,
    /// Something was held for too long, and this is when a frame last needed more than its share.
    relief: Option<Instant>,
    /// When somebody last waited for room for rows ([`Card::starves`]).
    lifted: Option<Instant>,
}

impl NewTextures {
    /// Looks whether something was held for [`HELD_MOST`], or keeps somebody from laying rows out (then nothing is held). It goes by the clock and not by
    /// frames: those may take so long because of what is held. Whether it begins now.
    fn relieve(&mut self, now: Instant, starved: bool) -> bool {
        let lately = |t: &Instant| now.saturating_duration_since(*t) < QUIET;
        self.lifted = if starved { Some(now) } else { self.lifted.filter(lately) };
        self.relief = self.relief.filter(lately);
        let went_on = self.relief.is_some();
        if starved || self.held.is_some_and(|t| now.saturating_duration_since(t) >= HELD_MOST) || went_on && self.spent >= self.limit {
            (self.relief, self.held) = (Some(now), None);
        }
        self.relief.is_some() && !went_on
    }

    /// Of a look at the queue: whether something is `held` for a later frame, and whether anything is `left` in it.
    fn holds(&mut self, now: Instant, held: bool, left: bool) {
        if held {
            self.held.get_or_insert(now);
        } else if !left {
            self.held = None;
        }
    }

    fn refresh(&mut self) {
        self.turn(super::frames::now(), Instant::now());
    }

    fn turn(&mut self, frame: u64, now: Instant) {
        if self.frame != frame || self.since.is_none_or(|since| now.duration_since(since) >= NAP) {
            (self.frame, self.since, self.spent) = (frame, Some(now), Duration::ZERO);
        }
    }

    fn full(&self) -> bool {
        let limit = if self.relief.is_some() { (self.limit * RELIEF_TIMES).max(RELIEF_AT_LEAST) } else { self.limit };
        self.lifted.is_none() && self.spent >= limit
    }
}

/// The thread that sends textures to the card and says when they are there.
#[derive(Default)]
pub(super) struct Worker {
    flights: VecDeque<Flight>,
    idle: Vec<Recorded>,
    tidied: Option<Instant>,
    /// The last list was one of [`Card::ahead`].
    went_ahead: bool,
    new_textures: NewTextures,
    deferred: bool,
    /// Textures that had other bytes until the files' fence came so far, because DirectStorage failed ([`Worker::proven`]).
    mended: Vec<(u64, Arc<Tex>)>,
}

impl Worker {
    /// Sends what is to be sent, and gives `done` every job the card is through with, in their order. Whether it tidied up.
    pub(super) fn turn(&mut self, card: &Card, done: &mut dyn FnMut(Done)) -> bool {
        let budget = new_texture_budget().filter(|_| super::frames::world_drawn());
        self.turn_with_budget(card, done, budget)
    }

    fn turn_with_budget(&mut self, card: &Card, done: &mut dyn FnMut(Done), budget: Option<Duration>) -> bool {
        // (What the card is through with makes room for more. A card that is gone says it is through with everything.)
        // SAFETY: a plain query.
        self.land(card, unsafe { card.fence.GetCompletedValue() }, done);
        self.deferred = false;
        while self.flights.len() < flying() + usize::from(!card.jobs.lock().first.is_empty()) {
            // (Snapshots of evicted textures go ahead of the rest, so their VRAM comes back soon.)
            let first_jobs = !card.jobs.lock().first.is_empty();
            if !first_jobs && !card.captures_empty() && self.flights.len() < flying() {
                let captures = card.next_captures();
                let mut ready = Vec::with_capacity(captures.len());
                for cap in captures {
                    match cap.tex.there() {
                        Some(made) => ready.push((cap, made)),
                        None => done(Done::Captured(Captured { name: cap.name, key: cap.key, snap: None, why: Some("not on the card".into()), held_bytes: cap.held_bytes, tick: cap.tick })),
                    }
                }
                if ready.is_empty() {
                    continue;
                }
                let mut held = Vec::new();
                match self.record(card, &|| format!("copies {} textures out", ready.len()), |list| {
                    fill_captures(card, list, &ready, &mut held);
                    last_ready(held.iter().map(|m| &m.place))
                }) {
                    Ok((value, recorded)) => {
                        let finished = ready
                            .into_iter()
                            .map(|(c, _)| Captured { name: c.name, key: c.key, snap: Some(c.snap), why: None, held_bytes: c.held_bytes, tick: c.tick })
                            .collect();
                        self.flights.push_back(Flight { value, jobs: Vec::new(), moves: Vec::new(), captures: finished, recorded, _held: held });
                    }
                    Err(failure) => {
                        let (why, recorded) = failure.into_parts();
                        let submitted = recorded.is_some();
                        card.failed(&why);
                        self.land(card, u64::MAX, done);
                        let mut made = held;
                        let mut snaps = Vec::new();
                        for (c, m) in ready {
                            made.push(m);
                            snaps.push(c.snap);
                            done(Done::Captured(Captured { name: c.name, key: c.key, snap: None, why: Some(why.clone()), held_bytes: c.held_bytes, tick: c.tick }));
                        }
                        if submitted {
                            if let Some(recorded) = recorded {
                                card.retain_if_live(vec![recorded]);
                            }
                            card.retain_if_live(made);
                            card.retain_if_live(snaps);
                        }
                    }
                }
                continue;
            }
            let (mut jobs, paced) = {
                let mut queue = card.jobs.lock();
                let hurried = !queue.first.is_empty();
                let mut jobs = if self.went_ahead || hurried {
                    Vec::new()
                } else {
                    card.ahead(&mut queue.rest)
                };
                self.went_ahead = !jobs.is_empty();
                if jobs.is_empty() {
                    jobs = card.next(if hurried {
                        &mut queue.first
                    } else {
                        &mut queue.rest
                    });
                }
                if jobs.is_empty() && queue.rest.is_empty() {
                    self.new_textures.held = None;
                }
                let paced = budget.is_some() && !hurried && !jobs.is_empty();
                queue.recording = paced;
                (jobs, paced)
            };
            if jobs.is_empty() {
                break;
            }
            if let Some(limit) = budget.filter(|_| paced) {
                self.new_textures.limit = limit;
                let now = Instant::now();
                if relieves() && self.new_textures.relieve(now, card.starved.load(Relaxed) > 0) {
                    card.counts.relieved.fetch_add(1, Relaxed);
                }
                let mut waiting = HashSet::new();
                let mut unfilled = HashSet::new();
                let deferred: Vec<_> = jobs
                    .extract_if(.., |job| {
                        let blocked = waiting.contains(&job.handle)
                            || unfilled.contains(&Arc::as_ptr(&job.into))
                            || job
                                .kept
                                .as_ref()
                                .is_some_and(|(old, _)| unfilled.contains(&Arc::as_ptr(old)));
                        let goes = !blocked
                            && (job.kept.is_some()
                                || !job.fills()
                                || job.into.there_paced(Some(&mut self.new_textures)).is_ok());
                        if !goes {
                            waiting.insert(job.handle);
                            unfilled.insert(Arc::as_ptr(&job.into));
                        }
                        !goes
                    })
                    .collect();
                self.deferred |= !deferred.is_empty();
                let mut queue = card.jobs.lock();
                self.new_textures.holds(now, !deferred.is_empty(), !queue.rest.is_empty());
                for job in deferred.into_iter().rev() {
                    queue.rest.push_front(job);
                }
                queue.recording = false;
            }
            if jobs.is_empty() {
                break;
            }
            let mut held = Vec::new();
            match self.record(card, &|| filling(&jobs), |list| {
                fill(card, list, &jobs, &mut held);
                last_ready(held.iter().map(|m| &m.place))
            }) {
                Ok((value, recorded)) => self.flights.push_back(Flight { value, jobs, moves: Vec::new(), captures: Vec::new(), recorded, _held: held }),
                Err(failure) => {
                    let (why, recorded) = failure.into_parts();
                    let submitted = recorded.is_some();
                    card.failed(&why);
                    let mut chunks = Vec::new();
                    let mut blocks = Vec::new();
                    for j in &jobs {
                        for u in &j.uploads {
                            chunks.push(u.chunk.clone());
                            blocks.extend(u.blocks.iter().cloned());
                        }
                    }
                    if let Some(loader) = card.gdeflate.get() {
                        // (No list waits for what this one asked DirectStorage for, and the textures may go now.)
                        loader.drain();
                    }
                    self.land(card, u64::MAX, done);
                    jobs.into_iter().for_each(|j| {
                        lock(&j.into.stored).take();
                        j.into.mark_failed();
                        done(Done::Failed(j));
                    });
                    if submitted {
                        if let Some(recorded) = recorded {
                            card.retain_if_live(vec![recorded]);
                        }
                        card.retain_if_live(held);
                        card.retain_if_live(chunks);
                        card.retain_if_live(blocks);
                    }
                }
            }
        }
        // (What only tidies up does not get in the way of who stands still.)
        if self.flights.len() < flying().min(2) && card.waited.load(Relaxed) == 0 {
            self.moves(card);
        }
        // SAFETY: a plain query. (A card that is gone says it is through with everything.)
        let reached = unsafe { card.fence.GetCompletedValue() };
        self.land(card, reached, done);
        let graves = std::mem::take(&mut *lock(&card.graves));
        card.bury(graves);
        let tidy = self.tidied.is_none_or(|t| t.elapsed() >= if card.full.load(Relaxed) { TIDY_FULL } else { TIDY });
        if tidy {
            self.tidied = Some(Instant::now());
            Self::tidy(card);
        }
        tidy
    }

    /// Whether the card has nothing to do for us.
    #[cfg(test)]
    pub(super) fn idle(&self, card: &Card) -> bool {
        self.flights.is_empty() && card.jobs.lock().none() && lock(&card.moves).is_empty() && card.captures_empty()
    }

    /// Sends some textures to other places.
    fn moves(&mut self, card: &Card) {
        let some = card.next_moves();
        if some.is_empty() {
            return;
        }
        // (While all move into new heaps, whatever moves does.)
        let since = card.moving();
        // (Copies of whole textures nobody writes. What was in their places before is of no interest.)
        let (mut moves, mut held) = (Vec::with_capacity(some.len()), Vec::with_capacity(some.len()));
        for (t, why) in some {
            let why = if since.is_none() && why == Moves::Together { why } else { Moves::Away(since) };
            if card.gdeflate.get().is_some() && lock(&t.stored).is_some() {
                // (It could fail yet, and its copy would be as wrong as it is.)
                continue;
            }
            let Some(old) = t.there() else { continue };
            // (Its heap goes on after all: then there is no reason to move.)
            if why == Moves::Together && !card.closes(old.place) {
                continue;
            }
            let Some(new) = t.make(Some(why), None).ok().flatten() else {
                if why == Moves::Together {
                    card.goes_on(old.place);
                }
                continue;
            };
            let copied = t.filled.load(Relaxed);
            if !copied {
                // There is nothing to copy yet. What fills it may come before the card is through with this, and behind the copy it would be lost in
                // the old place: so it goes to the new one from now on. (From an earlier port, origin: NOTICE.md.)
                *lock(&t.made) = Stand::There(new.clone());
            }
            held.push(old);
            moves.push(Move { tex: t, to: new, copied });
        }
        // (Those that only move together may have found no room.)
        if moves.is_empty() {
            return;
        }
        // SAFETY: two textures of one description each; both are held until the list has run.
        let copies = |list: &ID3D12GraphicsCommandList7| {
            held.iter().zip(&moves).filter(|(_, m)| m.copied).for_each(|(old, m)| unsafe { list.CopyResource(&m.to.resource, &old.resource) });
            moves_ready(held.iter().zip(&moves).map(|(old, m)| (&old.place, &m.to.place)))
        };
        match self.record(card, &|| format!("moves {} textures to other places", moves.len()), copies) {
            Ok((value, recorded)) => self.flights.push_back(Flight { value, jobs: Vec::new(), moves, captures: Vec::new(), recorded, _held: held }),
            Err(failure) => {
                let (why, recorded) = failure.into_parts();
                // (Nobody hears of the new places.)
                moves.iter().zip(&held).filter(|(m, _)| !m.copied).for_each(|(m, old)| *lock(&m.tex.made) = Stand::There(old.clone()));
                card.failed(&why);
                if let Some(recorded) = recorded {
                    card.retain_if_live(vec![recorded]);
                    card.retain_if_live(held);
                    card.retain_if_live(moves);
                }
            }
        }
    }

    /// Everything until the fence's value `reached` is done.
    fn land(&mut self, card: &Card, reached: u64, done: &mut dyn FnMut(Done)) {
        while let Some(front) = self.flights.front() {
            if front.value > reached {
                break;
            }
            let f = self.flights.pop_front().expect("just seen");
            let Flight { value, jobs, moves, captures, recorded, _held } = f;
            if reached == u64::MAX {
                // A normal query reports UINT64_MAX after device removal; an error path forces this wait to drain prior flights.
                // Only a successful wait on a live device confirms completion.
                // SAFETY: our fence; without an event the call returns when it has come so far.
                let waited = unsafe { card.fence.SetEventOnCompletion(value, HANDLE::default()) }.is_ok();
                // SAFETY: a plain device query.
                let alive = unsafe { card.device.GetDeviceRemovedReason() }.is_ok();
                if !waited || !alive {
                    // Completion could not be confirmed: none of these copies count. Keep the GPU's allocator and resources
                    // while the device lives; a gone device frees them.
                    let mut chunks = Vec::new();
                    let mut blocks = Vec::new();
                    for j in &jobs {
                        for u in &j.uploads {
                            chunks.push(u.chunk.clone());
                            blocks.extend(u.blocks.iter().cloned());
                        }
                    }
                    let mut snaps = Vec::new();
                    for c in captures {
                        if let Some(snap) = c.snap {
                            snaps.push(snap);
                        }
                        done(Done::Captured(Captured { name: c.name, key: c.key, snap: None, why: Some("completion could not be confirmed".into()), held_bytes: c.held_bytes, tick: c.tick }));
                    }
                    jobs.into_iter().for_each(|j| {
                        lock(&j.into.stored).take();
                        j.into.mark_failed();
                        done(Done::Failed(j));
                    });
                    card.retain_if_live(vec![recorded]);
                    card.retain_if_live(snaps);
                    card.retain_if_live(_held);
                    card.retain_if_live(moves);
                    card.retain_if_live(chunks);
                    card.retain_if_live(blocks);
                    continue;
                }
            }
            if card.gdeflate.get().is_some() {
                jobs.iter().for_each(|j| self.proven(card, j, value));
                self.mended.retain(|(until, _)| *until > value);
            }
            jobs.into_iter().for_each(|j| done(if j.into.failed() { Done::Failed(j) } else { Done::Filled(j) }));
            for c in captures {
                done(Done::Captured(c));
            }
            for Move { tex, to, copied } in moves {
                card.counts.moved.fetch_add(1, Relaxed);
                card.counts.moved_bytes.fetch_add(to.place.bytes, Relaxed);
                if copied {
                    *lock(&tex.made) = Stand::There(to);
                }
                done(Done::Moved(tex));
            }
            self.idle.push(recorded);
        }
    }

    /// Before anybody hears that a texture is filled: whether what DirectStorage was to bring is there. If not, the processor unpacks it, and this
    /// thread waits for the copy. Whoever took levels from such a texture in a list up to then takes them again. `value`: the list's.
    fn proven(&mut self, card: &Card, job: &Job, value: u64) {
        let Some(loader) = card.gdeflate.get() else { return };
        let supply = if job.fills() { lock(&job.into.stored).take() } else { None };
        let failed = supply.filter(|_| !job.into.failed()).filter(|s| matches!(loader.settled(s), Came::Failed(_) | Came::Early));
        let stale = job.kept.as_ref().is_some_and(|(old, parts)| !parts.is_empty() && self.mended.iter().any(|(until, t)| value <= *until && Arc::ptr_eq(t, old)));
        if failed.is_none() && !stale {
            return;
        }
        if let Err(why) = self.mend(card, job, failed.as_ref()) {
            card.failed(&format!("of the cache on the disk: {why}"));
            job.into.mark_failed();
        }
        let until = *lock(&card.sent);
        self.mended.push((until, job.into.clone()));
    }

    fn mend(&mut self, card: &Card, job: &Job, supply: Option<&Supply>) -> Result<(), String> {
        let into = job.into.there().ok_or("there is no texture")?;
        let old = match job.kept.as_ref().filter(|(_, parts)| !parts.is_empty()) {
            Some((old, parts)) => Some((old.there().ok_or("the one before it failed")?, parts)),
            None => None,
        };
        let mut all = Vec::new();
        if let (Some(loader), Some(supply)) = (card.gdeflate.get(), supply) {
            for (p, raw) in loader.unpacked(supply)? {
                let (chunk, at) = card.room(p.rows.bytes(), false)?;
                // SAFETY: a stretch of a mapped buffer that is this call's alone, and no shorter than the rows.
                unsafe { std::ptr::copy_nonoverlapping(raw.as_ptr(), (chunk.cpu + at as usize) as *mut u8, raw.len().min(p.rows.bytes() as usize)) };
                all.push((p.part, p.rows.footprint(job.into.desc.Format, at), chunk));
            }
        }
        // SAFETY: the textures and buffers are held until the list has run, which is waited for.
        let copies = |list: &ID3D12GraphicsCommandList7| unsafe {
            if let Some((old, parts)) = &old {
                for &(from, to) in *parts {
                    list.CopyTextureRegion(&of_part(&into.resource, to), 0, 0, 0, &of_part(&old.resource, from), None);
                }
            }
            for (part, rows, chunk) in &all {
                list.CopyTextureRegion(&of_part(&into.resource, *part), 0, 0, 0, &of_rows(&chunk.resource, *rows), None);
            }
            last_ready(std::iter::once(&into.place).chain(old.iter().map(|(old, _)| &old.place)))
        };
        let (value, recorded) = self.record(card, &|| "mends a texture behind something the cache on the disk did not bring".to_owned(), copies).map_err(|why| why.into_parts().0)?;
        // SAFETY: our fence; without an event the call returns when it has come so far.
        unsafe { card.fence.SetEventOnCompletion(value, HANDLE::default()) }.map_err(err("the wait for it"))?;
        self.idle.push(recorded);
        Ok(())
    }

    /// `what` records, and says for which value of [`Card::resident`] the list has to wait. `of`: what that list does, for the log.
    fn record(&mut self, card: &Card, of: &dyn Fn() -> String, what: impl FnOnce(&ID3D12GraphicsCommandList7) -> u64) -> Result<(u64, Recorded), Failure> {
        // SAFETY: a list of our own whose last run is over.
        unsafe {
            let (allocator, list) = match self.idle.pop() {
                Some((a, l)) => {
                    a.Reset().map_err(|e| Failure::Before(err("the files' allocator again")(e)))?;
                    l.Reset(&a, None).map_err(|e| Failure::Before(err("the files' list again")(e)))?;
                    (a, l)
                }
                None => card.list().map_err(Failure::Before)?,
            };
            stood::aside_begins(&list);
            let ready = what(&list);
            stood::aside_ends(&list);
            list.Close().map_err(|e| Failure::Before(err("the files' list")(e)))?;
            match card.execute(&list, ready, of) {
                Ok(value) => Ok((value, (allocator, list))),
                Err(SubmitError::Before(why)) => Err(Failure::Before(why)),
                Err(SubmitError::Submitted(why)) => Err(Failure::Submitted(why, (allocator, list))),
            }
        }
    }

    /// Gives back what nobody has used for a while.
    fn tidy(card: &Card) {
        let mut gone = Vec::new();
        if !card.keep_heaps.load(Relaxed) {
            let (short, came) = (card.short.load(Relaxed), card.came());
            // (No more at a time: Windows is at it a while for each, and nobody else gets to the card's memory meanwhile. And one whose memory is still
            // on its way stays until that is there.)
            // (While the textures move into new heaps none of the old ones stays; nor does any while textures go beside the card because it is over its limit:
            // new ones would go into it, and be moved out again, and the card would keep all of its heaps.)
            let too_much = limit::beside() && card.left.load(Relaxed) < 0;
            let stays = card.one_stays.load(Relaxed) && card.moving().is_none() && !too_much;
            let mut books = lock(&card.heaps);
            let mut kinds: Vec<_> = books.iter_mut().zip(HEAP).collect();
            if card.full.load(Relaxed) {
                kinds.reverse();
            }
            'heaps: for (heaps, usual) in kinds {
                let mut spare = stays;
                for h in heaps {
                    if gone.len() == GONE_AT_ONCE {
                        break 'heaps;
                    }
                    let Some(is) = h.as_mut().filter(|h| h.ready <= came && h.empty.is_some()) else { continue };
                    // (One that was chosen goes now, or is used again.)
                    card.counts.emptied.fetch_add(u64::from(is.closing.is_some()), Relaxed);
                    let goes = if is.bytes == usual { is.goes(short, &mut spare) } else { is.goes(short, &mut false) };
                    if goes {
                        let went = h.take();
                        went.iter().for_each(|_| super::crash::goes(0, || "a whole heap of the files' textures".into()));
                        gone.extend(went);
                    }
                }
            }
            drop(books);
            card.choose();
            card.clear_closing();
        }
        let chunks = {
            let mut room = lock(&card.room);
            if room.used.is_some_and(|u| u.elapsed() >= KEPT) {
                room.now = None;
            }
            // (Rows go into the first that is free, so it is the last ones that rest.)
            let mut spare = if room.now.is_none() || rows_go() { room.all.len().saturating_sub(CHUNKS_KEPT) } else { 0 };
            let mut gone = Vec::new();
            spare = spare.min(1);
            for n in (0..room.all.len()).rev() {
                let c = &room.all[n];
                if spare > 0 && Arc::strong_count(c) == 1 && lock(&c.taken).elapsed() >= CHUNK_RESTS {
                    gone.push(room.all.remove(n));
                    spare -= 1;
                }
            }
            gone
        };
        card.snapshot_trim();
        // (Outside the locks: it takes a while.)
        if !gone.is_empty() || !chunks.is_empty() {
            slow::freed((gone, chunks));
        }
    }

    /// Sleeps until there is something to do.
    pub(super) fn wait(&self, card: &Card) {
        if let Some(f) = self.flights.front() {
            // SAFETY: our fence and event.
            let _ = unsafe { card.fence.SetEventOnCompletion(f.value, card.woken[1].0) };
        }
        let nap = if self.deferred {
            Duration::from_millis(4)
        } else if card.full.load(Relaxed) {
            TIDY_FULL
        } else {
            NAP
        };
        // SAFETY: our events.
        unsafe { WaitForMultipleObjects(&[card.woken[0].0, card.woken[1].0], false, nap.as_millis() as u32) };
    }
}

/// What lies outside the card, in the files' line: the heaps that were made `beside` it, and what `more` there is than has a name ([`super::strayed`]).
fn outside(beside: u64, more: u64) -> String {
    format!("{} MiB of heaps beside the card; {} MiB more of the PC's memory are the card's than have a name ({})", beside >> 20, more >> 20, super::strayed::WHAT)
}

#[cfg(test)]
mod tests {
    use super::super::files_tiles::tests::{described, painted};
    use super::super::testgpu::Gpu;
    use super::*;

    #[test]
    fn heaps_beside_the_card_and_what_has_no_name_are_said_apart() {
        let line = outside(5 << 20, 860 << 20);
        assert!(line.starts_with("5 MiB of heaps beside the card; 860 MiB more of the PC's memory are the card's than have a name (asked for on the card and lying there instead, or "), "{line}");
    }

    #[test]
    fn so_many_lists_are_on_their_way_as_somebody_says() {
        assert_eq!([None, Some("1"), Some(" 16 "), Some("0"), Some("17"), Some("x")].map(lists_asked), [None, Some(1), Some(16), None, None, None]);
        assert!(crate::panels::on_wine() || flying() == FLYING);
    }

    #[test]
    fn stretches_are_dealt_out_the_shortest_first_and_join_again() {
        let mut s = Stretches::of(100);
        assert_eq!((s.take(30), s.take(10), s.take(40), s.take(30)), (Some(0), Some(30), Some(40), None));
        s.give(0, 30);
        s.give(40, 40);
        // 0..30, 40..100: the shortest that is long enough.
        assert_eq!((s.longest(), s.take(25), s.take(5)), (60, Some(0), Some(25)));
        s.give(30, 10);
        assert_eq!((s.longest(), s.free.clone()), (70, BTreeMap::from([(30, 70)])));
        s.give(25, 5);
        s.give(0, 25);
        assert_eq!((s.longest(), s.free.clone()), (100, BTreeMap::from([(0, 100)])));
        assert_eq!(s.take(100), Some(0));
        assert_eq!((s.longest(), s.take(1)), (0, None));
        let mut a = Stretches::of(128);
        assert_eq!(a.take_aligned(30, 16), Some(0));
        assert_eq!(a.take_aligned(20, 16), Some(32));
        assert_eq!(a.take_aligned(16, 16), Some(64));
        assert_eq!((a.longest(), a.free.clone()), (48, BTreeMap::from([(30, 2), (52, 12), (80, 48)])));
        assert_eq!(a.take_aligned(40, 16), Some(80));
        assert_eq!(a.take_aligned(40, 16), None);
        a.give(0, 30);
        a.give(32, 20);
        a.give(64, 16);
        a.give(80, 40);
        assert_eq!((a.longest(), a.free.clone()), (128, BTreeMap::from([(0, 128)])));
    }

    /// One let go is the next of its shape, and shows that one's picture and nothing of the last: not while anybody holds it, not out of a heap that is to
    /// become empty, and not for longer than it rests. What rests counts as free, and goes before there is another heap.
    #[test]
    fn one_let_go_is_the_next_of_its_shape() {
        let Some(gpu) = Gpu::get() else { return };
        let mut card = Card::new(&gpu.device).expect("a card");
        Arc::get_mut(&mut card).expect("ours alone").keeps_spares = true;
        // (No heap is chosen to become empty but where this says so.)
        card.keep_heaps.store(true, Relaxed);
        let mut worker = Worker::default();
        let (k, other) = (described(3, 512, 512, 1, 10, 98), described(3, 512, 512, 1, 10, 71));
        let l = tiles::layout(&k).expect("a layout");
        let show = |worker: &mut Worker, seed: u32| {
            let (tiled, pieces) = painted(&l, seed);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: 1, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            settle(&card, worker);
            assert!((0..l.desc.mips).all(|level| card.read(&t, &l, level).expect("read") == pieces[&(level, 0)]), "{seed}");
            t
        };
        let raw = |t: &Tex| t.there().expect("a texture").resource.as_raw() as usize;
        let again = || card.counts.again.load(Relaxed);
        let rest = || lock(&card.spares).len();

        let first = show(&mut worker, 1);
        let (was, bytes) = (raw(&first), first.bytes());
        // A slot, or a list on its way, still holds it: nobody else gets it.
        let held = first.there().expect("a texture");
        drop(first);
        settle(&card, &mut worker);
        let second = show(&mut worker, 2);
        assert!(raw(&second) != was && again() == 0);
        // Now nobody does. It is free, and it is the next one's.
        let (_, free) = card.memory();
        drop(held);
        settle(&card, &mut worker);
        assert_eq!((rest(), card.memory().1, card.counts.alive.load(Relaxed)), (1, free + bytes, 1));
        let t = Tex::new(&card, &other, &tiles::layout(&other).expect("a layout"), 0);
        assert!(raw(&t) != was, "another format is another shape");
        let third = show(&mut worker, 3);
        assert_eq!((raw(&third), again(), rest(), card.memory().1 < free), (was, 1, 0, true));
        // Somebody holds the resource itself, past everything that counts who does.
        let stray = third.there().expect("a texture").resource.clone();
        drop(third);
        settle(&card, &mut worker);
        let fourth = show(&mut worker, 4);
        assert_eq!((again(), rest()), (1, 0));
        drop(stray);
        // It moves as any other, and what it leaves in the heap that closes does not rest there.
        lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = Some(Instant::now()));
        drop(fourth);
        settle(&card, &mut worker);
        assert_eq!(rest(), 0);
        lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = None);
        // One that rests when its heap is chosen goes.
        drop(second);
        settle(&card, &mut worker);
        assert_eq!(rest(), 1);
        lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = Some(Instant::now()));
        card.clear_closing();
        assert_eq!(rest(), 0);
        lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = None);

        // Heaps full of what rests: a texture of another shape has room there without another heap.
        let many: Vec<_> = (0..60).map(|_| Tex::new(&card, &k, &l, 0)).collect();
        assert!(many.iter().all(|t| t.there().is_some()));
        drop(many);
        settle(&card, &mut worker);
        let before = card.memory().0;
        assert_eq!(rest(), 60);
        let large = described(3, 1024, 1024, 1, 11, 98);
        let some: Vec<_> = (0..8).map(|_| Tex::new(&card, &large, &tiles::layout(&large).expect("a layout"), 0)).collect();
        assert!(some.iter().all(|t| t.there().is_some()));
        assert_eq!(card.memory().0, before, "{}", card.line());
        assert!(rest() < 60);
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    #[test]
    fn only_long_stretches_in_open_heaps_are_room_for_more() {
        let mut s = Stretches::of(100);
        let taken = [s.take(10), s.take(20), s.take(30), s.take(15)];
        assert_eq!(taken, [Some(0), Some(10), Some(30), Some(60)]);
        s.give(10, 20);
        // 10..30 and 75..100.
        assert_eq!([1, 20, 21, 25, 26].map(|least| s.in_long_ones(least)), [45, 45, 25, 25, 0]);

        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        assert_eq!(card.room_in_heaps(), 0);
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let all: Vec<_> = (0..2).map(|_| Tex::new(&card, &k, &l, 0)).collect();
        let used: u64 = all.iter().map(|t| t.there().expect("a texture").place.bytes).sum();
        assert_eq!(card.room_in_heaps(), HEAP[1] - used);
        // What is to become empty, or lies beside the card, is no room on it.
        let heap = |what: &dyn Fn(&mut Heap)| lock(&card.heaps).iter_mut().flatten().flatten().for_each(what);
        heap(&|h| h.closing = Some(Instant::now()));
        assert_eq!(card.room_in_heaps(), 0);
        heap(&|h| (h.closing, h.beside) = (None, true));
        assert_eq!(card.room_in_heaps(), 0);
        heap(&|h| h.beside = false);
        lock(&card.back).0 = Back::Moving(Instant::now(), 0);
        assert_eq!(card.room_in_heaps(), 0, "all of them are to become empty");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Empty chunks go back so many bytes at a time and count as ours for a while; whoever wants room gets as much as it asks for at once, and a new snapshot
    /// takes an empty one.
    #[test]
    fn empty_snapshot_chunks_go_back_a_few_at_a_time() {
        const MIB: u64 = 1 << 20;
        let Some(gpu) = Gpu::alone() else { return };
        let (books, card) = (ours::tests::own_books(), Card::new(&gpu.device).expect("a card"));
        card.snapshot_set_limit(256 * MIB);
        let whole = |bytes: u64, n: u64| (0..n).map(|_| card.snapshot_alloc(bytes).expect("a chunk")).collect::<Vec<_>>();
        let blocks = whole(4 * MIB, 12);
        assert_eq!((card.snapshot_holds(), card.snapshot_stats().0), ((48 * MIB, 48 * MIB), 48 * MIB));
        drop(blocks);
        assert_eq!(card.snapshot_holds(), (0, 48 * MIB));
        card.snapshot_trim();
        card.snapshot_trim();
        assert_eq!((card.snapshot_stats().0, card.snapshot_holds()), (32 * MIB, (0, 48 * MIB)), "16 MiB, and no more so soon after");
        std::thread::sleep(GIVE_EVERY);
        card.snapshot_trim();
        assert_eq!(card.snapshot_stats().0, 16 * MIB);
        assert_eq!((books.of(Kind::Snapshots)[1], books.of(Kind::Copies)), (16 * MIB, [0; 3]), "the log's line has the same");
        drop(card.snapshot_alloc(PLACEMENT).expect("a small one"));
        assert_eq!(card.snapshot_stats().0, 16 * MIB, "it takes an empty one");
        card.snapshot_clear();
        // Of blocks of other sizes as many as make 16 MiB: not fewer, and no more than one over it.
        drop(whole(5 * MIB, 6));
        std::thread::sleep(GIVE_EVERY);
        card.snapshot_trim();
        assert_eq!(card.snapshot_stats().0, 2 * 5 * MIB, "four of them");
        card.snapshot_clear();
        std::thread::sleep(GIVEN_LATELY);
        assert_eq!((card.snapshot_stats(), card.snapshot_holds()), ((0, 0), (0, 0)));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Room is made for a snapshot at once, however many empty chunks that takes, and no more of them go than it needs.
    #[test]
    fn room_for_a_large_snapshot_is_made_at_once() {
        const MIB: u64 = 1 << 20;
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.snapshot_set_limit(32 * MIB);
        drop((0..8).map(|_| card.snapshot_alloc(4 * MIB).expect("a chunk")).collect::<Vec<_>>());
        assert_eq!(card.snapshot_alloc(18 * MIB).err().as_deref(), Some(SNAPSHOT_FULL));
        let made = card.snapshot_alloc_with(18 * MIB, &mut || panic!("there are empty ones")).expect("room");
        assert_eq!(card.snapshot_stats(), (30 * MIB, 18 * MIB), "five of 4 MiB went");
        // With some room left under the limit only what is missing goes, not as much as the snapshot takes.
        drop(made);
        card.snapshot_clear();
        card.snapshot_set_limit(40 * MIB);
        drop((0..8).map(|_| card.snapshot_alloc(4 * MIB).expect("a chunk")).collect::<Vec<_>>());
        let made = card.snapshot_alloc_with(18 * MIB, &mut || panic!("there are empty ones")).expect("room");
        assert_eq!(card.snapshot_stats(), (38 * MIB, 18 * MIB), "three of 4 MiB went, and its own is as long as it is");
        // Nothing is empty: old ones go until something is.
        let mut old = vec![card.snapshot_alloc(MIB).expect("a small one"), made];
        let new = card.snapshot_alloc_with(20 * MIB, &mut || old.pop().is_some()).expect("room");
        assert_eq!((old.len(), new.bytes), (1, 20 * MIB));
    }

    /// What an old snapshot leaves is there for the one it went for: it does not go back first, to be made anew, and no second old one goes.
    #[test]
    fn what_an_old_snapshot_leaves_is_used_at_once() {
        const MIB: u64 = 1 << 20;
        let Some(gpu) = Gpu::alone() else { return };
        for its in [4 * MIB, 3 * MIB] {
            let card = Card::new(&gpu.device).expect("a card");
            card.snapshot_set_limit(4 * MIB);
            let mut old = vec![card.snapshot_alloc(its).expect("the only one")];
            let new = card.snapshot_alloc_with(MIB, &mut || old.pop().is_some()).expect("room");
            assert_eq!((card.snapshots.next.load(Relaxed), card.snapshot_stats()), (1, (its, new.bytes)), "nothing was made anew");
        }
    }

    /// Windows takes whole pages for a chunk of a snapshot's own size, and so much of the limit it takes.
    #[test]
    fn a_chunk_counts_with_its_whole_pages() {
        let Some(gpu) = Gpu::alone() else { return };
        let (books, card) = (ours::tests::own_books(), Card::new(&gpu.device).expect("a card"));
        card.snapshot_set_limit(64 << 20);
        let all: Vec<_> = (0..3).map(|_| card.snapshot_alloc((2 << 20) + 512).expect("a chunk")).collect();
        assert_eq!(card.snapshot_stats(), (3 * ((2 << 20) + (64 << 10)), 3 * ((2 << 20) + 512)));
        assert_eq!(books.of(Kind::Snapshots)[1], card.snapshot_stats().0, "the log's line has the same");
        drop(all);
        assert_eq!(card.snapshot_holds().0, 0);
    }

    /// One of more than half a chunk takes an empty chunk that is long enough, and none that others have something in.
    #[test]
    fn a_larger_snapshot_takes_an_empty_chunk_that_fits() {
        const MIB: u64 = 1 << 20;
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.snapshot_set_limit(8 * MIB);
        drop((0..2).map(|_| card.snapshot_alloc(4 * MIB).expect("a chunk")).collect::<Vec<_>>());
        let one = card.snapshot_alloc(3 * MIB).expect("an empty one");
        assert_eq!((card.snapshot_stats(), card.snapshot_holds().0), ((8 * MIB, 3 * MIB), 4 * MIB), "nothing was made for it");
        let small = card.snapshot_alloc(MIB).expect("behind it");
        assert_eq!(card.snapshot_holds().0, 4 * MIB, "a small one fills the first with room");
        let two = card.snapshot_alloc(3 * MIB).expect("the other empty one");
        assert_eq!((card.snapshot_stats().0, card.snapshot_holds().0), (8 * MIB, 8 * MIB));
        drop((one, two));
        assert_eq!(card.snapshot_holds().0, 4 * MIB, "the small one is still there");
        assert_eq!(card.snapshot_alloc(5 * MIB).err().as_deref(), Some(SNAPSHOT_FULL), "none is that long");
        drop(small);
        assert_eq!((card.snapshot_holds().0, card.snapshot_stats()), (0, (8 * MIB, 0)));
    }

    /// The PC's memory runs out after a rush, and the limit falls far below what lies there empty. That goes back at its pace, and not at once for the next
    /// snapshot (3 GiB at once were frames of 190 ms). One that finds no empty chunk is not made then, and no old one goes for it.
    #[test]
    fn what_a_fallen_limit_leaves_over_goes_back_at_its_pace() {
        const MIB: u64 = 1 << 20;
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.snapshot_set_limit(256 * MIB);
        let mut all: Vec<_> = (0..40).map(|_| card.snapshot_alloc(4 * MIB).expect("a chunk")).collect();
        all.truncate(10);
        card.snapshot_set_limit(64 * MIB);
        assert_eq!((card.snapshot_stats(), card.snapshot_holds().0), ((160 * MIB, 40 * MIB), 40 * MIB));
        let began = Instant::now();
        for _ in 0..8 {
            let made = card.snapshot_alloc_with(5 * MIB, &mut || panic!("an old one goes for nothing"));
            assert_eq!(made.err().as_deref(), Some(SNAPSHOT_FULL));
        }
        // (So much for each time that is over, as if nobody had asked.)
        let turns = 1 + (began.elapsed().as_millis() / GIVE_EVERY.as_millis()) as u64;
        let left = card.snapshot_stats().0;
        assert!(left >= 160 * MIB - turns * GIVE_AT_ONCE, "{} MiB are left of 160 after {turns} turns", left / MIB);
        assert!(card.snapshot_alloc(3 * MIB).is_ok(), "one that fits is made in what is there");
        // When it has gone back there is room again.
        while card.snapshot_stats().0 > 60 * MIB {
            card.snapshot_trim();
            std::thread::sleep(GIVE_EVERY);
        }
        assert!(card.snapshot_alloc_with(5 * MIB, &mut || panic!("an old one goes for nothing")).is_ok());
        drop(all);
        assert_eq!(card.snapshot_holds().0, 0);
    }

    /// A few small snapshots that outlive a burst do not hold all the memory it took: each a chunk at the most.
    #[test]
    fn what_outlives_a_burst_holds_little() {
        const SMALL: u64 = 128 << 10;
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.snapshot_set_limit(256 << 20);
        let burst: Vec<_> = (0..1024).map(|_| card.snapshot_alloc(SMALL).expect("a snapshot")).collect();
        assert_eq!(card.snapshot_stats(), (1024 * SMALL, 1024 * SMALL), "they lie close together");
        let kept: Vec<_> = burst.into_iter().step_by(64).collect();
        card.snapshot_clear();
        let (held, used) = card.snapshot_stats();
        println!("{} MiB held for {} MiB", held >> 20, used >> 20);
        assert_eq!(used, kept.len() as u64 * SMALL);
        assert!(held <= kept.len() as u64 * (4 << 20), "{} MiB held for {} snapshots", held >> 20, kept.len());
    }

    /// What a chunk costs: made and mapped, and given back (prints).
    #[test]
    #[ignore = "a measurement"]
    fn what_a_snapshot_chunk_costs() {
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        // SAFETY: a plain question.
        let luid = unsafe { gpu.device.GetAdapterLuid() };
        println!("the card {:x}", luid.LowPart);
        for round in 0..3 {
            for mib in [4u64, 16] {
                let n = (512 / mib) as usize;
                let each = |mut of: Vec<f64>| {
                    of.sort_by(f64::total_cmp);
                    format!("{:.3} ms in the middle, {:.3} at the 95th of a hundred, {:.2} at most, {:.1} in all", of[of.len() / 2], of[of.len() * 95 / 100], of[of.len() - 1], of.iter().sum::<f64>())
                };
                let timed = |f: &mut dyn FnMut()| {
                    let began = Instant::now();
                    f();
                    began.elapsed().as_secs_f64() * 1000.0
                };
                let mut all = Vec::new();
                let made: Vec<f64> = (0..n).map(|_| timed(&mut || all.push(card.chunk(mib << 20, Kind::Snapshots).expect("a chunk")))).collect();
                let gone: Vec<f64> = (0..n).map(|_| timed(&mut || drop(all.pop()))).collect();
                println!("round {round}, {n} of {mib} MiB: made in {}; gone in {}", each(made), each(gone));
            }
        }
    }

    /// An evicted texture is copied into its snapshot by the copy queue; its VRAM stays until the fence, and a block still read
    /// by a restore list is not reused.
    #[test]
    fn a_snapshot_block_lives_until_its_copy_list_is_through() {
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.snapshot_set_limit(64 << 20);
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = Arc::new(tiles::layout(&k).expect("a layout"));
        let (tiled, painted) = painted(&l, 31);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let t = Tex::new(&card, &k, &l, 0);
        let pieces = read.pieces((0, l.desc.mips)).0;
        let (upload, done) = card.lay(&t, &read, &pieces).expect("room");
        assert_eq!(done.len(), pieces.len());
        card.send(Job { handle: 1, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
        assert_eq!(settle(&card, &mut worker), [1]);
        // Capture its detiled rows from VRAM by the copy queue while the queue is blocked.
        let snap = card.capture_snapshot(&t, &l, &mut || false).expect("a snapshot");
        let snap_bytes = snap.bytes;
        let t_bytes = t.bytes();
        let name = Name { path: 1, index: 2, first: 0 };
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        unsafe { card.queue.Wait(&gate, 1) }.expect("a wait");
        card.send_capture(Capture { name, key: k, tex: t.clone(), snap, held_bytes: t_bytes, tick: 7 });
        let mut captured = None;
        worker.turn(&card, &mut |d| {
            if let Done::Captured(c) = d {
                captured = Some(c);
            }
        });
        assert_eq!(worker.flights.len(), 1);
        // The caller lets go of the texture before the copy finishes: the flight must keep it alive until the fence.
        drop(t);
        captured = None;
        unsafe { gate.Signal(1) }.expect("a signal");
        loop {
            worker.turn(&card, &mut |d| {
                if let Done::Captured(c) = d {
                    captured = Some(c);
                }
            });
            if worker.idle(&card) {
                break;
            }
            worker.wait(&card);
        }
        let captured = captured.expect("captured");
        assert_eq!((captured.name, captured.held_bytes, captured.tick, captured.snap.as_ref().map(|s| s.bytes)), (name, t_bytes, 7, Some(snap_bytes)));
        let snap = captured.snap.expect("snapshot");
        assert_eq!(snap.pieces.len(), pieces.len());
        // Restore it into a second texture while the copy queue is blocked, then drop the snapshot.
        let t2 = Tex::new(&card, &k, &l, 0);
        let uploads = card.restore(&t2, &snap).expect("restore");
        let first = snap.pieces[0].block.clone();
        let (first_ptr, first_at, first_len) = (first.chunk().cpu, first.offset(), first.bytes);
        let gate2: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        unsafe { card.queue.Wait(&gate2, 1) }.expect("a wait");
        card.send(Job { handle: 2, into: t2.clone(), uploads, kept: None, since: Instant::now() });
        worker.turn(&card, &mut |_| {});
        assert_eq!(worker.flights.len(), 1);
        drop(snap);
        drop(first);
        let second = card.snapshot_alloc(first_len).expect("another block");
        let (second_ptr, second_at) = (second.chunk().cpu, second.offset());
        assert!(second_ptr != first_ptr || second_at != first_at, "reused a range that an in-flight copy still reads");
        // SAFETY: the second block's own range.
        unsafe { std::ptr::write_bytes((second_ptr + second_at as usize) as *mut u8, 0xEE, first_len as usize) };
        // SAFETY: our fence.
        unsafe { gate2.Signal(1) }.expect("a signal");
        while !worker.idle(&card) {
            worker.wait(&card);
            worker.turn(&card, &mut |_| {});
        }
        assert_eq!(card.read(&t2, &l, 0).as_ref(), Some(&painted[&(0, 0)]));
        drop((second, t2));
        card.snapshot_clear();
        assert_eq!(card.snapshot_stats(), (0, 0));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));

    }

    fn settle(card: &Card, worker: &mut Worker) -> Vec<u64> {
        let mut done = Vec::new();
        loop {
            worker.turn(card, &mut |d| {
                if let Done::Filled(j) = d {
                    done.push(j.handle);
                }
            });
            if worker.idle(card) {
                return done;
            }
            worker.wait(card);
        }
    }

    /// Textures of the kinds there are in the files: filled by the copying queue in the layout they stay in, with levels of an older one, read back
    /// byte for byte, and their memory dealt out again; and the debug layer has nothing to say.
    #[test]
    fn textures_are_filled_and_read_back_as_they_were_painted() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        for (n, k) in [
            described(3, 512, 256, 1, 10, 98),
            described(3, 256, 256, 3, 9, 71),
            described(3, 60, 36, 1, 1, 28),
            described(3, 128, 128, 6, 8, 95),
            described(4, 64, 64, 32, 7, 28),
            described(3, 2048, 2048, 1, 12, 98),
        ]
        .into_iter()
        .enumerate()
        {
            let l = tiles::layout(&k).expect("a layout");
            let (tiled, painted) = painted(&l, 77 + n as u32);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            // The levels from 2 on by themselves (of what has as many), then all, for which those are taken over.
            let first = if l.desc.mips > 4 && !tiles::volume(&l) { 2 } else { 0 };
            let old = Tex::new(&card, &k, &l, first);
            let (upload, done) = card.lay(&old, &read, &read.pieces((first, l.desc.mips)).0).expect("room");
            assert_eq!(done.len() as u32, (l.desc.mips - first) * tiles::slices(&l));
            let now = Instant::now();
            card.send(Job { handle: 1, into: old.clone(), uploads: vec![upload], kept: None, since: now });
            let new = Tex::new(&card, &k, &l, 0);
            let kept: Vec<(u32, u32)> = (first..l.desc.mips).flat_map(|m| (0..tiles::slices(&l)).map(move |s| (m, s))).filter_map(|(m, s)| Card::common(&old, &new, m, s)).collect();
            let uploads = if first > 0 { vec![card.lay(&new, &read, &read.pieces((0, first)).0).expect("room").0] } else { Vec::new() };
            card.send(Job { handle: 2, into: new.clone(), uploads, kept: Some((old.clone(), kept)), since: now });
            assert_eq!(settle(&card, &mut worker), [1, 2]);
            for level in 0..l.desc.mips {
                let want: Vec<u8> = (0..tiles::slices(&l)).flat_map(|s| painted[&(level, s)].clone()).collect();
                assert_eq!(card.read(&new, &l, level).expect("read"), want, "level {level} of {k:?}");
                assert_eq!(card.read(&old, &l, level), (level >= first).then_some(want), "level {level} of the older one");
            }
            // Views, with the file's levels.
            let mut view = [0u32; 10];
            (view[1], view[2], view[4], view[5]) = (if tiles::volume(&l) { 8 } else { 4 }, 0x1688, 1, l.desc.mips - 1);
            if l.desc.mips > 1 {
                let w = old.view(Some(&view)).expect("a view");
                assert_eq!((w[0], w[4], w[5]), (k[8], 1u32.max(first) - first, l.desc.mips - first.max(1)));
            }
            assert!(new.view(None).is_some());
            view[1] = if tiles::volume(&l) { 4 } else { 8 };
            assert!(new.view(Some(&view)).is_none(), "other dimensions");
            view[1] = 9;
            assert_eq!(new.view(Some(&view)).is_some(), l.slices == 6 && !tiles::volume(&l), "a cube");
        }
        println!("{}", card.line());
        let (all, _) = card.memory();
        settle(&card, &mut worker);
        assert_eq!(card.memory(), (all, all), "all of it is free again");
        // (Four of the older ones were asked for the two levels they do not have.)
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 4 * 2), "{:?}", lock(&card.failures));
        println!("{:?}", card.budget());
    }

    /// While a list is being sent nobody can say how many there are, and nobody waits to learn it.
    #[test]
    fn how_many_lists_are_with_the_card_is_not_said_while_one_is_sent() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("the card's side");
        assert_eq!(card.on_their_way(), Some(0));
        let sends = lock(&card.sent);
        assert_eq!(card.on_their_way(), None);
        drop(sends);
        assert_eq!(card.on_their_way(), Some(0));
    }

    /// While the card is behind, what comes waits for the next list and goes in it together; the order stays, and nothing is lost.
    #[test]
    fn a_card_that_is_behind_gets_few_lists_with_much_in_them() {
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        // SAFETY: a plain creation.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: our queue and fence.
        unsafe { card.queue.Wait(&gate, 1) }.expect("a wait");
        let k = described(3, 60, 36, 1, 1, 28);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 9);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut textures = Vec::new();
        let mut order = Vec::new();
        let mut take = |d: Done| {
            if let Done::Filled(j) = d {
                order.push(j.handle);
            }
        };
        for n in 0..200 {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            worker.turn(&card, &mut take);
            textures.push(t);
        }
        assert_eq!((worker.flights.len(), card.jobs.lock().rest.len()), (FLYING, 200 - FLYING));
        // SAFETY: our fence.
        unsafe { gate.Signal(1) }.expect("a signal");
        while !worker.idle(&card) {
            worker.wait(&card);
            worker.turn(&card, &mut take);
        }
        assert_eq!(order, (0..200).collect::<Vec<u64>>());
        assert_eq!(card.counts.lists.load(Relaxed), FLYING as u64 + 1, "the rest goes in one");
        // (Each has marks of its own, for the report on a card that stands or is lost.)
        assert_eq!(super::super::stood::tests::SAID.take(), ["begins", "ends", "given: Textures"].repeat(FLYING + 1));
        assert!(textures.iter().all(|t| card.read(t, &l, 0).as_ref() == Some(&painted[&(0, 0)])));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// A texture has its place before the card fills it, and may have to leave that in between: what it is filled with then goes to where it lies next.
    #[test]
    fn one_that_moves_before_it_is_filled_is_filled_where_it_lies_then() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, pieces) = painted(&l, 11);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let same = |t: &Tex| (0..l.desc.mips).all(|level| card.read(t, &l, level).expect("read") == pieces[&(level, 0)]);
        for filled_before in [false, true] {
            // (As the thread that lays its rows out leaves it.)
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            let was = t.there().expect("a texture").place;
            let mut job = Some(Job { handle: 1, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            if filled_before {
                card.send(job.take().expect("a job"));
                settle(&card, &mut worker);
            }
            // Its heap is to become empty, and the worker sends what lies there elsewhere; only then the rows come.
            lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = Some(Instant::now()));
            lock(&card.moves).push_back((Arc::downgrade(&t), Moves::Away(None)));
            worker.moves(&card);
            job.into_iter().for_each(|j| card.send(j));
            settle(&card, &mut worker);
            assert!(t.there().expect("a texture").place != was, "it lies elsewhere");
            assert!(same(&t), "filled before it moved: {filled_before}");
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// ... and may have to leave the next place as well, before the card is through with the first move: only the last place counts.
    #[test]
    fn one_that_moves_twice_before_it_is_filled_is_filled_where_it_stays() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, pieces) = painted(&l, 13);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let t = Tex::new(&card, &k, &l, 0);
        let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
        let place = || t.there().expect("a texture").place;
        let mut places = vec![place()];
        for _ in 0..2 {
            lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = Some(Instant::now()));
            lock(&card.moves).push_back((Arc::downgrade(&t), Moves::Away(None)));
            worker.moves(&card);
            places.push(place());
        }
        assert!(places[0] != places[1] && places[1] != places[2] && worker.flights.len() == 2, "{places:?}");
        // The card is through with the first move, and what fills the texture comes before the worker hears of the second.
        let first = worker.flights[0].value;
        // SAFETY: our fence; without an event the call returns when it has come so far.
        unsafe { card.fence.SetEventOnCompletion(first, HANDLE::default()) }.expect("the first move");
        worker.land(&card, first, &mut |_| ());
        assert_eq!(place(), places[2], "it stays where it was sent last");
        card.send(Job { handle: 1, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
        settle(&card, &mut worker);
        assert_eq!(place(), places[2]);
        assert!((0..l.desc.mips).all(|level| card.read(&t, &l, level).expect("read") == pieces[&(level, 0)]));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// One somebody stands still for goes before the rest, behind what it builds on; everything else keeps its order, and shows what it should.
    #[test]
    fn who_is_waited_for_goes_first_with_what_he_builds_on() {
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        // SAFETY: a plain creation.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: our queue and fence.
        unsafe { card.queue.Wait(&gate, 1) }.expect("a wait");
        let k = described(3, 256, 256, 1, 9, 71);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 21);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut order = Vec::new();
        let mut take = |d: Done| {
            if let Done::Filled(j) = d {
                order.push(j.handle);
            }
        };
        let send = |handle: u64, first: u32, old: Option<&Arc<Tex>>| {
            let t = Tex::new(&card, &k, &l, first);
            let end = old.map_or(l.desc.mips, |o| o.held);
            let upload = card.lay(&t, &read, &read.pieces((first, end)).0).expect("room").0;
            let kept = old.map(|o| (o.clone(), (end..l.desc.mips).filter_map(|m| Card::common(o, &t, m, 0)).collect()));
            card.send(Job { handle, into: t.clone(), uploads: vec![upload], kept, since: Instant::now() });
            t
        };
        // So many are on their way already.
        for n in 0..FLYING as u64 {
            send(100 + n, 0, None);
            worker.turn(&card, &mut take);
        }
        assert!(!card.first(|h| h == 100), "it is on its way: nothing is to be done");
        let coarse = send(1, 3, None);
        send(2, 0, None);
        // Another handle shows the same texture, and finer ones are made of it for two.
        card.send(Job { handle: 3, into: coarse.clone(), uploads: Vec::new(), kept: None, since: Instant::now() });
        send(4, 0, None);
        let finer = send(3, 1, Some(&coarse));
        send(5, 0, None);
        let finest = send(3, 0, Some(&finer));
        send(6, 0, None);
        assert!(!card.first(|h| h == 77), "nobody asked for that");
        assert!(card.first(|h| h == 3) && card.first(|h| h == 3), "found again while it waits");
        // One more list than usual, and that is theirs: all four, or without barriers those before the first finer one, which goes when another list is through.
        worker.turn(&card, &mut take);
        let theirs = if card.barriers { 4 } else { 2 };
        assert_eq!((worker.flights.len(), worker.flights.back().map(|f| f.jobs.len()), card.jobs.lock().rest.len()), (FLYING + 1, Some(theirs), 4));
        // SAFETY: our fence.
        unsafe { gate.Signal(1) }.expect("a signal");
        while !worker.idle(&card) {
            worker.wait(&card);
            worker.turn(&card, &mut take);
        }
        let mut want: Vec<u64> = (100..100 + FLYING as u64).collect();
        want.extend([1, 3, 3, 3, 2, 4, 5, 6]);
        assert_eq!(order, want);
        for (t, from) in [(&coarse, 3), (&finer, 1), (&finest, 0)] {
            assert!((from..l.desc.mips).all(|m| card.read(t, &l, m).as_ref() == Some(&painted[&(m, 0)])), "from level {from}");
        }
        // Nothing moves while somebody waits.
        let waits = card.waits();
        lock(&card.moves).push_back((Arc::downgrade(&finest), Moves::Away(None)));
        worker.turn(&card, &mut |_| {});
        assert_eq!(lock(&card.moves).len(), 1);
        drop(waits);
        settle(&card, &mut worker);
        assert_eq!((card.counts.moved.load(Relaxed), card.read(&finest, &l, 0).as_ref()), (1, Some(&painted[&(0, 0)])));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// How long somebody stands still for the last texture of a burst, while others move together. (A measurement: `--ignored --nocapture`.)
    #[test]
    #[ignore = "a measurement"]
    fn how_long_one_is_waited_for_in_a_burst() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 512, 512, 1, 10, 98), described(3, 128, 128, 1, 8, 28)];
        let laid: Vec<_> = kinds.iter().map(|k| tiles::layout(k).expect("a layout")).collect();
        let bytes: Vec<_> = laid.iter().map(|l| painted(l, 5).0).collect();
        let kind = |n: u64| if n % 8 == 0 { 0 } else if n % 2 == 0 { 1 } else { 2 };
        let make = |n: u64, handle: u64| {
            let (k, l) = (&kinds[kind(n)], &laid[kind(n)]);
            let t = Tex::new(&card, k, l, 0);
            let read = Read { bytes: &bytes[kind(n)], offset: 0, image: l, shift: 0 };
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            (t.clone(), Job { handle, into: t, uploads: vec![upload], kept: None, since: Instant::now() })
        };
        for moving in [false, true] {
            let (mut most, mut all, mut whole) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
            const ROUNDS: u32 = 12;
            for _ in 0..ROUNDS {
                let mut old: Vec<Arc<Tex>> = Vec::new();
                for n in 0..if moving { 1200 } else { 0 } {
                    let (t, job) = make(n, n);
                    card.send(job);
                    old.push(t);
                    if n % 200 == 199 {
                        settle(&card, &mut worker);
                    }
                }
                let burst: Vec<_> = (0..430).map(|n| make(n, 10_000 + n).1).collect();
                let mut n = 0;
                old.retain(|_| {
                    n += 1;
                    n % 4 == 0
                });
                card.short.store(moving, Relaxed);
                lock(&card.moves).extend(old.iter().map(|t| (Arc::downgrade(t), Moves::Away(None))));
                let began = Instant::now();
                burst.into_iter().for_each(|j| card.send(j));
                let waits = card.waits();
                assert!(card.first(|h| h == 10_429));
                let mut came = None;
                while came.is_none() {
                    worker.turn(&card, &mut |d| {
                        if matches!(&d, Done::Filled(j) if j.handle == 10_429) {
                            came = Some(began.elapsed());
                        }
                    });
                    if came.is_none() {
                        worker.wait(&card);
                    }
                }
                drop(waits);
                let came = came.expect("just seen");
                (most, all) = (most.max(came), all + came);
                settle(&card, &mut worker);
                whole += began.elapsed();
            }
            let ms = |t: Duration| t.as_secs_f64() * 1000.0;
            println!("while others move: {moving}: {:.1} ms on the whole, {:.1} at the most; all of it done after {:.1}; {}", ms(all / ROUNDS), ms(most), ms(whole / ROUNDS), card.line());
        }
    }

    /// Whether textures may lie beside the card is one switch for all: one test at a time has it on.
    static ALONE_BESIDE: Mutex<()> = Mutex::new(());

    /// What leaves a heap for want of room does not go into the holes of the other heaps on the card: each heap is emptied once.
    #[test]
    fn what_leaves_a_card_that_is_too_full_leaves_it_at_once() {
        let _alone = lock(&ALONE_BESIDE);
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 5);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut textures = Vec::new();
        while card.memory().0 < 5 * HEAP[1] {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: textures.len() as u64, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            settle(&card, &mut worker);
            textures.push(t);
        }
        // (A hole for every fourth.)
        let mut n = 0;
        textures.retain(|_| {
            n += 1;
            n % 4 != 0
        });
        settle(&card, &mut worker);
        let heaps = card.memory().0 / HEAP[1];
        limit::set_beside(true);
        card.left.store(-1, Relaxed);
        let began = Instant::now();
        while card.memory().0 > 0 && began.elapsed() < Duration::from_secs(10) {
            worker.turn(&card, &mut |_| ());
            std::thread::sleep(Duration::from_millis(5));
        }
        let (left, emptied) = (card.memory().0, card.counts.emptied.load(Relaxed));
        limit::set_beside(false);
        assert_eq!(left, 0, "{}", card.line());
        assert!(emptied <= heaps + 1, "{emptied} heaps emptied of {heaps}: {}", card.line());
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// With no room left on the card textures go beside it, and come back when there is room; they are the same everywhere.
    #[test]
    fn what_the_card_has_no_room_for_lies_beside_it() {
        let _alone = lock(&ALONE_BESIDE);
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let books = ours::tests::own_books();
        let mut worker = Worker::default();
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 5);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut textures = Vec::new();
        let mut fill = |worker: &mut Worker, n: u64| {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            settle(&card, worker);
            textures.push(t);
        };
        limit::set_beside(true);
        card.left.store(i64::MAX, Relaxed);
        fill(&mut worker, 0);
        assert_eq!((card.memory().0, card.memory_beside().0), (HEAP[1], 0));
        assert_eq!((books.of(Kind::Files), books.of(Kind::Textures)), ([1, HEAP[1], 0], [0; 3]));
        // (What is free of a heap on the card is taken first.)
        card.left.store(0, Relaxed);
        (1..40).for_each(|n| fill(&mut worker, n));
        assert_eq!(card.memory().0, HEAP[1]);
        assert!(card.memory_beside().0 >= HEAP[1], "{}", card.line());
        assert_eq!(books.of(Kind::Textures)[1], card.memory_beside().0, "the log's line has the same");
        // More than the card is to have: what is left there goes as well.
        card.left.store(-1, Relaxed);
        let mut until = |so: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !so() && began.elapsed() < Duration::from_secs(5) {
                worker.turn(&card, &mut |_| ());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(so(), "{}", card.line());
        };
        until(&|| card.memory().0 == 0);
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        // Room again.
        card.left.store(1 << 40, Relaxed);
        until(&|| card.memory_beside().0 == 0);
        limit::set_beside(false);
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// Many textures, most of which go again: those that are left move together, are the same as before, and the memory goes back.
    #[test]
    fn what_is_left_in_many_heaps_moves_into_few() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 128, 128, 1, 8, 28)];
        let mut all = Vec::new();
        for n in 0..960u32 {
            let k = kinds[usize::from(n >= 160)];
            let l = tiles::layout(&k).expect("a layout");
            let t = Tex::new(&card, &k, &l, 0);
            // (A few are looked into later.)
            let shown = n % 40 == 7;
            let mut painted_ = BTreeMap::new();
            let mut uploads = Vec::new();
            if shown {
                let (tiled, pieces) = painted(&l, n);
                let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
                uploads.push(card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0);
                painted_ = pieces;
            }
            card.send(Job { handle: u64::from(n), into: t.clone(), uploads, kept: None, since: Instant::now() });
            all.push((t, l, painted_));
        }
        settle(&card, &mut worker);
        let (before, _) = card.memory();
        let was: Vec<Arc<Made>> = all.iter().filter(|(.., p)| !p.is_empty()).filter_map(|(t, ..)| t.there()).collect();
        // One of eight stays, among them those that are looked into.
        let mut n = 0;
        all.retain(|(.., p)| {
            n += 1;
            n % 8 == 0 || !p.is_empty()
        });
        let began = Instant::now();
        let mut moved = 0;
        while began.elapsed() < Duration::from_secs(8) {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
            // (What was shown is held for some frames in the game.)
            let (all, free) = card.memory();
            if was.is_empty() && all < before / 3 && free < all / 2 {
                break;
            }
            if began.elapsed() > Duration::from_secs(1) && !was.is_empty() {
                break;
            }
        }
        drop(was);
        while began.elapsed() < Duration::from_secs(8) && card.memory().0 >= before / 3 {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
        }
        println!("{} -> {} MiB, {moved} moved: {}", before >> 20, card.memory().0 >> 20, card.line());
        assert!(moved > 20 && card.memory().0 < before / 3, "{}", card.line());
        settle(&card, &mut worker);
        for (t, l, pieces) in all.iter().filter(|(.., p)| !p.is_empty()) {
            for level in 0..l.desc.mips {
                assert!(card.read(t, l, level).expect("read") == pieces[&(level, 0)], "level {level}");
            }
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    #[test]
    fn textures_come_back_by_themselves_but_on_intels_cards() {
        for none in [None, Some(""), Some("?")] {
            assert_eq!([false, true].map(|intel| comes_back(none, intel).0), [true, false], "{none:?}");
        }
        for intel in [false, true] {
            assert_eq!([Some("1"), Some(" on ")].map(|asked| comes_back(asked, intel)), [(true, true); 2]);
            assert_eq!(comes_back(Some("whole"), intel), (true, false));
            assert_eq!(comes_back(Some("0"), intel), (false, false));
        }
    }

    /// How the bytes read from the card and those that are expected differ, which side is wrong, and whether the card's are another texture's. `painted`: what
    /// is expected, made anew; `others`: the same part of other textures.
    fn differs<'a>(read: &[u8], expected: &[u8], painted: &[u8], others: impl Iterator<Item = (u32, &'a [u8])>) -> String {
        let wrong: Vec<usize> = (0..read.len().max(expected.len())).filter(|&n| read.get(n) != expected.get(n)).collect();
        let (Some(&first), Some(&last)) = (wrong.first(), wrong.last()) else { return "nothing differs".into() };
        let some = |of: &[u8]| format!("{:02x?}", &of[first.min(of.len())..(first + 16).min(of.len())]);
        let side = if expected == painted { "what is expected is as it was painted" } else { "what is EXPECTED is not as it was painted: somebody wrote over the test's own memory" };
        let whose: Vec<u32> = others.filter(|(_, of)| wrong.iter().all(|&n| of.get(n).is_some_and(|b| Some(b) == read.get(n)))).map(|(n, _)| n).collect();
        let whose = if whose.is_empty() { "no other texture's".into() } else { format!("those of texture {whose:?}") };
        format!("{} of {} bytes differ, {first} to {last}: read {}, expected {}; {side}; the bytes read there are {whose}", wrong.len(), expected.len(), some(read), some(expected))
    }

    #[test]
    fn a_texture_that_is_not_as_expected_says_how() {
        let (painted, other) = ([7u8; 40], [9u8; 40]);
        let others = || [(3, &other[..]), (4, &[8u8; 40][..]), (5, &other[..20])].into_iter();
        let with = |at: std::ops::Range<usize>, byte: u8| {
            let mut all = painted;
            all[at].fill(byte);
            all
        };
        // The card has another texture's bytes.
        let said = differs(&with(30..38, 9), &painted, &painted, others());
        assert!(said.starts_with("8 of 40 bytes differ, 30 to 37: read [09, 09, 09, 09, 09, 09, 09, 09, 07, 07], expected [07, 07, "), "{said}");
        assert!(said.contains("is as it was painted") && said.ends_with("those of texture [3]"), "{said}");
        // The card has the right ones.
        let said = differs(&painted, &with(30..38, 0xff), &painted, others());
        assert!(said.contains("EXPECTED is not as it was painted") && said.ends_with("no other texture's"), "{said}");
        // Fewer bytes than there should be.
        let said = differs(&painted[..39], &painted, &painted, others());
        assert!(said.starts_with("1 of 40 bytes differ, 39 to 39: read [], expected [07];"), "{said}");
    }

    /// Windows moved something out: when there is room all textures move into heaps of their own time, and are the same as before. Only when more is outside
    /// than was left the last time do they move again.
    #[test]
    fn what_windows_moved_out_comes_back_in_new_heaps() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 128, 128, 1, 8, 28)];
        let mut all = Vec::new();
        for n in 0..120u32 {
            let k = kinds[usize::from(n >= 60)];
            let l = tiles::layout(&k).expect("a layout");
            let t = Tex::new(&card, &k, &l, 0);
            let (tiled, pieces) = painted(&l, n);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            let uploads = vec![card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0];
            card.send(Job { handle: u64::from(n), into: t.clone(), uploads, kept: None, since: Instant::now() });
            all.push((t, l, pieces));
            settle(&card, &mut worker);
        }
        let (before, _) = card.memory();
        let (much, room) = (900 << 20, 8 << 30);
        let state = |card: &Card| lock(&card.back).0;
        // No room; then too little outside; then room, but not for long yet.
        card.fetch_back(much, room, room);
        card.fetch_back(OUTSIDE - 1, 0, room);
        assert!(matches!(state(&card), Back::No));
        card.fetch_back(much, 0, room);
        card.fetch_back(much, 0, room);
        assert!(matches!(state(&card), Back::Wanted(_)));
        let long_ago = Instant::now() - STEADY;
        lock(&card.back).0 = Back::Wanted(long_ago);
        card.fetch_back(much, 0, room);
        let since = card.moving().expect("they move");
        let (began, mut moved) = (Instant::now(), 0);
        while card.moving().is_some() && began.elapsed() < Duration::from_secs(20) {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
        }
        settle(&card, &mut worker);
        assert!(matches!(state(&card), Back::Over(..)), "{}", card.line());
        assert_eq!(moved, all.len(), "{}", card.line());
        assert!(lock(&card.heaps).iter().flatten().flatten().all(|h| h.born >= since), "{}", card.line());
        assert!(card.memory().0 <= before + 2 * HEAP[1], "{} -> {}", before >> 20, card.memory().0 >> 20);
        for (n, (t, l, pieces)) in (0u32..).zip(&all) {
            for level in 0..l.desc.mips {
                let read = card.read(t, l, level).expect("read");
                if read != pieces[&(level, 0)] {
                    let others = (0u32..).zip(&all).filter(|(other, _)| *other != n).filter_map(|(other, (.., p))| Some((other, &p.get(&(level, 0))?[..])));
                    panic!("texture {n}, level {level}, {:?}: {}", t.there().map(|m| m.place), differs(&read, &pieces[&(level, 0)], &painted(l, n).1[&(level, 0)], others));
                }
            }
        }
        // Something else stays outside: that is no reason to do it again, more than that is.
        lock(&card.back).0 = Back::Over(long_ago, much);
        card.fetch_back(500 << 20, 0, room);
        card.fetch_back(500 << 20, 0, room);
        assert!(matches!(state(&card), Back::No));
        card.fetch_back(much, 0, room);
        assert!(matches!(state(&card), Back::Wanted(_)));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    #[test]
    fn textures_on_their_way_back_stop_when_the_room_runs_out() {
        const MIB: u64 = 1 << 20;
        let (room, much) = (8 << 30, OUTSIDE + 16 * MIB);
        let with = |free: u64, beside: bool| ForBack::of(room - free, room, beside, true);
        let moving = Back::Moving(Instant::now(), much);
        // 512 MiB are enough, but not where new heaps would lie beside the card by then.
        assert_eq!((with(512 * MIB, false), with(512 * MIB, true)), (ForBack { begin: true, go_on: true }, ForBack { begin: false, go_on: false }));
        assert!(matches!(back_step(Back::No, 0, much, with(512 * MIB, false), true), Some((Back::Wanted(_), 0))));
        assert!(matches!(back_step(Back::No, 0, much, with(512 * MIB, true), true), Some((Back::No, 0))));
        // Those under way go on with less than it takes to begin, and stop when there is none for a heap.
        assert!(back_step(moving, 0, much, with(100 * MIB, false), true).is_none());
        let stopped = back_step(moving, 0, much, with(HEAP[1] - 1, false), true);
        assert!(matches!(stopped, Some((Back::No, 0))));
        // They are wanted again as soon as there is room.
        assert!(matches!(back_step(Back::No, 0, much, with(2048 * MIB, true), true), Some((Back::Wanted(_), 0))));
        assert!(back_step(moving, 0, much, ForBack::of(room, room, true, false), true).is_none(), "asked never to stop");
    }

    /// Nothing is decided otherwise than before where the later return is not asked for, whatever was seen meanwhile.
    #[test]
    fn textures_come_back_as_before_unless_they_are_to_do_so_later() {
        const MIB: u64 = 1 << 20;
        // (The decision as it was, line for line, before there was a word about that.)
        fn before(now: Back, stayed: u64, outside: u64, has: ForBack) -> Option<(Back, u64)> {
            let wanted = outside >= stayed + OUTSIDE && has.begin;
            Some(match now {
                Back::No if wanted => (Back::Wanted(Instant::now()), stayed),
                Back::No => (Back::No, stayed.min(outside)),
                Back::Wanted(_) if !wanted => (Back::No, stayed),
                Back::Wanted(since) if since.elapsed() >= STEADY => (Back::Moving(Instant::now(), outside), stayed),
                Back::Moving(..) if !has.go_on => (Back::No, stayed),
                Back::Over(at, _) if at.elapsed() >= STEADY => (Back::No, outside),
                _ => return None,
            })
        }
        let what = |next: Option<(Back, u64)>| next.map(|(back, left)| (std::mem::discriminant(&back), left));
        let now = Instant::now();
        let (room, long_ago) = (8192 * MIB, now.checked_sub(STEADY + REST).unwrap());
        let (mut looked, mut later) = (0, 0);
        for was_full in [false, true] {
            for ended in [None, Some(now), Some(long_ago)] {
                for back in [Back::No, Back::Wanted(now), Back::Wanted(long_ago), Back::Moving(long_ago, 900 * MIB), Back::Over(now, 900 * MIB), Back::Over(long_ago, 900 * MIB)] {
                    for (stayed, outside) in [(0, 0), (0, OUTSIDE - 1), (0, OUTSIDE), (0, 900 * MIB), (800 * MIB, 900 * MIB), (900 * MIB, 100 * MIB)] {
                        for used in [0, room - ROOM, room - ROOM + 1, room] {
                            for (begin, go_on) in [(false, false), (false, true), (true, false), (true, true)] {
                                let has = ForBack { begin, go_on };
                                let decided = |calm: bool| what(back_step(back, stayed, outside, has, MayBack { calm, was_full, ended }.look(used, room)));
                                let was = what(before(back, stayed, outside, has));
                                assert_eq!(decided(false), was, "{was_full} {ended:?} {stayed} {outside} {used} {has:?}");
                                later += u32::from(decided(true) != was);
                                looked += 1;
                            }
                        }
                    }
                }
            }
        }
        const { assert!(!LATER_BY_ITSELF, "whoever turns it on has driven with it on a card that is too full") };
        // (With it so many are: else the rows would say nothing.)
        assert_eq!((looked, later), (3456, 216));
    }

    /// Asked to come back later, they do so after the card was full, and not again so soon.
    #[test]
    fn textures_come_back_later_where_that_is_asked_for() {
        let room = 8192 << 20;
        let mut may = MayBack { calm: true, ..MayBack::default() };
        assert!(!may.look(0, room), "the card was not full yet");
        assert!(!may.look(room - ROOM, room) && may.look(room - ROOM + 1, room), "full: less than what it takes to begin is left");
        assert!(may.look(0, room), "it stays so until they begin");
        (may.was_full, may.ended) = (false, Some(Instant::now()));
        assert!(!may.look(0, room) && !may.look(room, room), "full again, but too soon");
        may.ended = Instant::now().checked_sub(APART);
        assert!(may.look(0, room));
        may.was_full = false;
        assert!(!may.look(0, room), "long ago, but not full since");
    }

    /// What that goes by is kept as the card goes through it: that it was full, that they began, that they stopped for want of room, that all did.
    #[test]
    fn a_card_keeps_in_mind_when_its_textures_may_come_back() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        lock(&card.may_back).calm = true;
        let (much, room, long_ago) = (900 << 20, 8 << 30, Instant::now().checked_sub(STEADY).unwrap());
        let goes = |outside: u64, used: u64| {
            card.fetch_back(outside, used, room);
            lock(&card.back).0
        };
        assert!(matches!(goes(much, 0), Back::No), "the card was not full yet");
        goes(much, room);
        assert!(matches!(goes(much, 0), Back::Wanted(_)));
        lock(&card.back).0 = Back::Wanted(long_ago);
        assert!(matches!(goes(much, 0), Back::Moving(..)) && !lock(&card.may_back).was_full, "they began");
        assert!(matches!(goes(much, room), Back::No));
        assert!(matches!(goes(much, 0), Back::Wanted(_)), "what stopped for want of room may begin again");
        lock(&card.back).0 = Back::Moving(long_ago, much);
        assert!(matches!(goes(much, room - HEAP[1]), Back::Moving(..)) && lock(&card.may_back).was_full, "the move itself has the card look full");
        lock(&card.back).0 = Back::Over(long_ago, much);
        assert!(matches!(goes(much, 0), Back::No) && lock(&card.may_back).ended == Some(long_ago), "all did, and since when is kept");
        let since = |ago: Duration| lock(&card.may_back).ended = Some(Instant::now().checked_sub(ago).expect("the PC runs for longer"));
        since(APART);
        assert!(matches!(goes(2 * much, 0), Back::No), "long ago, and more is outside, but the card was not full since");
        since(Duration::ZERO);
        goes(2 * much, room);
        assert!(matches!(goes(2 * much, 0), Back::No), "full, but too soon");
        since(APART);
        assert!(matches!(goes(2 * much, 0), Back::Wanted(_)));
    }

    #[test]
    fn nothing_waits_for_a_later_frame_for_long() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut new = NewTextures { limit: NEW_TEXTURE_BUDGET, ..NewTextures::default() };
        new.turn(1, start);
        new.spent = NEW_TEXTURE_BUDGET;
        new.holds(start, true, true);
        assert!(new.full() && !new.relieve(at(99), false) && new.full(), "a burst is spread");
        // What goes meanwhile does not end it, as long as something is left.
        new.holds(at(50), false, true);
        assert!(new.relieve(at(100), false) && !new.full());
        new.spent = NEW_TEXTURE_BUDGET * RELIEF_TIMES;
        assert!(new.full(), "more than a frame's share, but not all there is");
        // Who waits for room for rows lifts that too, and for a moment after.
        assert!(!new.relieve(at(101), true) && !new.full());
        new.spent = NEW_TEXTURE_BUDGET / 2;
        assert!(!new.relieve(at(600), false) && new.lifted.is_some());
        new.relieve(at(601), false);
        assert!(new.lifted.is_none() && new.relief.is_none(), "frames needed no more than their share for half a second");
        new.spent = NEW_TEXTURE_BUDGET;
        assert!(new.full());
        new.holds(at(700), true, true);
        new.holds(at(701), false, false);
        assert!(!new.relieve(at(900), false), "nothing is left that waits");
    }

    /// Who drives fast, with the figures of a player's log: 2,900 textures a second of 45 us each, and frames of 44 ms.
    #[test]
    fn a_stream_that_goes_on_is_not_held_back() {
        const EACH: Duration = Duration::from_micros(45);
        let drive = |relieves: bool| {
            let start = Instant::now();
            let (mut new, mut queue, mut most) = (NewTextures { limit: NEW_TEXTURE_BUDGET, ..NewTextures::default() }, 0u64, 0);
            for frame in 1..200u64 {
                let now = start + Duration::from_millis(44 * frame);
                queue += 2900 * 44 / 1000;
                if relieves {
                    new.relieve(now, false);
                }
                new.turn(frame, now);
                while queue > 0 && !new.full() {
                    (queue, new.spent) = (queue - 1, new.spent + EACH);
                }
                new.holds(now, queue > 0, queue > 0);
                most = most.max(queue);
            }
            (queue, most)
        };
        let (left, _) = drive(false);
        assert!(left > 5_000, "{left}");
        let (left, most) = drive(true);
        assert!(left == 0 && most < 200, "{left} {most}");
    }

    #[test]
    fn new_texture_budget_preserves_order_and_lets_urgent_work_through() {
        let gpu = Gpu::software();
        let card = Card::new(&gpu.device).unwrap();
        let key = described(3, 64, 64, 1, 1, 28);
        let layout = tiles::layout(&key).unwrap();
        let texture = || Tex::new(&card, &key, &layout, 0);
        let chunk = card.room(16, true).unwrap().0;
        let send = |handle, into, fills| {
            let uploads = if fills {
                vec![Upload {
                    chunk: chunk.clone(),
                    parts: Vec::new(),
                    bytes: 16,
                    blocks: Vec::new(),
                }]
            } else {
                Vec::new()
            };
            card.send(Job {
                handle,
                into,
                uploads,
                kept: None,
                since: Instant::now(),
            });
        };
        let (first, later, hit, next) = (texture(), texture(), texture(), texture());
        assert!(hit.there().is_some() && later.there().is_some());
        send(1, first.clone(), true);
        send(1, later, false);
        send(2, hit, false);
        send(3, next.clone(), true);
        let mut worker = Worker::default();
        worker
            .new_textures
            .turn(super::super::frames::now(), Instant::now() + NAP);
        worker.new_textures.spent = NEW_TEXTURE_BUDGET;
        // Turning the budget off exercises the old unrestricted selection with the same test.
        let budget = new_texture_budget().map(|_| NEW_TEXTURE_BUDGET);
        worker.turn_with_budget(&card, &mut |_| {}, budget);
        assert!(worker.deferred);
        assert_eq!(
            card.jobs
                .lock()
                .rest
                .iter()
                .map(|j| j.handle)
                .collect::<Vec<_>>(),
            [1, 1, 3]
        );
        assert_eq!(first.bytes(), 0);
        assert!(card.first(|handle| handle == 1));
        worker.turn_with_budget(&card, &mut |_| {}, budget);
        assert!(first.bytes() > 0);
        assert_eq!(next.bytes(), 0);

        // A stopped frame also gives the worker another turn without a signal.
        worker.new_textures.since = Some(Instant::now() - NAP);
        worker.turn_with_budget(&card, &mut |_| {}, budget);
        assert!(next.bytes() > 0);
    }

    /// Lists that go before finer levels: nothing is lost or done twice, every handle's jobs keep their order, one that shows another's texture stays
    /// behind what fills it, and what is left keeps its order.
    #[test]
    fn what_goes_ahead_never_overtakes_what_it_needs() {
        let Some(gpu) = Gpu::get() else { return };
        let key = described(3, 64, 64, 1, 1, 28);
        let layout = tiles::layout(&key).unwrap();
        let mut lists = 0;
        for (seed, on) in (1..80u64).flat_map(|seed| [(seed, false), (seed, true)]) {
            let mut card = Card::new(&gpu.device).unwrap();
            Arc::get_mut(&mut card).unwrap().goes_ahead = on;
            let chunk = card.room(16, true).unwrap().0;
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut dice = |n: u64| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (state >> 33) % n
            };
            // (As the books send them: a hit only of a texture that some job before it fills, and none is filled twice.)
            let mut filled: Vec<Arc<Tex>> = Vec::new();
            let mut sent = Vec::new();
            for n in 0..60u32 {
                let (handle, kind) = (dice(30), dice(4));
                let hit = kind == 0 && !filled.is_empty();
                let into = if hit { filled[dice(filled.len() as u64) as usize].clone() } else { Tex::new(&card, &key, &layout, 0) };
                let uploads = if hit { Vec::new() } else { vec![Upload { chunk: chunk.clone(), parts: vec![(n, Default::default())], bytes: (1 + dice(12)) << 20, blocks: Vec::new() }] };
                let kept = (!hit && kind > 1).then(|| (into.clone(), Vec::new()));
                if !hit {
                    filled.push(into.clone());
                }
                // (The number of a job is the moment it began.)
                let since = Instant::now() + Duration::from_secs(n.into());
                sent.push((handle, Arc::as_ptr(&into), hit, kept.is_none(), since));
                card.send(Job { handle, into, uploads, kept, since });
            }
            let of = |j: &Job| sent.iter().position(|s| s.4 == j.since).unwrap();
            let mut order = Vec::new();
            while !card.jobs.lock().none() {
                let list = card.ahead(&mut card.jobs.lock().rest);
                assert!(on || list.is_empty());
                lists += usize::from(!list.is_empty());
                assert!(list.iter().all(|j| sent[of(j)].3), "seed {seed}: finer levels go ahead");
                assert!(list.iter().map(Job::bytes).sum::<u64>() < AT_ONCE + (13 << 20));
                order.extend(list.iter().map(of));
                assert!(card.jobs.lock().rest.iter().map(of).is_sorted(), "seed {seed}");
                order.extend(card.next(&mut card.jobs.lock().rest).iter().map(of));
                assert!(card.jobs.lock().rest.iter().map(of).is_sorted(), "seed {seed}");
            }
            let mut place = vec![usize::MAX; sent.len()];
            for (at, &n) in order.iter().enumerate() {
                assert_eq!(std::mem::replace(&mut place[n], at), usize::MAX, "seed {seed}: twice");
            }
            assert_eq!(order.len(), sent.len(), "seed {seed}");
            for (n, job) in sent.iter().enumerate() {
                for (before, other) in sent[..n].iter().enumerate() {
                    let needs = other.0 == job.0 || job.2 && !other.2 && other.1 == job.1;
                    assert!(!needs || place[before] < place[n], "seed {seed}: {n} overtook {before}");
                }
            }
        }
        assert!(lists > 50, "{lists} lists");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// A card whose lists are watched, with barriers in them or not.
    fn watched_card(gpu: &Gpu, barriers: bool) -> (Arc<Card>, Worker) {
        let mut card = Card::new(&gpu.device).expect("a card");
        Arc::get_mut(&mut card).expect("ours alone").barriers = barriers;
        let idle = (0..8).map(|_| {
            let (a, l) = card.list().expect("a list");
            super::super::testgpu::watched(&l);
            // SAFETY: an open list of our own.
            unsafe { l.Close() }.expect("closed");
            (a, l)
        });
        let worker = Worker { idle: idle.collect(), ..Worker::default() };
        super::super::testgpu::calls();
        (card, worker)
    }

    /// A job for a texture of all levels from `first` on: those that `old` has out of it, the others painted.
    fn job_on(card: &Arc<Card>, handle: u64, k: &Key, l: &Layout, tiled: &[u8], first: u32, old: Option<&Arc<Tex>>) -> Job {
        let read = Read { bytes: tiled, offset: 0, image: l, shift: 0 };
        let into = Tex::new(card, k, l, first);
        let last = old.map_or(l.desc.mips, |old| old.held);
        let upload = card.lay(&into, &read, &read.pieces((first, last)).0).expect("room").0;
        let kept = old.map(|old| (old.clone(), (last..l.desc.mips).flat_map(|m| (0..tiles::slices(l)).map(move |s| (m, s))).filter_map(|(m, s)| Card::common(old, &into, m, s)).collect()));
        Job { handle, into, uploads: vec![upload], kept, since: Instant::now() }
    }

    /// Each of three textures takes levels from the one before, all asked for at once, and a fourth takes some from one that is there already. With barriers
    /// they are in one list, call for call as ever; without, there is no barrier in any, and what builds on a texture is in a list after the one that fills it:
    /// no list more than that. The bytes are right both ways.
    #[test]
    fn without_barriers_what_builds_on_a_texture_is_in_a_list_after_it() {
        let Some(gpu) = Gpu::get() else { return };
        let k = described(3, 512, 512, 1, 10, 98);
        let l = tiles::layout(&k).expect("a layout");
        assert_eq!(l.desc.mips, 10);
        let (tiled, painted) = painted(&l, 41);
        // (Parts of rows, and of an older texture: of the first 6, then 2 from the rows each.)
        let t = |n: usize| "T".repeat(n);
        for (barriers, want) in [(true, format!("{}|{}|{}|{}.", t(6), t(10), t(8), t(10))), (false, format!("{}.{}.{}.", t(6 + 10), t(8), t(10)))] {
            let (card, mut worker) = watched_card(&gpu, barriers);
            let there = job_on(&card, 1, &k, &l, &tiled, 4, None);
            let old = there.into.clone();
            card.send(there);
            assert_eq!(settle(&card, &mut worker), [1]);
            assert_eq!(super::super::testgpu::calls(), t(6) + ".");
            let a = job_on(&card, 2, &k, &l, &tiled, 4, None);
            let apart = job_on(&card, 3, &k, &l, &tiled, 0, Some(&old));
            let b = job_on(&card, 4, &k, &l, &tiled, 2, Some(&a.into));
            let c = job_on(&card, 5, &k, &l, &tiled, 0, Some(&b.into));
            let all: Vec<_> = [&a, &apart, &b, &c].map(|j| j.into.clone()).into();
            [a, apart, b, c].into_iter().for_each(|j| card.send(j));
            assert_eq!(settle(&card, &mut worker), [2, 3, 4, 5]);
            assert_eq!(super::super::testgpu::calls(), want, "barriers: {barriers}");
            // (Each list was handed in by a call of its own, which is counted there.)
            let sent = [&card.counts.lists, &card.counts.cut].map(|n| n.load(Relaxed));
            assert_eq!(sent, if barriers { [1 + 1, 0] } else { [1 + 3, 2] });
            assert_eq!(card.line().contains("2 cut short"), !barriers);
            for t in &all {
                for level in 0..l.desc.mips {
                    assert_eq!(card.read(t, &l, level).as_ref(), (level >= t.held).then(|| &painted[&(level, 0)]), "level {level} of the one from {}", t.held);
                }
            }
            // (Those asked for the levels they do not have are the four and the two of two of them.)
            assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 4 + 2), "{:?}", lock(&card.failures));
        }
    }

    /// A texture is copied out while the list that fills it is still on its way: a list of its own, and what comes back out of that is as it was painted.
    #[test]
    fn without_barriers_a_snapshot_right_behind_its_texture_is_whole() {
        let Some(gpu) = Gpu::alone() else { return };
        let k = described(3, 256, 256, 1, 9, 98);
        let l = Arc::new(tiles::layout(&k).expect("a layout"));
        let (tiled, painted) = painted(&l, 43);
        for (barriers, want) in [(true, "TTTTTTTTT.|TTTTTTTTT.TTTTTTTTT."), (false, "TTTTTTTTT.TTTTTTTTT.TTTTTTTTT.")] {
            let (card, mut worker) = watched_card(&gpu, barriers);
            card.snapshot_set_limit(64 << 20);
            // SAFETY: a plain creation.
            let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
            let opens = Comes(gate.clone(), 1);
            // SAFETY: our queue and fence.
            unsafe { card.queue.Wait(&gate, 1) }.expect("a wait");
            let job = job_on(&card, 1, &k, &l, &tiled, 0, None);
            let t = job.into.clone();
            card.send(job);
            worker.turn(&card, &mut |_| {});
            let snap = card.capture_snapshot(&t, &l, &mut || false).expect("a snapshot");
            card.send_capture(Capture { name: Name { path: 1, index: 2, first: 0 }, key: k, tex: t.clone(), snap, held_bytes: t.bytes(), tick: 1 });
            let mut came = Vec::new();
            worker.turn(&card, &mut |d| came.push(d));
            assert_eq!((worker.flights.len(), came.len()), (2, 0), "both are on their way");
            drop(opens);
            while !worker.idle(&card) {
                worker.wait(&card);
                worker.turn(&card, &mut |d| came.push(d));
            }
            let snap = came.into_iter().find_map(|d| if let Done::Captured(c) = d { c.snap } else { None }).expect("the snapshot");
            let again = Tex::new(&card, &k, &l, 0);
            card.send(Job { handle: 2, into: again.clone(), uploads: card.restore(&again, &snap).expect("restored"), kept: None, since: Instant::now() });
            assert_eq!(settle(&card, &mut worker), [2]);
            assert_eq!(super::super::testgpu::calls(), want, "barriers: {barriers}");
            for level in 0..l.desc.mips {
                assert_eq!(card.read(&again, &l, level).as_ref(), Some(&painted[&(level, 0)]), "level {level}");
            }
            assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
        }
    }

    /// The second of two lists cannot be sent while the first is still on its way: that one's texture is there and whole, and only once it is, the other's is
    /// said to have failed, and so does the third's, which was to be built on it.
    #[test]
    fn without_barriers_a_list_that_fails_leaves_the_one_before_it_whole() {
        let Some(gpu) = Gpu::alone() else { return };
        let k = described(3, 512, 512, 1, 10, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 47);
        let (card, mut worker) = watched_card(&gpu, false);
        // (The last is taken first. One that is still open cannot be begun again.)
        let good = worker.idle.pop().expect("a list");
        worker.idle = vec![card.list().expect("an open list"), good];
        // SAFETY: a plain creation.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        let opens = Comes(gate.clone(), 1);
        // SAFETY: our queue and fence.
        unsafe { card.queue.Wait(&gate, 1) }.expect("a wait");
        let a = job_on(&card, 1, &k, &l, &tiled, 4, None);
        let b = job_on(&card, 2, &k, &l, &tiled, 2, Some(&a.into));
        let c = job_on(&card, 3, &k, &l, &tiled, 0, Some(&b.into));
        let all = [&a, &b, &c].map(|j| j.into.clone());
        [a, b, c].into_iter().for_each(|j| card.send(j));
        let opened = AtomicBool::new(false);
        let mut came = Vec::new();
        std::thread::scope(|s| {
            s.spawn(|| {
                let opens = opens;
                std::thread::sleep(Duration::from_millis(100));
                opened.store(true, Relaxed);
                drop(opens);
            });
            let mut done = |d| {
                assert!(opened.load(Relaxed), "said before the first list was through");
                came.push(match d {
                    Done::Filled(j) => (j.handle, !j.into.failed()),
                    Done::Failed(j) => (j.handle, false),
                    _ => (0, false),
                });
            };
            loop {
                worker.turn(&card, &mut done);
                if worker.idle(&card) {
                    break;
                }
                worker.wait(&card);
            }
        });
        assert_eq!(came, [(1, true), (2, false), (3, false)]);
        assert_eq!(all.each_ref().map(|t| t.failed()), [false, true, true]);
        for level in 4..l.desc.mips {
            assert_eq!(card.read(&all[0], &l, level).as_ref(), Some(&painted[&(level, 0)]), "level {level}");
        }
        assert_eq!(card.counts.failed.load(Relaxed), 1, "{:?}", lock(&card.failures));
        // (Of the open list's memory: that is ours to hear, not the next test's.)
        gpu.complaints();
    }

    /// A list was handed in and the signal behind it fails: the card may be at it, so its rows, its texture and the list itself stay for good, and the texture is
    /// said to have failed.
    #[test]
    fn what_a_list_names_stays_where_the_signal_behind_it_fails() {
        let Some(gpu) = Gpu::alone() else { return };
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (card, mut worker) = watched_card(&gpu, true);
        let job = job_on(&card, 1, &k, &l, &painted(&l, 53).0, 0, None);
        let (t, chunk) = (job.into.clone(), job.uploads[0].chunk.clone());
        let made = t.there().expect("a texture");
        let held = || [Arc::strong_count(&chunk), Arc::strong_count(&made)];
        let before = held();
        super::super::testgpu::next_signal_fails(&card.queue);
        card.send(job);
        let mut came = Vec::new();
        worker.turn(&card, &mut |d| came.push(matches!(d, Done::Failed(j) if j.handle == 1)));
        assert_eq!((came, t.failed(), worker.flights.len(), worker.idle.len()), (vec![true], true, 0, 7));
        // (The job's hold of its rows is gone: the one there is instead is the list's. And the texture has the list's as well.)
        assert_eq!(held(), [before[0], before[1] + 1]);
        assert_eq!(card.counts.failed.load(Relaxed), 1, "{:?}", lock(&card.failures));
    }

    /// Whatever is asked for: without barriers no list has what it fills itself as an older texture, none ends sooner than it has to, and every job goes once
    /// and in its turn. With them, lists are as long as ever.
    #[test]
    fn without_barriers_a_list_ends_only_before_what_builds_on_it() {
        let Some(gpu) = Gpu::get() else { return };
        let key = described(3, 64, 64, 1, 1, 28);
        let layout = tiles::layout(&key).unwrap();
        let mut early = 0;
        for (seed, barriers) in (1..60u64).flat_map(|seed| [(seed, false), (seed, true)]) {
            let mut card = Card::new(&gpu.device).unwrap();
            Arc::get_mut(&mut card).unwrap().barriers = barriers;
            let chunk = card.room(16, true).unwrap().0;
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut dice = |n: u64| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (state >> 33) % n
            };
            let mut filled: Vec<Arc<Tex>> = Vec::new();
            let mut want = Vec::new();
            for n in 0..400u64 {
                let one = |dice: &mut dyn FnMut(u64) -> u64| (!filled.is_empty()).then(|| filled[filled.len() - 1 - dice(filled.len().min(40) as u64) as usize].clone());
                // (One in eight shows a texture another fills: it copies nothing.)
                let (shown, old) = match dice(8) {
                    0 => (one(&mut dice), None),
                    1..4 => (None, one(&mut dice)),
                    _ => (None, None),
                };
                let copies = shown.is_none();
                let into = shown.unwrap_or_else(|| Tex::new(&card, &key, &layout, 0));
                let uploads = if copies && old.is_none() { vec![Upload { chunk: chunk.clone(), parts: Vec::new(), bytes: dice(2) << 20, blocks: Vec::new() }] } else { Vec::new() };
                if copies {
                    filled.push(into.clone());
                }
                want.push((n, copies.then(|| Arc::as_ptr(&into)), old.as_ref().map(Arc::as_ptr), uploads.iter().map(|u| u.bytes).sum::<u64>()));
                card.send(Job { handle: n, into, uploads, kept: old.map(|old| (old, Vec::new())), since: Instant::now() });
            }
            let mut at = 0;
            while !card.jobs.lock().none() {
                let list = card.next(&mut card.jobs.lock().rest);
                let mine = &want[at..at + list.len()];
                assert!(!mine.is_empty() && list.iter().zip(mine).all(|(j, w)| j.handle == w.0), "seed {seed}: in turn");
                let builds = |(n, w): (usize, &(u64, Option<*const Tex>, Option<*const Tex>, u64))| w.2.is_some() && want[at..at + n].iter().any(|f| f.1 == w.2);
                assert!(barriers || !mine.iter().enumerate().any(builds), "seed {seed}: a list builds on itself");
                let full = mine.len() == MANY || mine.iter().map(|w| w.3).sum::<u64>() >= AT_ONCE;
                let next = want.get(at + mine.len());
                let has_to = next.is_none() || !barriers && next.is_some_and(|w| builds((mine.len(), w)));
                assert!(full || has_to, "seed {seed}: a list ended early at {}", at + mine.len());
                early += u32::from(!full && next.is_some());
                at += mine.len();
            }
            assert_eq!(at, want.len(), "seed {seed}");
        }
        assert!(early > 100, "{early} lists ended for it");
    }

    /// By itself only with AMD's own driver and with Intel's.
    #[test]
    fn the_files_lists_go_without_barriers_on_amds_cards_and_intels_alone() {
        use super::super::card::{Intel, Radeon, TEST_INTEL, TEST_RADEON, copy_barriers};
        let Some(gpu) = Gpu::get() else { return };
        let amds = [Radeon::Rdna2, Radeon::Rdna3, Radeon::Later].map(|kind| (Some(kind), None));
        let intels = [Intel::First, Intel::Second, Intel::Other].map(|kind| (None, Some(kind)));
        for (amd, intel) in [(None, None)].into_iter().chain(amds).chain(intels) {
            TEST_RADEON.set(amd);
            TEST_INTEL.set(intel);
            let (has, says) = (Card::new(&gpu.device).expect("a card").barriers, copy_barriers());
            TEST_RADEON.set(None);
            TEST_INTEL.set(None);
            // (Where the tests run with the switch, that says, in any of its words. And the card they run on may be one of these.)
            let by_itself = std::env::var_os("LEONIDA_COPY_QUEUE_BARRIER").is_none();
            let usual = copy_barriers() && amd.is_none() && intel.is_none();
            assert_eq!(has, if by_itself { usual } else { says }, "{amd:?}, {intel:?}");
        }
    }

    /// The worker sends such a list first, and then the finer levels in the same turn; a little that is before it is not worth a list.
    #[test]
    fn a_first_view_has_its_own_list_only_before_much() {
        let Some(gpu) = Gpu::get() else { return };
        // (A MiB each.)
        let key = described(3, 512, 512, 1, 1, 28);
        let layout = tiles::layout(&key).unwrap();
        for (on, finer, want) in [(true, 5u64, &[&[9][..], &[1, 2, 3, 4, 5]][..]), (true, 3, &[&[1, 2, 3, 9]]), (false, 5, &[&[1, 2, 3, 4, 5, 9]])] {
            let mut card = Card::new(&gpu.device).unwrap();
            Arc::get_mut(&mut card).unwrap().goes_ahead = on;
            let mut worker = Worker::default();
            let job = |handle, kept| {
                let into = Tex::new(&card, &key, &layout, 0);
                let uploads = vec![card.blank(&into, &layout, &[(0, 0)]).unwrap()];
                Job { handle, into, uploads, kept, since: Instant::now() }
            };
            let old = Tex::new(&card, &key, &layout, 0);
            (1..=finer).for_each(|n| card.send(job(n, Some((old.clone(), Vec::new())))));
            card.send(job(9, None));
            assert_eq!(settle(&card, &mut worker), want.concat());
            assert_eq!(card.counts.lists.load(Relaxed), want.len() as u64);
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Threads that need room at once never share a byte, and make no more buffers than there may be.
    #[test]
    fn room_for_rows_grows_for_many_threads_at_once() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).unwrap();
        let all: Vec<(Arc<Chunk>, u64)> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..8).map(|_| s.spawn(|| (0..10).map(|_| card.room(3 << 20, true).unwrap()).collect::<Vec<_>>())).collect();
            threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        let mut places: Vec<_> = all.iter().map(|(c, at)| (Arc::as_ptr(c), *at)).collect();
        places.sort_unstable();
        assert!(places.windows(2).all(|w| w[0].0 != w[1].0 || w[0].1 + (3 << 20) <= w[1].1));
        // (Five in each. The card has nothing to do, so there is no most.)
        assert_eq!(lock(&card.room).all.len(), 16);
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// While one plays something is always on its way, so what a rush of loading took has to go without a pause.
    #[test]
    fn buffers_of_a_rush_go_back_while_others_are_in_use() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("the card");
        let count = || lock(&card.room).all.len();
        let one = || card.room(CHUNK / 2, false).expect("room").0;
        let rush: Vec<_> = (0..12).map(|_| one()).collect();
        assert_eq!(count(), 6);
        // The rush is over: they stay for a while, in case there is another.
        drop(rush);
        Worker::tidy(&card);
        assert_eq!(count(), 6);
        let long_ago = || lock(&card.room).all.iter().for_each(|c| *lock(&c.taken) -= CHUNK_RESTS);
        long_ago();
        // Something goes on being loaded, and somebody holds one of the last.
        let held = lock(&card.room).all[4].clone();
        let busy = [one(), one(), one()];
        // (One at a time.)
        Worker::tidy(&card);
        assert_eq!(count(), 5);
        (0..5).for_each(|_| Worker::tidy(&card));
        assert!(count() == 3 && lock(&card.room).all.iter().any(|c| Arc::ptr_eq(c, &held)));
        drop((held, busy));
        lock(&card.room).now = None;
        long_ago();
        (0..3).for_each(|_| Worker::tidy(&card));
        assert_eq!(count(), CHUNKS_KEPT);
    }

    /// Of an sRGB texture and one without a kind of numbers, views of every kind its bits are read as.
    #[test]
    fn a_texture_shows_as_any_of_its_family() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        for (format, views, not) in [(99, vec![98, 99, 0], 71), (70, vec![71, 72], 0), (29, vec![28, 29, 30], 24)] {
            let k = described(3, 64, 64, 1, 7, format);
            let t = Tex::new(&card, &k, &tiles::layout(&k).expect("a layout"), 1);
            let made = t.there().expect("a texture");
            let heap: ID3D12DescriptorHeap = {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default() };
                // SAFETY: a plain creation.
                unsafe { gpu.device.CreateDescriptorHeap(&desc) }.expect("a heap")
            };
            let view = |f: u32| t.view(Some(&[f, 4, 0x1688, 0, 0, 7, 0, 0, 0, 0]));
            for f in views {
                let w = view(f).unwrap_or_else(|| panic!("{format} as {f}"));
                assert_eq!((w[4], w[5]), (0, 6));
                let desc = super::super::textures::as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&w);
                // SAFETY: a view of a live texture in a heap of ours.
                unsafe { gpu.device.CreateShaderResourceView(&made.resource, Some(&desc), heap.GetCPUDescriptorHandleForHeapStart()) };
            }
            assert!(view(not).is_none(), "{format} as {not}");
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn the_driver_says_once_how_large_a_texture_of_a_shape_is() {
        let sizes = Sizes::default();
        let d = D3D12_RESOURCE_DESC1 { Width: 256, Height: 128, DepthOrArraySize: 1, MipLevels: 7, Format: DXGI_FORMAT_BC7_UNORM, ..Default::default() };
        // A driver that has small steps for what is no wider than 256 texels.
        let ask = |d: &D3D12_RESOURCE_DESC1| {
            let little = d.Alignment == STEP[0] && d.Width <= 256;
            D3D12_RESOURCE_ALLOCATION_INFO { SizeInBytes: if little { 12 << 10 } else { d.Width << 10 }, Alignment: if little { STEP[0] } else { STEP[1] } }
        };
        let asked = || sizes.asked.load(Relaxed);
        for _ in 0..3 {
            let (kind, bytes, made) = sizes.of(&d, true, true, ask);
            assert_eq!((kind, bytes, made.Alignment, made.Width), (0, 12 << 10, STEP[0], 256));
        }
        assert_eq!(asked(), 1);
        // The same where small steps are out of the question, and one the driver has none for: other answers.
        for (width, small) in [(256, false), (512, true)] {
            let d = D3D12_RESOURCE_DESC1 { Width: width, ..d };
            for _ in 0..2 {
                let (kind, bytes, made) = sizes.of(&d, small, true, ask);
                assert_eq!((kind, bytes, made.Alignment), (1, width << 10, 0));
            }
        }
        assert_eq!(asked(), 3);
        // Another flag is another description, though it is looked up by the same: it is asked for, and takes the place. With the switch off all is asked.
        let other = D3D12_RESOURCE_DESC1 { Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, ..d };
        (0..2).for_each(|_| _ = sizes.of(&other, true, true, ask));
        assert_eq!(asked(), 4);
        (0..2).for_each(|_| _ = sizes.of(&d, true, false, ask));
        assert_eq!(asked(), 6);
        // No size at all is not kept.
        let none = D3D12_RESOURCE_DESC1 { Width: 9, ..d };
        for _ in 0..2 {
            assert_eq!(sizes.of(&none, false, true, |_| D3D12_RESOURCE_ALLOCATION_INFO { SizeInBytes: u64::MAX, Alignment: 0 }).1, u64::MAX);
        }
        assert_eq!(asked(), 8);
    }

    /// With `keep_heaps` enabled (Wine/vkd3d-proton), `tidy` neither queues compaction moves nor drops empty heaps,
    /// while freed texture stretches are still reclaimed and reused in-place.
    #[test]
    fn keep_heaps_skips_compaction_and_retains_empty_heaps_for_reuse() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(true, Relaxed);
        card.short.store(true, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 128, 128, 1, 8, 28);
        let l = tiles::layout(&k).expect("a layout");
        let mut all: Vec<Arc<Tex>> = (0..120).map(|_| Tex::new(&card, &k, &l, 0)).collect();
        for t in &all {
            assert!(t.there().is_some());
        }
        let (before_all, _) = card.memory();
        assert!(before_all >= 2 * HEAP[0], "expected multiple small heaps, got {}", card.line());
        // Drop most textures so at least one heap becomes empty or eligible for compaction.
        all.truncate(10);
        let mut moved = 0;
        for _ in 0..4 {
            worker.tidied = None;
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
        }
        let (after_all, after_free) = card.memory();
        assert_eq!(moved, 0, "keep_heaps must not compact/move textures: {}", card.line());
        assert_eq!(card.counts.emptied.load(Relaxed), 0, "keep_heaps must not empty heaps: {}", card.line());
        assert_eq!(after_all, before_all, "keep_heaps must retain allocated heaps: {}", card.line());
        assert!(after_free > 0, "freed stretches must return to heap free lists: {}", card.line());
        // Re-allocating textures reuses existing heap stretches without growing total heap bytes.
        let reused: Vec<Arc<Tex>> = (0..60).map(|_| Tex::new(&card, &k, &l, 0)).collect();
        for t in &reused {
            assert!(t.there().is_some());
        }
        assert_eq!(card.memory().0, before_all, "reused allocations should fit in retained heaps: {}", card.line());
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// Eight threads that need room at once make as many heaps as that takes and no more, and get different places.
    #[test]
    fn who_finds_no_room_waits_for_the_heap_that_is_being_made() {
        let Some(gpu) = Gpu::get() else { return };
        for later in [true, false] {
            let card = Card::new(&gpu.device).expect("a card");
            card.keep_heaps.store(false, Relaxed);
            card.heaps_later.store(later, Relaxed);
            let bytes = 2 << 20;
            let mut places: Vec<Place> = std::thread::scope(|s| {
                let one = || (0..16).map(|_| card.take(1, bytes, &Weak::new(), None).expect("a heap").expect("a place").1).collect::<Vec<_>>();
                let all: Vec<_> = (0..8).map(|_| s.spawn(one)).collect();
                all.into_iter().flat_map(|t| t.join().expect("a thread")).collect()
            });
            let heaps = (8 * 16 * bytes).div_ceil(HEAP[1]);
            // (Counted first: what the message says takes the same lock.)
            let there = lock(&card.heaps)[1].iter().flatten().count() as u64;
            assert_eq!(there, heaps, "{}", card.line());
            places.sort_by_key(|p| (p.heap, p.at));
            assert!(places.windows(2).all(|p| (p[0].heap, p[0].at) != (p[1].heap, p[1].at)));
            assert_eq!(*lock(&card.asked), if later { heaps } else { 0 }, "heaps that had their memory later");
            assert!(places.iter().all(|p| (p.ready > 0) == later));
            places.into_iter().for_each(|p| card.give(p));
            assert_eq!(gpu.complaints(), Vec::<String>::new());
        }
    }

    /// Under Wine heaps are made as before.
    #[test]
    fn heaps_that_stay_have_their_memory_at_once() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(true, Relaxed);
        let place = card.take(1, 1 << 20, &Weak::new(), None).expect("a heap").expect("a place").1;
        assert_eq!((place.ready, *lock(&card.asked)), (0, 0));
    }

    /// Of all the heaps a list names it waits for the last one, wherever that stands in the row; of what moves, for either side.
    #[test]
    fn a_list_waits_for_the_last_of_its_heaps() {
        let at = |ready| Place { kind: 1, heap: 0, at: 0, bytes: 1, ready };
        let [none, first, last] = [0, 3, 7].map(at);
        for all in [[&last, &first, &none], [&none, &first, &last], [&first, &last, &none]] {
            assert_eq!(last_ready(all), 7);
        }
        assert_eq!((last_ready([]), last_ready([&none, &none])), (0, 0));
        assert_eq!([moves_ready([(&first, &last), (&none, &none)]), moves_ready([(&last, &none), (&none, &first)]), moves_ready([])], [7, 7, 0]);
    }

    /// Windows' memory for a heap comes when this goes: also where a test fails, or the card would wait for good.
    struct Comes(ID3D12Fence, u64);

    impl Drop for Comes {
        fn drop(&mut self) {
            // SAFETY: a fence that lives as long as this does.
            let _ = unsafe { self.0.Signal(self.1) };
        }
    }

    /// As if Windows were still looking for the memory of the heap a place is in.
    fn held_up(card: &Card, place: Place) -> Comes {
        let mut asked = lock(&card.asked);
        *asked += 1;
        lock(&card.heaps)[place.kind][place.heap].as_mut().expect("its heap").ready = *asked;
        Comes(card.resident.clone(), *asked)
    }

    /// `f` sends a list that names something in the last heap there is, and maybe in others: as if Windows had come with none of them yet, then with all but
    /// that one, it is not sent.
    fn waits_for_the_last<T>(card: &Card, what: &str, f: impl FnOnce() -> T) -> T {
        let (last, lists, came) = (*lock(&card.asked), card.counts.lists.load(Relaxed), AtomicBool::new(false));
        // (What Windows still has to say it says before that.)
        all_came(card);
        let late = Comes(card.resident.clone(), last);
        // SAFETY: a fence of the card's, which goes back for this.
        let comes = |value| unsafe { card.resident.Signal(value) }.expect("a value");
        comes(0);
        std::thread::scope(|s| {
            s.spawn(|| {
                let late = late;
                for (value, how) in [(0, "before any memory was there"), (last - 1, "before the last heap's memory was there")] {
                    comes(value);
                    std::thread::sleep(Duration::from_millis(60));
                    assert_eq!(card.counts.lists.load(Relaxed), lists, "{what}: sent {how}");
                }
                came.store(true, Relaxed);
                drop(late);
            });
            let done = f();
            assert!(came.load(Relaxed), "{what}");
            done
        })
    }

    /// Whatever sends a list: one that fills from an older texture, one that moves a texture, one that copies a texture out, and one that reads.
    #[test]
    fn every_kind_of_list_waits_for_each_heap_it_names() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        card.snapshot_set_limit(64 << 20);
        let mut worker = Worker::default();
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = Arc::new(tiles::layout(&k).expect("a layout"));
        let (tiled, painted) = painted(&l, 5);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let send = |t: &Arc<Tex>, kept: Option<&Arc<Tex>>| {
            let all = read.pieces((0, l.desc.mips)).0;
            let kept = kept.map(|old| (old.clone(), all.iter().filter_map(|&(level, slice)| Card::common(old, t, level, slice)).collect::<Vec<_>>()));
            let uploads = if kept.is_none() { vec![card.lay(t, &read, &all).expect("room").0] } else { Vec::new() };
            card.send(Job { handle: 1, into: t.clone(), uploads, kept, since: Instant::now() });
        };
        let new = || Tex::new(&card, &k, &l, 0);
        let place = |t: &Arc<Tex>| t.there().expect("a place").place;
        let one = new();
        send(&one, None);
        settle(&card, &mut worker);
        // Another in a heap of its own: nothing new finds room in the first one.
        let closes = |closing: Option<Instant>| lock(&card.heaps)[1][0].as_mut().expect("the heap").closing = closing;
        closes(Some(Instant::now()));
        let two = new();
        assert_eq!([place(&one), place(&two)].map(|p| (p.heap, p.ready)), [(0, 1), (1, 2)]);
        send(&two, Some(&one));
        waits_for_the_last(&card, "a new texture's heap", || settle(&card, &mut worker));
        closes(None);
        let three = new();
        assert_eq!(place(&three).heap, 0);
        send(&three, Some(&two));
        waits_for_the_last(&card, "an older texture's heap", || settle(&card, &mut worker));
        closes(Some(Instant::now()));
        lock(&card.moves).push_back((Arc::downgrade(&one), Moves::Away(None)));
        waits_for_the_last(&card, "the heap a texture moves to", || settle(&card, &mut worker));
        assert_eq!(place(&one).heap, 1);
        closes(None);
        lock(&card.heaps)[1][1].as_mut().expect("the heap").closing = Some(Instant::now());
        lock(&card.moves).push_back((Arc::downgrade(&one), Moves::Away(None)));
        waits_for_the_last(&card, "the heap a texture moves from", || settle(&card, &mut worker));
        assert_eq!(place(&one).heap, 0);
        let snap = card.capture_snapshot(&two, &l, &mut || false).expect("room for a copy");
        card.send_capture(Capture { name: Name { path: 1, index: 0, first: 0 }, key: k, tex: two.clone(), snap, held_bytes: 0, tick: 0 });
        waits_for_the_last(&card, "a texture that is copied out", || settle(&card, &mut worker));
        let bytes = waits_for_the_last(&card, "a texture that is read", || card.read(&two, &l, 0));
        assert_eq!(bytes.expect("read"), painted[&(0, 0)]);
        for t in [&one, &three] {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// A heap whose memory is not there yet: what is to be written into it waits, and it does not go back before; then the texture is as painted.
    #[test]
    fn a_list_waits_for_the_memory_it_writes_to() {
        // (Alone: what Windows says of the memory in use is the whole program's.)
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 7);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let send = |n: u64| {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            t
        };
        let first = send(1);
        settle(&card, &mut worker);
        let place = first.there().expect("a place").place;
        let used = card.budget().map(|(_, used)| used);
        let late = held_up(&card, place);
        // (Windows has counted it since it was asked for the memory: once is enough.)
        assert!(card.budget().map(|(_, used)| used) < used.map(|used| used + HEAP[place.kind] / 2), "it is counted twice until then");
        // It does not go back, though it says that nobody has anything of it.
        let goes = |empty| lock(&card.heaps)[place.kind][place.heap].as_mut().expect("its heap").empty = empty;
        goes(Instant::now().checked_sub(2 * KEPT));
        Worker::tidy(&card);
        assert!(lock(&card.heaps)[place.kind][place.heap].is_some(), "it went back too early");
        goes(None);
        let second = send(2);
        // (The first may have waited too: on a card its heap was new.)
        let (waits, stood) = (card.counts.memory_waits.load(Relaxed), slow::sums()[On::Making as usize]);
        let (lists, came) = (card.counts.lists.load(Relaxed), AtomicBool::new(false));
        std::thread::scope(|s| {
            s.spawn(|| {
                let late = late;
                std::thread::sleep(Duration::from_millis(200));
                assert_eq!(card.counts.lists.load(Relaxed), lists, "it was sent before its memory was there");
                assert!(card.busy(), "what waits to be sent will give its room back");
                came.store(true, Relaxed);
                drop(late);
            });
            assert_eq!(settle(&card, &mut worker), [2]);
            assert!(came.load(Relaxed));
        });
        assert_eq!((second.there().expect("a place").place.heap, card.counts.memory_waits.load(Relaxed)), (place.heap, waits + 1));
        let (all, most) = (card.counts.memory_waited.load(Relaxed), card.counts.memory_waited_most.load(Relaxed));
        assert!(all >= most && (100_000..10_000_000).contains(&most), "it stood for 200 ms: {most} us of {all}");
        assert!(slow::sums()[On::Making as usize] - stood >= 100_000_000, "a long frame is not laid on Windows for it");
        assert!(card.line().contains("lists waited") && card.counts.memory_waited_most.load(Relaxed) == 0, "the longest since the last line");
        for t in [&first, &second] {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// Keeps what is said on this thread.
    #[derive(Default)]
    struct Heard(Mutex<Vec<String>>);

    impl tracing::Subscriber for Heard {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Text(String);
            impl tracing::field::Visit for Text {
                fn record_debug(&mut self, _: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                    self.0 += &format!("{value:?}");
                }
            }
            let mut text = Text(String::new());
            event.record(&mut text);
            lock(&self.0).push(text.0);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    impl Heard {
        /// Of a heap's memory.
        fn all(&self) -> Vec<String> {
            lock(&self.0).iter().filter(|said| said.contains("a heap's memory")).cloned().collect()
        }

        /// Until something was said of it; not for ever.
        fn once(&self) -> Vec<String> {
            let began = Instant::now();
            while self.all().is_empty() && began.elapsed() < 2 * LONG + Duration::from_secs(4) {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.all()
        }
    }

    /// Until a list waits for a heap's memory; not for ever. (A thread may begin late where there is much to do.)
    fn stands(card: &Card) {
        let began = Instant::now();
        while !card.held_back.load(Relaxed) && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The thread that copies waits for a heap's memory without a limit, and its sums are written behind that. So a long wait is told of while it lasts, and once more when it is over;
    /// of a short one nothing is said.
    #[test]
    fn a_long_wait_for_a_heaps_memory_is_told_of_while_it_lasts() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, _) = painted(&l, 7);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let send = |n: u64| {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            t
        };
        let first = send(1);
        settle(&card, &mut worker);
        let place = first.there().expect("a place").place;
        let heard = Arc::new(Heard::default());
        // What a list does that fills some, where another job only waits for one of them.
        let job = |uploads: Vec<Upload>| Job { handle: 9, into: first.clone(), uploads, kept: None, since: Instant::now() };
        let rows = || vec![card.lay(&first, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0];
        let (one, both) = (filling(&[job(rows())]), filling(&[job(Vec::new()), job(rows())]));
        assert!(one == both && one.starts_with("fills 1 textures with ") && one.ends_with(" KiB of rows, the first 256x256 in format 98"), "{one} | {both}");
        // (Each texture is kept to the end. The next one would take over the place of one that went, and that place has the number its heap had then.)
        // A short one.
        let waits = card.counts.memory_waits.load(Relaxed);
        let late = held_up(&card, place);
        let _second = send(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                let late = late;
                stands(&card);
                std::thread::sleep(Duration::from_millis(100));
                drop(late);
            });
            tracing::subscriber::with_default(heard.clone(), || settle(&card, &mut worker));
        });
        assert_eq!((heard.all(), card.counts.memory_waits.load(Relaxed) - waits, card.counts.memory_long.load(Relaxed)), (vec![], 1, 0), "it waited, and not for long");
        // A long one: the memory comes only once something was said.
        let late = held_up(&card, place);
        let (ready, lists) = (late.1, card.counts.lists.load(Relaxed));
        let _third = send(3);
        let while_it_lasts = std::thread::scope(|s| {
            let other = s.spawn(|| {
                let late = late;
                let said = heard.once();
                assert_eq!(card.counts.lists.load(Relaxed), lists, "it was sent before its memory was there");
                drop(late);
                said
            });
            tracing::subscriber::with_default(heard.clone(), || settle(&card, &mut worker));
            other.join().unwrap()
        });
        let all = heard.all();
        assert_eq!((while_it_lasts.len(), all.len()), (1, 2), "once while it lasts, and once when it is over: {all:?}");
        let me = std::thread::current();
        // SAFETY: a plain question.
        let begins = format!("PC renderer: thread {}, {} has waited ", unsafe { GetCurrentThreadId() }, me.name().unwrap_or("without a name"));
        // (A PC with much to do may wake a thread late, never early.)
        let seconds = |said: &str, before: &str| said.strip_prefix(before).and_then(|rest| rest.split_once(" s")?.0.parse::<f64>().ok()).unwrap_or_else(|| panic!("{said}"));
        let told = seconds(&all[0], &begins);
        assert!(told >= LONG.as_secs_f64() && all[0].contains(" for a list that fills 1 textures with ") && all[0].contains(" KiB of rows, the first 256x256 in format 98."), "{all:?}");
        assert!(all[0].contains(&format!(" It needs request {ready} to Windows, which has come to {} of {ready}; the card is through with {lists} of {lists} lists", ready - 1)), "{all:?}");
        assert!(seconds(&all[1], &format!("PC renderer: the wait for a heap's memory, request {ready}, is over after ")) >= told, "{all:?}");
        assert!(all[1].ends_with(" s: the memory came, and the list goes to the card"), "{all:?}");
        assert!(card.line().contains(", 1 of them 2 s or more"), "the sums have it, too: {}", card.line());
        // After many of them nobody hears of each, but the one that does not end is told of for ever.
        assert_eq!([0, LONG_TOLD - 1, LONG_TOLD, u64::MAX].map(told_from), [LONG, LONG, ENDLESS, ENDLESS]);
        card.counts.memory_long.store(LONG_TOLD, Relaxed);
        let (heard, late) = (Arc::new(Heard::default()), held_up(&card, place));
        let _fourth = send(4);
        std::thread::scope(|s| {
            s.spawn(|| {
                let late = late;
                stands(&card);
                std::thread::sleep(LONG + Duration::from_millis(50));
                drop(late);
            });
            tracing::subscriber::with_default(heard.clone(), || settle(&card, &mut worker));
        });
        assert_eq!((heard.all(), card.counts.memory_long.load(Relaxed)), (vec![], LONG_TOLD + 1), "one more of the many");
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// A card that is lost ends such a wait as well, for its fences say that all has come: that is not told of as memory that came. (In a process of its own, for the device is taken
    /// away.)
    #[test]
    fn a_long_wait_that_a_lost_card_ended_says_so() {
        const CHILD: &str = "LEONIDA_NATIVE_TEST_LOST_IN_A_WAIT";
        if std::env::var_os(CHILD).is_none() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "render::files_card::tests::a_long_wait_that_a_lost_card_ended_says_so", "--nocapture", "--test-threads=1"]);
            let ended = child.env(CHILD, "1").output().unwrap();
            let said = String::from_utf8_lossy(&ended.stdout);
            assert!(ended.status.success() && said.contains("said it all"), "{said} {}", String::from_utf8_lossy(&ended.stderr));
            return;
        }
        let Some(gpu) = Gpu::to_lose() else {
            println!("said it all");
            return;
        };
        let card = Card::new(&gpu.device).expect("a card");
        let heard = Arc::new(Heard::default());
        std::thread::scope(|s| {
            s.spawn(|| {
                heard.once();
                crate::render::testgpu::take_away(&gpu.device);
            });
            // (Nobody was asked for this one.)
            let _ = tracing::subscriber::with_default(heard.clone(), || card.until_it_comes(5, Duration::from_millis(50), &|| "is a test's".to_owned()));
        });
        let all = heard.all();
        assert!(all.len() == 2 && all[0].contains(" for a list that is a test's. It needs request 5 to Windows, which has come to 0 of 0; "), "{all:?}");
        assert!(all[1].contains("request 5, is over after ") && all[1].contains(" s: the card was lost") && all[1].ends_with(", and whether the memory came is not known"), "{all:?}");
        println!("said it all");
        // (Nothing of a device that is gone is given back in order.)
        std::process::exit(0);
    }

    /// Heaps of the larger kind, each as `(empty since, closing)`, whose memory is there.
    fn empty_heaps(card: &Card, of: &[(Option<Instant>, bool)]) {
        heaps_of(card, &of.iter().map(|&(empty, closing)| (HEAP[1], empty, closing)).collect::<Vec<_>>());
    }

    /// The same with their bytes.
    fn heaps_of(card: &Card, of: &[(u64, Option<Instant>, bool)]) {
        let heaps: Vec<_> = of
            .iter()
            .map(|&(bytes, empty, closing)| {
                let (heap, beside, ready, born) = card.new_heap(bytes, false).expect("a heap");
                let closing = closing.then(Instant::now);
                Some(Heap { heap, bytes, used: 0, stretches: Stretches::of(bytes), of: BTreeMap::new(), empty, closing, rests: None, beside, born, ready })
            })
            .collect();
        lock(&card.heaps)[1] = heaps;
        all_came(card);
    }

    /// Windows has come with the memory of every heap it was asked for.
    fn all_came(card: &Card) {
        let (asked, until) = (*lock(&card.asked), Instant::now() + Duration::from_secs(5));
        while card.came() < asked && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(card.came() >= asked, "no memory for a heap in five seconds");
    }

    /// Which of them are there, and whether they are to become empty.
    fn there(card: &Card) -> Vec<Option<bool>> {
        lock(&card.heaps)[1].iter().map(|h| h.as_ref().map(|h| h.closing.is_some())).collect()
    }

    #[test]
    fn a_full_card_keeps_one_empty_heap_for_a_moment() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        card.short.store(true, Relaxed);
        let now = Some(Instant::now());
        empty_heaps(&card, &[(now, true), (now, true)]);
        Worker::tidy(&card);
        assert_eq!(there(&card), [Some(false), None], "one stays and may be used again, the other goes");
        Worker::tidy(&card);
        assert_eq!(there(&card), [Some(false), None]);
        // What only moves together with others does not go into it, and gets no heap made; what is new does.
        assert!(card.take(1, 1 << 20, &Weak::new(), Some(Moves::Together)).expect("asked").is_none());
        let place = card.take(1, 1 << 20, &Weak::new(), None).expect("asked").expect("a place").1;
        assert_eq!((place.heap, lock(&card.heaps)[1].len()), (0, 2));
        // (While something is in it, it takes those too.)
        let beside = card.take(1, 1 << 20, &Weak::new(), Some(Moves::Together)).expect("asked").expect("a place").1;
        assert_eq!(beside.heap, 0);
        card.give(beside);
        card.give(place);
        // Nobody wanted it for long: it goes as well.
        lock(&card.heaps)[1][0].as_mut().expect("the heap").empty = Instant::now().checked_sub(2 * KEPT);
        Worker::tidy(&card);
        assert_eq!(there(&card), [None, None]);
        // One of a texture's own size does not stay, nor one beside the card: only a texture of that size would want it, and that one is no room on the card.
        heaps_of(&card, &[(12 * HEAP[1], now, false)]);
        Worker::tidy(&card);
        assert_eq!(there(&card), [None]);
        empty_heaps(&card, &[(now, false)]);
        lock(&card.heaps)[1][0].as_mut().expect("the heap").beside = true;
        Worker::tidy(&card);
        assert_eq!(there(&card), [None]);
        // Without that, and while all textures move into new heaps, none stays.
        empty_heaps(&card, &[(now, true)]);
        card.one_stays.store(false, Relaxed);
        Worker::tidy(&card);
        assert_eq!(there(&card), [None]);
        card.one_stays.store(true, Relaxed);
        empty_heaps(&card, &[(now, false)]);
        *lock(&card.back) = (Back::Moving(Instant::now(), 0), 0);
        Worker::tidy(&card);
        assert_eq!(there(&card), [None]);
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    #[test]
    fn a_card_that_is_all_but_full_has_its_heaps_go_sooner() {
        const GIB: u64 = 1 << 30;
        let room = 7 * GIB;
        assert_eq!([room - FULL, room - FULL + 1, room + GIB].map(|used| all_but_full(true, used, room)), [false, true, true]);
        assert!(!all_but_full(false, room + GIB, room), "a large card's heaps are wanted again");
        let of = |short, full, free: u64| closing_at_once(short, full, free * 100, 1000);
        assert_eq!([of(false, false, 9), of(true, false, 9), of(true, true, 2), of(true, true, 3)], [1, 3, 3, 6]);

        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        card.short.store(true, Relaxed);
        // Of eight heaps with one small texture each six are to become empty at a time, and three where the card is only short.
        for (full, most) in [(false, CLOSING[1]), (true, CLOSING[2])] {
            card.full.store(full, Relaxed);
            empty_heaps(&card, &[(None, false); 8]);
            let nobody = Weak::new();
            let places: Vec<_> = (0..8)
                .map(|n| {
                    // (Each in the next one: the others are closed meanwhile.)
                    lock(&card.heaps)[1].iter_mut().enumerate().for_each(|(i, h)| h.as_mut().expect("a heap").closing = (i != n).then(Instant::now));
                    card.take(1, 1 << 20, &nobody, None).expect("asked").expect("a place").1
                })
                .collect();
            lock(&card.heaps)[1].iter_mut().flatten().for_each(|h| h.closing = None);
            (0..10).for_each(|_| card.choose());
            assert_eq!(there(&card).iter().filter(|h| **h == Some(true)).count(), most, "full: {full}");
            lock(&card.moves).clear();
            places.into_iter().for_each(|p| card.give(p));
        }
        // The large ones go first, two at a time as ever.
        let now = Some(Instant::now());
        empty_heaps(&card, &[(now, true), (now, true), (now, true)]);
        card.one_stays.store(false, Relaxed);
        Worker::tidy(&card);
        assert_eq!(there(&card), [None, None, Some(true)]);
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    #[test]
    fn a_card_with_room_lets_go_of_what_was_chosen_and_keeps_the_rest_for_a_while() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let now = Some(Instant::now());
        empty_heaps(&card, &[(now, true), (now, false), (now, false)]);
        Worker::tidy(&card);
        assert_eq!(there(&card), [None, Some(false), Some(false)]);
    }

    /// The card is over what it may have, and its textures are to go beside it: not into the heap that has just become empty, or two heaps would hand
    /// each other their textures for good.
    #[test]
    fn what_goes_beside_the_card_does_not_go_into_the_empty_heap() {
        let _alone = lock(&ALONE_BESIDE);
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        card.short.store(true, Relaxed);
        empty_heaps(&card, &[(Some(Instant::now()), false)]);
        limit::set_beside(true);
        card.left.store(-1, Relaxed);
        let moved = card.take(1, 1 << 20, &Weak::new(), Some(Moves::Away(None))).expect("asked").expect("a place").1;
        // (One nobody has yet does: that costs the card nothing more.)
        let new = card.take(1, 1 << 20, &Weak::new(), None).expect("asked").expect("a place").1;
        // Room again: what comes back may.
        card.give(new);
        card.left.store(i64::MAX, Relaxed);
        let back = card.take(1, 1 << 20, &Weak::new(), Some(Moves::Away(None))).expect("asked").expect("a place").1;
        limit::set_beside(false);
        assert_eq!((moved.heap, new.heap, back.heap), (1, 0, 0));
        assert!(lock(&card.heaps)[1][1].as_ref().expect("a heap").beside);
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// The room in an empty heap is none that would let another one run empty.
    #[test]
    fn no_heap_is_chosen_for_the_room_there_is_in_an_empty_one() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        card.short.store(true, Relaxed);
        empty_heaps(&card, &[(Some(Instant::now()), false), (None, false), (None, false)]);
        // What is in the second would need some room to spare in the third, which has just as much: only with the first it seems enough.
        for (h, mib) in lock(&card.heaps)[1][1..].iter_mut().flatten().zip([6, 10]) {
            h.used = mib << 20;
            let at = h.stretches.take(h.used).expect("room");
            h.of.insert(at, Weak::new());
        }
        card.choose();
        assert_eq!(there(&card), [Some(false); 3]);
    }

    /// A texture that is too large for a heap of the usual size had one of its own, which is empty now: the others are chosen as without it.
    #[test]
    fn an_empty_heap_of_a_textures_own_size_does_not_count_when_one_is_chosen() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let usual = (HEAP[1], None, false);
        heaps_of(&card, &[(4 * HEAP[1], Some(Instant::now()), false), usual, usual, usual]);
        for (h, mib) in lock(&card.heaps)[1][1..].iter_mut().flatten().zip([3, 2, 4]) {
            h.used = mib << 20;
            let at = h.stretches.take(h.used).expect("room");
            h.of.insert(at, Weak::new());
        }
        card.choose();
        assert_eq!(there(&card), [Some(false), Some(false), Some(true), Some(false)]);
        // What is in it moves so that there are fewer heaps: not into a new one or an empty one.
        assert_eq!(lock(&card.moves).iter().map(|(_, why)| *why).collect::<Vec<_>>(), [Moves::Together]);
    }

    /// The card is over its limit, and textures go beside it: also while new ones come all the time its heaps go back to Windows, one after the other.
    #[test]
    fn over_its_limit_the_card_gives_its_heaps_back_while_textures_come() {
        let _alone = lock(&ALONE_BESIDE);
        let Some(gpu) = Gpu::alone() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 5);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut textures = Vec::new();
        let mut comes = |worker: &mut Worker| {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: textures.len() as u64, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            settle(&card, worker);
            textures.push(t);
        };
        while card.memory().0 < 4 * HEAP[1] {
            comes(&mut worker);
        }
        limit::set_beside(true);
        card.left.store(-1, Relaxed);
        card.short.store(true, Relaxed);
        let mut on_card = Vec::new();
        for _ in 0..12 {
            worker.tidied = None;
            comes(&mut worker);
            on_card.push(card.memory().0 / HEAP[1]);
        }
        limit::set_beside(false);
        assert_eq!(on_card.last(), Some(&0), "heaps on the card, round by round: {on_card:?}; {}", card.line());
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// What was to run empty takes textures in again as soon as one of its own finds no room, and the rest of them stay where they are.
    #[test]
    fn a_heap_whose_textures_find_no_room_goes_on_at_once() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let two = [(); 2].map(|()| Tex::new(&card, &k, &l, 0));
        let was = two.each_ref().map(|t| t.there().expect("a place").place);
        assert_eq!(was.map(|p| p.heap), [0, 0]);
        // The only other heap is full.
        full_heap(&card);
        lock(&card.heaps)[1][0].as_mut().expect("the heap").closing = Some(Instant::now());
        lock(&card.moves).extend(two.iter().map(|t| (Arc::downgrade(t), Moves::Together)));
        worker.moves(&card);
        assert_eq!(there(&card), [Some(false), Some(false)]);
        assert!(lock(&card.heaps)[1][0].as_ref().is_some_and(|h| h.rests.is_some()), "it is left alone for a while");
        assert_eq!((card.counts.stubborn.load(Relaxed), card.counts.moved.load(Relaxed), worker.flights.len()), (1, 0, 0));
        assert_eq!(two.each_ref().map(|t| t.there().expect("a place").place), was);
        // What is new goes into it, and no heap is made.
        let new = card.take(1, 1 << 20, &Weak::new(), None).expect("asked").expect("a place").1;
        assert_eq!((new.heap, there(&card).len()), (0, 2));
        card.give(new);
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// One heap more, with no room in it.
    fn full_heap(card: &Card) {
        let (heap, beside, ready, born) = card.new_heap(HEAP[1], false).expect("a heap");
        let mut stretches = Stretches::of(HEAP[1]);
        let at = stretches.take(HEAP[1]).expect("all of it");
        let of = BTreeMap::from([(at, Weak::new())]);
        lock(&card.heaps)[1].push(Some(Heap { heap, bytes: HEAP[1], used: HEAP[1], stretches, of, empty: None, closing: None, rests: None, beside, born, ready }));
    }
}
