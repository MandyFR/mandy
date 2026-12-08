//! The layer's allocator of streamed memory, in place of the title's pager.
//!
//! **What it replaces.** The title's pager hands streamed resources
//! address ranges in two windows (A for the CPU, B for the GPU) and
//! maps pool pages under them with page-mapping calls on its own copy
//! queue. Here the windows are one
//! arena of ordinary title memory, write-watched like any plain reservation
//! (`crate::watch`), and nothing is mapped or unmapped in it: the
//! front end replaces the pager's entry points whole (`leonida-loader`
//! `event_pager`) and they call this module. The pager's init
//! publishes the arena as both windows, so every address the title derives
//! from them (window B to A and back) is the arena address itself; the
//! title's own windows stay reserved and idle.
//!
//! **The arena.** A reservation of the window's size in the title's own
//! window's address range, made by the runtime as the title's plain
//! reservations are (`leonida-hle` xmem `XMemVirtualAlloc`, registered in
//! `crate::regions`). Its pages are committed where the title's pager
//! mapped pool pages and decommitted where it unmapped them: a block's
//! first pages, as many as its chunk's size rounded to 64 KiB (the title
//! maps no more of a block), and a small page, at the hand-out; all of them
//! when the block or the emptied small page goes back to the free ones
//! (one a storage read still writes: when it leaves its rest). So what the
//! process has committed of the arena is what is handed out, and a title
//! or layer access to memory given back faults as it would on the console
//! once the unmap ran, where it read whatever the next owner wrote. The
//! layer's own reads of title memory at an address it holds from before a
//! release go through the kernel and fail there (`crate::safecopy`). Two
//! of its accesses come after the recording. The rectangle expansion
//! (`crate::draw`) reads its vertices at the submission: a streamed
//! buffer's only where a pipeline got no rectangle stage and its vertex
//! buffer is a piece (the pieces' line counts those reads). It reads a
//! piece's system copy with a copy that fails instead of faulting
//! (`crate::safecopy` `copy_known`): a page decommitted by then leaves the
//! rectangles zeroed and not drawn (counted in the pieces' line), and one
//! handed out again holds the next owner's bytes, as on the console. A
//! read-back's rows (`crate::host` `read_backs`) are written to the
//! address of the title's buffer object, which for a streamed buffer is
//! its piece's and no memory at all (`crate::pieces`).
//!
//! **The shapes.** As the title's pager hands them out:
//! - A chunk of over 61441 bytes gets a block of its own: 64 KiB pages, a
//!   power of two of them, aligned to the block's size, from a buddy
//!   allocator over the arena's pages ([`Buddy`]); the lowest free address
//!   that fits is taken.
//! - A smaller chunk gets 4 KiB slots in a small page (one 64 KiB page of 16
//!   slots); a chunk of the CPU (a resource map's virtual chunk) and one of
//!   the GPU (a physical chunk) never share a page. The first run of free
//!   slots that fits is taken, in the lowest page that has one.
//! - A map with a page count (`small_pages`, the trim of its last virtual
//!   chunk) gives back all of that chunk but its first slots: its page
//!   becomes a small page whose first `small_pages` slots stay handed out.
//!
//! **The budget.** The pool's used count is kept as
//! the title's pager keeps it, under the title's own lock
//! (the pager's lock, through the title's lock functions): a block adds
//! its chunk's size rounded to 64 KiB at the map's success, a new small
//! page adds 64 KiB, a small page emptied takes it back. A map whose
//! estimate does not fit under the pool's budget is refused and
//! sets the starved flag; a new small page is refused when the
//! counter stands at the budget. The peak is kept. This module keeps its
//! own count from what it holds, for the frame line beside the title's.
//!
//! **The GPU side.** Nothing of the arena is on the card: a buffer whose
//! memory lies in it has a piece of the layer's buffers (`crate::pieces`),
//! made from its bytes there and released when the memory comes back here
//! (a block, a small page's slots), and the ray-tracing structures named
//! in that memory end with it (`crate::rt::released`). Mip levels hold no
//! range of the arena: they are held under handles (`crate::mips`). A
//! loaded texture's bytes come with its chunk and go to the card under a
//! handle at the place; the pages that hold nothing else stay handed out
//! and committed, their content given up (`crate::streamed::placed`). Where
//! the title's pager would have unmapped pages of window B, the texture
//! events hear it (`crate::texevents::unmapped`).
//!
//! **Reads in flight.** The title's pager counts a block's users: a storage
//! read into a block holds it from its enqueue to its batch's poll, so a
//! block released meanwhile is not handed out again until the read is done.
//! Here a block or an emptied small page that a read the layer serves still
//! writes ([`install`]'s question, answered by the storage queue) rests
//! until it does not, and is looked at again before the next block is taken.
//! The title's count leaves at the release, as the title's does.
//!
//! **Checks.** A wrong hand-out corrupts memory silently. Every hand-out is
//! taken from free space only, so two live ones cannot overlap; every
//! release is checked against what is live there (a block of that shape, or
//! slots all handed out), and one that does not match is refused and said
//! loudly ([`breach`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The pager's page and a small page's slot.
pub const PAGE: usize = 64 << 10;
const SLOT: usize = 4 << 10;
/// The smallest chunk that gets a block of its own (the title's
/// the pager's resource map allocation: a chunk of 0 to 61441 bytes gets slots).
const BIG: u64 = 61442;
/// Orders of the buddy allocator: blocks of 1 to 2^MAX_ORDER pages.
const MAX_ORDER: usize = 20;

/// Where the title keeps what the allocator works with: offsets resolved to
/// addresses in its image.
#[derive(Clone, Copy, Debug)]
pub struct Title {
    /// the pager's lock and the title's functions that take and give
    /// it (`fn(&lock)`).
    pub lock: usize,
    pub lock_fn: usize,
    pub unlock_fn: usize,
    /// The pool's used count and budget (eight bytes
    /// each), the starved flag (a byte) and the peak of the used
    /// count (eight bytes).
    pub used: usize,
    pub budget: usize,
    pub starved: usize,
    pub peak: usize,
    /// The category budgets: [`CATEGORIES`] budgets of eight
    /// bytes each.
    pub categories: usize,
}

/// The title's streaming categories, each with a budget of its own.
const CATEGORIES: usize = 10;

/// Where the title keeps the allocator's lock and counters ([`install`]).
static TITLE: OnceLock<Title> = OnceLock::new();
/// The pool budget the launch asked for, in bytes, or the default for the
/// card once [`lower_budget`] has resolved it; 0 for the title's own
/// ([`install`], [`lower_budget`]).
static ASKED: AtomicU64 = AtomicU64::new(0);
/// Whether the launch left `LEONIDA_EVENT_STREAM_BUDGET_MB` unset: then a card with 12 GiB of its own memory or less
/// gets a pool budget of [`DEFAULT_BUDGET`], a larger or unknown card the title's own, and `0` keeps the title's on
/// any card ([`lower_budget`], [`default_budget`]).
static UNSET: AtomicBool = AtomicBool::new(false);
/// Whether a storage read the layer serves, not finished, writes `[at, at +
/// len)` (`leonida-hle` dstorage `destination_in_flight`).
static IN_FLIGHT: OnceLock<fn(usize, usize) -> bool> = OnceLock::new();
/// The arena's start and length, from [`open`].
static ARENA: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
/// The length of the reservation [`open`] was given, which the title is told as its windows'
/// size (the arena is its whole 64 KiB pages).
static RESERVED: AtomicUsize = AtomicUsize::new(0);

