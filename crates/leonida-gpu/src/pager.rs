//! The layer's allocator of streamed memory, in place of the title's pager.
//!
//! **What it replaces.** The title's pager hands streamed resources
//! address ranges in two windows (A for the CPU, B for the GPU) and
//! maps pool pages under them with page-mapping calls on its own copy
//! queue. Here the windows are one
//! arena of ordinary title memory, write-watched like any plain reservation
//! (`crate::watch`), and nothing is mapped or unmapped in it: the
//! front end replaces the pager's entry points whole (`apps/leonida`
//! `hooks::stream_pager`) and they call this module. `xmem_pager_init`
//! publishes the arena as both windows, so every address the title derives
//! from them (window B to A and back) is the arena address itself; the
//! title's own windows stay reserved and idle.
//!
//! **The arena.** A reservation of the window's size in the title's own
//! window's address range, made by the runtime as the title's plain
//! reservations are (`leonida_hle` xmem `XMemVirtualAlloc`, registered in
//! `crate::regions`). Its pages are committed where the title's pager
//! mapped pool pages and decommitted where it unmapped them: a block's
//! first pages, as many as its chunk's size rounded to 64 KiB (the title
//! maps no more of a block), and a small page, at the hand-out; all of them
//! when the block or the emptied small page goes back to the free ones
//! (one a storage read still writes: when it leaves its rest). A block given
//! back waits with its pages for the next hand-out of its size first, while
//! the PC has the memory ([`keep`], `LEONIDA_STREAM_KEEP_COMMIT`). So what the
//! process has committed of the arena is what is handed out and that. A title
//! or layer access to memory given back reads what the last owner left, or
//! the next one wrote, as on the console, and faults once the pages went. The
//! layer's own reads of title memory at an address it holds from before a
//! release go through the kernel and fail there then (`crate::safecopy`). Two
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
//! **The budget.** The title's counter `g_mem_stream_pool_used` is kept as
//! the title's pager keeps it, under the title's own lock
//! (`g_xmem_pager_lock`, through the title's lock functions): a block adds
//! its chunk's size rounded to 64 KiB at the map's success, a new small
//! page adds 64 KiB, a small page emptied takes it back. A block given back
//! takes off what it was charged (its committed pages), and no release takes
//! the counter below zero (`LEONIDA_PAGER_CHARGED`, on; `0`: the release's
//! own size rounded to 64 KiB, wrapping, as the title's pager). Where the
//! sizes agree, which is every release the title makes, both give the same
//! counts. Where they differ, the switch moves more than the counts: the
//! range said unmapped to the textures' events (`crate::texevents::unmapped`)
//! is then the block's committed pages too, not the release's size (the
//! pages that really go back). A map whose
//! estimate does not fit under `g_mem_stream_pool_budget` is refused and
//! sets `g_mem_stream_starved`; a new small page is refused when the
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
//! Slots given back on a small page that other slots keep in use rest the
//! same way, on their own (`LEONIDA_PAGER_SLOT_REST`, on): they are not
//! handed out again while a read still writes them, and are looked at again
//! when their class would otherwise take a new page.
//! The title's count leaves at the release, as the title's does.
//!
//! **A full pool.** The title's streaming thread asks again at once for
//! what was refused, for as long as the pool is at its budget; with
//! `LEONIDA_OPT_PAGER_PARK=1` it waits a moment first (`park`).
//!
//! A load refused for seconds on end is let in over a budget that was lowered
//! (`waited`, `LEONIDA_STREAM_WAITED`).
//!
//! **Checks.** A wrong hand-out corrupts memory silently. Every hand-out is
//! taken from free space only, so two live ones cannot overlap; every
//! release is checked against what is live there (a block of that shape, or
//! slots all handed out), and one that does not match is refused and said
//! loudly ([`breach`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

mod change;
pub(crate) use change::again as card_budget_changed;
pub use change::{ask, follows as budget_follows};
mod keep;
use keep::{Attempt, TakeError};
pub(crate) use keep::{kept_bytes, reclaim_kept};
mod park;
pub use park::{Streamer, freed, install as install_park, pass_starts};
mod waited;

/// The pager's page and a small page's slot.
pub const PAGE: usize = 64 << 10;
const SLOT: usize = 4 << 10;
/// The smallest chunk that gets a block of its own (the title's
/// `xmem_pager_alloc_resource_map`: a chunk of 0 to 61441 bytes gets slots).
const BIG: u64 = 61442;
/// Orders of the buddy allocator: blocks of 1 to 2^MAX_ORDER pages.
const MAX_ORDER: usize = 20;

/// Where the title keeps what the allocator works with: offsets resolved to
/// addresses in its image.
#[derive(Clone, Copy, Debug)]
pub struct Title {
    /// `g_xmem_pager_lock` and the title's functions that take and give
    /// it (`fn(&lock)`).
    pub lock: usize,
    pub lock_fn: usize,
    pub unlock_fn: usize,
    /// `g_mem_stream_pool_used`, `g_mem_stream_pool_budget` (eight bytes
    /// each), `g_mem_stream_starved` (a byte) and the peak of the used
    /// count (eight bytes).
    pub used: usize,
    pub budget: usize,
    pub starved: usize,
    pub peak: usize,
    /// `g_mem_stream_category_budgets`: [`CATEGORIES`] budgets of eight
    /// bytes each; and what each category uses, eight bytes each.
    pub categories: usize,
    pub categories_used: usize,
}

/// The title's streaming categories, each with a budget of its own.
const CATEGORIES: usize = 10;

/// Where the title keeps the allocator's lock and counters ([`install`]).
static TITLE: OnceLock<Title> = OnceLock::new();
/// The pool budget the launch asked for, in bytes; 0 for the title's own
/// ([`install`], [`lower_budget`]).
static ASKED: AtomicU64 = AtomicU64::new(0);
/// Whether a storage read the layer serves, not finished, writes `[at, at +
/// len)` (`leonida_hle` dstorage `destination_in_flight`).
static IN_FLIGHT: OnceLock<fn(usize, usize) -> bool> = OnceLock::new();
/// The arena's start and length, from [`open`].
static ARENA: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
/// The length of the reservation [`open`] was given, which the title is told as its windows'
/// size (the arena is its whole 64 KiB pages).
static RESERVED: AtomicUsize = AtomicUsize::new(0);

/// Whether any of `[at, at + len)` lies in the address range of streamed memory: the
/// reservation published as the pager's windows, `[base, base + its size)` as the title tests
/// an address against them (false before [`open`]). No buffer of `crate::rt` that holds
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

/// The front end replaced the pager's entry points; `title` is where the
/// title keeps its lock and counters, `in_flight` whether a storage read
/// still writes a range, `budget` the pool budget the launch asked for in
/// place of the title's ([`lower_budget`]). Call before the title runs.
pub fn install(title: Title, in_flight: fn(usize, usize) -> bool, budget: Option<u64>) {
    let _ = TITLE.set(title);
    let _ = IN_FLIGHT.set(in_flight);
    ASKED.store(budget.unwrap_or(0), Relaxed);
}

/// The pool budget to lower the title's to: the launch's own where it asked
/// for one, else — on a card whose dedicated memory is under 10 GiB — three
/// fifths on an 8 GB card ([`stream_budget_of`]), on the others a
/// third of the smaller of that and the process's current card budget
/// (before a small card's margin, `crate::cardmem`, [`system_budget`]),
/// else none (the title's stands). The classification is by the adapter's
/// physical memory, not the process budget (which moves with other
/// processes): a large card under pressure is not a small card. One the
/// player holds to less (`limit`, `--card-budget`) is
/// ([`OwnMemory::held_to`]). The title's budgets are sized for a console's memory and
/// it asks the system nothing, so on an 8 GB card the unasked-for budget
/// streams past what the card can hold beside the title's other memory
/// and the layer's own heaps; a third leaves that memory its room while
/// staying near the 2500 MB the setup guide recommends there.
/// [`lower_budget`] still only ever lowers.
fn auto_stream_budget(asked: u64, process_budget: u64, card: OwnMemory, limit: u64) -> u64 {
    let card = card.held_to(limit);
    let budget = stream_budget_of(asked, process_budget, card.bytes, || !card.shared && crate::perf_flags::stream_budget_fifths(card.bytes));
    if asked == 0 && budget != 0 { budget.max(STARTS_WITH) } else { budget }
}

/// The least an automatic budget is. The title starts with one hand-out for
/// all its shaders, 420 MiB on a Series S and 900 MiB on a Series X; refused
/// that, it goes on from address 0 and ends at the first shader it reads
/// (`title+0x2219650`).
const STARTS_WITH: u64 = 1280 << 20;

/// What the card has for the title's streamed pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OwnMemory {
    bytes: u64,
    /// It is the PC's memory (an integrated GPU).
    shared: bool,
}

impl OwnMemory {
    /// Of a card with `dedicated` bytes. An integrated GPU's few hundred
    /// megabytes are only what the firmware set aside: it has what the
    /// system lets the process use, `system_budget`.
    fn of(dedicated: u64, integrated: Option<bool>, system_budget: u64) -> Self {
        let shared = integrated == Some(true);
        Self { bytes: if shared { dedicated.max(system_budget) } else { dedicated }, shared }
    }

    /// The card as the player's `limit` for the whole of it makes it, in bytes (0: none). A card of 24 GB held to 8 kept
    /// the title's own budget, as a Series X 6,236 MB of the 7,168 that are the title's for everything there: it gets
    /// what a card of 8 GB does. The limit is meant as it was named: the title's part of it, with what other programs
    /// hold taken off, is the process's budget, and taken for the card's size it would make a smaller card still. A limit
    /// of 10 GB is a card that is sold as one, which has a little less ([`LARGE`]). A card under that goes by the
    /// process's budget as it is.
    fn held_to(self, limit: u64) -> Self {
        if limit == 0 || self.bytes < LARGE {
            return self;
        }
        let sold = if limit == LARGE { LARGE - 1 } else { limit };
        Self { bytes: self.bytes.min(sold), ..self }
    }
}

/// From this much memory of its own on a card has the title's own streaming budget. (One of 10 GB says it has some
/// 10,050 MB.)
const LARGE: u64 = 10 << 30;

/// A third of the smaller of the process's card budget and the adapter's
/// dedicated memory.
fn third(process_budget: u64, physical: u64) -> u64 {
    (process_budget.min(physical) / 3) & !0xFFFF
}

/// With `LEONIDA_STREAM_BUDGET_FIFTHS` ([`stream_budget_of`]): the smallest
/// card it is for, and the most and the least it gives.
const FIFTHS_FROM: u64 = 7 << 30;
const FIFTHS_MOST: u64 = 4000 << 20;
const FIFTHS_LEAST: u64 = 2880 << 20;

/// [`auto_stream_budget`], `fifths` telling whether a card of
/// [`FIFTHS_FROM`] to under 10 GiB gets three fifths of its budget: at most
/// [`FIFTHS_MOST`], at least [`FIFTHS_LEAST`] or half the process's budget,
/// and never over two thirds of that. The title refused loads for want of
/// budget asks for them again without end, and its fit over category
/// budgets cut to a third takes levels off textures it then loads again:
/// the mip handles' copies of a room where nothing moves (an RTX 4070
/// Laptop, 1080p: up to 440 a frame, half the submitting thread's time).
/// Adapted from a GPL-3.0 port (see docs/credits.md).
fn stream_budget_of(asked: u64, process_budget: u64, physical: u64, fifths: impl FnOnce() -> bool) -> u64 {
    if asked != 0 {
        return asked;
    }
    if physical == 0 || physical >= LARGE {
        return 0;
    }
    if physical >= FIFTHS_FROM && process_budget != 0 && fifths() {
        let card = process_budget.min(physical);
        let least = FIFTHS_LEAST.min(process_budget / 2);
        return (card / 5 * 3).min(FIFTHS_MOST).max(least).min(process_budget / 3 * 2) & !0xFFFF;
    }
    third(process_budget, physical)
}

/// The WARN line of a budget `launch` asked for that is a quarter or more
/// over the automatic one for this card, `auto` (bytes; 0: none, a card of
/// 10 GiB or more): `None` where it is not, or where none was asked for. An
/// asked-for budget always stands, and past what the card holds beside the
/// rest, the system moves textures to the PC's memory: one player's 2600 MB on
/// a 6 GB card, 1.5 GB over its target, ended at 2.3 fps (issue 3851).
fn over_auto_line(launch: u64, auto: u64) -> Option<String> {
    (launch != 0 && auto != 0 && launch >= auto + auto / 4).then(|| {
        format!(
            "streamed memory: the budget asked for at launch, {} MB, is well over the {} MB there would be without \
             it, for this card's memory or its limit; if the game slows down a lot after a while (the card's memory \
             full, textures moved to the PC's), set it back to default (the launcher's streaming budget, the settings \
             menu's stream_budget, or no --stream-budget)",
            launch >> 20,
            auto >> 20,
        )
    })
}

/// The system's budget of the card, in bytes (0: no figures), before a small
/// card's margin, so the margin does not lower the title's automatic stream
/// budget. What a limit leaves of it comes with that ([`change::now`]).
fn system_budget(figures: Option<crate::cardmem::Figures>) -> u64 {
    figures.map_or(0, |f| f.system)
}

/// Where the title's pool budget came from: [`BUDGET_TITLES`] until
/// [`lower_budget`] lowers it.
static BUDGET_FROM: AtomicU8 = AtomicU8::new(BUDGET_TITLES);
const BUDGET_TITLES: u8 = 0;
const BUDGET_ASKED: u8 = 1;
const BUDGET_AUTO: u8 = 2;

/// [`BUDGET_FROM`] in words, for the refusal line.
fn budget_from(from: u8) -> &'static str {
    match from {
        BUDGET_ASKED => "asked for at launch",
        BUDGET_AUTO => "automatic for this card's memory or its limit",
        _ => "the title's own",
    }
}

/// The pool budget this card has when none is asked for, in bytes; 0 before the title set its own.
static BY_ITSELF: AtomicU64 = AtomicU64::new(0);

/// [`BY_ITSELF`]: the title's `own`, or the automatic one (0: none) where that is lower.
fn by_itself(own: u64, auto: u64) -> u64 {
    if auto == 0 { own } else { auto.min(own) }
}

/// The streaming budget this card has when none is asked for, in MB, for the settings menu; `None` before the title runs.
pub fn budget_by_itself() -> Option<u64> {
    Some(BY_ITSELF.load(Relaxed) >> 20).filter(|&mb| mb != 0)
}

/// The streaming budget asked for at the launch, in MB, once the title was refused many loads for it in this run
/// ([`starved_by_asked_budget`]): the player is told (`crate::budget_notice`).
pub fn starving_budget() -> Option<u64> {
    STARVED_SAID.load(Relaxed).then(|| ASKED.load(Relaxed) >> 20)
}

/// The budget the launch asked for (`leonida run --stream-budget`) takes
/// the place of the title's, with the category budgets lowered in its
/// ratio. Where the launch asked for none and the adapter's dedicated
/// memory is under 10 GiB, or the player holds the card to less, a third
/// of the smaller of that and the process's card budget (before a small
/// card's margin) is asked for instead, on an 8 GB card three fifths
/// ([`auto_stream_budget`]).
///
/// The title's budgets are constants its graphics init sets by the console
/// it sees (`xmem_set_stream_budgets`: the pool's and one for each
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
    // (First: with the figures it is known what other programs hold of a limit.)
    let system = system_budget(crate::cardmem::figures());
    // (An integrated GPU has what the system lets the title have, whatever the limit is now: it may be lifted in play.)
    let card = crate::host::host().map_or(OwnMemory { bytes: 0, shared: false }, |h| OwnMemory::of(h.adapter_memory(), h.is_uma(), system));
    let t = title();
    let own = change::Own {
        // SAFETY: the title's pool budget, eight bytes in its mapped image.
        pool: unsafe { (t.budget as *const u64).read_volatile() },
        // SAFETY: the title's ten budgets, eight bytes each, in its mapped image.
        categories: std::array::from_fn(|i| unsafe { ((t.categories + i * 8) as *const u64).read_volatile() }),
        system,
        card,
    };
    change::start(own);
    let now = change::now(&own);
    BY_ITSELF.store(by_itself(own.pool, now.auto), Relaxed);
    waited::budget_is(if now.lower { now.pool } else { 0 }, own.pool);
    let source = source(now.launch, card, now.limit);
    if !now.lower {
        match stays_line(&now, own.pool, source) {
            Some((true, line)) => tracing::warn!("{line}"),
            Some((false, line)) => tracing::info!("{line}"),
            None => {}
        }
        return;
    }
    if let Some(line) = over_auto_line(now.launch, now.auto) {
        tracing::warn!("{line}");
    }
    for (i, budget) in now.categories.iter().enumerate() {
        // SAFETY: the title's ten budgets, eight bytes each, in its mapped
        // image; its init thread is in the pager's init and nothing reads
        // them before a hand-out.
        unsafe { ((t.categories + i * 8) as *mut u64).write_volatile(*budget) };
    }
    // SAFETY: the title's pool budget, as above.
    unsafe { (t.budget as *mut u64).write_volatile(now.pool) };
    let from = elastic_arm(now.launch, now.pool, own.pool, now.pool > third(now.process, card.bytes).max(STARTS_WITH));
    BUDGET_FROM.store(from, Relaxed);
    let mb = |of: [u64; CATEGORIES]| of.map(|c| format!("{:.1}", c as f64 / 1048576.0)).join(", ");
    tracing::info!(
        "streamed memory: the title's pool budget lowered from {} MB to {} MB ({}), its category budgets from {} MB to {} MB",
        own.pool >> 20,
        now.pool >> 20,
        source,
        mb(own.categories),
        mb(now.categories)
    );
}