/// Whether any of `[at, at + len)` lies in the address range of streamed memory: the
/// reservation published as the pager's windows, `[base, base + its size)` as the title tests
/// an address against them (false before [`open`]). No buffer of ray tracing that holds
/// ray-tracing structures has a card range that meets it, so a structure's card address is
/// never a prebuilt structure's title address, nor an address the title would rebase as one
/// of its windows'.
pub(crate) fn meets_window(at: u64, len: u64) -> bool {
    let (base, size) = (ARENA[0].load(Relaxed) as u64, RESERVED.load(Relaxed) as u64);
    size != 0 && at < base + size && base < at.saturating_add(len.max(1))
}

/// Whether `[at, at + len)` lies in the arena (none before [`open`]).
pub(crate) fn in_arena(at: usize, len: usize) -> bool {
    let (base, size) = (ARENA[0].load(Relaxed), ARENA[1].load(Relaxed));
    size != 0 && at >= base && at.checked_add(len).is_some_and(|end| end <= base + size)
}

/// The pool budget the launch asked for (`LEONIDA_EVENT_STREAM_BUDGET_MB`),
/// in whole 64 KiB pages, if it asked for one: the kept mip levels' ceiling
/// follows it (`crate::mips`).
pub(crate) fn asked_budget() -> Option<u64> {
    as_asked(ASKED.load(Relaxed))
}

/// A budget in bytes as [`asked_budget`] says it: whole 64 KiB pages, none
/// for 0.
fn as_asked(bytes: u64) -> Option<u64> {
    let asked = bytes & !0xFFFF;
    (asked != 0).then_some(asked)
}

/// The pool budget a card gets when the launch sets no
/// `LEONIDA_EVENT_STREAM_BUDGET_MB` ([`default_budget`]), below the title's
/// own 6236 MB. The one place the default's value is set (2500 MB today; not
/// settled: 3977 MB is a candidate, and a freeze was seen at 2500 MB on an
/// RTX 4060); the logic and the tests read it from here. On an RTX 4070 Laptop (8 GB) it gave 21.1 fps and 44
/// frames over 100 ms against 17 to 18.6 fps and 171 without (08/12, with the
/// kept mip levels' ceiling it raises, `crate::mips`); a third of the card's
/// memory (about 2222 MB there) gave stalls of 2.6 s, so the default is a
/// fixed figure, not a share of the card.
// The pager, and so this default, runs only with the event memory on (`LEONIDA_EVENT_MEMORY=1`, which beta-defaults.txt
// sets for the beta builds); without it nothing here is asked and the title keeps its own pool.
const DEFAULT_BUDGET: u64 = 2500 << 20;
// Never above the title's own pool, 6236 MB.
const _: () = assert!(DEFAULT_BUDGET < 6236 << 20);

/// The most dedicated memory a card has for [`DEFAULT_BUDGET`] to be its
/// default: 12 GiB.
const DEFAULT_UP_TO: u64 = 12 << 30;

/// The default pool budget for a card with `card` bytes of its own memory
/// (`DedicatedVideoMemory`): [`DEFAULT_BUDGET`] at [`DEFAULT_UP_TO`] or
/// less, none (the title's own) above it or when the card's memory is not
/// known (none or 0 reported).
fn default_budget(card: Option<u64>) -> Option<u64> {
    card.filter(|&c| c != 0 && c <= DEFAULT_UP_TO).map(|_| DEFAULT_BUDGET)
}

/// `LEONIDA_EVENT_STREAM_BUDGET_MB` as [`install`] takes it: `None` unset
/// (or empty), so the card's default applies ([`default_budget`]); `Some(0)`
/// for a value that is not a positive number of MB (`0`, `off`), the
/// title's own budget; otherwise the budget in bytes.
pub fn parse_budget(value: Option<&str>) -> Option<u64> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }
    Some(value.parse::<u64>().ok().map_or(0, |mb| mb.saturating_mul(1 << 20)))
}

/// The budget the pool gets, in bytes (0: the title's own), from what the
/// launch asked for ([`parse_budget`]) and the card's own memory, asked only
/// when the launch set nothing; with the card's memory when it is the
/// card's default.
fn resolve_budget(asked: Option<u64>, card: impl FnOnce() -> Option<u64>) -> (u64, Option<u64>) {
    match asked {
        Some(bytes) => (bytes, None),
        None => {
            let card = card();
            default_budget(card).map_or((0, None), |b| (b, card))
        }
    }
}

/// The card's own memory, in bytes, if known.
#[cfg(not(test))]
fn card_memory() -> Option<u64> {
    crate::host::host().and_then(|h| h.card_memory())
}

/// No device in unit tests: the card's memory is not known.
#[cfg(test)]
fn card_memory() -> Option<u64> {
    None
}

/// The front end replaced the pager's entry points; `title` is where the
/// title keeps its lock and counters, `in_flight` whether a storage read
/// still writes a range, `budget` the pool budget the launch asked for in
/// place of the title's ([`lower_budget`]), as [`parse_budget`] reads it
/// (`None`: unset, the card's default). Call before the title runs.
pub fn install(title: Title, in_flight: fn(usize, usize) -> bool, budget: Option<u64>) {
    let _ = TITLE.set(title);
    let _ = IN_FLIGHT.set(in_flight);
    ASKED.store(budget.unwrap_or(0), Relaxed);
    UNSET.store(budget.is_none(), Relaxed);
}

/// The budget the launch asked for (`LEONIDA_EVENT_STREAM_BUDGET_MB`) takes
/// the place of the title's, with the category budgets lowered in its
/// ratio; unset, a card with 12 GiB of its own memory or less gets
/// [`DEFAULT_BUDGET`] ([`default_budget`]), seen by the kept mip levels' ceiling as if asked
/// for (`crate::mips`), and `0` keeps the title's on any card.
///
/// The title's budgets are constants its graphics init sets by the console
/// it sees (the pager's budget setter: the pool's and one for each
/// category), sized for a console's memory; it asks the system nothing.
/// The card's memory the layer takes for streamed textures and buffers
/// follows what the title streams, so a card with less memory than the
/// console needs the title to stream less, and the budgets are the title's
/// own means for that: its fit lowers the level caps of the lowest
/// priority owners of a category that is over its budget, and a hand-out
/// past the pool's is refused. Lowering the pool's alone would refuse
/// loads without telling the fit what to thin, hence the categories.
///
/// Called from [`open`]: the title's init calls the pager's init right
/// after it has set the budgets and has read the pool's for nothing but
/// that call's arguments, and no hand-out comes before it. A budget is a
/// multiple of 64 KiB, as the title counts its use (a small page is
/// refused where the use equals the budget). Only lower: one at or above
/// the title's leaves the title's.
fn lower_budget() {
    let mut defaulted = None;
    if UNSET.swap(false, Relaxed) {
        let (bytes, card) = resolve_budget(None, card_memory);
        ASKED.store(bytes, Relaxed);
        defaulted = card;
        if card.is_none() {
            tracing::info!(
                "streamed memory: no LEONIDA_EVENT_STREAM_BUDGET_MB and no default for this card (over 12 GB or not \
                 known): the title's pool budget stays"
            );
        }
    }
    let asked = ASKED.load(Relaxed) & !(PAGE as u64 - 1);
    if asked == 0 {
        return;
    }
    let source = defaulted.map_or_else(
        || "LEONIDA_EVENT_STREAM_BUDGET_MB".to_owned(),
        |card| {
            let gb = (card + (1 << 29)) >> 30;
            format!("default for a card of {gb} GB; LEONIDA_EVENT_STREAM_BUDGET_MB=0 keeps the title's")
        },
    );
    let t = title();
    // SAFETY: the title's pool budget, eight bytes in its mapped image.
    let own = unsafe { (t.budget as *const u64).read_volatile() };
    if own == 0 || asked >= own {
        tracing::warn!(
            asked_mb = asked >> 20,
            title_mb = own >> 20,
            "streamed memory: the budget asked for ({source}) is not below the title's, which stays"
        );
        return;
    }
    let mut before = [0u64; CATEGORIES];
    for (i, budget) in before.iter_mut().enumerate() {
        // SAFETY: the title's ten budgets, eight bytes each, in its mapped
        // image; its init thread is in the pager's init and nothing reads
        // them before a hand-out.
        *budget = unsafe { ((t.categories + i * 8) as *const u64).read_volatile() };
    }
    let after = lowered(own, asked, before);
    for (i, &budget) in after.iter().enumerate() {
        // SAFETY: the title's ten budgets, as above.
        unsafe { ((t.categories + i * 8) as *mut u64).write_volatile(budget) };
    }
    // SAFETY: the title's pool budget, as above.
    unsafe { (t.budget as *mut u64).write_volatile(asked) };
    let mb = |budgets: &[u64; CATEGORIES]| {
        budgets.iter().map(|&b| format!("{:.1}", b as f64 / 1048576.0)).collect::<Vec<_>>().join(", ")
    };
    tracing::info!(
        "streamed memory: the title's pool budget lowered from {} MB to {} MB ({}), its category budgets from {} MB to {} MB",
        own >> 20,
        asked >> 20,
        source,
        mb(&before),
        mb(&after)
    );
}

/// The category budgets `categories` become when the launch's pool budget `asked` takes the place
/// of the title's `own`: each in the same ratio, rounded down to 64 KiB, as the title counts its use
/// (a small page is refused where the use equals the budget). The pool itself becomes `asked`; that
/// `own` is not zero and `asked` is below it is [`lower_budget`]'s to check, so this stays a function
/// of numbers, tested without a title (`tests::lowered_*`).
fn lowered(own: u64, asked: u64, categories: [u64; CATEGORIES]) -> [u64; CATEGORIES] {
    let mut lowered = [0u64; CATEGORIES];
    for (at, &budget) in categories.iter().enumerate() {
        lowered[at] = ((u128::from(budget) * u128::from(asked) / u128::from(own)) as u64) & !(PAGE as u64 - 1);
    }
    lowered
}

/// The arena `[base, base + len)` was reserved (in place of
/// the pager's init): hand-outs come from it from now on.
pub fn open(base: usize, len: usize) {
    let pages = (len / PAGE) as u32;
    RESERVED.store(len, Relaxed);
    ARENA[0].store(base, Relaxed);
    ARENA[1].store(pages as usize * PAGE, Relaxed);
    *state() = Some(State::new(base, pages));
    lower_budget();
    tracing::debug!(
        base = format_args!("{base:#x}"),
        len = format_args!("{:#x}", pages as usize * PAGE),
        "streamed memory: the layer's allocator serves the pager's hand-outs from this arena (both of the pager's \
         windows)"
    );
}

/// The arena of `len` bytes could not be reserved: the pager's windows
/// stay unset (said).
pub fn not_reserved(len: usize) {
    tracing::error!(
        len = format_args!("{len:#x}"),
        "streamed memory: the arena could not be reserved; the pager's windows stay unset"
    );
}

fn title() -> &'static Title {
    TITLE.get().expect("the allocator is installed before the title runs")
}

/// The title's lock, held while this lives.
struct Locked(&'static Title);

impl Locked {
    fn take() -> Locked {
        let t = title();
        // SAFETY: the title's lock function on its lock, as its pager calls it.
        let lock: extern "system" fn(usize) = unsafe { std::mem::transmute(t.lock_fn) };
        lock(t.lock);
        Locked(t)
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        // SAFETY: as above.
        let unlock: extern "system" fn(usize) = unsafe { std::mem::transmute(self.0.unlock_fn) };
        unlock(self.0.lock);
    }
}

impl Locked {
    fn used(&self) -> u64 {
        // SAFETY: the title's counter, eight bytes in its image; written
        // under the lock this holds.
        unsafe { (self.0.used as *const u64).read_volatile() }
    }
    fn set_used(&self, v: u64) {
        // SAFETY: as above.
        unsafe { (self.0.used as *mut u64).write_volatile(v) }
    }
    fn budget(&self) -> u64 {
        // SAFETY: as above.
        unsafe { (self.0.budget as *const u64).read_volatile() }
    }
    fn starve(&self) {
        // SAFETY: the title's flag, a byte in its image.
        unsafe { (self.0.starved as *mut u8).write_volatile(1) }
    }
    fn peak(&self) {
        let used = self.used();
        // SAFETY: the title's peak, eight bytes in its image.
        unsafe {
            let peak = self.0.peak as *mut u64;
            if peak.read_volatile() < used {
                peak.write_volatile(used);
            }
        }
    }
}

/// What a block was handed out for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A resource map's virtual chunk: the CPU's.
    Cpu,
    /// A physical chunk: the GPU's.
    Gpu,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    order: u8,
    kind: Kind,
    /// Its first pages that are committed: its chunk's.
    committed: u32,
}

/// A small page: whether it holds GPU chunks, and which of its 16 slots are
/// handed out.
#[derive(Clone, Copy, Debug)]
struct Small {
    gpu: bool,
    used: u16,
}

/// The longest run of free slots in a small page's bitmap: its start and
/// length.
fn longest_free(used: u16) -> (u32, u32) {
    let (mut best, mut at, mut run) = ((0, 0), 0, 0);
    for slot in 0..16 {
        if used >> slot & 1 == 0 {
            if run == 0 {
                at = slot;
            }
            run += 1;
            if run > best.1 {
                best = (at, run);
            }
        } else {
            run = 0;
        }
    }
    best
}

/// The first run of `n` free slots in a small page's bitmap.
fn first_fit(used: u16, n: u32) -> Option<u32> {
    let mask = ((1u32 << n) - 1) as u16;
    (0..=16 - n).find(|&slot| used & (mask << slot) == 0)
}

/// The buddy allocator over the arena's pages: free blocks by order, each
/// at a page aligned to its size.
struct Buddy {
    free: Vec<BTreeSet<u32>>,
}

impl Buddy {
    fn new(pages: u32) -> Buddy {
        let mut free = vec![BTreeSet::new(); MAX_ORDER + 1];
        let mut at = 0u32;
        while at < pages {
            let order = (0..=MAX_ORDER as u32)
                .rev()
                .find(|&k| at.is_multiple_of(1 << k) && at as u64 + (1u64 << k) <= pages as u64)
                .unwrap_or(0);
            free[order as usize].insert(at);
            at += 1 << order;
        }
        Buddy { free }
    }

    /// A block of 2^`order` pages: the lowest free one that fits.
    fn take(&mut self, order: usize) -> Option<u32> {
        let (mut k, at) =
            (order..=MAX_ORDER).filter_map(|k| Some((k, *self.free[k].first()?))).min_by_key(|&(_, at)| at)?;
        self.free[k].remove(&at);
        while k > order {
            k -= 1;
            self.free[k].insert(at + (1 << k));
        }
        Some(at)
    }

    fn give(&mut self, mut at: u32, mut order: usize) {
        while order < MAX_ORDER {
            let buddy = at ^ (1 << order);
            if !self.free[order].remove(&buddy) {
                break;
            }
            at = at.min(buddy);
            order += 1;
        }
        self.free[order].insert(at);
    }
}