/// Where the budget comes from that a start goes by, for the log.
fn source(launch: u64, card: OwnMemory, limit: u64) -> &'static str {
    match launch {
        0 if card.held_to(limit) != card => "auto for a card of the size of the video memory limit",
        0 => "auto for this card's memory",
        _ => "--stream-budget",
    }
}

/// What the log says where the title's own budget (`title`) stays, and whether as a warning: one the player asked for
/// that does nothing is one, what the card gets by itself is not. `None`: nothing was to lower it.
fn stays_line(now: &change::Goal, title: u64, source: &str) -> Option<(bool, String)> {
    let asked = if now.launch != 0 { now.launch } else { now.auto };
    (asked != 0).then(|| {
        let line = format!(
            "streamed memory: the budget of {} MB ({source}) is not below the title's {} MB, which stays",
            asked >> 20,
            title >> 20
        );
        (now.launch != 0, line)
    })
}

/// The largest category budget kept as it is when the pool's is lowered, and
/// the least pool that keeps them ([`category_budget`]).
const SMALL_CATEGORY: u64 = 16 << 20;
const SMALL_CATEGORIES_FROM: u64 = 1 << 30;

/// A category's budget for a pool lowered from `pool` to `asked`: in
/// proportion, but a small one ([`SMALL_CATEGORY`] or less) stays whole, as
/// long as the pool is not tiny. The small ones (16, 8, 16 and 1 MB for the
/// Series S, 8 and 1 MB for the Series X) are what menus, the phone and the
/// map load on demand: cut to a third they hold less than one of their
/// textures, for a few megabytes in all.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn category_budget(own: u64, asked: u64, pool: u64) -> u64 {
    if own <= SMALL_CATEGORY && asked >= SMALL_CATEGORIES_FROM {
        return own & !0xFFFF;
    }
    ((u128::from(own) * u128::from(asked) / u128::from(pool)) as u64) & !0xFFFF
}

/// The arena `[base, base + len)` was reserved (in place of
/// `xmem_pager_init`): hand-outs come from it from now on.
pub fn open(base: usize, len: usize) {
    let pages = (len / PAGE) as u32;
    RESERVED.store(len, Relaxed);
    ARENA[0].store(base, Relaxed);
    ARENA[1].store(pages as usize * PAGE, Relaxed);
    *state() = Some(State::new(base, pages));
    // Read (and said) here, not under the locks at the first release.
    let _ = (charged_release(), keep::keep_commit());
    lower_budget();
    tracing::debug!(
        base = format_args!("{base:#x}"),
        len = format_args!("{:#x}", pages as usize * PAGE),
        "streamed memory: the layer's allocator serves the pager's hand-outs from this arena (both of the pager's \
         windows)"
    );
    // A structure buffer made before the range was known may meet it (counted).
    crate::rt::window_opened(base as u64, len as u64);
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
    /// Takes `bytes` given back off the title's count. With
    /// [`charged_release`] on, a release past the count stops at zero (said
    /// and counted) instead of wrapping to near `u64::MAX`, which the title
    /// would read as a budget spent for good (every hand-out refused).
    /// Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.
    fn release_used(&self, bytes: u64) {
        let used = self.used();
        if !charged_release() {
            self.set_used(used.wrapping_sub(bytes));
            return;
        }
        if bytes > used {
            CHARGED[1].fetch_add(1, Relaxed);
            breach(format_args!(
                "a release of {bytes:#x} bytes past the title's count of {used:#x}; the count stops at 0"
            ));
        }
        self.set_used(used.saturating_sub(bytes));
    }
    fn budget(&self) -> u64 {
        // SAFETY: as above.
        unsafe { (self.0.budget as *const u64).read_volatile() }
    }
    fn set_budget(&self, v: u64) {
        // SAFETY: the title's pool budget, eight bytes in its image; the
        // pager reads it under the lock this holds.
        unsafe { (self.0.budget as *mut u64).write_volatile(v) }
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
    /// Its first pages that are committed and charged: its chunk's.
    committed: u32,
    /// Committed pages after those, kept from a longer chunk before it
    /// ([`keep`]). Not charged to the title.
    tail: u32,
}

/// A small page: whether it holds GPU chunks, and which of its 16 slots are
/// handed out.
#[derive(Clone, Copy, Debug)]
struct Small {
    gpu: bool,
    used: u16,
    /// Slots given back while a storage read still wrote them
    /// ([`State::unslot`]): neither in use nor free, until
    /// [`State::settle_slots`] finds the read done.
    resting: u16,
}

impl Small {
    /// The slots that cannot be handed out: those in use and those resting.
    fn occupied(self) -> u16 {
        self.used | self.resting
    }
}

/// `LEONIDA_PAGER_SLOT_REST` (on; `0`: off): slots given back on a small page
/// that other slots keep in use rest while a storage read still writes them.
/// Off: they are free again at once, as before.
fn slot_rest() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PAGER_SLOT_REST"))
}

/// The slots of `mask` (not 0) that `written(first, n)` says a read still
/// writes, asked for the span from `mask`'s first slot to its last, then (a
/// span written of more than one slot) slot by slot.
fn slots_written(mask: u16, mut written: impl FnMut(u32, u32) -> bool) -> u16 {
    debug_assert_ne!(mask, 0);
    let first = mask.trailing_zeros();
    let end = 16 - mask.leading_zeros();
    if !written(first, end - first) {
        return 0;
    }
    if end == first + 1 {
        return mask;
    }
    (first..end).filter(|&i| mask & (1 << i) != 0 && written(i, 1)).fold(0, |w, i| w | 1 << i)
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
                .find(|&k| at % (1 << k) == 0 && at as u64 + (1u64 << k) <= pages as u64)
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

/// The bytes a block of a chunk of `bytes` commits and is charged: its
/// whole 64 KiB pages. The same as [`round64k`] for every size the title
/// makes, but it does not wrap for a size near `u64::MAX`.
fn charge_of(bytes: u64) -> u64 {
    bytes.div_ceil(PAGE as u64).saturating_mul(PAGE as u64)
}

/// `LEONIDA_PAGER_CHARGED` (on where unset; `0` gives the count of before):
/// a block given back takes off the title's count and the allocator's what
/// it was charged when handed out (its committed pages), not what the
/// release's size rounds to, and no release takes the title's count below
/// zero ([`Locked::release_used`]). Read once.
/// Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.
fn charged_release() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let word = leonida_core::switch::word(
            "LEONIDA_PAGER_CHARGED",
            &["0", "off", "false", "no", "1", "on", "true", "yes"],
        );
        let on = !matches!(word, Some("0" | "off" | "false" | "no"));
        if on {
            tracing::info!(
                "streamed memory: a block given back leaves the counts by the pages it was charged, and the title's \
                 count never goes below zero (LEONIDA_PAGER_CHARGED on)"
            );
        } else {
            tracing::info!(
                "streamed memory: a block given back leaves the counts by the release's own size, wrapping \
                 (LEONIDA_PAGER_CHARGED off: as before)"
            );
        }
        on
    })
}

/// Since the start: blocks given back with a size whose pages differ from
/// those charged, and releases that would have taken the title's count
/// below zero; the bytes the first set right (charged less the release's
/// rounded size, either way).
static CHARGED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// The counts of [`CHARGED`] last said, and when.
static CHARGED_SAID: Mutex<([u64; 3], Option<std::time::Instant>)> = Mutex::new(([0; 3], None));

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
    /// The small pages with resting slots ([`Small::resting`]).
    resting_small: Vec<u32>,
    /// What is handed out, by the allocator's own count: blocks of chunks
    /// (their chunks' bytes rounded to 64 KiB), small pages (64 KiB each).
    counted: u64,
    // The rest is [`keep`]'s, empty with `LEONIDA_STREAM_KEEP_COMMIT` off.
    arena_gen: u64,
    /// The blocks kept with their pages for the next hand-outs.
    warm: keep::WarmPool,
    /// Bytes of live blocks' kept tails, within the pool's cap.
    tail_bytes: u64,
    /// Sampled outside both locks at the start of each map's hand-out or
    /// release (`keep::Caps`): `warm_cap` its `keep`.
    warm_cap: u64,
    admit: u64,
    /// Bytes kept past a cap that came down, not yet staged, and those staged
    /// for the next batch (for the log).
    over: u64,
    relief: u64,
    /// What goes back to the system once the locks are given back.
    pending_decommits: Vec<keep::PendingDecommit>,
    /// The tails on their way back, by their first page: the block before one
    /// if it was given back meanwhile.
    trimming: BTreeMap<u32, Option<(u32, usize, u32)>>,
}

/// Settles resting blocks in place, keeping the vector's allocation for later waits.
fn settle_resting(
    resting: &mut Vec<(u32, usize, u32)>,
    mut written: impl FnMut(u32, usize) -> bool,
    mut release: impl FnMut(u32, usize, u32),
) {
    let mut i = 0;
    while i < resting.len() {
        let (page, order, committed) = resting[i];
        if written(page, order) {
            i += 1;
        } else {
            // Resting ranges are independent; their order does not affect release.
            resting.swap_remove(i);
            release(page, order, committed);
        }
    }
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
            resting_small: Vec::new(),
            counted: 0,
            arena_gen: keep::ARENA_GEN.fetch_add(1, Relaxed),
            warm: keep::WarmPool::default(),
            tail_bytes: 0,
            warm_cap: keep::WARM_CAP_NORMAL,
            admit: u64::MAX,
            over: 0,
            relief: 0,
            pending_decommits: Vec::new(),
            trimming: BTreeMap::new(),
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
        Self::written_at(self.base, page, order)
    }

    fn written_at(base: usize, page: u32, order: usize) -> bool {
        Self::written_range(base + page as usize * PAGE, PAGE << order)
    }

    /// Whether a storage read still writes any of the `len` bytes at `at`
    /// (counted, with its time).
    fn written_range(at: usize, len: usize) -> bool {
        let Some(f) = IN_FLIGHT.get() else { return false };
        let started = std::time::Instant::now();
        let written = f(at, len);
        add(IN_FLIGHT_ASKS, 1);
        add(IN_FLIGHT_NS, started.elapsed().as_nanos() as u64);
        written
    }

    /// The slots of `mask` (not 0) on small page `page` that a storage read
    /// still writes: one question for the span from the first to the last,
    /// and one a slot only where that span is written and holds more than one.
    fn written_slots(&self, page: u32, mask: u16) -> u16 {
        let at = self.address(page);
        slots_written(mask, |first, n| Self::written_range(at + first as usize * SLOT, n as usize * SLOT))
    }

    /// The resting slots of the class's small pages whose reads are done
    /// become free.
    fn settle_slots(&mut self, gpu: bool) {
        let mut pages = std::mem::take(&mut self.resting_small);
        pages.retain(|&page| {
            let mut s = self.small[&page];
            if s.gpu == gpu {
                let still = self.written_slots(page, s.resting);
                if still != s.resting {
                    s.resting = still;
                    self.set_small(page, s);
                }
            }
            s.resting != 0
        });
        self.resting_small = pages;
    }

    /// The first small page of the class with a free run of `n` slots.
    fn page_with_run(&self, n: u32, gpu: bool) -> Option<u32> {
        (n as usize..=16).filter_map(|run| self.runs[usize::from(gpu)][run].first().copied()).min()
    }

    /// A block nothing holds any more, its first `committed` pages
    /// committed, is kept for the next hand-out of its size ([`keep`]); with
    /// the switch off it goes back to the free ones and its pages to the
    /// system. Unless a storage read still writes it: then it rests as it is.
    fn give(&mut self, page: u32, order: usize, committed: u32) {
        if keep::keep_commit() {
            self.give_kept(page, order, committed);
        } else if self.written(page, order) {
            self.resting.push((page, order, committed));
            add(RESTED, 1);
        } else {
            self.decommit(page, committed);
            self.buddy.give(page, order);
        }
    }

    /// The resting blocks whose reads are done go back to the free ones (or
    /// are kept, as in [`State::give`]).
    fn settle(&mut self) {
        if keep::keep_commit() {
            return self.settle_kept();
        }
        let base = self.base;
        let (resting, buddy) = (&mut self.resting, &mut self.buddy);
        settle_resting(
            resting,
            |page, order| Self::written_at(base, page, order),
            |page, order, committed| {
                Self::decommit_at(base, page, committed, committed);
                buddy.give(page, order);
            },
        );
    }

    /// Commits `pages` pages from `page`, which a hand-out takes from the
    /// free ones, or past a kept block's own (none of them committed); false
    /// if the host refused.
    fn commit(&self, page: u32, pages: u32) -> bool {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_READWRITE, VirtualAlloc};
        let _zone = leonida_tracy::zone_fine!("streamed: arena pages committed");
        let started = std::time::Instant::now();
        let (at, len) = (self.address(page), pages as usize * PAGE);
        #[cfg(test)]
        if COMMITTED.load(Relaxed) + len as u64 > keep::tests::COMMIT_MOST.load(Relaxed) {
            return false;
        }
        // SAFETY: inside the arena's reservation, which is ours.
        let done = unsafe { VirtualAlloc(at as *const _, len, MEM_COMMIT, PAGE_READWRITE) };
        add(SYSTEM_NS, started.elapsed().as_nanos() as u64);
        if done.is_null() {
            tracing::error!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                error = std::io::Error::last_os_error().to_string(),
                "streamed memory: the host refused to commit pages of the arena; the hand-out is tried again once the \
                 pages kept for reuse went back, if there are any, and refused otherwise"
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
        Self::decommit_at(self.base, page, pages, pages);
    }

    /// Decommits `pages` pages from `page`, of which `committed` were; false
    /// if the host refused (said).
    fn decommit_at(base: usize, page: u32, pages: u32, committed: u32) -> bool {
        use windows_sys::Win32::System::Memory::{MEM_DECOMMIT, VirtualFree};
        #[cfg(test)]
        if keep::tests::FAIL_DECOMMIT.swap(false, Relaxed) {
            return false;
        }
        let _zone = leonida_tracy::zone_fine!("streamed: arena pages decommitted");
        let started = std::time::Instant::now();
        let (at, len) = (base + page as usize * PAGE, pages as usize * PAGE);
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
            return false;
        }
        add(DECOMMITS, 1);
        COMMITTED.fetch_sub(u64::from(committed) * PAGE as u64, Relaxed);
        true
    }

    /// A block that holds `bytes`, handed out as `kind`: it commits and
    /// counts the whole 64 KiB pages of `bytes` ([`charge_of`]).
    ///
    /// Not under `LEONIDA_PAGER_CHARGED`, and not quite the base with it off:
    /// a size above `u64::MAX - 0xFFFF` (no chunk the title makes) is now
    /// refused for room (`REFUSED_ROOM`, its order past the buddy's), where
    /// the title's rounding wrapped it to 0 and gave an empty block of order 0.
    fn block(&mut self, bytes: u64, kind: Kind, attempt: &mut Attempt) -> Result<usize, TakeError> {
        let order = order_for(bytes);
        let charge = charge_of(bytes);
        if order > MAX_ORDER {
            refuse(REFUSED_ROOM, charge);
            return Err(TakeError::Refused);
        }
        // At most 2^MAX_ORDER pages.
        let committed = (charge / PAGE as u64) as u32;
        let (page, tail) = self.take_pages(order, committed, attempt).inspect_err(|e| no_room(e, charge))?;
        self.blocks.insert(page, Block { order: order as u8, kind, committed, tail });
        self.tail_bytes += u64::from(tail) * PAGE as u64;
        self.counted += charge;
        Ok(self.address(page))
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
        self.tail_bytes -= u64::from(b.tail) * PAGE as u64;
        self.give(page, b.order as usize, b.committed + b.tail);
        self.counted = self.counted.saturating_sub(released_bytes(&b, bytes));
        // The buffers whose memory lies in it have their pieces released, and the
        // ray-tracing structures named in it end.
        crate::pieces::released(address, PAGE << b.order);
        crate::rt::released(address, PAGE << b.order);
        Some(b)
    }

    fn index(&mut self, page: u32, s: Small, on: bool) {
        let occupied = s.occupied();
        let run = if occupied == u16::MAX { 0 } else { longest_free(occupied).1 } as usize;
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
    /// unless it stands at the budget. Before a new page, the class's
    /// resting slots are looked at once a map (`attempt`, by class).
    fn slots(&mut self, t: &Locked, n: u32, gpu: bool, attempt: &mut Attempt) -> Result<usize, TakeError> {
        if n <= 15 {
            let class = usize::from(gpu);
            let mut found = self.page_with_run(n, gpu);
            if found.is_none() && !self.resting_small.is_empty() && !attempt.settled[class] {
                attempt.settled[class] = true;
                self.settle_slots(gpu);
                found = self.page_with_run(n, gpu);
            }
            if let Some(page) = found {
                let mut s = self.small[&page];
                let slot = first_fit(s.occupied(), n).expect("a page indexed by its longest free run has it");
                s.used |= (((1u32 << n) - 1) as u16) << slot;
                self.set_small(page, s);
                return Ok(self.address(page) + slot as usize * SLOT);
            }
        }
        let asked = u64::from(n) * SLOT as u64;
        if t.used() == t.budget() {
            attempt.over_budget = true;
            refuse(REFUSED_BUDGET, asked);
            return Err(TakeError::Refused);
        }
        let (page, _) = self.take_pages(0, 1, attempt).inspect_err(|e| no_room(e, asked))?;
        t.set_used(t.used() + PAGE as u64);
        self.counted += PAGE as u64;
        self.set_small(page, Small { gpu, used: ((1u32 << n) - 1) as u16, resting: 0 });
        add(SMALL_PAGES, 1);
        Ok(self.address(page))
    }

    /// Gives back `n` slots from `address` (the title's
    /// `xmem_pager_free_small`): a page handed out as a one-page block
    /// becomes a small page first, all of its slots handed out; a small page
    /// emptied goes back, and takes 64 KiB from the title's count. With
    /// [`slot_rest`], slots a storage read still writes rest on a page other
    /// slots keep (`published`: the title had the slots; not those of a
    /// refused map, which no read can have been given).
    fn unslot(&mut self, t: &Locked, address: usize, n: u32, what: &str, published: bool) {
        let Some(page) = self.page_of(address) else {
            breach(format_args!("{what}: {address:#x} is outside the arena; nothing is given back"));
            return;
        };
        let slot = ((address - self.address(page)) / SLOT) as u32;
        if n == 0 || slot + n > 16 || address % SLOT != 0 {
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
                    self.set_small(page, Small { gpu, used: u16::MAX, resting: 0 });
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
        crate::rt::released(address, (n as usize) << 12);
        if s.used != 0 {
            // (an emptied page is asked about as a whole by `give` below)
            let written = if published && slot_rest() { self.written_slots(page, mask) } else { 0 };
            if written != 0 {
                if s.resting == 0 {
                    self.resting_small.push(page);
                }
                s.resting |= written;
                add(RESTED_SLOTS, u64::from(written.count_ones()));
            }
            self.set_small(page, s);
            return;
        }
        if s.resting != 0 {
            self.resting_small.retain(|&p| p != page);
        }
        self.index(page, self.small[&page], false);
        self.small.remove(&page);
        self.give(page, 0, 1);
        t.release_used(PAGE as u64);
        self.counted = self.counted.saturating_sub(PAGE as u64);
        add(SMALL_EMPTIED, 1);
        // The title's pager unmaps it for both processors.
        let at = self.address(page);
        crate::texevents::unmapped(at, PAGE);
    }
}

/// Counts a chunk of `bytes` that found no room in the arena, but for one
/// tried again once kept blocks made some.
fn no_room(error: &TakeError, bytes: u64) {
    if *error == TakeError::Refused {
        refuse(REFUSED_ROOM, bytes);
    }
}

/// How a map's hand-out went.
enum Handed {
    Done,
    /// Undone, to be tried again: as [`TakeError::ReclaimAndRetry`].
    ReclaimAndRetry(Option<usize>),
    Refused(waited::Why),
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

/// In place of `xmem_pager_alloc_resource_map(cmds, map)`: every chunk of
/// the map gets its memory (the destination of each written in the map,
/// the map's base the first chunk's), or none does. True if they did.
///
/// # Safety
/// `map` is the title's resource map (`virtual_count` at +0,
/// `physical_count` at +1, the base at +8, the chunks from +16), alive and
/// the caller's for the call.
pub unsafe fn alloc_map(map: *mut u8) -> bool {
    for attempt in 0..=keep::MAX_RECLAIM_RETRIES {
        let caps = keep::cached_caps();
        let t = Locked::take();
        // SAFETY: by the contract.
        if !unsafe { map_fits(&t, map) } {
            return false;
        }
        let mut g = state();
        let Some(st) = g.as_mut() else {
            breach(format_args!("a resource map's hand-out before the arena was opened; it is refused"));
            return false;
        };
        st.set_caps(caps);
        // SAFETY: by the contract, with the title's lock held.
        let handed = unsafe { hand_out(&t, st, map, attempt < keep::MAX_RECLAIM_RETRIES) };
        st.enforce_cap(caps.keep);
        match handed {
            Handed::ReclaimAndRetry(order) => st.make_room(order, attempt == 0),
            // SAFETY: by the contract.
            Handed::Refused(why) => unsafe { refused_again(&t, map, why) },
            Handed::Done => {}
        }
        let pending = st.take_pending();
        drop(g);
        drop(t);
        keep::finish_decommits(pending);
        match handed {
            Handed::Done => {
                // SAFETY: by the contract.
                waited::served(|| unsafe { load_of(map) });
                return true;
            }
            Handed::Refused(_) => return false,
            Handed::ReclaimAndRetry(_) => {}
        }
    }
    // (The last try never asks for another.)
    false
}

/// `map` as [`waited`] knows it.
///
/// # Safety
/// As [`alloc_map`].
unsafe fn load_of(map: *mut u8) -> waited::Load {
    // SAFETY: the map's header and chunks, by the contract.
    unsafe { waited::Load::new([map.read(), map.add(1).read()], |i| chunk(map, i).add(2).read_unaligned()) }
}

/// `map` fits the budget by the title's estimate and was refused all the same,
/// for `why`: a small page more than the estimate counts, or no room.
///
/// # Safety
/// As [`alloc_map`], with the title's lock held.
unsafe fn refused_again(t: &Locked, map: *mut u8, why: waited::Why) {
    // SAFETY: by the contract.
    let load = unsafe { load_of(map) };
    match why {
        waited::Why::Room => waited::no_room(load),
        // (Let in, it finds its room at the next ask.)
        // SAFETY: by the contract.
        waited::Why::Budget => _ = waited::let_in(t, load, unsafe { estimate(map) }),
    }
}

/// The title's estimate of `map` against its budget, before any hand-out:
/// false (counted, and the pool starved) where it does not fit, nor is let in
/// for having waited long ([`waited`]).
///
/// # Safety
/// As [`alloc_map`].
unsafe fn map_fits(t: &Locked, map: *mut u8) -> bool {
    // SAFETY: by the contract.
    let total = unsafe { estimate(map) };
    // SAFETY: as above.
    if t.used().wrapping_add(total) > t.budget() && !waited::let_in(t, unsafe { load_of(map) }, total) {
        t.starve();
        refuse(REFUSED_BUDGET, total);
        return false;
    }
    true
}

/// The title's estimate of the pool's bytes `map` takes.
///
/// # Safety
/// As [`alloc_map`].
unsafe fn estimate(map: *mut u8) -> u64 {
    // SAFETY: the map's header and chunks, by the contract.
    let (virtuals, physicals) = unsafe { (usize::from(map.read()), usize::from(map.add(1).read())) };
    let count = virtuals + physicals;
    // SAFETY: as above.
    let size = |i: usize| unsafe { chunk(map, i).add(2).read_unaligned() };
    // Blocks by their 64 KiB, the slots of the small chunks (4 KiB each,
    // summed in 32 bits) by the 64 KiB pages they would fill together.
    let (mut slots, mut blocks) = (0u32, 0u64);
    for i in 0..count {
        let s = size(i);
        if s.wrapping_add(4095) < 0x10000 {
            slots = slots.wrapping_add((s.wrapping_add(4095) & 0xF000) as u32);
        } else {
            blocks = blocks.wrapping_add(round64k(s));
        }
    }
    blocks.wrapping_add(u64::from(slots.wrapping_add(0xFFFF) & 0xFFFF_0000))
}

/// Every chunk of `map` gets its memory, or none does. `allow_reclaim`: a map
/// that finds kept blocks in its way says so instead of being refused.
///
/// # Safety
/// As [`alloc_map`], with the title's lock held.
unsafe fn hand_out(t: &Locked, st: &mut State, map: *mut u8, allow_reclaim: bool) -> Handed {
    // SAFETY: the map's header and chunks, by the contract.
    let (virtuals, physicals) = unsafe { (usize::from(map.read()), usize::from(map.add(1).read())) };
    let count = virtuals + physicals;
    // SAFETY: as above.
    let size = |i: usize| unsafe { chunk(map, i).add(2).read_unaligned() };
    let mut done = 0;
    let mut attempt = Attempt::new(allow_reclaim);
    let mut failed = None;
    for i in 0..count {
        let s = size(i);
        let gpu = i >= virtuals;
        let at = if s < BIG {
            st.slots(t, slots_for(s), gpu, &mut attempt)
        } else {
            st.block(s, if gpu { Kind::Gpu } else { Kind::Cpu }, &mut attempt)
        };
        let at = match at {
            Ok(at) => at,
            Err(error) => {
                failed = Some(error);
                break;
            }
        };
        // SAFETY: as above.
        unsafe { chunk(map, i).add(1).write_unaligned(at as u64) };
        done += 1;
    }
    if let Some(error) = failed {
        // What was handed out goes back, the last first; the title's count
        // keeps only what its small pages did.
        for i in (0..done).rev() {
            let s = size(i);
            // SAFETY: as above.
            let at = unsafe { chunk(map, i).add(1).read_unaligned() } as usize;
            if s < BIG {
                st.unslot(t, at, slots_for(s), "a refused map's hand-out back", false);
            } else {
                let kind = if i >= virtuals { Kind::Gpu } else { Kind::Cpu };
                let _ = st.unblock(at, s, kind, "a refused map's hand-out back");
            }
        }
        if let TakeError::ReclaimAndRetry(order) = error {
            return Handed::ReclaimAndRetry(order);
        }
        add(REFUSED_MAPS, 1);
        return Handed::Refused(if attempt.over_budget { waited::Why::Budget } else { waited::Why::Room });
    }
    for i in 0..count {
        let s = size(i);
        let gpu = i >= virtuals;
        if s >= BIG {
            t.set_used(t.used().wrapping_add(charge_of(s)));
            add(if gpu { BLOCKS_GPU } else { BLOCKS_CPU }, 1);
        } else {
            add(if gpu { SLOTS_GPU } else { SLOTS_CPU }, 1);
        }
    }
    t.peak();
    // SAFETY: as above; the title's map takes its first chunk's address as
    // its base (whatever +24 holds when the map is empty).
    unsafe { map.add(8).cast::<u64>().write_unaligned(map.add(24).cast::<u64>().read_unaligned()) };
    Handed::Done
}

/// The slots of a small chunk of `size` bytes; a chunk of no bytes takes
/// one, so that its address is its own.
fn slots_for(size: u64) -> u32 {
    (size.wrapping_add(4095) >> 12).clamp(1, 16) as u32
}

/// In place of `xmem_pager_free_resource_map(cmds, map)`: the map's chunks
/// go back, but with a page count at +2 (`small_pages`) the last virtual
/// chunk keeps its first `small_pages` slots (as a small page), and the
/// title's loop then walks one chunk fewer from the first.
///
/// # Safety
/// As [`alloc_map`].
pub unsafe fn free_map(map: *mut u8) {
    let caps = keep::cached_caps();
    // SAFETY: by the contract.
    let pending = unsafe { give_map(map, caps) };
    // With both locks given back: what is not kept goes to the system, and
    // the thread this wakes takes the title's.
    keep::finish_decommits(pending);
    park::freed();
}

/// [`free_map`] itself. Returns the pages that go back to the system.
///
/// # Safety
/// As [`alloc_map`].
unsafe fn give_map(map: *mut u8, caps: keep::Caps) -> Option<keep::PendingBatch> {
    let t = Locked::take();
    // SAFETY: the map's header, by the contract.
    let (mut virtuals, physicals, kept) =
        unsafe { (usize::from(map.read()), usize::from(map.add(1).read()), map.add(2).cast::<u16>().read_unaligned()) };
    // SAFETY: the map's chunks.
    let field = |i: usize, f: usize| unsafe { chunk(map, i).add(f).read_unaligned() };
    let mut g = state();
    let Some(st) = g.as_mut() else {
        breach(format_args!("a resource map's release before the arena was opened; nothing is given back"));
        return None;
    };
    st.set_caps(caps);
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
            st.unslot(&t, at, slots_for(size), "a map's small chunk", true);
            add(if gpu { FREED_SLOTS_GPU } else { FREED_SLOTS_CPU }, 1);
            continue;
        }
        let Some(block) = st.unblock(at, size, if gpu { Kind::Gpu } else { Kind::Cpu }, "a map's chunk") else {
            continue;
        };
        let bytes = released_bytes(&block, size);
        note_released(&block, size);
        t.release_used(bytes);
        add(if gpu { FREED_GPU } else { FREED_CPU }, 1);
        if gpu {
            crate::texevents::unmapped(at, bytes as usize);
        }
    }
    st.enforce_cap(caps.keep);
    st.take_pending()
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
            st.unslot(t, at + (usize::from(kept) << 12), 16 - u32::from(kept & 0xF), "a trim", true);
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
        st.unslot(t, at + (usize::from(kept) << 12), n - u32::from(kept), "a trim of a small chunk", true);
    }
}

/// The bytes a block `b` given back with the release's size `size` takes
/// off the counts: with [`charged_release`] on, what it was charged when
/// handed out (its committed pages); off, the release's size rounded to 64
/// KiB, as before. Counts nothing: [`note_released`] does, once a release.
/// Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.
fn released_bytes(b: &Block, size: u64) -> u64 {
    if !charged_release() {
        return round64k(size);
    }
    u64::from(b.committed) * PAGE as u64
}

/// A map's block `b` given back with the size `size` (`give_map`, once a
/// release): a size whose pages differ from those charged is counted in
/// [`CHARGED`], with the bytes the charge set right.
fn note_released(b: &Block, size: u64) {
    let charged = u64::from(b.committed) * PAGE as u64;
    let asked = charge_of(size);
    if charged_release() && asked != charged {
        CHARGED[0].fetch_add(1, Relaxed);
        CHARGED[2].fetch_add(asked.abs_diff(charged), Relaxed);
    }
}