/// The order of the block for `bytes`: the power of two of pages that holds
/// them.
fn order_for(bytes: u64) -> usize {
    let pages = bytes.div_ceil(PAGE as u64).max(1);
    pages.next_power_of_two().trailing_zeros() as usize
}

fn round64k(bytes: u64) -> u64 {
    bytes.wrapping_add(0xFFFF) & !0xFFFF
}

struct State {
    base: usize,
    pages: u32,
    buddy: Buddy,
    /// Live blocks by first page.
    blocks: BTreeMap<u32, Block>,
    /// Small pages by page, and per class (CPU 0, GPU 1) and longest free
    /// run (1 to 16) the pages that have it.
    small: BTreeMap<u32, Small>,
    runs: [[BTreeSet<u32>; 17]; 2],
    /// Blocks given back while a storage read still wrote them (first
    /// page, order and committed pages): free again once it does not
    /// ([`State::settle`]).
    resting: Vec<(u32, usize, u32)>,
    /// What is handed out, by the allocator's own count: blocks of chunks
    /// (their chunks' bytes rounded to 64 KiB), small pages (64 KiB each).
    counted: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    fn new(base: usize, pages: u32) -> State {
        State {
            base,
            pages,
            buddy: Buddy::new(pages),
            blocks: BTreeMap::new(),
            small: BTreeMap::new(),
            runs: std::array::from_fn(|_| std::array::from_fn(|_| BTreeSet::new())),
            resting: Vec::new(),
            counted: 0,
        }
    }

    fn address(&self, page: u32) -> usize {
        self.base + page as usize * PAGE
    }

    /// The arena page of `address`, if it lies in the arena.
    fn page_of(&self, address: usize) -> Option<u32> {
        let off = address.checked_sub(self.base)?;
        let page = (off / PAGE) as u32;
        (page < self.pages).then_some(page)
    }

    /// Whether a storage read still writes the block of 2^`order` pages at
    /// `page`. Asks the scheduler's destination index with the allocator's
    /// lock held: counted, with its time.
    fn written(&self, page: u32, order: usize) -> bool {
        let Some(f) = IN_FLIGHT.get() else { return false };
        let started = std::time::Instant::now();
        let written = f(self.address(page), PAGE << order);
        add(IN_FLIGHT_ASKS, 1);
        add(IN_FLIGHT_NS, started.elapsed().as_nanos() as u64);
        written
    }

    /// A block nothing holds any more, its first `committed` pages
    /// committed, goes back to the free ones and its pages to the system,
    /// unless a storage read still writes it: then it rests as it is.
    fn give(&mut self, page: u32, order: usize, committed: u32) {
        if self.written(page, order) {
            self.resting.push((page, order, committed));
            add(RESTED, 1);
        } else {
            self.decommit(page, committed);
            self.buddy.give(page, order);
        }
    }

    /// The resting blocks whose reads are done go back to the free ones.
    fn settle(&mut self) {
        if self.resting.is_empty() {
            return;
        }
        let resting = std::mem::take(&mut self.resting);
        for (page, order, committed) in resting {
            if self.written(page, order) {
                self.resting.push((page, order, committed));
            } else {
                self.decommit(page, committed);
                self.buddy.give(page, order);
            }
        }
    }