/// The INFO line of [`CHARGED`]: where a count moved since the last one, at
/// most every [`REFUSALS_EVERY`] (none in a run where nothing moves).
fn charged_line() {
    let now: [u64; 3] = std::array::from_fn(|i| CHARGED[i].load(Relaxed));
    let mut said = CHARGED_SAID.lock().unwrap_or_else(|e| e.into_inner());
    if now == said.0 || said.1.is_some_and(|at| at.elapsed() < REFUSALS_EVERY) {
        return;
    }
    tracing::info!(
        "streamed memory, charged releases (LEONIDA_PAGER_CHARGED) since the start: {} blocks given back with a size \
         whose pages differ from those charged ({} MB set right in the counts), {} releases stopped at a count of 0",
        now[0],
        now[2] >> 20,
        now[1]
    );
    *said = (now, Some(std::time::Instant::now()));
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
/// Slots given back under a read on a small page other slots keep
/// ([`State::unslot`]).
const RESTED_SLOTS: usize = 17;
const RESTED: usize = 21;
const COMMITS: usize = 22;
const DECOMMITS: usize = 23;
/// Nanoseconds in the system's commits and decommits.
const SYSTEM_NS: usize = 24;
/// Asks whether a storage read writes a block ([`State::written`]), and
/// the nanoseconds in them.
const IN_FLIGHT_ASKS: usize = 25;
const IN_FLIGHT_NS: usize = 26;
/// The bytes asked for by the hand-outs refused for the budget and for room
/// (a refused map's estimate; a refused chunk's blocks or slots).
const REFUSED_BUDGET_BYTES: usize = 27;
const REFUSED_ROOM_BYTES: usize = 28;
/// Hand-outs served from kept blocks, those that found none, and kept blocks
/// given back to the system ([`keep`]).
const WARM_HITS: usize = 29;
const WARM_MISSES: usize = 30;
const WARM_EVICTED: usize = 31;
const COUNTS: usize = 32;

static FRAME: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
static BREACHES: AtomicU64 = AtomicU64::new(0);
/// Bytes of the arena committed now.
static COMMITTED: AtomicU64 = AtomicU64::new(0);

fn add(i: usize, n: u64) {
    FRAME[i].fetch_add(n, Relaxed);
}

/// A hand-out of `bytes` refused for the reason `i` ([`REFUSED_BUDGET`] or
/// [`REFUSED_ROOM`]): counted, and its bytes summed.
fn refuse(i: usize, bytes: u64) {
    add(i, 1);
    if i == REFUSED_BUDGET {
        BUDGET_REFUSALS.fetch_add(1, Relaxed);
    }
    add(if i == REFUSED_BUDGET { REFUSED_BUDGET_BYTES } else { REFUSED_ROOM_BYTES }, bytes);
    park::refused();
}

/// The shortest time between two INFO lines of refused hand-outs.
const REFUSALS_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Hand-outs refused for the title's budget and for room in the arena: how
/// many, and the bytes they asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Refused {
    budget: u64,
    budget_bytes: u64,
    room: u64,
    room_bytes: u64,
}

/// Hand-outs refused since the last INFO line about them, so a pool held at
/// its budget shows in the log of every build (the frame line below is DEBUG
/// only) without a line each frame (#375).
struct Refusals {
    /// When the last line was said; `None` before the first.
    said: Option<std::time::Instant>,
    sum: Refused,
}

impl Refusals {
    const fn new() -> Self {
        Self {
            said: None,
            sum: Refused { budget: 0, budget_bytes: 0, room: 0, room_bytes: 0 },
        }
    }

    /// Adds the refusals of one report. Returns the refusals to say now and
    /// the time since the last line (`None` for the first), at most once a
    /// [`REFUSALS_EVERY`]; the sums start again from zero once said.
    fn note(
        &mut self,
        now: std::time::Instant,
        r: Refused,
    ) -> Option<(Refused, Option<std::time::Duration>)> {
        let sum = &mut self.sum;
        // Saturating: a garbage estimate must not panic a debug build.
        sum.budget = sum.budget.saturating_add(r.budget);
        sum.budget_bytes = sum.budget_bytes.saturating_add(r.budget_bytes);
        sum.room = sum.room.saturating_add(r.room);
        sum.room_bytes = sum.room_bytes.saturating_add(r.room_bytes);
        if sum.budget == 0 && sum.room == 0 {
            return None;
        }
        let since = self.said.map(|s| now.saturating_duration_since(s));
        if since.is_some_and(|d| d < REFUSALS_EVERY) {
            return None;
        }
        self.said = Some(now);
        Some((std::mem::take(&mut self.sum), since))
    }

    /// Whether refusals are summed but not said yet.
    fn held(&self) -> bool {
        self.sum != Refused::default()
    }
}

/// Whether a report must take [`REFUSALS`]' lock: it has refusals (or their
/// bytes) to add, or some are held for a later line.
fn must_note(r: Refused, held: bool) -> bool {
    held || r != Refused::default()
}

/// The INFO line of the refusals `r` said `since` the last (`None`: since
/// the start), with the title's pool's use and budget in bytes and where
/// the budget came from ([`budget_from`]).
fn refusals_line(
    r: Refused,
    since: Option<std::time::Duration>,
    used: u64,
    budget: u64,
    from: &str,
) -> String {
    let mb = |b: u64| b as f64 / (1 << 20) as f64;
    let since = since.map_or_else(
        || "since the start".to_owned(),
        |d| format!("in the last {} s", d.as_secs()),
    );
    let refusals = if r.budget == 1 { "refusal" } else { "refusals" };
    format!(
        "streamed memory: {} {refusals} of {:.1} MB in all for the title's budget and {} of {:.1} MB \
         for room in the arena {since} (in use {:.1} MB of a {:.1} MB budget, {from}); while \
         refused, the title may show lower-detail or missing streamed models and textures",
        r.budget,
        mb(r.budget_bytes),
        r.room,
        mb(r.room_bytes),
        mb(used),
        mb(budget),
    )
}

/// Refusals for the title's budget in one line's period (at least
/// [`REFUSALS_EVERY`]) from which a budget asked for at launch is said to
/// keep the pool full; start-up blips are a few.
const STARVED_REFUSALS: u64 = 10_000;

/// Whether the refusals `r` of one line show the budget asked for at launch
/// ([`BUDGET_ASKED`]) keeping the pool full. Judged by the count, not the
/// pool's use: a period with millions of refusals still had more than a MB
/// free. A budget the user did not set never is.
fn starved_by_asked_budget(r: Refused, from: u8) -> bool {
    from == BUDGET_ASKED && r.budget >= STARVED_REFUSALS
}

/// The WARN line, said once, of the refusals `r` said `since` the last under
/// a `budget` (bytes) asked for at launch ([`starved_by_asked_budget`]).
/// A pool kept full this way also holds the title's scripted prestreams,
/// and its own streaming deadlock check then ends the run (`0x80000003`
/// at title+0x2279daa).
fn starved_line(r: Refused, since: Option<std::time::Duration>, budget: u64) -> String {
    let since = since.map_or_else(
        || "since the start".to_owned(),
        |d| format!("in the last {} s", d.as_secs()),
    );
    format!(
        "streamed memory: the title's budget of {} MB was asked for at launch, and {} streamed loads were \
         refused for it {since}; the title asks for them again, so streamed models and textures stay \
         lower-detail or missing, and a scripted streaming wait can end the run (0x80000003 at +0x2279daa). \
         If the card has the memory, raise the streaming budget (the launcher's, the settings menu's \
         stream_budget, or --stream-budget) or leave it at default",
        budget >> 20,
        r.budget,
    )
}

/// Whether [`starved_line`] was said.
static STARVED_SAID: AtomicBool = AtomicBool::new(false);

/// Whether the refusals `r` under a budget from `from` say the WARN line
/// now: they starve streaming ([`starved_by_asked_budget`]) and `said`
/// ([`STARVED_SAID`] in a run) was not yet set, which this sets.
fn starved_say_once(said: &AtomicBool, r: Refused, from: u8) -> bool {
    starved_by_asked_budget(r, from) && !said.swap(true, Relaxed)
}

static REFUSALS: Mutex<Refusals> = Mutex::new(Refusals::new());
/// [`Refusals::held`] as of the last report, so a report with nothing
/// refused and nothing held skips the lock.
static REFUSALS_HELD: AtomicBool = AtomicBool::new(false);

/// The title's streamed pool's use and budget, in bytes.
fn title_use() -> (u64, u64) {
    let t = title();
    // SAFETY: the title's counters, eight bytes each in its image; read
    // without its lock, for the log.
    unsafe {
        (
            (t.used as *const u64).read_volatile(),
            (t.budget as *const u64).read_volatile(),
        )
    }
}

// ---------------------------------------------------------------------------
// The elastic budget (`LEONIDA_STREAM_BUDGET_ELASTIC`).
//
// The automatic budget of a small card ([`lower_budget`]) is a third of its
// budget, which a world keeps full: the title is refused tens of millions
// of loads a minute and its fit lowers the level caps of its textures. With
// the elastic budget on, that third is a floor: while the title is refused
// for the budget and the card is a step or more under its target
// (`crate::cardmem::Figures::target`: the budget, less a small card's
// margin where it has one, less a sixteenth of it and at least 256 MB), the
// pool's budget rises by [`ELASTIC_STEP`] a frame, up to the title's own;
// once nothing has been refused for [`ELASTIC_CALM`] frames, or as soon as
// the card is past its target (but not within [`ELASTIC_HOLD`] frames of a
// rise: the step between the two is a band a card at its target stays in),
// it steps down again toward the floor, never under what the pool holds then
// (rounded up to a step): a budget under the pool's use had the title retry
// without end and shed slowly (`crate::cardmem` module comment). What the
// pool holds past the floor is given back only as the title lets it go.
// The category budgets stay as [`lower_budget`] set them.
//
// Free space in the placed textures' heaps (`crate::texheap`), less the one
// heap the allocator keeps, is card memory already counted in the use that
// the pool's next textures go to first: it takes the place of as much of
// the pool's growth the card has not shown yet, but the card's own use must
// still be a step under its target (past it, `crate::mips` frees that space
// to come back under, and it is no room). A hand-out counts in the pool at
// once and on the card only when its textures are placed, frames later: the
// pool's growth the card has not shown yet counts as card use
// ([`card_ahead`]); the step down after a rise waits [`ELASTIC_HOLD`] frames
// for the same reason.
//
// Adapted from skuza-oss/vodka 3fa131b and 0585b40 (GPL-3.0-or-later): the
// step, the calm, the floor at the pool's use, the heaps' room and the
// check again under the title's lock are theirs; the bounds (the automatic
// budget to the title's own, theirs the title's own to the arena), the
// switch, the step down past the target while refused, the band and the
// hold after a rise, the growth not yet on the card, the frame's call and
// the line are ours.

/// How far the pool's budget moves in one frame.
const ELASTIC_STEP: u64 = 32 << 20;
/// Frames in a row without a refusal for the budget before it steps down.
const ELASTIC_CALM: u64 = 300;
/// Frames after a rise before the budget may step down ([`elastic_next`]):
/// the rise's loads reach the card over a few frames.
const ELASTIC_HOLD: u64 = 10;
/// The shortest time between two INFO lines of the elastic budget.
const ELASTIC_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// Frames the pool's growth is waited for on the card ([`card_ahead`]): past
/// them, what it has not shown is taken for memory that is not the card's
/// (the CPU's chunks).
const LANDING_FRAMES: u64 = 30;
/// Frames in a row in which loads were refused and the pool's use stood still
/// ([`STILL`]) before the budget rises past the card's target ([`waits_next`]).
const WAITS_FRAMES: u64 = 240;
/// Frames between two such rises: what the title asks for may be larger than one.
const WAITS_EVERY: u64 = 15;
/// The pool's use stands still while it is this close to where it was.
const STILL: u64 = 2 << 20;

/// The elastic budget's floor and ceiling in bytes ([`elastic_bounds`]);
/// 0: not armed, the budget stays where [`lower_budget`] left it. The
/// ceiling is stored first and the floor released after it: a reader that
/// acquires a floor that is not 0 reads the ceiling that goes with it.
static ELASTIC: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Refusals for the title's budget since the start, never reset: a reader
/// takes differences.
static BUDGET_REFUSALS: AtomicU64 = AtomicU64::new(0);

/// [`BUDGET_REFUSALS`] now: another count than before says the title's
/// streaming wants room (`crate::cardmem::placeline`).
pub(crate) fn budget_refusals() -> u64 {
    BUDGET_REFUSALS.load(Relaxed)
}

/// The bounds of the elastic budget, if it is armed: with the budget
/// automatic for a small card (`from`, [`BUDGET_AUTO`]) and the switch `on`,
/// the automatic budget `floor` to the title's own `own`, both in bytes. A
/// budget the player set ([`BUDGET_ASKED`]: the settings menu's
/// `stream_budget` or `--stream-budget`) always stands.
fn elastic_bounds(from: u8, on: bool, floor: u64, own: u64) -> Option<[u64; 2]> {
    let ceiling = own & !0xFFFF;
    (from == BUDGET_AUTO && on && floor != 0 && floor < ceiling).then_some([floor, ceiling])
}

/// The budget `floor` replaced the title's own `own` (bytes), for the
/// launch's ask `launch` (0: none): the elastic budget is armed between them
/// where it is automatic for a small card ([`elastic_bounds`]) and not
/// switched off (by default it is over three fifths, `fifths`:
/// `crate::perf_flags::stream_budget_elastic`). The switch is read only
/// there. Where the budget came from ([`lowered_from`]).
fn elastic_arm(launch: u64, floor: u64, own: u64, fifths: bool) -> u8 {
    let on = || crate::perf_flags::stream_budget_elastic(fifths);
    let (from, armed) = lowered_from(&ELASTIC, launch, on, floor, own);
    let Some([floor, ceiling]) = armed else { return from };
    // The refusals before the first armed frame are not that frame's.
    ELASTIC_FRAMES.lock().unwrap_or_else(|e| e.into_inner()).seen = BUDGET_REFUSALS.load(Relaxed);
    tracing::info!(
        "streamed memory: elastic budget on (LEONIDA_STREAM_BUDGET_ELASTIC): the pool's budget moves between {} MB \
         and {} MB by {} MB a frame, while the card has room under its target",
        floor >> 20,
        ceiling >> 20,
        ELASTIC_STEP >> 20
    );
    from
}

/// Where the budget `floor` that replaced the title's own `own` came from,
/// for the launch's ask `launch` (0: none): [`BUDGET_ASKED`] or
/// [`BUDGET_AUTO`], and the elastic budget armed in `cell` from it
/// ([`elastic_arm_in`]).
fn lowered_from(
    cell: &[AtomicU64; 2],
    launch: u64,
    on: impl FnOnce() -> bool,
    floor: u64,
    own: u64,
) -> (u8, Option<[u64; 2]>) {
    let from = if launch != 0 { BUDGET_ASKED } else { BUDGET_AUTO };
    (from, elastic_arm_in(cell, from, on, floor, own))
}

/// [`elastic_arm`] into `cell`: the bounds stored and returned if armed;
/// the switch `on` is asked only for a budget from [`BUDGET_AUTO`].
fn elastic_arm_in(cell: &[AtomicU64; 2], from: u8, on: impl FnOnce() -> bool, floor: u64, own: u64) -> Option<[u64; 2]> {
    if from != BUDGET_AUTO {
        return None;
    }
    let [floor, ceiling] = elastic_bounds(from, on(), floor, own)?;
    cell[1].store(ceiling, Relaxed);
    cell[0].store(floor, std::sync::atomic::Ordering::Release);
    Some([floor, ceiling])
}

/// The armed bounds `[floor, ceiling]` of `cell`; `None`: not armed.
fn elastic_armed(cell: &[AtomicU64; 2]) -> Option<[u64; 2]> {
    let floor = cell[0].load(std::sync::atomic::Ordering::Acquire);
    (floor != 0).then(|| [floor, cell[1].load(Relaxed)])
}

/// The card as the elastic budget goes by it, in bytes: its use `used`
/// against its `target`, and `ahead`, what that use will be once what the
/// pool holds is placed (the use less the free space of the textures' heaps,
/// plus the pool's growth it has not shown yet, [`card_ahead`]).
#[derive(Clone, Copy, Debug)]
struct Card {
    used: u64,
    ahead: u64,
    target: u64,
}

/// Where [`card_ahead`] last saw the pool's growth shown on the card: the
/// card's use less its heaps' room, the pool's use then, and the frames
/// since.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Landing {
    card: u64,
    pool: u64,
    frames: u64,
}

/// What the card will hold once the pool's growth since `mark` is placed:
/// `card` (its use less its heaps' room) plus the part of the pool's growth
/// (`pool` now against the mark's) the card has not shown. The mark moves to
/// now once the card has shown it all, or after [`LANDING_FRAMES`].
fn card_ahead(mark: &mut Landing, card: u64, pool: u64) -> u64 {
    let grown = pool.saturating_sub(mark.pool);
    let shown = card.saturating_sub(mark.card);
    mark.frames += 1;
    if shown >= grown || mark.frames > LANDING_FRAMES {
        *mark = Landing { card, pool, frames: 0 };
        return card;
    }
    card + (grown - shown)
}