    /// Commits `pages` pages from `page`, which a hand-out takes from the
    /// free ones (none of them committed); false if the host refused.
    fn commit(&self, page: u32, pages: u32) -> bool {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_READWRITE, VirtualAlloc};
        let _zone = leonida_tracy::zone_fine!("streamed: arena pages committed");
        let started = std::time::Instant::now();
        let (at, len) = (self.address(page), pages as usize * PAGE);
        // SAFETY: inside the arena's reservation, which is ours.
        let done = unsafe { VirtualAlloc(at as *const _, len, MEM_COMMIT, PAGE_READWRITE) };
        add(SYSTEM_NS, started.elapsed().as_nanos() as u64);
        if done.is_null() {
            tracing::error!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                error = std::io::Error::last_os_error().to_string(),
                "streamed memory: the host refused to commit pages of the arena; the hand-out is refused"
            );
            return false;
        }
        add(COMMITS, 1);
        COMMITTED.fetch_add(len as u64, Relaxed);
        true
    }

    /// The `pages` committed pages from `page`, of a block that goes back
    /// to the free ones, go back to the system. Refused (said): they stay
    /// committed and counted, a later hand-out's commit finds them so, and
    /// the count of committed bytes runs high by them from then on.
    fn decommit(&self, page: u32, pages: u32) {
        use windows_sys::Win32::System::Memory::{MEM_DECOMMIT, VirtualFree};
        let _zone = leonida_tracy::zone_fine!("streamed: arena pages decommitted");
        let started = std::time::Instant::now();
        let (at, len) = (self.address(page), pages as usize * PAGE);
        // SAFETY: pages of the arena's reservation that nothing is handed
        // out in and no storage read writes (`give`, `settle`).
        let done = unsafe { VirtualFree(at as *mut _, len, MEM_DECOMMIT) } != 0;
        add(SYSTEM_NS, started.elapsed().as_nanos() as u64);
        if !done {
            tracing::error!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                error = std::io::Error::last_os_error().to_string(),
                "streamed memory: the host refused to decommit pages of the arena; they stay committed"
            );
            return;
        }
        add(DECOMMITS, 1);
        COMMITTED.fetch_sub(len as u64, Relaxed);
    }

    /// A block that holds `bytes`, handed out as `kind`: it counts `bytes`
    /// (a multiple of 64 KiB).
    fn block(&mut self, bytes: u64, kind: Kind) -> Option<usize> {
        let order = order_for(bytes);
        self.settle();
        let Some(page) = self.buddy.take(order) else {
            add(REFUSED_ROOM, 1);
            return None;
        };
        let committed = (round64k(bytes) / PAGE as u64) as u32;
        if !self.commit(page, committed) {
            self.buddy.give(page, order);
            add(REFUSED_ROOM, 1);
            return None;
        }
        self.blocks.insert(page, Block { order: order as u8, kind, committed });
        self.counted += round64k(bytes);
        Some(self.address(page))
    }

    /// Gives back the block at `address` that was handed out as `kind` for
    /// `bytes`: its bytes counted, or None (said) if no such block is live.
    fn unblock(&mut self, address: usize, bytes: u64, kind: Kind, what: &str) -> Option<Block> {
        let page = self.page_of(address).filter(|&p| self.address(p) == address);
        let Some((page, b)) = page.and_then(|p| Some((p, *self.blocks.get(&p)?))) else {
            breach(format_args!("{what}: {address:#x}+{bytes:#x} is no block handed out; nothing is given back"));
            return None;
        };
        if b.kind != kind || (PAGE << b.order) < round64k(bytes) as usize {
            breach(format_args!(
                "{what}: {address:#x}+{bytes:#x} does not match the block handed out there ({:?}, {:#x} bytes); \
                 nothing is given back",
                b.kind,
                PAGE << b.order
            ));
            return None;
        }
        self.blocks.remove(&page);
        self.give(page, b.order as usize, b.committed);
        self.counted = self.counted.saturating_sub(round64k(bytes));
        // The buffers whose memory lies in it have their pieces released, and the
        // ray-tracing structures named in it end.
        crate::pieces::released(address, PAGE << b.order);
        // (No ray-tracing structure of ours is named by arena memory: the reference's
        // `rt::released` has no counterpart here, so nothing ends.)
        Some(b)
    }

    fn index(&mut self, page: u32, s: Small, on: bool) {
        let run = if s.used == u16::MAX { 0 } else { longest_free(s.used).1 } as usize;
        if run == 0 {
            return;
        }
        let set = &mut self.runs[usize::from(s.gpu)][run];
        if on {
            set.insert(page);
        } else {
            set.remove(&page);
        }
    }

    fn set_small(&mut self, page: u32, s: Small) {
        if let Some(old) = self.small.insert(page, s) {
            self.index(page, old, false);
        }
        self.index(page, s, true);
    }

    /// `n` slots (1 to 16) in a small page of the class, from an existing
    /// page if one has them; a new page adds 64 KiB to the title's count,
    /// unless it stands at the budget.
    fn slots(&mut self, t: &Locked, n: u32, gpu: bool) -> Option<usize> {
        if n <= 15 {
            let found = (n as usize..=16)
                .filter_map(|run| self.runs[usize::from(gpu)][run].first().copied())
                .min();
            if let Some(page) = found {
                let mut s = self.small[&page];
                let slot = first_fit(s.used, n).expect("a page indexed by its longest free run has it");
                s.used |= (((1u32 << n) - 1) as u16) << slot;
                self.set_small(page, s);
                return Some(self.address(page) + slot as usize * SLOT);
            }
        }
        if t.used() == t.budget() {
            add(REFUSED_BUDGET, 1);
            return None;
        }
        self.settle();
        let Some(page) = self.buddy.take(0) else {
            add(REFUSED_ROOM, 1);
            return None;
        };
        if !self.commit(page, 1) {
            self.buddy.give(page, 0);
            add(REFUSED_ROOM, 1);
            return None;
        }
        t.set_used(t.used() + PAGE as u64);
        self.counted += PAGE as u64;
        self.set_small(page, Small { gpu, used: ((1u32 << n) - 1) as u16 });
        add(SMALL_PAGES, 1);
        Some(self.address(page))
    }

    /// Gives back `n` slots from `address` (the title's
    /// the pager's small free): a page handed out as a one-page block
    /// becomes a small page first, all of its slots handed out; a small page
    /// emptied goes back, and takes 64 KiB from the title's count.
    fn unslot(&mut self, t: &Locked, address: usize, n: u32, what: &str) {
        let Some(page) = self.page_of(address) else {
            breach(format_args!("{what}: {address:#x} is outside the arena; nothing is given back"));
            return;
        };
        let slot = ((address - self.address(page)) / SLOT) as u32;
        if n == 0 || slot + n > 16 || !address.is_multiple_of(SLOT) {
            breach(format_args!(
                "{what}: {n} slots from {address:#x} do not lie in one small page; nothing is given back"
            ));
            return;
        }
        if !self.small.contains_key(&page) {
            match self.blocks.get(&page) {
                Some(b) if b.order == 0 => {
                    let gpu = b.kind == Kind::Gpu;
                    self.blocks.remove(&page);
                    // Its 64 KiB stay counted, as the small page's.
                    self.set_small(page, Small { gpu, used: u16::MAX });
                    add(MADE_SMALL, 1);
                }
                _ => {
                    breach(format_args!(
                        "{what}: {n} slots from {address:#x}, a page that is no small page; nothing is given back"
                    ));
                    return;
                }
            }
        }
        let mut s = self.small[&page];
        let mask = (((1u32 << n) - 1) as u16) << slot;
        if s.used & mask != mask {
            breach(format_args!(
                "{what}: {n} slots from {address:#x}, of which some were not handed out (page {:#06x}); nothing is \
                 given back",
                s.used
            ));
            return;
        }
        s.used &= !mask;
        // The buffers whose memory lies in the slots have their pieces
        // released, and the ray-tracing structures named in them end.
        crate::pieces::released(address, (n as usize) << 12);
        // (No ray-tracing structure of ours is named by arena memory: the reference's
        // `rt::released` has no counterpart here, so nothing ends.)
        if s.used != 0 {
            self.set_small(page, s);
            return;
        }
        self.index(page, self.small[&page], false);
        self.small.remove(&page);
        self.give(page, 0, 1);
        t.set_used(t.used().wrapping_sub(PAGE as u64));
        self.counted = self.counted.saturating_sub(PAGE as u64);
        add(SMALL_EMPTIED, 1);
        // The title's pager unmaps it for both processors.
        let at = self.address(page);
        crate::texevents::unmapped(at, PAGE);
    }
}

/// A chunk of a resource map, 24 bytes from +16: `{source, destination,
/// size}`; the virtual chunks first.
///
/// # Safety
/// `map` is a live resource map with at least `i + 1` chunks.
unsafe fn chunk(map: *mut u8, i: usize) -> *mut u64 {
    // SAFETY: by the contract.
    unsafe { map.add(16 + 24 * i).cast::<u64>() }
}

/// In place of the pager's resource map allocation: every chunk of
/// the map gets its memory (the destination of each written in the map,
/// the map's base the first chunk's), or none does. True if they did.
///
/// # Safety
/// `map` is the title's resource map (`virtual_count` at +0,
/// `physical_count` at +1, the base at +8, the chunks from +16), alive and
/// the caller's for the call.
pub unsafe fn alloc_map(map: *mut u8) -> bool {
    let t = Locked::take();
    // SAFETY: the map's header and chunks, by the contract.
    let (virtuals, physicals) = unsafe { (usize::from(map.read()), usize::from(map.add(1).read())) };
    let count = virtuals + physicals;
    // SAFETY: as above.
    let size = |i: usize| unsafe { chunk(map, i).add(2).read_unaligned() };
    // The title's estimate before any hand-out: blocks by their 64 KiB, the
    // slots of the small chunks (4 KiB each, summed in 32 bits) by the 64
    // KiB pages they would fill together.
    let (mut slots, mut blocks) = (0u32, 0u64);
    for i in 0..count {
        let s = size(i);
        if s.wrapping_add(4095) < 0x10000 {
            slots = slots.wrapping_add((s.wrapping_add(4095) & 0xF000) as u32);
        } else {
            blocks = blocks.wrapping_add(round64k(s));
        }
    }
    let total = blocks.wrapping_add(u64::from(slots.wrapping_add(0xFFFF) & 0xFFFF_0000));
    if t.used().wrapping_add(total) > t.budget() {
        t.starve();
        add(REFUSED_BUDGET, 1);
        return false;
    }
    let mut g = state();
    let Some(st) = g.as_mut() else {
        breach(format_args!("a resource map's hand-out before the arena was opened; it is refused"));
        return false;
    };
    let mut done = 0;
    for i in 0..count {
        let s = size(i);
        let gpu = i >= virtuals;
        let at = if s < BIG {
            st.slots(&t, slots_for(s), gpu)
        } else {
            st.block(round64k(s), if gpu { Kind::Gpu } else { Kind::Cpu })
        };
        let Some(at) = at else { break };
        // SAFETY: as above.
        unsafe { chunk(map, i).add(1).write_unaligned(at as u64) };
        done += 1;
    }
    if done < count {
        // What was handed out goes back, the last first; the title's count
        // keeps only what its small pages did.
        for i in (0..done).rev() {
            let s = size(i);
            // SAFETY: as above.
            let at = unsafe { chunk(map, i).add(1).read_unaligned() } as usize;
            if s < BIG {
                st.unslot(&t, at, slots_for(s), "a refused map's hand-out back");
            } else {
                let kind = if i >= virtuals { Kind::Gpu } else { Kind::Cpu };
                let _ = st.unblock(at, round64k(s), kind, "a refused map's hand-out back");
            }
        }
        add(REFUSED_MAPS, 1);
        return false;
    }
    for i in 0..count {
        let s = size(i);
        let gpu = i >= virtuals;
        if s >= BIG {
            t.set_used(t.used().wrapping_add(round64k(s)));
            add(if gpu { BLOCKS_GPU } else { BLOCKS_CPU }, 1);
        } else {
            add(if gpu { SLOTS_GPU } else { SLOTS_CPU }, 1);
        }
    }
    t.peak();
    // SAFETY: as above; the title's map takes its first chunk's address as
    // its base (whatever +24 holds when the map is empty).
    unsafe { map.add(8).cast::<u64>().write_unaligned(map.add(24).cast::<u64>().read_unaligned()) };
    true
}