/// The elastic budget's next value, in bytes: `budget` now between `floor`
/// and `ceiling`, the pool's use `used`, `refused` refusals for the budget
/// since the last frame, `calm` frames in a row without any, the card, and
/// `since_rise` frames since the budget last rose.
/// It rises only on a card a step or more under its target, with a step of
/// room left there too once the pool's holdings are placed; past the target
/// it steps down, refused or not, but not within [`ELASTIC_HOLD`] frames of
/// a rise. The step between the two is the band a card that sits at its
/// target stays in: without it, such a card rose and stepped down a frame
/// out of two, every step down under the title's lock.
/// Adapted from skuza-oss/vodka 3fa131b (GPL-3.0-or-later).
#[allow(clippy::too_many_arguments)] // one frame's figures
fn elastic_next(
    budget: u64,
    floor: u64,
    ceiling: u64,
    used: u64,
    refused: u64,
    calm: u64,
    card: Card,
    since_rise: u64,
) -> u64 {
    let over = card.used > card.target;
    let room = card.used + ELASTIC_STEP <= card.target && card.ahead + ELASTIC_STEP <= card.target;
    if refused > 0 && room && budget < ceiling {
        return (budget + ELASTIC_STEP).min(ceiling);
    }
    if since_rise < ELASTIC_HOLD {
        return budget;
    }
    if budget > floor && (over || (refused == 0 && calm >= ELASTIC_CALM)) {
        // Never under the pool's use, rounded up to a step.
        let keep = floor.max(used.div_ceil(ELASTIC_STEP) * ELASTIC_STEP);
        return budget.saturating_sub(ELASTIC_STEP).max(keep).min(budget);
    }
    budget
}

/// Frames the pool's use has stood still with loads refused in each, counted on
/// from `frames` and the use `at` which that began.
fn still(frames: u64, at: u64, used: u64, refused: u64) -> (u64, u64) {
    if refused > 0 && used.abs_diff(at) < STILL { (frames + 1, at) } else { (0, used) }
}

/// The budget where the title waits for loads that never come: after
/// [`WAITS_FRAMES`] frames of `waited` a step more every [`WAITS_EVERY`], up to
/// `ceiling` and while Windows still has the step and one more for us on the
/// card (`whole`, all of its budget). None: it does not wait so.
///
/// At its target with everything in the pool in use the budget could neither
/// rise nor fall. The title's map asked for its pictures 260,000 times a second
/// then, for minutes, and the player could not leave it (a card of 6 GB in a PC
/// with 8 GB, which kept [`ceiling_now`] down as well). A little over the target
/// is better than that; the budget falls again as the title lets go.
fn waits_next(waited: u64, budget: u64, ceiling: u64, card: u64, whole: u64) -> Option<u64> {
    let past = waited.checked_sub(WAITS_FRAMES)?;
    let room = budget < ceiling && card + 2 * ELASTIC_STEP <= whole;
    Some(if past % WAITS_EVERY == 0 && room { (budget + ELASTIC_STEP).min(ceiling) } else { budget })
}

/// How high the elastic budget, `budget` now, may go this frame: more streamed
/// memory is more of the PC's too, so no higher while that is `short`
/// (`crate::ram`). Its steps down go on.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn ceiling_now(ceiling: u64, budget: u64, short: bool) -> u64 {
    if short { ceiling.min(budget) } else { ceiling }
}

/// The elastic budget's frames: what [`frame_begins`] carries from one to
/// the next, and what it did since the last line ([`elastic_line`]).
struct Elastic {
    /// [`BUDGET_REFUSALS`] at the last frame, and frames since a refusal.
    seen: u64,
    calm: u64,
    /// Frames since the budget last rose ([`ELASTIC_HOLD`]).
    since_rise: u64,
    /// Steps up and down since the last line, and their bytes.
    rises: u64,
    risen: u64,
    falls: u64,
    fallen: u64,
    /// [`BUDGET_REFUSALS`] at the last line, and when it was said.
    said_refusals: u64,
    said: Option<std::time::Instant>,
    /// The card's use and target at the last frame, in bytes.
    card: u64,
    target: u64,
    /// Where the pool's growth was last seen on the card ([`card_ahead`]).
    landing: Landing,
    /// [`still`]'s count, and the use it began at; the times it came to a rise.
    waited: u64,
    waited_at: u64,
    past_target: u64,
}

static ELASTIC_FRAMES: Mutex<Elastic> = Mutex::new(Elastic {
    seen: 0,
    calm: 0,
    since_rise: ELASTIC_HOLD,
    rises: 0,
    risen: 0,
    falls: 0,
    fallen: 0,
    said_refusals: 0,
    said: None,
    card: 0,
    target: 0,
    landing: Landing { card: 0, pool: 0, frames: 0 },
    waited: 0,
    waited_at: 0,
    past_target: 0,
});

// ---------------------------------------------------------------------------
// The textures' budget lowered in play (`crate::roomfirst::ask`).
//
// The title's own means to stream less is its stream tick: every frame it reads each
// category's budget and use, and has the owners in a category over its budget go to
// a coarser band. The first category, by far the largest (1,190 of 1,680 MB on an 8 GB
// card), alone goes down here: the others are kinds of their own, of which some hold
// little more than what is on screen. What its textures leave must not go to the loads
// the pool refused before, so the pool's budget follows its use down by as much, never
// under it.

/// The first category's budget and the pool's before anything was taken off them, once
/// something was.
static WHOLE: Mutex<Option<[u64; 2]>> = Mutex::new(None);

/// Whether the budgets are lowered in play for the card's room just now ([`thin`]); no while another thread is at it.
fn lowered_for_room() -> bool {
    WHOLE.try_lock().is_ok_and(|whole| whole.is_some())
}

/// The title's budget for its first category of textures, whole, and what they use of it;
/// 0 where the allocator does not serve the title.
pub(crate) fn textures() -> [u64; 2] {
    let Some(t) = TITLE.get().filter(|t| t.categories != 0 && ARENA[1].load(Relaxed) != 0) else { return [0; 2] };
    // SAFETY: the title's first category budget and use, eight bytes each in its mapped
    // image; the use is a counter it adds to from any thread.
    let [budget, used] = unsafe { [t.categories, t.categories_used].map(|at| (at as *const u64).read_volatile()) };
    let whole = WHOLE.lock().unwrap_or_else(|e| e.into_inner()).map_or(budget, |[textures, _]| textures);
    // (Under zero between two threads' counts.)
    [whole, if used > i64::MAX as u64 { 0 } else { used }]
}

/// `off` bytes off the textures' budget, and `less` off the pool's as its use goes
/// down; 0 of both: whole again. To be called again while the use goes down.
pub(crate) fn thin(off: u64, less: u64) {
    let [textures, _] = textures();
    let mut whole = WHOLE.lock().unwrap_or_else(|e| e.into_inner());
    if textures == 0 || off == 0 && whole.is_none() {
        return;
    }
    let t = title();
    let (used, now) = title_use();
    let [textures, pool] = *whole.get_or_insert([textures, now]);
    // SAFETY: the title's first category budget, an aligned write of eight bytes in its
    // image, which its stream tick reads once a frame.
    unsafe { (t.categories as *mut u64).write_volatile(textures.saturating_sub(off) & !0xFFFF) };
    // (The elastic budget moves the pool's by the card's room, which is asked down too.)
    if elastic_armed(&ELASTIC).is_none() {
        let next = pool_thinned(pool, less, used);
        if next > now {
            // SAFETY: the title's pool budget, as in [`frame_begins`]: a higher one
            // needs no lock.
            unsafe { (t.budget as *mut u64).write_volatile(next) };
            park::freed();
        } else if next < now {
            elastic_apply(&Locked::take(), |used, _| pool_thinned(pool, less, used));
        }
    }
    if off == 0 {
        *whole = None;
    }
}

/// The pool's budget `pool` with `less` taken off it, no lower than its use `used`.
fn pool_thinned(pool: u64, less: u64, used: u64) -> u64 {
    pool.saturating_sub(less).max(used.div_ceil(ELASTIC_STEP) * ELASTIC_STEP).min(pool)
}

/// Free space in the placed textures' heaps less the one heap the allocator
/// keeps: room under the card's target the pool's next textures take first.
/// Adapted from skuza-oss/vodka 3fa131b (GPL-3.0-or-later).
fn texture_heap_room() -> u64 {
    crate::texheap::bytes()
        .map_or(0, |[heaps, taken]| heaps.saturating_sub(taken).saturating_sub(crate::texheap::block()))
}

/// A step down written as `step` gives it from the title's use and budget
/// read under its lock `l`: a hand-out may have taken the room of the step
/// while this thread waited for the lock. A step that would now rise is not
/// taken here. The budget before and after.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
fn elastic_apply(l: &Locked, step: impl FnOnce(u64, u64) -> u64) -> (u64, u64) {
    let budget = l.budget();
    let next = step(l.used(), budget).min(budget);
    if next != budget {
        l.set_budget(next);
    }
    (budget, next)
}