/// The slots of a small chunk of `size` bytes; a chunk of no bytes takes
/// one, so that its address is its own.
fn slots_for(size: u64) -> u32 {
    (size.wrapping_add(4095) >> 12).clamp(1, 16) as u32
}

/// In place of the pager's resource map release: the map's chunks
/// go back, but with a page count at +2 (`small_pages`) the last virtual
/// chunk keeps its first `small_pages` slots (as a small page), and the
/// title's loop then walks one chunk fewer from the first.
///
/// # Safety
/// As [`alloc_map`].
pub unsafe fn free_map(map: *mut u8) {
    let t = Locked::take();
    // SAFETY: the map's header, by the contract.
    let (mut virtuals, physicals, kept) =
        unsafe { (usize::from(map.read()), usize::from(map.add(1).read()), map.add(2).cast::<u16>().read_unaligned()) };
    // SAFETY: the map's chunks.
    let field = |i: usize, f: usize| unsafe { chunk(map, i).add(f).read_unaligned() };
    let mut g = state();
    let Some(st) = g.as_mut() else {
        breach(format_args!("a resource map's release before the arena was opened; nothing is given back"));
        return;
    };
    // The first physical chunk, as the header says.
    let first_physical = virtuals;
    if kept != 0 && virtuals != 0 {
        let i = virtuals - 1;
        let (at, size) = (field(i, 1) as usize, field(i, 2));
        trim(st, &t, at, size, kept);
        virtuals -= 1;
    } else if kept != 0 {
        breach(format_args!("a map with a page count and no virtual chunk; the count is not read"));
    }
    if kept != 0 && physicals != 0 {
        breach(format_args!(
            "a map with a page count and {physicals} physical chunks: the title's release walks its chunks from the \
             first to one before the last, as here"
        ));
    }
    for i in 0..virtuals + physicals {
        let (at, size) = (field(i, 1) as usize, field(i, 2));
        let gpu = i >= first_physical;
        if size < BIG {
            st.unslot(&t, at, slots_for(size), "a map's small chunk");
            add(if gpu { FREED_SLOTS_GPU } else { FREED_SLOTS_CPU }, 1);
            continue;
        }
        let bytes = round64k(size);
        if st.unblock(at, bytes, if gpu { Kind::Gpu } else { Kind::Cpu }, "a map's chunk").is_none() {
            continue;
        }
        t.set_used(t.used().wrapping_sub(bytes));
        add(if gpu { FREED_GPU } else { FREED_CPU }, 1);
        if gpu {
            crate::texevents::unmapped(at, bytes as usize);
        }
    }
}

/// The trim of the chunk at `at`, `size` bytes, to its first `kept` slots
/// (the title's release of a map with a page count): the 64 KiB pages past
/// the kept slots' go back (and leave the title's count), and the kept
/// slots' last page becomes a small page whose slots past them go back.
fn trim(st: &mut State, t: &Locked, at: usize, size: u64, kept: u16) {
    add(TRIMS, 1);
    let keep = (u64::from(kept) << 12).wrapping_add(0xFFFF) & 0x1FFF_0000;
    let gone = (size.wrapping_add(4095) & !0xFFFF).wrapping_sub(keep);
    if size >= BIG {
        let Some(page) = st.page_of(at).filter(|&p| st.address(p) == at) else {
            breach(format_args!("a trim of {at:#x}+{size:#x}, which is no block; nothing is given back"));
            return;
        };
        let Some(b) = st.blocks.get(&page).copied() else {
            breach(format_args!("a trim of {at:#x}+{size:#x}, which is no block; nothing is given back"));
            return;
        };
        if b.order != 0 || gone != 0 {
            // The title's trim writer trims chunks of at most 64 KiB, which
            // are one page.
            breach(format_args!(
                "a trim of {at:#x}+{size:#x} to {kept} slots, a block of {} pages: not a shape the title makes; the \
                 chunk is kept whole",
                1u32 << b.order
            ));
            return;
        }
        if kept & 0xF != 0 {
            st.unslot(t, at + (usize::from(kept) << 12), 16 - u32::from(kept & 0xF), "a trim");
        }
        return;
    }
    // A chunk of slots: the slots past the kept ones go back. Under 61441
    // bytes the title's own arithmetic would also give back a range of
    // pages that is not there (its 64 KiB rounding of the size is 0 and of
    // the kept slots is not).
    if gone != 0 {
        breach(format_args!(
            "a trim of the small chunk {at:#x}+{size:#x} to {kept} slots, which the title's release would mishandle; \
             its slots past those go back"
        ));
    }
    let n = slots_for(size);
    if u32::from(kept) < n {
        st.unslot(t, at + (usize::from(kept) << 12), n - u32::from(kept), "a trim of a small chunk");
    }
}

/// Something the allocator was asked that does not match what it holds:
/// said loudly (the first [`SAID`] of them), counted for the report.
fn breach(what: std::fmt::Arguments) {
    const SAID: u64 = 64;
    let n = BREACHES.fetch_add(1, Relaxed);
    if n < SAID {
        tracing::error!("streamed memory: {what} (an invariant of the allocator broken; {} so far)", n + 1);
    } else if n == SAID {
        tracing::error!("streamed memory: further broken invariants are counted in the report only");
    }
}

// Per-frame counts.
const BLOCKS_CPU: usize = 0;
const BLOCKS_GPU: usize = 1;
const SLOTS_CPU: usize = 2;
const SLOTS_GPU: usize = 3;
const FREED_CPU: usize = 5;
const FREED_GPU: usize = 6;
const FREED_SLOTS_CPU: usize = 7;
const FREED_SLOTS_GPU: usize = 8;
const SMALL_PAGES: usize = 10;
const SMALL_EMPTIED: usize = 11;
const MADE_SMALL: usize = 12;
const TRIMS: usize = 13;
const REFUSED_BUDGET: usize = 14;
const REFUSED_MAPS: usize = 15;
const REFUSED_ROOM: usize = 16;
const RESTED: usize = 21;
const COMMITS: usize = 22;
const DECOMMITS: usize = 23;
/// Nanoseconds in the system's commits and decommits.
const SYSTEM_NS: usize = 24;
/// Asks whether a storage read writes a block ([`State::written`]), and
/// the nanoseconds in them.
const IN_FLIGHT_ASKS: usize = 25;
const IN_FLIGHT_NS: usize = 26;
const COUNTS: usize = 27;

static FRAME: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
static BREACHES: AtomicU64 = AtomicU64::new(0);
/// Bytes of the arena committed now.
static COMMITTED: AtomicU64 = AtomicU64::new(0);

fn add(i: usize, n: u64) {
    FRAME[i].fetch_add(n, Relaxed);
}

/// The allocator's frame line, in every build, beside the line of changes
/// of title memory's mapping (`crate::host`).
pub(crate) fn line(frames: f64) {
    if ARENA[1].load(Relaxed) == 0 {
        return;
    }
    let c: [f64; COUNTS] = std::array::from_fn(|i| FRAME[i].swap(0, Relaxed) as f64 / frames);
    // The registry walk and allocator lock below are only for the debug
    // line. Do not stop a title present or streaming worker for a hidden line.
    if !tracing::enabled!(tracing::Level::DEBUG) { return; }
    let (counted, resting) = state().as_ref().map_or((0, 0), |s| (s.counted, s.resting.len()));
    let t = title();
    // SAFETY: the title's counters, eight bytes each in its image; read
    // without its lock, for the log.
    let (used, budget) =
        unsafe { ((t.used as *const u64).read_volatile(), (t.budget as *const u64).read_volatile()) };
    let mb = |b: u64| b as f64 / (1 << 20) as f64;
    let (textures, texture_bytes, texture_pages) =
        crate::texevents::placed_in(ARENA[0].load(Relaxed) as u64, ARENA[1].load(Relaxed) as u64);
    tracing::debug!(
        "streamed memory per frame (the layer's allocator): handed out {:.1} CPU blocks, {:.1} GPU blocks, {:.1} CPU \
         slot runs, {:.1} GPU slot runs ({:.1} new small pages); given back {:.1} CPU blocks, {:.1} GPU blocks, \
         {:.1} CPU slot runs, {:.1} GPU slot runs ({:.1} small pages emptied, {:.2} trims, {:.2} blocks made small \
         pages); refused {:.2} for the budget, {:.2} maps undone, {:.2} for room in the arena; blocks given back \
         under a read {:.2} (resting now {}); now in use {:.1} MB by its count, {:.1} MB by the title's \
         (the pool count, budget {:.1} MB), arena committed {:.1} MB ({:.1} commits and {:.1} decommits a \
         frame, {:.3} ms in them); {:.1} asks whether a storage read writes a block, {:.3} ms in them; \
         textures placed in it now {} of {:.1} MB, {:.1} MB of that on pages that hold nothing else; loaded \
         textures' pages given up to the system since the start {:.1} MB; broken invariants since the start {}",
        c[BLOCKS_CPU],
        c[BLOCKS_GPU],
        c[SLOTS_CPU],
        c[SLOTS_GPU],
        c[SMALL_PAGES],
        c[FREED_CPU],
        c[FREED_GPU],
        c[FREED_SLOTS_CPU],
        c[FREED_SLOTS_GPU],
        c[SMALL_EMPTIED],
        c[TRIMS],
        c[MADE_SMALL],
        c[REFUSED_BUDGET],
        c[REFUSED_MAPS],
        c[REFUSED_ROOM],
        c[RESTED],
        resting,
        mb(counted),
        mb(used),
        mb(budget),
        mb(COMMITTED.load(Relaxed)),
        c[COMMITS],
        c[DECOMMITS],
        c[SYSTEM_NS] / 1e6,
        c[IN_FLIGHT_ASKS],
        c[IN_FLIGHT_NS] / 1e6,
        textures,
        mb(texture_bytes),
        mb(texture_pages),
        mb(crate::mips::given_up_bytes()),
        BREACHES.load(Relaxed),
    );
}