/// A title frame begins (`crate::frame`): the elastic budget takes its
/// step, if it is armed. A rise is written without the title's lock: this
/// is the budget's only writer once the title runs, an aligned write of
/// eight bytes is whole, and a higher budget cannot leave the pool's use
/// over it. Only a step down takes the lock, to look at the use again.
pub(crate) fn frame_begins() {
    change::frame_begins();
    let Some([floor, ceiling]) = elastic_armed(&ELASTIC) else { return };
    let mut e = match ELASTIC_FRAMES.try_lock() {
        Ok(e) => e,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    let Some(f) = crate::cardmem::figures() else { return };
    let total = BUDGET_REFUSALS.load(Relaxed);
    let refused = total.saturating_sub(std::mem::replace(&mut e.seen, total));
    e.calm = if refused > 0 { 0 } else { e.calm.saturating_add(1) };
    let (used, budget) = title_use();
    let ahead = card_ahead(&mut e.landing, f.used.saturating_sub(texture_heap_room()), used);
    let card = Card { used: f.used, ahead, target: f.target() };
    (e.card, e.target) = (card.used, card.target);
    e.since_rise = e.since_rise.saturating_add(1);
    let (calm, since_rise) = (e.calm, e.since_rise);
    (e.waited, e.waited_at) = still(e.waited, e.waited_at, used, refused);
    let waits = waits_next(e.waited, budget, ceiling, card.used, f.budget).filter(|_| crate::perf_flags::stream_budget_waits());
    let ceiling = ceiling_now(ceiling, budget, crate::ram::short());
    let step = |used, budget| elastic_next(budget, floor, ceiling, used, refused, calm, card, since_rise);
    let next = waits.unwrap_or_else(|| step(used, budget));
    if waits.is_some() && next > budget {
        e.past_target += 1;
        if e.past_target == 1 {
            tracing::info!(
                "streamed memory: the title asked {WAITS_FRAMES} frames in a row for loads that had no room, and nothing in the \
                 pool went: its budget rises past the card's target (LEONIDA_STREAM_BUDGET_WAITS)"
            );
        }
    }
    if next > budget {
        // SAFETY: the title's pool budget, eight bytes in its image (above).
        unsafe { (title().budget as *mut u64).write_volatile(next) };
        e.since_rise = 0;
        e.rises += 1;
        e.risen += next - budget;
        // A streaming thread parked on a refusal asks again.
        park::freed();
    } else if next < budget {
        let (before, after) = elastic_apply(&Locked::take(), step);
        if after < before {
            e.falls += 1;
            e.fallen += before - after;
        }
    }
}

/// The elastic budget's INFO line, at most once an [`ELASTIC_EVERY`] and
/// only when the budget moved or loads were refused, from the allocator's
/// line on the present's path: it never waits for the frame's step.
fn elastic_line() {
    let Some([floor, ceiling]) = elastic_armed(&ELASTIC) else { return };
    let mut e = match ELASTIC_FRAMES.try_lock() {
        Ok(e) => e,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    let now = std::time::Instant::now();
    if e.said.is_some_and(|s| now.saturating_duration_since(s) < ELASTIC_EVERY) {
        return;
    }
    let since = e.said.replace(now).map(|s| now.saturating_duration_since(s));
    let total = BUDGET_REFUSALS.load(Relaxed);
    let refused = total.saturating_sub(std::mem::replace(&mut e.said_refusals, total));
    if e.rises == 0 && e.falls == 0 && refused == 0 {
        return;
    }
    let (used, budget) = title_use();
    tracing::info!("{}", elastic_said(&e, since, [budget, floor, ceiling, used], refused));
    (e.rises, e.risen, e.falls, e.fallen) = (0, 0, 0, 0);
}

/// "1 time", "2 times".
fn times(n: u64) -> String {
    if n == 1 { "1 time".to_owned() } else { format!("{n} times") }
}

/// [`elastic_line`]'s words: the pool's `[budget, floor, ceiling, use]` in
/// bytes, what `e` did `since` the last line, and the `refused` refusals
/// for the budget.
fn elastic_said(e: &Elastic, since: Option<std::time::Duration>, pool: [u64; 4], refused: u64) -> String {
    let [budget, floor, ceiling, used] = pool.map(|b| b >> 20);
    let since = since.map_or_else(|| "since the start".to_owned(), |d| format!("in the last {} s", d.as_secs()));
    format!(
        "streamed memory, elastic budget: {budget} MB ({floor} to {ceiling} MB), in use {used} MB; {since} up {} by \
         {} MB, down {} by {} MB, {refused} refusals for the budget; card {} MB of a target of {} MB",
        times(e.rises),
        e.risen >> 20,
        times(e.falls),
        e.fallen >> 20,
        e.card >> 20,
        e.target >> 20,
    )
}


/// The allocator's frame line, in every build, beside the line of changes
/// of title memory's mapping (`crate::host`).
pub(crate) fn line(frames: f64) {
    if ARENA[1].load(Relaxed) == 0 {
        return;
    }
    elastic_line();
    charged_line();
    waited::line();
    let n: [u64; COUNTS] = std::array::from_fn(|i| FRAME[i].swap(0, Relaxed));
    let c: [f64; COUNTS] = n.map(|n| n as f64 / frames);
    let mb = |b: u64| b as f64 / (1 << 20) as f64;
    let refused = Refused {
        budget: n[REFUSED_BUDGET],
        budget_bytes: n[REFUSED_BUDGET_BYTES],
        room: n[REFUSED_ROOM],
        room_bytes: n[REFUSED_ROOM_BYTES],
    };
    let said = if must_note(refused, REFUSALS_HELD.load(Relaxed)) {
        let mut r = REFUSALS.lock().unwrap_or_else(|e| e.into_inner());
        let said = r.note(std::time::Instant::now(), refused);
        REFUSALS_HELD.store(r.held(), Relaxed);
        said
    } else {
        None
    };
    if let Some((r, since)) = said {
        let (used, budget) = title_use();
        let from = BUDGET_FROM.load(Relaxed);
        tracing::info!("{}{}", refusals_line(r, since, used, budget, budget_from(from)), park::said());
        if starved_say_once(&STARVED_SAID, r, from) {
            tracing::warn!("{}", starved_line(r, since, budget));
        }
    }
    // On the title's streaming thread; and each decommit has every processor
    // the title runs on drop the range's addresses.
    if crate::phasestats::on() {
        let [kept, _, cap] = keep::figures();
        tracing::info!(
            "streamed memory's pages, per frame: {:.1} ranges committed and {:.1} given back to the system, {:.3} ms in it; \
             {:.1} blocks from those kept and {:.1} not, {:.0} MB kept now of at most {:.0}",
            c[COMMITS],
            c[DECOMMITS],
            c[SYSTEM_NS] / 1e6,
            c[WARM_HITS],
            c[WARM_MISSES],
            mb(kept),
            mb(cap),
        );
    }
    // The registry walk and allocator lock below are only for the debug
    // line. Do not stop a title present or streaming worker for a hidden line.
    if !tracing::enabled!(tracing::Level::DEBUG) { return; }
    let (counted, resting, resting_small) =
        state().as_ref().map_or((0, 0, 0), |s| (s.counted, s.resting.len(), s.resting_small.len()));
    let [kept, tails, cap] = keep::figures();
    let (used, budget) = title_use();
    let (textures, texture_bytes, texture_pages) =
        crate::texevents::placed_in(ARENA[0].load(Relaxed) as u64, ARENA[1].load(Relaxed) as u64);
    tracing::debug!(
        "streamed memory per frame (the layer's allocator): handed out {:.1} CPU blocks, {:.1} GPU blocks, {:.1} CPU \
         slot runs, {:.1} GPU slot runs ({:.1} new small pages); given back {:.1} CPU blocks, {:.1} GPU blocks, \
         {:.1} CPU slot runs, {:.1} GPU slot runs ({:.1} small pages emptied, {:.2} trims, {:.2} blocks made small \
         pages); refused {:.2} for the budget, {:.2} maps undone, {:.2} for room in the arena; blocks given back \
         under a read {:.2} (resting now {}), slots of kept small pages under a read {:.2} (pages with some resting \
         now {}); now in use {:.1} MB by its count, {:.1} MB by the title's \
         (g_mem_stream_pool_used, budget {:.1} MB), arena committed {:.1} MB ({:.1} commits and {:.1} decommits a \
         frame, {:.3} ms in them); kept for the next hand-outs {:.1} MB, {:.1} MB of it live blocks' tails, of at most \
         {:.1} MB ({:.1} blocks taken from there a frame, {:.1} not, {:.1} given up); \
         {:.1} asks whether a storage read writes a block, {:.3} ms in them; \
         textures placed in it now {} of \
         {:.1} MB, {:.1} MB of that on pages that hold nothing else; loaded textures' pages given up to the system \
         since the start {:.1} MB; broken invariants since the start {}",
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
        c[RESTED_SLOTS],
        resting_small,
        mb(counted),
        mb(used),
        mb(budget),
        mb(COMMITTED.load(Relaxed)),
        c[COMMITS],
        c[DECOMMITS],
        c[SYSTEM_NS] / 1e6,
        mb(kept),
        mb(tails),
        mb(cap),
        c[WARM_HITS],
        c[WARM_MISSES],
        c[WARM_EVICTED],
        c[IN_FLIGHT_ASKS],
        c[IN_FLIGHT_NS] / 1e6,
        textures,
        mb(texture_bytes),
        mb(texture_pages),
        mb(crate::mips::given_up_bytes()),
        BREACHES.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A budget asked for a quarter or more over the automatic one is said,
    /// with both; one near it or under it, none asked for, and a card with no
    /// automatic budget are not. The player's 6 GB card of issue 3851 is.
    #[test]
    fn a_budget_asked_well_over_the_automatic_one_is_said() {
        let mb = |n: u64| n << 20;
        let auto = stream_budget_of(0, mb(4857), 6 << 30, || false);
        assert_eq!(auto, third(mb(4857), 6 << 30));
        let line = over_auto_line(mb(2600), auto).expect("2600 MB on a 6 GB card");
        assert!(line.contains("2600 MB") && line.contains(&format!("{} MB", auto >> 20)), "{line}");
        assert!(over_auto_line(mb(1250), mb(1000)).is_some());
        assert!(over_auto_line(mb(1249), mb(1000)).is_none());
        assert!(over_auto_line(mb(500), mb(1000)).is_none());
        assert!(over_auto_line(0, mb(1000)).is_none(), "none asked for");
        assert!(over_auto_line(mb(2600), 0).is_none(), "a card with no automatic budget");
    }

    #[test]
    fn a_lowered_pool_keeps_its_small_categories_whole() {
        const MIB: u64 = 1 << 20;
        let of = |asked: u64, pool: u64, categories: [u64; 10]| {
            categories.map(|c| category_budget(c * MIB, asked * MIB, pool * MIB) / MIB)
        };
        // Series S at 2048 of 3991 MB: the large ones by the ratio, the four small ones whole.
        let s = of(2048, 3991, [1249, 250, 144, 520, 16, 8, 16, 1, 0, 80]);
        assert_eq!(s, [640, 128, 73, 266, 16, 8, 16, 1, 0, 41]);
        // Series X at 4000 of 6236 MB, an 8 GB card.
        let x = of(4000, 6236, [1855, 246, 200, 80, 100, 64, 8, 64, 1, 0]);
        assert_eq!(x, [1189, 157, 128, 51, 64, 41, 8, 41, 1, 0]);
        // What they keep over the ratio is a few megabytes, and a tiny pool keeps nothing.
        assert_eq!(of(768, 3991, [0, 0, 0, 0, 16, 8, 16, 1, 0, 0])[4..8], [3, 1, 3, 0]);
        assert_eq!(category_budget(16 * MIB + 0x1234, 2048 * MIB, 3991 * MIB) & 0xFFFF, 0);
    }

    /// What a card has by itself: the title's own on a large one, what is found for it on a small one, and no more than
    /// the title's.
    #[test]
    fn a_card_has_the_titles_budget_or_a_lower_one_by_itself() {
        const MIB: u64 = 1 << 20;
        let (x, s) = (6236 * MIB, 3977 * MIB);
        assert_eq!([by_itself(x, 0), by_itself(s, 0)], [x, s]);
        assert_eq!([by_itself(x, 4000 * MIB), by_itself(s, 4000 * MIB)], [4000 * MIB, s]);
    }

    #[test]
    fn auto_stream_budget_only_lowers_small_cards_without_an_asked_budget() {
        const MIB: u64 = 1 << 20;
        let auto_stream_budget = |asked, process, physical| stream_budget_of(asked, process, physical, || false);
        // An asked-for budget always stands, whatever the card.
        assert_eq!(auto_stream_budget(2000 * MIB, 8 << 30, 8 << 30), 2000 * MIB);
        assert_eq!(auto_stream_budget(2000 * MIB, 16 << 30, 16 << 30), 2000 * MIB);
        // No ask: a third of the smaller of process budget and the adapter's
        // physical memory, gated on the physical size being under 10 GiB.
        assert_eq!(auto_stream_budget(0, 8 << 30, 8 << 30), ((8 << 30) / 3) & !0xFFFF);
        assert_eq!(auto_stream_budget(0, 6 << 30, 8 << 30), 2 << 30);
        // A larger adapter whose process budget currently sits below the
        // gate (pressure, or a low --card-budget) is not a small card.
        assert_eq!(auto_stream_budget(0, 8 << 30, 16 << 30), 0);
        assert_eq!(auto_stream_budget(0, 4 << 30, 16 << 30), 0);
        // At and above the physical gate, and with either figure unknown,
        // nothing is asked for.
        assert_eq!(auto_stream_budget(0, 10 << 30, 10 << 30), 0);
        assert_eq!(auto_stream_budget(0, 16 << 30, 16 << 30), 0);
        assert_eq!(auto_stream_budget(0, 0, 0), 0);
        assert_eq!(auto_stream_budget(0, 8 << 30, 0), 0);
    }

    /// A card of 24 GB held to 8 streams what an 8 GB card does, not what the title streams on a console, 6,236 MB as a
    /// Series X. The size is the one the player named, not the title's part of it, which would make an 8 GB card a
    /// smaller one.
    #[test]
    fn a_large_card_held_to_a_limit_streams_what_a_card_of_that_size_does() {
        let card = |mb: u64| OwnMemory { bytes: mb * MB, shared: false };
        let of = |process: u64, limit: u64, card| auto_stream_budget(0, process * MB, card, limit * MB) / MB;
        // Whatever part of the limit is the title's.
        for (eighths, pool) in [(6, 3686), (7, 4000), (8, 4000)] {
            let title = 8192 / 8 * eighths;
            assert_eq!(of(title, 8192, card(24_322)), pool, "three fifths, 4,000 MB at the most: {eighths}");
            assert_eq!(of(title, 8192, card(24_322)), of(title, 0, card(8192)), "as a card of 8 GB: {eighths}");
            let title = 6144 / 8 * eighths;
            assert_eq!(of(title, 6144, card(24_322)), title / 3, "a card of 6 GB has a third: {eighths}");
        }
        // Every choice of the menu is the card that is sold by that name, which has a little less: one of 10 GB has a
        // third, one of 12 the title's own. So has a card without a limit, whatever Windows lets the title have.
        for has in [12_282, 16_376, 24_322] {
            assert_eq!([4096, 6144, 8192, 10_240].map(|limit| of(limit / 8 * 7, limit, card(has)) != 0), [true; 4], "{has}");
            assert_eq!(of(8960, 10_240, card(has)), of(8960, 0, card(10_053)), "{has}");
            assert_eq!([of(8960, 10_240, card(has)), of(10_752, 12_288, card(has)), of(14_336, 16_384, card(has))], [2986, 0, 0]);
        }
        assert_eq!([of(23_554, 0, card(24_322)), of(6144, 0, card(24_322))], [0; 2]);
        // A small card goes by the budget already, whose part of the limit is its own; one not known has the title's own.
        for has in [8188, 10_053] {
            assert_eq!(of(5376, 6144, card(has)), of(5376, 0, card(has)), "{has}");
        }
        assert_eq!(of(7168, 8192, card(0)), 0);
        // Never under what the title starts with.
        assert_eq!([of(3584, 4096, card(24_322)), of(1792, 2048, card(24_322))], [1280; 2]);
        // One that shares the PC's memory, much of it set aside for it or none: a third, as one with that much.
        for dedicated in [512, 16 << 10] {
            let shared = OwnMemory::of(dedicated * MB, Some(true), 15 << 30);
            assert_eq!([of(7168, 8192, shared), of(15 << 10, 0, shared)], [2389, 0], "{dedicated}");
        }
        // The player's own streaming budget stands.
        assert_eq!(auto_stream_budget(5000 * MB, 7168 * MB, card(24_322), 8192 * MB), 5000 * MB);
    }

    /// The line that says a run went by the limit names it only where it is what counts, and only a budget the player
    /// asked for is warned about where it does nothing: as a Series S the title's own 3,977 MB are under an 8 GB card's
    /// 4,000, at every start.
    #[test]
    fn the_start_says_what_it_went_by_and_warns_only_about_what_was_asked_for() {
        let card = |mb: u64| OwnMemory { bytes: mb * MB, shared: false };
        let limit = "auto for a card of the size of the video memory limit";
        let own = "auto for this card's memory";
        assert_eq!([source(0, card(24_322), 8192 * MB), source(0, card(24_322), 10_240 * MB)], [limit; 2]);
        assert_eq!([source(0, card(8188), 6144 * MB), source(0, card(24_322), 0), source(0, card(24_322), 32_768 * MB)], [own; 3]);
        assert_eq!(source(3000 * MB, card(24_322), 8192 * MB), "--stream-budget");
        let now = |launch: u64, auto: u64| change::Goal {
            pool: 3977 * MB,
            categories: [0; CATEGORIES],
            lower: false,
            auto: auto * MB,
            process: 7168 * MB,
            launch: launch * MB,
            limit: 8192 * MB,
        };
        let (warns, line) = stays_line(&now(0, 4000), 3977 * MB, limit).expect("said");
        assert!(!warns && line.contains("4000 MB") && line.contains("3977 MB") && line.contains(limit), "{line}");
        let (warns, line) = stays_line(&now(5000, 4000), 3977 * MB, "--stream-budget").expect("said");
        assert!(warns && line.contains("5000 MB") && line.contains("--stream-budget"), "{line}");
        assert_eq!(stays_line(&now(0, 0), 3977 * MB, own), None, "a large card without a limit says nothing");
    }

    /// The figures of three PCs whose logs we have: a handheld and a thin
    /// laptop got 139 and 42 MB, and the title did not start.
    #[test]
    fn an_integrated_gpu_goes_by_what_the_system_lets_it_use() {
        const MIB: u64 = 1 << 20;
        let of = |dedicated: u64, process: u64| {
            let card = OwnMemory::of(dedicated * MIB, Some(true), process * MIB);
            assert!(card.shared);
            auto_stream_budget(0, process * MIB, card, 0) / MIB
        };
        assert_eq!([of(418, 7537), of(128, 8382)], [2512, 2794]);
        // One with enough has the title's own, one with little what the title starts with.
        assert_eq!([of(512, 15 << 10), of(128, 3000)], [0, 1280]);
        // No figures, no budget; and what the player asks for stands.
        assert_eq!(of(0, 0), 0);
        assert_eq!(auto_stream_budget(700 * MIB, 7537 * MIB, OwnMemory::of(418 * MIB, Some(true), 7537 * MIB), 0), 700 * MIB);
        // Every other card goes by its own memory, as before.
        for integrated in [Some(false), None] {
            let card = OwnMemory::of(6001 * MIB, integrated, 5233 * MIB);
            assert_eq!(card, OwnMemory { bytes: 6001 * MIB, shared: false });
            assert_eq!(auto_stream_budget(0, 5233 * MIB, card, 0) / MIB, 1744);
        }
    }

    #[test]
    fn three_fifths_are_for_an_8_gb_card_that_asks_for_none() {
        const MIB: u64 = 1 << 20;
        let of = |asked, process, physical| stream_budget_of(asked, process, physical, || true);
        assert_eq!(of(0, 7180 * MIB, 7948 * MIB), 4000 * MIB, "an RTX 4070 Laptop");
        assert_eq!(of(0, 6000 * MIB, 8 << 30), 3600 * MIB);
        assert_eq!(of(0, 3000 * MIB, 8 << 30), 1800 * MIB, "never under half of it, nor over two thirds");
        assert_eq!(of(0, 4600 * MIB, 8 << 30), 2760 * MIB);
        assert_eq!(of(2000 * MIB, 7180 * MIB, 7948 * MIB), 2000 * MIB, "what was asked for stands");
        assert_eq!(of(0, 6 << 30, 6 << 30), 2 << 30, "a smaller card keeps its third");
        assert_eq!(of(0, 16 << 30, 16 << 30), 0);
        assert_eq!(of(0, 0, 8 << 30), 0, "no figures");
        // What tells `elastic_arm` the three fifths are in force: always over the third.
        for process in [1000, 3000, 4600, 6000, 7180, 9000] {
            assert!(of(0, process * MIB, 8 << 30) > third(process * MIB, 8 << 30), "{process} MB");
        }
        let unread = || -> bool { unreachable!("the switch is read only for such a card") };
        assert_eq!(stream_budget_of(0, 6 << 30, 6 << 30, unread), 2 << 30);
        assert_eq!(stream_budget_of(0, 16 << 30, 16 << 30, unread), 0);
    }

    #[test]
    fn the_automatic_stream_budget_goes_by_the_budget_before_a_small_cards_margin() {
        const MIB: u64 = 1 << 20;
        let auto_stream_budget = |asked, process, physical| stream_budget_of(asked, process, physical, || false);
        // An 8 GB card's figures with 512 MB of margin: 7,300 MB, not the
        // planned 6,788.
        let small = crate::cardmem::Figures {
            budget: 6788 * MIB,
            unplanned: 7300 * MIB,
            system: 7300 * MIB,
            margin: 512 * MIB,
            used: 0,
        };
        assert_eq!(system_budget(Some(small)), 7300 * MIB);
        assert_eq!(system_budget(None), 0);
        // So the title's pool budget is a third of 7,300 MB, as before the
        // margin.
        assert_eq!(
            auto_stream_budget(0, system_budget(Some(small)), 8 << 30),
            ((7300 * MIB) / 3) & !0xFFFF
        );
    }

    const MB: u64 = 1 << 20;
    /// The 8 GB RTX 4070 Laptop's figures in a Series S run: the automatic
    /// budget, the title's own, the card's target (a planned budget of
    /// 6529 MB less a sixteenth).
    const FLOOR: u64 = 2393 * MB;
    const CEILING: u64 = 3968 * MB;
    const TARGET: u64 = 6121 * MB;

    /// One frame of [`elastic_next`] with the floor and ceiling above, a card
    /// using `card` with `room` free in its heaps and nothing pending, and no
    /// rise in the last [`ELASTIC_HOLD`] frames.
    fn step(budget: u64, used: u64, refused: u64, calm: u64, card: u64, room: u64) -> u64 {
        let card = Card { used: card, ahead: card.saturating_sub(room), target: TARGET };
        elastic_next(budget, FLOOR, CEILING, used, refused, calm, card, ELASTIC_HOLD)
    }

    #[test]
    fn past_its_target_the_card_never_rises_whatever_room_its_heaps_have() {
        // `crate::mips` frees heap space past the target: that is no room.
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET + MB, 400 * MB), FLOOR);
        let raised = 3200 * MB;
        // Refused, with room: it steps down rather than up.
        assert_eq!(step(raised, 2000 * MB, 1_000, 0, TARGET + MB, 400 * MB), raised - ELASTIC_STEP);
        // Or stays, where the use holds it.
        assert_eq!(step(raised, raised - MB, 1_000, 0, TARGET + MB, 400 * MB), raised);
        // At the target exactly, with room: it stays (the band, below).
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET, 400 * MB), FLOOR);
        // A step under it, with room: it rises.
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET - ELASTIC_STEP, 400 * MB), FLOOR + ELASTIC_STEP);
    }

    #[test]
    fn a_step_down_never_raises_a_budget_off_the_steps() {
        // The floor is not on 32 MB: a use of 2420 MB rounds up to 2432 MB,
        // over a budget of 2425 MB, which stays.
        let budget = 2425 * MB;
        assert_eq!(step(budget, 2420 * MB, 0, ELASTIC_CALM, 4000 * MB, 0), budget);
        assert_eq!(step(budget, 2420 * MB, 1_000, 0, TARGET + MB, 0), budget);
    }

    #[test]
    fn the_pools_growth_counts_on_the_card_until_it_shows_there() {
        let mut mark = Landing::default();
        // The first look sets the mark.
        assert_eq!(card_ahead(&mut mark, 5000 * MB, 2400 * MB), 5000 * MB);
        // The pool grew 300 MB, the card shows 100 of it: 200 to come.
        assert_eq!(card_ahead(&mut mark, 5100 * MB, 2700 * MB), 5300 * MB);
        // So with 6121 MB of target, a card at 5100 MB with 1100 MB pending
        // does not rise, where it would with nothing pending.
        let pending = card_ahead(&mut mark, 5100 * MB, 3600 * MB);
        assert_eq!(pending, 6200 * MB);
        let card = Card { used: 5100 * MB, ahead: pending, target: TARGET };
        assert_eq!(elastic_next(3600 * MB, FLOOR, CEILING, 3600 * MB, 1_000, 0, card, ELASTIC_HOLD), 3600 * MB);
        let card = Card { ahead: 5100 * MB, ..card };
        assert_eq!(elastic_next(3600 * MB, FLOOR, CEILING, 3600 * MB, 1_000, 0, card, ELASTIC_HOLD), 3632 * MB);
        // All of it shown: the mark moves to now.
        assert_eq!(card_ahead(&mut mark, 6200 * MB, 3600 * MB), 6200 * MB);
        assert_eq!(mark, Landing { card: 6200 * MB, pool: 3600 * MB, frames: 0 });
        // Growth never shown (the CPU's chunks) stops counting after LANDING_FRAMES.
        card_ahead(&mut mark, 6000 * MB, 3700 * MB);
        for _ in 1..LANDING_FRAMES {
            assert_eq!(card_ahead(&mut mark, 6000 * MB, 3700 * MB), 6100 * MB);
        }
        assert_eq!(card_ahead(&mut mark, 6000 * MB, 3700 * MB), 6000 * MB);
        // The pool shrinking leaves nothing pending.
        assert_eq!(card_ahead(&mut mark, 5900 * MB, 3000 * MB), 5900 * MB);
    }

    #[test]
    fn a_title_that_waits_for_a_full_pool_gets_room_past_the_target() {
        const WHOLE: u64 = 5130 * MB;
        // The map of the report: 1,853 MB, all in use, the card 94 MB over its target.
        let (mut budget, mut waited, mut at) = (1853 * MB, 0, 0);
        let mut frames = 0;
        // It wants 70 MB at once: two steps do not do.
        while budget < (1853 + 70) * MB {
            (waited, at) = still(waited, at, 1853 * MB, 9_000);
            let card = Card { used: 4423 * MB, ahead: 4423 * MB, target: 4329 * MB };
            let held = elastic_next(budget, 1725 * MB, 3977 * MB, 1853 * MB, 9_000, 0, card, ELASTIC_HOLD);
            assert!(held <= budget, "without it nothing ever rises");
            budget = waits_next(waited, budget, 3977 * MB, 4423 * MB, WHOLE).unwrap_or(budget);
            frames += 1;
            assert!(frames < 2 * WAITS_FRAMES, "{budget}");
        }
        assert!(frames > WAITS_FRAMES);
        // What the pool holds moved, or nothing was refused: it begins anew.
        assert_eq!(still(waited, at, at + STILL, 9_000), (0, at + STILL));
        assert_eq!(still(waited, at, at, 0), (0, at));
        // No further than Windows gives the card, nor than the title's own.
        assert_eq!(waits_next(WAITS_FRAMES, budget, 3977 * MB, WHOLE - ELASTIC_STEP, WHOLE), Some(budget));
        assert_eq!(waits_next(WAITS_FRAMES, 3977 * MB, 3977 * MB, 0, WHOLE), Some(3977 * MB));
        assert_eq!(waits_next(WAITS_FRAMES - 1, budget, 3977 * MB, 0, WHOLE), None);
    }

    #[test]
    fn refused_with_room_on_the_card_rises_a_step_a_frame_up_to_the_titles_own() {
        let mut budget = FLOOR;
        let mut frames = 0;
        while budget < CEILING {
            let next = step(budget, budget, 1_000, 0, 4000 * MB, 0);
            assert_eq!(next, (budget + ELASTIC_STEP).min(CEILING));
            budget = next;
            frames += 1;
        }
        assert_eq!(frames, (CEILING - FLOOR).div_ceil(ELASTIC_STEP));
        // At the ceiling it stays, refused or not.
        assert_eq!(step(CEILING, CEILING, 1_000, 0, 4000 * MB, 0), CEILING);
        // Nothing refused: no rise.
        assert_eq!(step(FLOOR, FLOOR, 0, 0, 4000 * MB, 0), FLOOR);
    }

    #[test]
    fn no_rise_without_a_step_of_room_under_the_cards_target() {
        // The card at its target, or less than a step under it: refused as before.
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET, 0), FLOOR);
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET - ELASTIC_STEP + 1, 0), FLOOR);
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET - ELASTIC_STEP, 0), FLOOR + ELASTIC_STEP);
        // Free space in the textures' heaps is room already on the card: it
        // takes the place of growth not shown yet...
        let pending = Card { used: TARGET - 200 * MB, ahead: TARGET, target: TARGET };
        let rise = |card| elastic_next(FLOOR, FLOOR, CEILING, FLOOR, 1_000, 0, card, ELASTIC_HOLD);
        assert_eq!(rise(pending), FLOOR);
        assert_eq!(rise(Card { ahead: TARGET - 100 * MB, ..pending }), FLOOR + ELASTIC_STEP);
        assert_eq!(rise(Card { ahead: TARGET - ELASTIC_STEP / 2, ..pending }), FLOOR);
        // ...but the card's own use still needs a step under the target.
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET, 200 * MB), FLOOR);
        assert_eq!(step(FLOOR, FLOOR, 1_000, 0, TARGET - ELASTIC_STEP + 1, 200 * MB), FLOOR);
    }

    #[test]
    fn the_card_past_its_target_steps_down_at_once_never_under_the_use() {
        let raised = 3200 * MB;
        // Calm or not, refused or not: down a step.
        assert_eq!(step(raised, 2000 * MB, 0, 1, TARGET + MB, 0), raised - ELASTIC_STEP);
        assert_eq!(step(raised, 2000 * MB, 1_000, 0, TARGET + MB, 0), raised - ELASTIC_STEP);
        // Not under the pool's use, rounded up to a step.
        assert_eq!(step(raised, raised - MB, 1_000, 0, TARGET + MB, 0), raised);
        assert_eq!(step(raised, raised - ELASTIC_STEP + MB, 0, 1, TARGET + MB, 0), raised);
        assert_eq!(step(raised, raised - ELASTIC_STEP - MB, 0, 1, TARGET + MB, 0), raised - ELASTIC_STEP);
        // Nor under the floor.
        assert_eq!(step(FLOOR + MB * 16, 0, 0, 1, TARGET + MB, 0), FLOOR);
        assert_eq!(step(FLOOR, 0, 0, 1, 7000 * MB, 0), FLOOR);
    }

    #[test]
    fn a_card_at_its_target_no_longer_rises_and_falls_a_frame_out_of_two() {
        // A card whose use moves a few MB about its target, refused all
        // along, heaps with room: it rose under the target and stepped down
        // past it, a frame out of two. Now it stays in the band.
        let raised = 3200 * MB;
        let mut budget = raised;
        let (mut rises, mut falls, mut since_rise) = (0, 0, ELASTIC_HOLD);
        for frame in 0..300u64 {
            let used = if frame % 2 == 0 { TARGET - 8 * MB } else { TARGET + 8 * MB };
            let card = Card { used, ahead: used - 400 * MB, target: TARGET };
            since_rise += 1;
            let next = elastic_next(budget, FLOOR, CEILING, 2000 * MB, 1_000, 0, card, since_rise);
            if next > budget {
                rises += 1;
                since_rise = 0;
            } else if next < budget {
                falls += 1;
            }
            budget = next;
        }
        assert_eq!(rises, 0);
        // Past the target it still steps down, a step each frame it is
        // over, to the floor.
        assert_eq!(falls, (raised - FLOOR).div_ceil(ELASTIC_STEP));
        assert_eq!(budget, FLOOR);
        // Moving a few MB under the target, it rises when a step under it and
        // only stays when not: never down.
        let (mut budget, mut since_rise) = (FLOOR, ELASTIC_HOLD);
        for frame in 0..300u64 {
            let used = if frame % 2 == 0 { TARGET - 40 * MB } else { TARGET - 8 * MB };
            let card = Card { used, ahead: used, target: TARGET };
            since_rise += 1;
            let next = elastic_next(budget, FLOOR, CEILING, 2000 * MB, 1_000, 0, card, since_rise);
            assert!(next >= budget);
            if next > budget {
                since_rise = 0;
            }
            budget = next;
        }
        assert_eq!(budget, CEILING);
    }

    #[test]
    fn no_step_down_within_the_hold_after_a_rise() {
        let raised = 3200 * MB;
        let over = Card { used: TARGET + MB, ahead: TARGET + MB, target: TARGET };
        let down = |since_rise| elastic_next(raised, FLOOR, CEILING, 2000 * MB, 1_000, 0, over, since_rise);
        for since_rise in 0..ELASTIC_HOLD {
            assert_eq!(down(since_rise), raised);
        }
        assert_eq!(down(ELASTIC_HOLD), raised - ELASTIC_STEP);
        // Nor after calm frames (none can follow a rise this close, which
        // needs a refusal; the hold is the same).
        let calm = Card { used: 4000 * MB, ahead: 4000 * MB, target: TARGET };
        assert_eq!(elastic_next(raised, FLOOR, CEILING, 2000 * MB, 0, ELASTIC_CALM, calm, 1), raised);
        // A rise is never held.
        let room = Card { used: 4000 * MB, ahead: 4000 * MB, target: TARGET };
        assert_eq!(elastic_next(raised, FLOOR, CEILING, 2000 * MB, 1_000, 0, room, 0), raised + ELASTIC_STEP);
    }

    #[test]
    fn three_hundred_calm_frames_step_it_down_to_the_floor() {
        let raised = 3200 * MB;
        // Under the calm: it stays.
        assert_eq!(step(raised, 1500 * MB, 0, ELASTIC_CALM - 1, 4000 * MB, 0), raised);
        // At the calm: a step down a frame, down to the floor.
        let mut budget = raised;
        let mut calm = ELASTIC_CALM;
        while budget > FLOOR {
            let next = step(budget, 1500 * MB, 0, calm, 4000 * MB, 0);
            assert_eq!(next, (budget - ELASTIC_STEP).max(FLOOR));
            budget = next;
            calm += 1;
        }
        assert_eq!(step(FLOOR, 1500 * MB, 0, calm, 4000 * MB, 0), FLOOR);
    }

    #[test]
    fn the_elastic_budget_does_not_rise_while_the_pc_is_short_of_memory() {
        let card = |used| Card { used, ahead: used, target: 6_000 * MB };
        let budget = FLOOR + 4 * ELASTIC_STEP;
        let next = |short, refused, calm, card| {
            elastic_next(budget, FLOOR, ceiling_now(CEILING, budget, short), FLOOR, refused, calm, card, ELASTIC_HOLD)
        };
        assert_eq!(next(false, 1_000, 0, card(3_000 * MB)), budget + ELASTIC_STEP);
        assert_eq!(next(true, 1_000, 0, card(3_000 * MB)), budget);
        // Down as ever: past the card's target, or after a calm.
        assert_eq!(next(true, 1_000, 0, card(6_001 * MB)), budget - ELASTIC_STEP);
        assert_eq!(next(true, 0, ELASTIC_CALM, card(3_000 * MB)), budget - ELASTIC_STEP);
    }

    #[test]
    fn a_budget_the_player_set_never_moves() {
        // `stream_budget` in the menu or `--stream-budget`: not armed.
        assert_eq!(elastic_bounds(BUDGET_ASKED, true, 2600 * MB, 3977 * MB), None);
        // The title's own (a large card): not armed.
        assert_eq!(elastic_bounds(BUDGET_TITLES, true, 2600 * MB, 3977 * MB), None);
        // Switched off: not armed.
        assert_eq!(elastic_bounds(BUDGET_AUTO, false, FLOOR, 3977 * MB), None);
        // Automatic, on: from the automatic budget to the title's own on 64 KiB.
        assert_eq!(
            elastic_bounds(BUDGET_AUTO, true, FLOOR, 3977 * MB + 100),
            Some([FLOOR, 3977 * MB])
        );
        assert_eq!(elastic_bounds(BUDGET_AUTO, true, FLOOR, FLOOR), None);
        // The arming itself, which `lower_budget` calls with any budget.
        let cell = [const { AtomicU64::new(0) }; 2];
        let asked = || panic!("the switch is read only for an automatic budget");
        assert_eq!(elastic_arm_in(&cell, BUDGET_ASKED, asked, 2600 * MB, 3977 * MB), None);
        assert_eq!(elastic_arm_in(&cell, BUDGET_TITLES, asked, 2600 * MB, 3977 * MB), None);
        assert_eq!(elastic_armed(&cell), None);
        assert_eq!(elastic_arm_in(&cell, BUDGET_AUTO, || false, FLOOR, 3977 * MB), None);
        assert_eq!(elastic_armed(&cell), None);
        assert_eq!(elastic_arm_in(&cell, BUDGET_AUTO, || true, FLOOR, 3977 * MB), Some([FLOOR, 3977 * MB]));
        assert_eq!(elastic_armed(&cell), Some([FLOOR, 3977 * MB]));
        // Not armed, the frame's step does nothing either (ELASTIC unset here).
        frame_begins();
    }

    #[test]
    fn the_budget_lowered_for_a_launch_ask_is_never_elastic() {
        // What `lower_budget` arms by: a budget asked for at launch is the
        // player's and stands, whatever the switch says.
        let cell = [const { AtomicU64::new(0) }; 2];
        let asked = || panic!("the switch is read only for an automatic budget");
        assert_eq!(lowered_from(&cell, 2600 * MB, asked, 2600 * MB, 3977 * MB), (BUDGET_ASKED, None));
        assert_eq!(elastic_armed(&cell), None);
        // No ask: automatic, armed where the switch is on.
        assert_eq!(lowered_from(&cell, 0, || false, FLOOR, 3977 * MB), (BUDGET_AUTO, None));
        assert_eq!(elastic_armed(&cell), None);
        assert_eq!(lowered_from(&cell, 0, || true, FLOOR, 3977 * MB), (BUDGET_AUTO, Some([FLOOR, 3977 * MB])));
        assert_eq!(elastic_armed(&cell), Some([FLOOR, 3977 * MB]));
    }

    /// [`slots_written`]: none asked past the span when it is not written,
    /// one slot alone as the span, and slot by slot otherwise.
    #[test]
    fn the_slots_a_read_writes_are_found_slot_by_slot_only_under_a_written_span() {
        let mut asked = Vec::new();
        assert_eq!(slots_written(0b0110_0100, |f, n| { asked.push((f, n)); false }), 0);
        assert_eq!(asked, [(2, 5)]);
        asked.clear();
        assert_eq!(slots_written(1 << 9, |f, n| { asked.push((f, n)); true }), 1 << 9);
        assert_eq!(asked, [(9, 1)]);
        asked.clear();
        // Slots 2, 5 and 6 given back; a read writes slot 5 only (and the span).
        let w = slots_written(0b0110_0100, |f, n| {
            asked.push((f, n));
            f <= 5 && 5 < f + n
        });
        assert_eq!(w, 1 << 5);
        assert_eq!(asked, [(2, 5), (2, 1), (5, 1), (6, 1)]);
    }

    /// The storage reads [`the_slots_under_a_read_rest_until_it_is_done`]
    /// says are in flight, as `[at, at + len)`.
    pub(super) static TEST_WRITES: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

    pub(super) fn test_written(at: usize, len: usize) -> bool {
        TEST_WRITES.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(a, l)| at < a + l && a < at + len)
    }

    /// Slots given back under a read on a page other slots keep are not
    /// handed out again until the read is done; a refused map's are free at
    /// once.
    #[test]
    fn the_slots_under_a_read_rest_until_it_is_done() {
        if !slot_rest() {
            return; // LEONIDA_PAGER_SLOT_REST=0 in the test's environment.
        }
        // (The kept pages' tests ask the same question of the same list.)
        let _serial = keep::tests::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let _ = IN_FLIGHT.set(test_written);
        let t = Locked(plain_title(0));
        // A small page far from anything real; nothing is committed here.
        let base = 0x7e00_0000_0000usize;
        let mut st = State::new(base, 4);
        let page = 1;
        let at = st.address(page);
        // Slots 0 to 7 in use; slot 0 stays, 1 to 7 go back, a read writes 3 and 4.
        st.set_small(page, Small { gpu: true, used: 0x00FF, resting: 0 });
        TEST_WRITES.lock().unwrap().push((at + 3 * SLOT, 2 * SLOT));
        st.unslot(&t, at + SLOT, 7, "a test", true);
        let s = st.small[&page];
        assert_eq!((s.used, s.resting), (0x0001, 0b0001_1000));
        assert_eq!(st.resting_small, [page]);
        // Two slots come from the free ones (1 and 2), and three only after
        // the resting ones (5): they are not given while the read lasts.
        assert_eq!(st.slots(&t, 2, true, &mut Attempt::default()), Ok(at + SLOT));
        assert_eq!(st.small[&page].used, 0x0007);
        assert_eq!(first_fit(st.small[&page].occupied(), 3), Some(5));
        // The read done, the slots come back when the class needs them (the
        // page now has no free run of 6 without them).
        TEST_WRITES.lock().unwrap().clear();
        st.set_small(page, Small { gpu: true, used: 0xFF01, resting: 0b0001_1000 });
        let mut attempt = Attempt::default();
        assert_eq!(st.slots(&t, 6, true, &mut attempt), Ok(at + SLOT));
        assert!(attempt.settled[1] && !attempt.settled[0]);
        assert_eq!(st.small[&page].resting, 0);
        assert!(st.resting_small.is_empty());
        // A refused map's slots are free at once, written or not.
        TEST_WRITES.lock().unwrap().push((at + SLOT, SLOT));
        st.unslot(&t, at + SLOT, 1, "a test", false);
        assert_eq!(st.small[&page].resting, 0);
        TEST_WRITES.lock().unwrap().clear();
    }

    /// A title of plain memory with a lock that does nothing, for the
    /// counts' tests.
    fn plain_title(used: u64) -> &'static Title {
        extern "system" fn no_lock(_: usize) {}
        let (used, budget) = (Box::leak(Box::new(used)), Box::leak(Box::new(u64::MAX)));
        let (starved, peak) = (Box::leak(Box::new(0u8)), Box::leak(Box::new(0u64)));
        Box::leak(Box::new(Title {
            lock: 0,
            lock_fn: no_lock as *const () as usize,
            unlock_fn: no_lock as *const () as usize,
            used: std::ptr::from_mut(used) as usize,
            budget: std::ptr::from_mut(budget) as usize,
            starved: std::ptr::from_mut(starved) as usize,
            peak: std::ptr::from_mut(peak) as usize,
            categories: 0,
            categories_used: 0,
        }))
    }

    #[test]
    fn a_thinned_pool_follows_its_use_down_and_never_goes_under_it() {
        let mb = |n: u64| n << 20;
        // 171 MB off a pool of 4,000 that is full: nothing yet, then as its use goes down.
        assert_eq!(pool_thinned(mb(4_000), mb(171), mb(4_000)), mb(4_000));
        assert_eq!(pool_thinned(mb(4_000), mb(171), mb(3_900)), mb(3_904));
        assert_eq!(pool_thinned(mb(4_000), mb(171), mb(3_000)), mb(3_829));
        assert_eq!(pool_thinned(mb(4_000), 0, mb(3_000)), mb(4_000), "whole again");
        assert_eq!(pool_thinned(mb(100), mb(200), 0), 0);
    }

    #[test]
    fn a_block_is_charged_its_whole_pages_and_no_size_wraps() {
        let page = PAGE as u64;
        assert_eq!(charge_of(BIG), page);
        assert_eq!(charge_of(page), page);
        assert_eq!(charge_of(page + 1), 2 * page);
        assert_eq!(charge_of(3 * page - 7), 3 * page);
        // The title's rounding wraps to 0 here; the charge does not.
        assert_eq!(round64k(u64::MAX), 0);
        assert!(charge_of(u64::MAX) >= u64::MAX - page);
        for s in [BIG, page, page + 1, 5 * page + 4095, 200 * page] {
            assert_eq!(charge_of(s), round64k(s), "the same as the title's rounding for {s:#x}");
        }
    }

    #[test]
    fn a_release_takes_off_what_was_charged_and_the_count_never_wraps() {
        if !charged_release() {
            return; // LEONIDA_PAGER_CHARGED=0 in the test's environment.
        }
        let page = PAGE as u64;
        let b = Block { order: 2, kind: Kind::Gpu, committed: 3, tail: 1 };
        let mismatched = CHARGED[0].load(Relaxed);
        assert_eq!(released_bytes(&b, 3 * page - 1), 3 * page);
        note_released(&b, 3 * page - 1);
        assert_eq!(CHARGED[0].load(Relaxed), mismatched, "a release of the same pages is no mismatch");
        // A release with a smaller size (still within the block) took off its
        // own size before, leaving a page charged for good.
        assert_eq!(released_bytes(&b, 2 * page), 3 * page);
        assert_eq!(CHARGED[0].load(Relaxed), mismatched, "the amount alone counts nothing");
        note_released(&b, 2 * page);
        assert!(CHARGED[0].load(Relaxed) > mismatched);
        // A release past the title's count stops at zero.
        let l = Locked(plain_title(page));
        let clamped = CHARGED[1].load(Relaxed);
        l.release_used(3 * page);
        assert_eq!(l.used(), 0);
        assert!(CHARGED[1].load(Relaxed) > clamped);
        l.set_used(5 * page);
        l.release_used(2 * page);
        assert_eq!(l.used(), 3 * page);
    }

    #[test]
    fn the_step_down_is_checked_again_under_the_titles_lock() {
        extern "system" fn no_lock(_: usize) {}
        let (used, budget) = (Box::leak(Box::new(0u64)), Box::leak(Box::new(FLOOR + ELASTIC_STEP)));
        let (starved, peak) = (Box::leak(Box::new(0u8)), Box::leak(Box::new(0u64)));
        let t = Box::leak(Box::new(Title {
            lock: 0,
            lock_fn: no_lock as *const () as usize,
            unlock_fn: no_lock as *const () as usize,
            used: std::ptr::from_mut(used) as usize,
            budget: std::ptr::from_mut(budget) as usize,
            starved: std::ptr::from_mut(starved) as usize,
            peak: std::ptr::from_mut(peak) as usize,
            categories: 0,
            categories_used: 0,
        }));
        let l = Locked(t);
        let card = Card { used: 4000 * MB, ahead: 4000 * MB, target: TARGET };
        let calm = |used, budget| elastic_next(budget, FLOOR, CEILING, used, 0, ELASTIC_CALM, card, ELASTIC_HOLD);
        // A hand-out took the step's room before the lock: the budget stays.
        l.set_used(FLOOR + ELASTIC_STEP - MB);
        assert_eq!(elastic_apply(&l, calm), (FLOOR + ELASTIC_STEP, FLOOR + ELASTIC_STEP));
        assert_eq!(l.budget(), FLOOR + ELASTIC_STEP);
        // Given back: down to the floor.
        l.set_used(1000 * MB);
        assert_eq!(elastic_apply(&l, calm), (FLOOR + ELASTIC_STEP, FLOOR));
        assert_eq!(l.budget(), FLOOR);
        // A step that would rise by now is not taken under the lock.
        let rise = |_, budget| budget + ELASTIC_STEP;
        assert_eq!(elastic_apply(&l, rise), (FLOOR, FLOOR));
        assert_eq!(l.budget(), FLOOR);
    }

    #[test]
    fn the_elastic_line_is_one_short_line_with_its_figures() {
        let e = Elastic {
            seen: 0,
            calm: 0,
            since_rise: 0,
            rises: 3,
            risen: 96 * MB,
            falls: 1,
            fallen: 32 * MB,
            said_refusals: 0,
            said: None,
            card: 5200 * MB,
            target: TARGET,
            landing: Landing::default(),
            waited: 0,
            waited_at: 0,
            past_target: 0,
        };
        let line = elastic_said(
            &e,
            Some(std::time::Duration::from_secs(5)),
            [2457 * MB, FLOOR, CEILING, 2450 * MB],
            41_000,
        );
        assert_eq!(
            line,
            "streamed memory, elastic budget: 2457 MB (2393 to 3968 MB), in use 2450 MB; in the last 5 s up 3 times \
             by 96 MB, down 1 time by 32 MB, 41000 refusals for the budget; card 5200 MB of a target of 6121 MB"
        );
        assert!(elastic_said(&e, None, [0; 4], 0).contains("since the start"));
    }

    fn refused(budget: u64, budget_bytes: u64, room: u64, room_bytes: u64) -> Refused {
        Refused { budget, budget_bytes, room, room_bytes }
    }

    #[test]
    fn settling_resting_entries_reuses_capacity_while_reads_remain_in_flight() {
        let mut resting = Vec::with_capacity(8);
        resting.extend([(1u32, 0usize, 1u32), (2, 0, 1), (3, 0, 1), (4, 0, 1)]);
        let capacity = resting.capacity();
        let mut released = [0u32; 2];
        let mut released_count = 0;

        settle_resting(
            &mut resting,
            |page, _| page % 2 == 0,
            |page, _, _| {
                released[released_count] = page;
                released_count += 1;
            },
        );

        released.sort_unstable();
        assert_eq!(released, [1, 3]);
        assert_eq!(resting.len(), 2);
        assert!(resting.iter().all(|(page, _, _)| page % 2 == 0));
        assert_eq!(resting.capacity(), capacity);

        for _ in 0..32 {
            settle_resting(
                &mut resting,
                |_, _| true,
                |_, _, _| panic!("in-flight entries must remain"),
            );
            assert_eq!(resting.capacity(), capacity);
        }
    }

    #[test]
    fn refusals_quiet_until_a_hand_out_is_refused() {
        let mut r = Refusals::new();
        let t0 = Instant::now();
        assert_eq!(r.note(t0, Refused::default()), None);
        assert_eq!(r.note(t0 + Duration::from_secs(600), Refused::default()), None);
    }

    #[test]
    fn first_refusal_said_at_once_then_at_most_once_a_period() {
        let mut r = Refusals::new();
        let t0 = Instant::now();
        assert_eq!(
            r.note(t0, refused(3, 3 << 20, 1, 64 << 10)),
            Some((refused(3, 3 << 20, 1, 64 << 10), None))
        );
        // Within the period: counted and summed, not said.
        assert_eq!(
            r.note(t0 + Duration::from_secs(1), refused(5, 5 << 20, 0, 0)),
            None
        );
        assert_eq!(
            r.note(
                t0 + REFUSALS_EVERY - Duration::from_millis(1),
                refused(2, 8 << 10, 4, 4 << 20)
            ),
            None
        );
        // At the period: the sums since the last line, per reason, and the time since it.
        assert_eq!(
            r.note(t0 + REFUSALS_EVERY, Refused::default()),
            Some((refused(7, (5 << 20) + (8 << 10), 4, 4 << 20), Some(REFUSALS_EVERY)))
        );
        // Counts and bytes start again from zero.
        assert_eq!(r.note(t0 + 3 * REFUSALS_EVERY, Refused::default()), None);
        assert_eq!(
            r.note(t0 + 3 * REFUSALS_EVERY, refused(0, 0, 2, 128 << 10)),
            Some((refused(0, 0, 2, 128 << 10), Some(2 * REFUSALS_EVERY)))
        );
    }

    #[test]
    fn refusals_line_says_the_bytes_refused_per_reason() {
        let line = refusals_line(
            refused(12, 48 << 20, 3, 1_258_291),
            Some(REFUSALS_EVERY),
            1998 << 20,
            2000 << 20,
            budget_from(BUDGET_AUTO),
        );
        assert_eq!(
            line,
            "streamed memory: 12 refusals of 48.0 MB in all for the title's budget and 3 of 1.2 MB \
             for room in the arena in the last 60 s (in use 1998.0 MB of a 2000.0 MB budget, \
             automatic for this card's memory or its limit); while refused, the title may show lower-detail or \
             missing streamed models and textures"
        );
        let first = refusals_line(
            refused(1, 64 << 10, 0, 0),
            None,
            0,
            0,
            budget_from(BUDGET_TITLES),
        );
        assert!(first.contains(
            "1 refusal of 0.1 MB in all for the title's budget and 0 of 0.0 MB for room in the \
             arena since the start (in use 0.0 MB of a 0.0 MB budget, the title's own)"
        ));
        assert_eq!(budget_from(BUDGET_ASKED), "asked for at launch");
    }

    #[test]
    fn only_an_asked_budget_refusing_thousands_a_period_warns() {
        // A reported period: 28,034,417 refusals under 2600 MB asked for at
        // launch, beneath a title pool of 3977 MB.
        let storm = refused(28_034_417, 4_842_576_000_000, 0, 0);
        assert!(starved_by_asked_budget(storm, BUDGET_ASKED));
        // The user set nothing: the title's own budget, or the automatic one.
        assert!(!starved_by_asked_budget(storm, BUDGET_AUTO));
        assert!(!starved_by_asked_budget(storm, BUDGET_TITLES));
        // A start-up blip, and the boundary.
        for (n, warns) in [(4, false), (9_999, false), (10_000, true)] {
            let r = refused(n, n << 16, 0, 0);
            assert_eq!(starved_by_asked_budget(r, BUDGET_ASKED), warns, "{n}");
        }
        // Refusals for room in the arena are not the budget's.
        let room = refused(0, 0, 1_000_000, 0);
        assert!(!starved_by_asked_budget(room, BUDGET_ASKED));

        let line = starved_line(storm, Some(Duration::from_secs(60)), 2600 << 20);
        assert!(line.contains("2600 MB"), "{line}");
        assert!(line.contains("28034417 streamed loads"), "{line}");
        assert!(line.contains("in the last 60 s"), "{line}");
        assert!(line.contains("stream_budget"), "{line}");
        assert!(line.contains("--stream-budget"), "{line}");
        assert!(line.contains("+0x2279daa"), "{line}");
        let first = starved_line(storm, None, 2600 << 20);
        assert!(first.contains("since the start"), "{first}");
    }

    #[test]
    fn the_starved_warning_is_said_once_a_run() {
        let said = AtomicBool::new(false);
        let storm = refused(28_034_417, 4_842_576_000_000, 0, 0);
        let blip = refused(4, 4 << 16, 0, 0);
        // Neither a blip nor a budget the user did not set uses up the once.
        assert!(!starved_say_once(&said, blip, BUDGET_ASKED));
        assert!(!starved_say_once(&said, storm, BUDGET_AUTO));
        assert!(!said.load(Relaxed));
        // The first starving period says it, and no later one does.
        assert!(starved_say_once(&said, storm, BUDGET_ASKED));
        assert!(said.load(Relaxed));
        for _ in 0..3 {
            assert!(!starved_say_once(&said, storm, BUDGET_ASKED));
        }
    }

    #[test]
    fn the_starved_warning_is_one_line() {
        // One log line: no carriage return or line feed inside, and the
        // source's line continuations leave no run of indentation behind.
        let storm = refused(28_034_417, 4_842_576_000_000, 0, 0);
        for line in [
            starved_line(storm, Some(Duration::from_secs(60)), 2600 << 20),
            starved_line(storm, None, 2600 << 20),
        ] {
            assert!(!line.contains('\r'), "{line:?}");
            assert!(!line.contains('\n'), "{line:?}");
            assert!(!line.contains("  "), "{line:?}");
        }
    }

    #[test]
    fn the_lock_is_taken_only_with_refusals_new_or_held() {
        assert!(!must_note(Refused::default(), false));
        assert!(must_note(Refused::default(), true));
        assert!(must_note(refused(0, 0, 1, 0), false));
        // Bytes swapped in the report after their count still go in.
        assert!(must_note(refused(0, 64 << 10, 0, 0), false));
        let mut r = Refusals::new();
        let t0 = Instant::now();
        assert!(!r.held());
        assert!(r.note(t0, refused(1, 1, 0, 0)).is_some());
        assert!(!r.held());
        assert_eq!(r.note(t0, refused(0, 0, 1, 1)), None);
        assert!(r.held());
        assert!(r.note(t0 + REFUSALS_EVERY, Refused::default()).is_some());
        assert!(!r.held());
    }

    #[test]
    fn refusal_sums_saturate() {
        let mut r = Refusals::new();
        let t0 = Instant::now();
        assert!(r.note(t0, refused(1, 1, 0, 0)).is_some());
        assert_eq!(r.note(t0, refused(1, u64::MAX, 0, 0)), None);
        assert_eq!(
            r.note(t0 + REFUSALS_EVERY, Refused::default()),
            Some((refused(1, u64::MAX, 0, 0), Some(REFUSALS_EVERY)))
        );
    }
}