/// Bytes of the arena committed now (for the bilan line).
pub(crate) fn committed() -> u64 {
    COMMITTED.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;

    #[test]
    fn a_card_of_twelve_gib_or_less_gets_the_default_budget_when_none_is_asked_for() {
        let unasked = |card: Option<u64>| resolve_budget(None, || card);
        // An 8 GB card (as it reports itself, a little under 8 GiB) and one of 12 GiB.
        assert_eq!(unasked(Some(8188 * MIB)), (DEFAULT_BUDGET, Some(8188 * MIB)));
        assert_eq!(unasked(Some(8 * GIB)), (DEFAULT_BUDGET, Some(8 * GIB)));
        assert_eq!(unasked(Some(12 * GIB)), (DEFAULT_BUDGET, Some(12 * GIB)));
        // Above 12 GiB, or the card's memory not known: the title's own.
        assert_eq!(unasked(Some(12 * GIB + 1)), (0, None));
        assert_eq!(unasked(Some(16 * GIB)), (0, None));
        assert_eq!(unasked(None), (0, None));
        assert_eq!(unasked(Some(0)), (0, None));
    }

    #[test]
    fn an_explicit_budget_wins_over_the_cards_default() {
        let card_never_asked = || -> Option<u64> { panic!("the card is asked only when nothing is set") };
        assert_eq!(resolve_budget(Some(4000 * MIB), card_never_asked), (4000 * MIB, None));
        // 0 (or off) keeps the title's even on a small card.
        assert_eq!(resolve_budget(Some(0), card_never_asked), (0, None));
        assert_eq!(resolve_budget(parse_budget(Some("0")), || Some(8 * GIB)), (0, None));
        assert_eq!(resolve_budget(parse_budget(Some("off")), || Some(8 * GIB)), (0, None));
        assert_eq!(resolve_budget(parse_budget(Some("3000")), || Some(8 * GIB)), (3000 * MIB, None));
        assert_eq!(resolve_budget(parse_budget(None), || Some(8 * GIB)), (DEFAULT_BUDGET, Some(8 * GIB)));
    }

    #[test]
    fn the_variable_reads_unset_off_or_megabytes() {
        assert_eq!(parse_budget(None), None);
        assert_eq!(parse_budget(Some("")), None);
        assert_eq!(parse_budget(Some("  ")), None);
        assert_eq!(parse_budget(Some("0")), Some(0));
        assert_eq!(parse_budget(Some("off")), Some(0));
        assert_eq!(parse_budget(Some("-1")), Some(0));
        assert_eq!(parse_budget(Some(" 2500 ")), Some(2500 * MIB));
        assert_eq!(parse_budget(Some("18446744073709551615")), Some(u64::MAX));
    }

    #[test]
    fn the_kept_mips_ceiling_sees_the_default_as_the_same_value_set_explicitly() {
        let (defaulted, _) = resolve_budget(None, || Some(8 * GIB));
        let set = format!("{}", DEFAULT_BUDGET / MIB);
        let (explicit, _) = resolve_budget(parse_budget(Some(&set)), || None);
        assert_eq!(as_asked(defaulted), Some(DEFAULT_BUDGET));
        assert_eq!(as_asked(defaulted), as_asked(explicit));
        // An 8 GB card's target: the ceiling is the budget's, not the model's (280 MiB).
        let target = 6720 * MIB;
        let ceiling = crate::mips::kept_limit(target, None, as_asked(defaulted));
        assert_eq!(ceiling, crate::mips::kept_limit(target, None, as_asked(explicit)));
        assert_ne!(ceiling, crate::mips::kept_limit(target, None, None));
        // Off or a large card: the model's ceiling.
        assert_eq!(as_asked(resolve_budget(None, || Some(16 * GIB)).0), None);
        assert_eq!(as_asked(resolve_budget(Some(0), || None).0), None);
    }

    #[test]
    fn a_buddy_gives_the_lowest_block_and_joins_what_comes_back() {
        let mut b = Buddy::new(8);
        let a = b.take(1).unwrap();
        let c = b.take(1).unwrap();
        assert_eq!((a, c), (0, 2));
        let one = b.take(0).unwrap();
        assert_eq!(one, 4);
        b.give(a, 1);
        b.give(c, 1);
        b.give(one, 0);
        // Everything is whole again: the whole arena is one block of 8 pages.
        assert_eq!(b.take(3), Some(0));
        assert_eq!(b.take(0), None);
    }

    #[test]
    fn an_arena_that_is_not_a_power_of_two_is_cut_in_aligned_blocks() {
        let mut b = Buddy::new(11);
        assert_eq!(b.take(3), Some(0));
        assert_eq!(b.take(1), Some(8));
        assert_eq!(b.take(0), Some(10));
        assert_eq!(b.take(0), None);
    }

    #[test]
    fn slots_are_found_by_runs() {
        assert_eq!(longest_free(0), (0, 16));
        assert_eq!(longest_free(0b0000_0000_0000_1111), (4, 12));
        assert_eq!(longest_free(u16::MAX), (0, 0));
        assert_eq!(first_fit(0b11, 2), Some(2));
        assert_eq!(first_fit(0b0101_0101_0101_0101, 2), None);
        assert_eq!(first_fit(0, 16), Some(0));
        assert_eq!(slots_for(0), 1);
        assert_eq!(slots_for(4097), 2);
        assert_eq!(slots_for(61440), 15);
    }

    #[test]
    fn a_chunk_gets_a_block_from_61442_bytes_and_its_order_holds_the_bytes() {
        assert_eq!(order_for(1), 0);
        assert_eq!(order_for(PAGE as u64), 0);
        assert_eq!(order_for(PAGE as u64 + 1), 1);
        assert_eq!(order_for(5 * PAGE as u64), 3);
        assert_eq!(round64k(1), 0x10000);
        assert_eq!(round64k(0x10000), 0x10000);
    }

    // The title's lock and counters, as plain memory.
    static LOCKS: AtomicU64 = AtomicU64::new(0);
    extern "system" fn lock(_: usize) {
        LOCKS.fetch_add(1, Relaxed);
    }
    extern "system" fn unlock(_: usize) {
        LOCKS.fetch_sub(1, Relaxed);
    }

    /// A map of `virtuals` and `physicals` chunk sizes.
    fn map(virtuals: &[u64], physicals: &[u64]) -> Vec<u64> {
        let mut m = vec![0u64; 2 + 3 * (virtuals.len() + physicals.len())];
        let bytes = m.as_mut_ptr().cast::<u8>();
        // SAFETY: inside the vector's bytes.
        unsafe {
            bytes.write(virtuals.len() as u8);
            bytes.add(1).write(physicals.len() as u8);
        }
        for (i, &size) in virtuals.iter().chain(physicals).enumerate() {
            m[2 + 3 * i] = 1;
            m[2 + 3 * i + 2] = size;
        }
        m
    }

    /// One flow over the process-wide allocator: the tests that need it are this one.
    #[test]
    fn a_map_is_handed_out_of_the_arena_counted_and_given_back() {
        use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        static COUNTERS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
        static CATS: [AtomicU64; CATEGORIES] = [const { AtomicU64::new(0) }; CATEGORIES];
        static STARVED: AtomicU64 = AtomicU64::new(0);
        COUNTERS[1].store(1 << 30, Relaxed);
        let len = 64 * PAGE;
        // SAFETY: a plain reservation of our own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        install(
            Title {
                lock: 0,
                lock_fn: lock as *const () as usize,
                unlock_fn: unlock as *const () as usize,
                used: COUNTERS[0].as_ptr() as usize,
                budget: COUNTERS[1].as_ptr() as usize,
                starved: STARVED.as_ptr() as usize,
                peak: COUNTERS[2].as_ptr() as usize,
                categories: CATS[0].as_ptr() as usize,
            },
            |_, _| false,
            None,
        );
        open(base, len);
        assert!(in_arena(base, len));
        assert!(meets_window(base as u64 + 5, 1));
        assert!(!meets_window(base as u64 + len as u64, 1));

        // A block of 100 KiB for the CPU and 8 KiB of slots for the GPU.
        let mut m = map(&[100 << 10], &[8 << 10]);
        // SAFETY: a map as the title builds them.
        assert!(unsafe { alloc_map(m.as_mut_ptr().cast()) });
        assert_eq!(LOCKS.load(Relaxed), 0, "the lock is given back");
        let (block, slots) = (m[2 + 1] as usize, m[2 + 3 + 1] as usize);
        assert!(in_arena(block, 100 << 10) && block % PAGE == 0);
        assert!(in_arena(slots, 8 << 10) && slots % SLOT == 0);
        // The block's own 2 pages are committed and writable; the slots' page too.
        // SAFETY: committed pages of the arena just handed out.
        unsafe {
            (block as *mut u8).add(2 * PAGE - 1).write(7);
            (slots as *mut u8).add((8 << 10) - 1).write(9);
        }
        assert_eq!(COUNTERS[0].load(Relaxed), 2 * PAGE as u64 + PAGE as u64, "block 128 KiB and a new small page");
        assert_eq!(m[1], block as u64, "the map's base is its first chunk's");
        // SAFETY: as above.
        unsafe { free_map(m.as_mut_ptr().cast()) };
        assert_eq!(COUNTERS[0].load(Relaxed), 0);
        assert_eq!(BREACHES.load(Relaxed), 0);
        // The same block is the lowest again.
        let mut again = map(&[100 << 10], &[]);
        // SAFETY: as above.
        assert!(unsafe { alloc_map(again.as_mut_ptr().cast()) });
        assert_eq!(again[3] as usize, block);
        // A map over the budget is refused and says so.
        COUNTERS[1].store(0, Relaxed);
        let mut refused = map(&[100 << 10], &[]);
        // SAFETY: as above.
        assert!(!unsafe { alloc_map(refused.as_mut_ptr().cast()) });
        assert_eq!(STARVED.load(Relaxed) & 0xff, 1);
    }

    /// The category budgets a run showed (SH-B2500: a `-SeriesX` profile's pool of 6236 MB, a launch
    /// asking for 2500 MB) worked out in 64 KiB pages: the same ratio, rounded down.
    #[test]
    fn lowered_categories_keep_the_ratio_in_64_kib_pages() {
        const MIB: u64 = 1 << 20;
        let before = [1855, 246, 200, 80, 100, 64, 8, 64, 1, 0].map(|mb| mb * MIB);
        let after = lowered(6236 * MIB, 2500 * MIB, before);
        // The run's line, in MB: 743.6, 98.6, 80.1, 32.1, 40.1, 25.6, 3.2, 25.6, 0.4, 0.0 — and in bytes here,
        // not in pages: a 4 KiB alignment (`& !0xFFF`) divides to the same page counts, so only the bytes hold
        // what the test is about.
        assert_eq!(
            after,
            [779_747_328, 103_350_272, 84_017_152, 33_619_968, 42_008_576, 26_869_760, 3_342_336, 26_869_760, 393_216, 0]
        );
    }

    /// Every budget comes back a whole number of the title's 64 KiB pages, none is ever raised, and one
    /// so small that its share is under a page becomes none.
    #[test]
    fn lowered_categories_are_pages_and_never_raised() {
        let before = [0, 100 << 10, 1 << 20, 6236 << 20, 0, 0, 0, 0, 0, 0];
        let after = lowered(6236 << 20, 2500 << 20, before);
        assert_eq!(after[0], 0, "none stays none");
        assert_eq!(after[1], 0, "40 KiB of a 64 KiB page is none");
        assert!(after.iter().all(|&b| b % PAGE as u64 == 0), "{after:?}");
        for (i, &was) in before.iter().enumerate() {
            assert!(after[i] <= was, "raised budget {i}: {was} -> {}", after[i]);
        }
    }
}
