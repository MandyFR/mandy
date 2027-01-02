//! What is known of a card that stopped answering: why, and with `LEONIDA_NATIVE_D3D12_DRED=1` the address it could not read, what lies there, and what
//! it was at. (`LEONIDA_NATIVE_D3D12_DRED=faults`: the address alone, which costs next to nothing. `0`: nothing of it.) Without that variable the record is
//! on in the one start after the card was lost (`settings::watch_next_start`): a card that stops often stops again, and the log then says where.
//!
//! The runtime then keeps the kinds of the commands of each list and how many of them the card has finished, but not whose they are. So each
//! piece of our work has a marker in front of it, and what the markers stand for is kept here: the n-th marker in what the runtime kept of a
//! list is the n-th name of ours.
//!
//! How much an indirect draw is of stands in the card's memory, and goes with it. The engine's records hold all ones where nothing was written yet, and
//! a card may be at such a draw for ever. So just before it the card copies the numbers into memory of this process, which stays ([`sized`]).
//!
//! On a Mac the runtime keeps no commands, and a card that calculates for ever is not taken away: it goes on, and nothing says at what. There the card
//! itself writes down what it comes to ([`steps`]), and a game that stands still says where that ends ([`where_it_is`]).
//! `LEONIDA_NATIVE_D3D12_DRED=draws`: in front of every indirect draw too, which is slow.
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
use windows::core::{Interface, PCSTR, PCWSTR};

use super::recorder::Open;

/// So many names are told of a list that stopped, from the last one before the commands the card was at.
const NAMES: usize = 40;

/// What a marker stands for.
pub(crate) struct Crumb {
    name: String,
    /// Where its numbers are among the [`Sizes`], and which command signature they are of.
    size: Option<(u32, usize)>,
}

/// The markers of a list from when it was recorded last, and the how manieth it was to go to the card.
struct Sent {
    turn: u64,
    crumbs: Vec<Crumb>,
}

/// By the list's address.
static LISTS: Mutex<BTreeMap<usize, Sent>> = Mutex::new(BTreeMap::new());

fn lists() -> MutexGuard<'static, BTreeMap<usize, Sent>> {
    LISTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the runtime keeps the commands. (`super::card` switches it on, before there is a device.)
pub(crate) fn on() -> bool {
    kept()[1]
}

/// Whether it keeps what it can say of an address the card could not read.
pub(crate) fn watched() -> bool {
    kept()[0]
}

/// Whether somebody asked for the record: what is slow is only done then.
pub(crate) fn asked() -> bool {
    on() && !AFTER_LOSS.load(Relaxed)
}

/// The card was lost lately. (Before there is a device; what the variable says counts for more.)
pub(crate) fn after_loss() {
    AFTER_LOSS.store(std::env::var_os("LEONIDA_NATIVE_D3D12_DRED").is_none(), Relaxed);
}

static AFTER_LOSS: AtomicBool = AtomicBool::new(false);

fn kept() -> [bool; 2] {
    static KEPT: OnceLock<[bool; 2]> = OnceLock::new();
    *KEPT.get_or_init(|| wanted(std::env::var_os("LEONIDA_NATIVE_D3D12_DRED").as_deref().and_then(|v| v.to_str()), AFTER_LOSS.load(Relaxed)))
}

/// Whether the addresses and the commands are kept.
fn wanted(said: Option<&str>, after_loss: bool) -> [bool; 2] {
    match said {
        None => [after_loss; 2],
        Some("0") => [false; 2],
        Some(what) => [true, what != "faults"],
    }
}

/// Whether the card is to write down which piece of work it comes to: where the runtime keeps nothing of that (D3DMetal).
pub(super) fn steps() -> bool {
    static STEPS: OnceLock<bool> = OnceLock::new();
    *STEPS.get_or_init(|| on() && crate::panels::on_mac())
}

/// Whether it does so in front of every indirect draw. (Each such copy ends a pass of the Mac's card and begins another.)
fn each_draw() -> bool {
    static EACH: OnceLock<bool> = OnceLock::new();
    *EACH.get_or_init(|| !steps() || std::env::var_os("LEONIDA_NATIVE_D3D12_DRED").is_some_and(|v| v == "draws"))
}

/// What a list of ours is called where the runtime keeps names: with Streamline between, the runtime knows a list by another address than we do.
fn title(list: usize) -> String {
    format!("Mandy's list {list:x}")
}

/// The address in such a name.
fn titled(name: &str) -> Option<usize> {
    usize::from_str_radix(name.strip_prefix("Mandy's list ")?, 16).ok()
}

/// What follows in the list is this.
pub(super) fn mark(open: &mut Open, name: String) {
    if open.crumbs.is_empty() {
        // SAFETY: a live list; the text is copied. (Without a name the report says less, no more.)
        let _ = unsafe { open.list.SetName(&windows::core::HSTRING::from(title(open.list.as_raw() as usize))) };
    }
    // (A text nobody reads, as the runtime wants one: two letters of 16 bits, the second its end.)
    const TEXT: [u16; 2] = [b'.' as u16, 0];
    // SAFETY: a list that is being recorded; the text is copied.
    unsafe { open.list.SetMarker(0, Some(TEXT.as_ptr().cast()), 4) };
    open.crumbs.push(Crumb { name, size: None });
}

/// The numbers of the indirect draws and dispatches of the last frames.
struct Sizes {
    at: *mut [u32; WORDS],
    buffer: ID3D12Resource,
    /// A word that says the card came by ([`Self::came`]).
    one: ID3D12Resource,
    next: AtomicU32,
}
// SAFETY: memory that is never given back; a word at a time is read and written, by us and by the card.
unsafe impl Send for Sizes {}
// SAFETY: as above.
unsafe impl Sync for Sizes {}

const WORDS: usize = 8;
/// Some frames' worth.
const SIZES: u32 = 1 << 16;
/// What stands there until the card has written.
const UNWRITTEN: u32 = 0xa5a5_a5a5;
/// The kind of what is only a step: it has no size.
const STEP: usize = 4;

impl Sizes {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        let bytes = SIZES as usize * size_of::<[u32; WORDS]>();
        // SAFETY: memory of our own, whole granules of it, that stays; a heap over all of it and a buffer over all of the heap.
        unsafe {
            let at = VirtualAlloc(None, bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
            let heap: ID3D12Heap = device.cast::<ID3D12Device3>()?.OpenExistingHeapFromAddress(at)?;
            super::ours::counted(super::ours::Kind::ReadBack, &heap, bytes as u64);
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes as u64,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
                ..Default::default()
            };
            let mut buffer: Option<ID3D12Resource> = None;
            device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)?;
            let buffer = buffer.expect("made");
            super::ours::lies(super::ours::Kind::ReadBack, &buffer, bytes as u64);
            Ok(Self { at: at.cast(), buffer, one: Self::one(device)?, next: AtomicU32::new(0) })
        }
    }

    fn one(device: &ID3D12Device) -> windows::core::Result<ID3D12Resource> {
        let (one, at) = shared(device, D3D12_HEAP_TYPE_UPLOAD, 256)?;
        // SAFETY: the buffer's memory, which nobody else has yet.
        unsafe { at.cast::<u32>().write_volatile(1) };
        Ok(one)
    }

    /// Has the card write down the numbers at `offset` of `from`, for a command of the kind `kind`: where.
    ///
    /// # Safety
    /// `list` is being recorded, and `from` lives until it has run.
    unsafe fn take(&self, list: &ID3D12GraphicsCommandList7, kind: usize, from: &ID3D12Resource, offset: u64) -> u32 {
        let n = self.next.fetch_add(1, Relaxed) % SIZES;
        // SAFETY: a place inside our memory; the caller's list and buffer.
        unsafe {
            self.at.add(n as usize).cast::<u32>().write_volatile(UNWRITTEN);
            list.CopyBufferRegion(&self.buffer, u64::from(n) * size_of::<[u32; WORDS]>() as u64, from, offset, [16, 20, 12, 12, 4][kind]);
        }
        n
    }

    /// Has the card write down that it came here with all before it done.
    ///
    /// # Safety
    /// `list` is being recorded.
    unsafe fn came(&self, list: &ID3D12GraphicsCommandList7) -> u32 {
        // SAFETY: the caller's list, a buffer of ours that stays.
        unsafe {
            all_done(list);
            self.take(list, STEP, &self.one, 0)
        }
    }

    fn reached(&self, n: u32) -> bool {
        // SAFETY: a place inside our memory.
        unsafe { self.at.add(n as usize).cast::<u32>().read_volatile() != UNWRITTEN }
    }

    /// The groups of an indirect dispatch, once the card has read them.
    fn groups(&self, (n, kind): (u32, usize)) -> Option<[u32; 3]> {
        // SAFETY: as above.
        ((kind == 2 || kind == 3) && self.reached(n)).then(|| unsafe { self.at.add(n as usize).cast::<[u32; 3]>().read_volatile() })
    }

    fn says(&self, (n, kind): (u32, usize)) -> String {
        // SAFETY: a place inside our memory.
        let w = unsafe { self.at.add(n as usize).read_volatile() };
        match kind {
            STEP => String::new(),
            _ if w[0] == UNWRITTEN => "of a size the card had not read yet".to_owned(),
            0 | 1 => format!("of {} x {}", w[0], w[1]),
            _ => format!("of {} x {} x {} groups", w[0], w[1], w[2]),
        }
    }
}

/// Memory of the card's that the processor has too, for good.
pub(super) fn shared(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, bytes: usize) -> windows::core::Result<(ID3D12Resource, *mut std::ffi::c_void)> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let state = if kind == D3D12_HEAP_TYPE_UPLOAD { D3D12_RESOURCE_STATE_GENERIC_READ } else { D3D12_RESOURCE_STATE_COPY_DEST };
    let (mut buffer, mut at): (Option<ID3D12Resource>, _) = (None, std::ptr::null_mut());
    // SAFETY: plain creations; the memory stays mapped as long as the buffer is there.
    unsafe {
        device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut buffer)?;
        let buffer = buffer.expect("made");
        super::ours::buffer(kind, &buffer, bytes as u64);
        buffer.Map(0, None, Some(&mut at))?;
        Ok((buffer, at))
    }
}

/// What follows waits for all before it.
///
/// # Safety
/// `list` is being recorded.
pub(super) unsafe fn all_done(list: &ID3D12GraphicsCommandList7) {
    let all = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_ALL,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
    };
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &all } };
    // SAFETY: the caller's list; the call copies what it is given.
    unsafe { list.Barrier(&[group]) };
}

fn sizes(list: Option<&ID3D12GraphicsCommandList7>) -> Option<&'static Sizes> {
    static ALL: OnceLock<Option<Sizes>> = OnceLock::new();
    let Some(list) = list else { return ALL.get()?.as_ref() };
    let new = || {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain query.
        unsafe { list.GetDevice(&mut device) }.ok()?;
        Sizes::new(&device?).inspect_err(|why| tracing::warn!("PC renderer: the sizes of the card's draws are not kept: {why}")).ok()
    };
    ALL.get_or_init(new).as_ref()
}

/// The command of the last marker takes its numbers from the card's memory, there.
///
/// # Safety
/// As [`Sizes::take`].
pub(super) unsafe fn sized(open: &mut Open, kind: usize, from: &ID3D12Resource, offset: u64) {
    if kind != 2 && !each_draw() {
        return;
    }
    if let (Some(crumb), Some(sizes)) = (open.crumbs.last_mut(), sizes(Some(&open.list))) {
        // SAFETY: the caller's.
        unsafe {
            if steps() {
                all_done(&open.list);
            }
            crumb.size = Some((sizes.take(&open.list, kind, from, offset), kind));
        }
    }
}

/// The card writes down that it came to the command of the last marker ([`steps`]).
///
/// # Safety
/// The list is being recorded.
pub(super) unsafe fn step(open: &mut Open) {
    if let (Some(crumb), Some(sizes)) = (open.crumbs.last_mut(), sizes(Some(&open.list))) {
        // SAFETY: the caller's.
        crumb.size = Some((unsafe { sizes.came(&open.list) }, STEP));
    }
}

impl Crumb {
    fn says(&self) -> String {
        match self.size.zip(sizes(None)) {
            Some(((_, STEP), _)) | None => self.name.clone(),
            Some((size, all)) => format!("{} {}", self.name, all.says(size)),
        }
    }

    /// Whether the card came to it, if it was to say so.
    fn came(&self) -> Option<bool> {
        self.size.zip(sizes(None)).map(|((n, _), all)| all.reached(n))
    }
}

/// More groups than any dispatch of the title's is of: it asks for a quarter of a million at the most.
fn too_many(groups: &[u32; 3]) -> bool {
    groups.iter().map(|&g| u128::from(g)).product::<u128>() > 1 << 20
}

/// For a game that stands still on a Mac: how far the card is in these lists of ours, which it was sent in this order and is not through with. (Nobody is
/// waited for.)
pub(super) fn where_it_is(sent: &[usize]) -> Option<String> {
    if !steps() {
        return None;
    }
    let lists = LISTS.try_lock().ok()?;
    let mut text = String::new();
    for (i, list) in sent.iter().enumerate() {
        let Some(crumbs) = lists.get(list) else { continue };
        let names: Vec<_> = crumbs.crumbs.iter().map(|c| (c.says(), c.came())).collect();
        let _ = write!(text, "; list {} of {} {}", i + 1, sent.len(), stands(&names));
    }
    let odd = |c: &Crumb| c.size.zip(sizes(None)).and_then(|(size, all)| all.groups(size)).is_some_and(|g| too_many(&g));
    let odd: Vec<String> = lists.values().flat_map(|l| &l.crumbs).filter(|&c| odd(c)).map(Crumb::says).collect();
    let _ = write!(text, "; of the last lists {} dispatches have more groups than can be", odd.len());
    odd.iter().take(8).for_each(|name| text += &format!(" [{name}]"));
    Some(text)
}

/// Where the card stands among these: the last step it wrote down, the next one it did not, and what lies between.
fn stands(names: &[(String, Option<bool>)]) -> String {
    let told = |from: usize, to: usize| {
        let all: Vec<_> = (from..to).take(NAMES).map(|i| format!("[{i} {}]", names[i].0)).collect();
        (!all.is_empty()).then(|| all.join(" "))
    };
    let steps = names.iter().filter(|(_, came)| came.is_some()).count();
    if steps == 0 {
        return format!("has no step the card writes down, of {} names", names.len());
    }
    let Some(last) = names.iter().rposition(|(_, came)| *came == Some(true)) else {
        let first = names.iter().position(|(_, came)| came.is_some()).unwrap_or_default();
        return format!("came to none of its {steps} steps, the first of them [{first} {}]", names[first].0);
    };
    let at = format!("[{last} {}]", names[last].0);
    match (last + 1..names.len()).find(|&i| names[i].1 == Some(false)) {
        Some(next) => {
            let between = told(last + 1, next).map_or(String::new(), |all| format!("; between them: {all}"));
            format!("came to {at} and not to [{next} {}]{between}", names[next].0)
        }
        None => format!("came to its last step, {at}{}", told(last + 1, names.len()).map_or(String::new(), |all| format!("; behind it: {all}"))),
    }
}

/// On a Mac, with steps: what the card left out of these lists, whose call it is through with. D3DMetal makes several pieces of work of a call, and when macOS
/// ends one of them the others run: the end of the call says nothing of it. The first of such a gap, or what lies in front of it, is what failed.
pub(super) fn left_out(sent: &[usize]) -> Option<String> {
    if !steps() {
        return None;
    }
    let lists = LISTS.try_lock().ok()?;
    let mut text = String::new();
    for (i, list) in sent.iter().enumerate() {
        let Some(crumbs) = lists.get(list) else { continue };
        if crumbs.crumbs.iter().any(|c| c.came() == Some(false)) {
            let names: Vec<_> = crumbs.crumbs.iter().map(|c| (c.says(), c.came())).collect();
            let _ = write!(text, "; of list {} of {} it {}", i + 1, sent.len(), left(&names).unwrap_or_default());
        }
    }
    (!text.is_empty()).then_some(text)
}

/// The gaps among these: the last step in front of each, what lies between, and its first and last step.
fn left(names: &[(String, Option<bool>)]) -> Option<String> {
    let name = |i: usize| format!("[{i} {}]", names[i].0);
    let steps: Vec<(usize, bool)> = names.iter().enumerate().filter_map(|(i, (_, came))| came.map(|c| (i, c))).collect();
    let mut gaps = Vec::new();
    let mut before: Option<usize> = None;
    for run in steps.chunk_by(|a, b| a.1 == b.1) {
        let ((first, came), (last, _)) = (run[0], run[run.len() - 1]);
        if came {
            before = Some(last);
            continue;
        }
        let gap = format!("left out {} to {}", name(first), name(last));
        gaps.push(match before {
            Some(at) => {
                let between: Vec<String> = (at + 1..first).take(NAMES).map(name).collect();
                let between = if between.is_empty() { String::new() } else { format!("; between them: {}", between.join(" ")) };
                format!("came to {} and {gap}{between}", name(at))
            }
            None => format!("{gap} from the beginning"),
        });
    }
    (!gaps.is_empty()).then(|| gaps.join(", "))
}

/// The list is about to run.
pub(super) fn sent(open: &mut Open) {
    if on() {
        keep(open.list.as_raw() as usize, std::mem::take(&mut open.crumbs));
    }
}

/// The device is gone: the names stay as they are. (All its lists count as done then, and are recorded anew while the report is still to come.)
static GONE: AtomicBool = AtomicBool::new(false);

/// Before the first list of a device that is gone is given back.
pub(super) fn stops() {
    GONE.store(true, Relaxed);
}

/// Whether it is.
pub(super) fn gone() -> bool {
    GONE.load(Relaxed)
}

fn keep(list: usize, crumbs: Vec<Crumb>) {
    static TURN: AtomicU64 = AtomicU64::new(0);
    if !GONE.load(Relaxed) {
        lists().insert(list, Sent { turn: TURN.fetch_add(1, Relaxed), crumbs });
    }
}

/// Memory of the card's that went lately: when, how much, and what it was.
static WENT: Mutex<VecDeque<(Instant, u64, String)>> = Mutex::new(VecDeque::new());
/// So many of them are kept, and those of so long before the loss are told.
const WENT_KEPT: usize = 256;
const LATELY: Duration = Duration::from_secs(8);

/// Memory of the card's goes now, where faults are watched. (An Arc B580 could not read addresses among those of textures and buffers, and the runtime
/// named nothing there, neither now nor lately.)
pub(super) fn goes(bytes: u64, what: impl FnOnce() -> String) {
    if watched() && !GONE.load(Relaxed) {
        let mut went = WENT.lock().unwrap_or_else(PoisonError::into_inner);
        if went.len() == WENT_KEPT {
            went.pop_front();
        }
        went.push_back((Instant::now(), bytes, what()));
    }
}

/// What went in the last seconds, the last first.
fn went() -> String {
    let went = WENT.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    let late: Vec<_> = went.iter().rev().take_while(|(when, ..)| now.duration_since(*when) <= LATELY).collect();
    if late.is_empty() {
        return format!("; none of the renderer's memory went in the last {} s", LATELY.as_secs());
    }
    let mut text = format!("; {} pieces of the renderer's memory went in the last {} s with {} KiB:", late.len(), LATELY.as_secs(), late.iter().map(|(_, bytes, _)| bytes >> 10).sum::<u64>());
    for (when, bytes, what) in late.iter().take(NAMES) {
        let _ = write!(text, " [{what}, {} KiB, {} ms before]", bytes >> 10, now.duration_since(*when).as_millis());
    }
    text
}

/// Who can say what lies at one of the card's addresses.
type Where = Box<dyn Fn(u64) -> Option<String> + Send + Sync>;
static WHERE: OnceLock<(Where, Where)> = OnceLock::new();

/// Who can say where the card has what is ours.
type All = Box<dyn Fn() -> String + Send + Sync>;
static ALL: OnceLock<All> = OnceLock::new();

/// The same of what is only there once the renderer is.
static MORE: OnceLock<(Where, All, All)> = OnceLock::new();

/// `also`: what else the renderer has to say of the time before the loss.
pub(crate) fn ask_too(says: Where, all: All, also: All) {
    let _ = MORE.set((says, all, also));
}

/// What this log says of an address it cannot name. (Not that nothing of ours is there: a texture has an address, too, and nobody is told which.)
const UNKNOWN: &str = "in nothing this log knows (it does not know where textures lie, nor what the driver or a library made)";

/// The nearest of what ends below an address, in words: of the title's memory and of our buffers. (Of those also why nobody could look.)
pub(crate) fn nearest(titles: Option<(u64, String)>, ours: Result<Option<(u64, String)>, &str>) -> Option<String> {
    let (ours, unseen) = ours.map_or_else(|why| (None, Some(why.to_owned())), |ours| (ours, None));
    let near = [titles, ours].into_iter().flatten().min_by_key(|(far, _)| *far).map(|(far, what)| format!("{far:#x} past the end of {what}"));
    let said: Vec<String> = unseen.into_iter().chain(near).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// What is said of an address the card could not read: what lies there, or that nobody knows, and then what else helps to find it (`near`: what of the title's memory
/// or of our buffers ends below it, `all`: where everything is. Something nearly always ends below, however far, so it is not said in place of the rest).
fn placed(there: Option<String>, near: Option<String>, all: impl FnOnce() -> String) -> String {
    match there {
        Some(what) => format!(": {what}"),
        None => format!(": {UNKNOWN}{}; addresses of the card's: {}", near.map_or_else(String::new, |near| format!("; {near}")), all()),
    }
}

/// All that is said of the address `va`: what lies there, and what else is known of it (`rest`); and behind all that what lies where one of Intel's cards may have meant.
fn of_address(va: u64, intels: bool, says: impl Fn(u64) -> Option<String>, near: Option<String>, all: impl FnOnce() -> String, rest: &str) -> String {
    placed(says(va), near, all) + rest + &if intels { tiled(va, says) } else { String::new() }
}

/// Where the card has everything whose place is known.
fn everything() -> Option<String> {
    let all: Vec<String> = ALL.get().into_iter().chain(MORE.get().map(|more| &more.1)).map(|all| all()).collect();
    (!all.is_empty()).then(|| all.join("; "))
}

/// `says` is asked what lies at the address a card could not read, `near` what ends below it if nobody knows, and `all` where everything is.
pub(crate) fn ask(says: Where, near: Where, all: All) {
    let _ = WHERE.set((says, near));
    let _ = ALL.set(all);
}

/// All that is known of a device that is gone, for the end of a message. Whoever asks later (the present that fails) is told the same.
pub(crate) fn told(device: &ID3D12Device) -> String {
    static SAID: OnceLock<String> = OnceLock::new();
    // SAFETY: a plain query.
    let Err(why) = (unsafe { device.GetDeviceRemovedReason() }) else { return known(device) };
    SAID.get_or_init(|| {
        // (Lines by themselves, for they can be long. What two or three reports have in common in them narrows down which program it was.)
        super::stood::which().iter().for_each(|which| tracing::error!("PC renderer: begun and not finished as the card was lost: {which}"));
        super::suns_rays::suns().report(super::first_drawn::frames(), &super::stood::unfinished()).iter().for_each(|given| tracing::error!("PC renderer: what the sun's rays were given before the card was lost: {given}"));
        crate::settings::watch_next_start();
        if super::guests::is_so(why.code()) {
            crate::settings::window_by_engine();
        }
        let known = known(device);
        let options = to_blame(&known);
        if !options.is_empty() {
            BLAMED.store(true, Relaxed);
            crate::settings::off_after_loss(options);
        }
        format!("; the card's device is gone: {why}{known}")
    })
    .clone()
}

/// The report named a program that only a few options bring.
static BLAMED: AtomicBool = AtomicBool::new(false);

/// Whether the report itself says which option the card was lost with. (Nobody has to guess then.)
pub(super) fn blamed() -> bool {
    BLAMED.load(Relaxed)
}

/// The options without which the program the card was at does not run, the likeliest first. (These two build the mask of the shadows with the hair
/// looked up in the picture, and the game takes them only where some option of the shadows is raised. Cards were lost at the first again and
/// again, at every start for some players: most with the lamps' shadows traced, one with the sun's alone.)
fn to_blame(known: &str) -> &'static [&'static str] {
    let there = ["888af37a584acf98", "2889c21328c69e58"].iter().any(|cs| known.contains(&format!(" of \"cs={cs}\"")));
    if there { &["rt_local_shadows rt_directional_shadows", "shadow_soft_shadows shadow_alpha_tinted_shadows"] } else { &[] }
}

/// What the runtime kept, as far as it was to.
fn known(device: &ID3D12Device) -> String {
    let mut text = super::stood::told() + &super::first_drawn::told() + &super::hooks::before_the_loss() + &super::rays::told() + &super::hits::told();
    text += &super::unbuilt::report();
    if let Some(more) = MORE.get() {
        text += &more.2();
    }
    if watched() {
        text += &fault(device);
        text += &went();
    }
    if on() {
        text += &lists_of(device);
    }
    if !text.contains(COULD_NOT_READ)
        && let Some(all) = everything()
    {
        let _ = write!(text, "; addresses of the card's: {all}");
    }
    text
}

const COULD_NOT_READ: &str = "; it could not read ";

/// The address the card used, of the one Windows gives: on Intel's cards addresses have the upper 16 bits set like the 48th, and they are cut off there.
fn whole(va: u64) -> u64 {
    if va >> 47 == 1 { va | 0xffff << 48 } else { va }
}

/// The same address as a place among Intel's tiled ones, as if its upper bits had been cut off: A GUESS. Intel's cards have a space of 44 bits for buffers that get their memory by tiles (tiles
/// of 64 KiB, 28 bits for which one), and in thirty logs of Arc cards our structures for rays lie at 0xfffff00100000000 or 0xfffff00200000000. One such card, a B570, could not read 0xa00000000
/// and 0x1e00000000, and a B580 0xdbe00000000. They may be such places without the bits above. They may as well be two numbers read as one address, 0 and 10, 0 and 30, 0 and 3518: then
/// nothing was cut, and what lies at the other place has nothing to do with it.
fn among_tiles(va: u64) -> Option<u64> {
    (va < 1 << 44).then_some(va | 0xf_ffff << 44)
}

/// What `says` knows of that place, for one of Intel's cards.
fn tiled(va: u64, says: impl Fn(u64) -> Option<String>) -> String {
    let Some(there) = among_tiles(va) else { return String::new() };
    let what = says(there).unwrap_or_else(|| "nothing this log knows".into());
    format!("; if its upper bits were cut off it would be {there:#x} among Intel's tiled addresses (a guess): {what}")
}

/// The address the card could not read, what is there now, and what was there and went lately.
fn fault(device: &ID3D12Device) -> String {
    let Ok(kept) = device.cast::<ID3D12DeviceRemovedExtendedData>() else { return "; the runtime keeps nothing".into() };
    // SAFETY: what the runtime kept is there as long as the device; the nodes are walked as they are linked, their names end with a nought.
    unsafe {
        let found = match kept.GetPageFaultAllocationOutput() {
            Ok(found) if found.PageFaultVA != 0 => found,
            Ok(_) => return "; no address it could not read".into(),
            Err(e) => return format!("; nothing of an address it could not read ({e})"),
        };
        let va = whole(found.PageFaultVA);
        let text = format!("{COULD_NOT_READ}{va:#x}");
        let says = |va| MORE.get().and_then(|more| more.0(va)).or_else(|| WHERE.get().and_then(|says| says.0(va)));
        let mut rest = String::new();
        if let Some(what) = crate::system::pieces::at_card(va) {
            let _ = write!(rest, "; of the pieces of the title's memory: {what}");
        }
        for (what, mut node) in [("there now", found.pHeadExistingAllocationNode), ("gone lately", found.pHeadRecentFreedAllocationNode)] {
            let mut all = Vec::new();
            while let Some(n) = node.as_ref()
                && all.len() < 12
            {
                let name = if n.ObjectNameW.is_null() { "without a name".into() } else { n.ObjectNameW.to_string().unwrap_or_default() };
                all.push(format!("{name} (kind {})", n.AllocationType.0));
                node = n.pNext;
            }
            let _ = write!(rest, "; {what}: {}", if all.is_empty() { "nothing".into() } else { all.join(", ") });
        }
        text + &of_address(va, super::card::intels(), says, WHERE.get().and_then(|says| says.1(va)), || everything().unwrap_or_default(), &rest)
    }
}

/// What the runtime kept of the lists the card did not finish: of ours by our names, of any other (the window's, Streamline's, a library's) what it is called.
fn lists_of(device: &ID3D12Device) -> String {
    let mut text = String::new();
    let Ok(kept) = device.cast::<ID3D12DeviceRemovedExtendedData>() else { return text };
    // SAFETY: what the runtime kept is there as long as the device; the nodes are walked as they are linked, each record has its count.
    unsafe {
        let crumbs = match kept.GetAutoBreadcrumbsOutput() {
            Ok(crumbs) => crumbs,
            Err(e) => return format!("; no record of the lists ({e})"),
        };
        let lists = lists();
        let (mut seen, mut under_way, mut waiting) = (0, 0, 0);
        // Of ours: the last the card finished, and the first it did not begin.
        let (mut finished, mut next): (Option<&Sent>, Option<&Sent>) = (None, None);
        let mut node = crumbs.pHeadAutoBreadcrumbNode;
        while let Some(n) = node.as_ref() {
            node = n.pNext;
            seen += 1;
            let done = n.pLastBreadcrumbValue.as_ref().map_or(0, |&d| d as usize);
            let called = |wide: PCWSTR, narrow: *const u8| match () {
                () if !wide.is_null() => wide.to_string().unwrap_or_default(),
                () if !narrow.is_null() => PCSTR(narrow).to_string().unwrap_or_default(),
                () => String::new(),
            };
            let by_name = || titled(&called(n.pCommandListDebugNameW, n.pCommandListDebugNameA)).and_then(|l| lists.get(&l));
            let names = n.pCommandList.as_ref().and_then(|l| lists.get(&(l.as_raw() as usize))).or_else(by_name);
            if done >= n.BreadcrumbCount as usize {
                finished = finished.into_iter().chain(names).max_by_key(|l| l.turn);
                continue;
            }
            if n.pCommandHistory.is_null() {
                continue;
            }
            let history = std::slice::from_raw_parts(n.pCommandHistory, n.BreadcrumbCount as usize);
            // (Which queue: 0 graphics, 2 compute, 3 copy.)
            let kind = n.pCommandQueue.as_ref().map_or(-1, |q| q.GetDesc().Type.0);
            if done == 0 {
                // Not begun, or stopped at its very first command: the first few are told of, for the card may have stood at one of them.
                waiting += 1;
                next = next.into_iter().chain(names).min_by_key(|l| l.turn);
                if waiting <= 4 {
                    let first: Vec<String> = history.iter().take(8).map(|op| op.0.to_string()).collect();
                    let whose = if names.is_some() { "of the PC renderer" } else { "that is not the PC renderer's" };
                    let _ = write!(text, "; a list {whose} (queue of type {kind}) had not finished its first command of {}: ops {}", history.len(), first.join(" "));
                }
                continue;
            }
            under_way += 1;
            let _ = match names {
                Some(sent) => {
                    let names: Vec<String> = sent.crumbs.iter().map(Crumb::says).collect();
                    write!(text, "; a list of the PC renderer (queue of type {kind}) stopped at command {done} of {}: {}", history.len(), at(history, &names, done))
                }
                None => {
                    let [list, queue] = [called(n.pCommandListDebugNameW, n.pCommandListDebugNameA), called(n.pCommandQueueDebugNameW, n.pCommandQueueDebugNameA)];
                    write!(text, "; {} (queue of type {kind})", other(&list, &queue, history, done))
                }
            };
        }
        if waiting != 0 {
            let _ = write!(text, "; {waiting} lists with no command done");
        }
        if under_way == 0 {
            let _ = write!(text, "; none of the {seen} lists the runtime kept was under way");
            // (Then the card stood between two lists, or at the very beginning of one.)
            text += &between(finished, next);
        }
    }
    text
}

/// What the card did last and what it was to do next, where it stood in no list.
fn between(finished: Option<&Sent>, next: Option<&Sent>) -> String {
    let mut text = String::new();
    let mut tell = |what: &str, sent: &Sent, from: usize| {
        let _ = write!(text, "; {what} (number {}, {} pieces of work):", sent.turn, sent.crumbs.len());
        for (i, crumb) in sent.crumbs.iter().enumerate().skip(from).take(NAMES / 2) {
            let _ = write!(text, " [{i} {}]", crumb.says());
        }
    };
    if let Some(l) = finished {
        tell("the last list of ours it finished ended with", l, l.crumbs.len().saturating_sub(NAMES / 2));
    }
    if let Some(l) = next {
        tell("the first it did not begin was to do", l, 0);
    }
    text
}

/// A list without names of ours that stopped at command `done`: whose it is, and the kinds of the commands around that one.
fn other(list: &str, queue: &str, history: &[D3D12_AUTO_BREADCRUMB_OP], done: usize) -> String {
    let called = |name: &str| if name.is_empty() { "without a name".to_owned() } else { format!("\"{name}\"") };
    let (from, to) = (done.saturating_sub(4), (done + 4).min(history.len()));
    let around: Vec<_> = (from..to).map(|i| format!("{}{}", history[i].0, if i == done { " HERE" } else { "" })).collect();
    format!("another list ({}, on the queue {}) stopped at command {done} of {}; the ops there: {}", called(list), called(queue), history.len(), around.join(", "))
}

/// The work between the barriers around command `done`, which may all have been under way: nothing there waits for another.
fn at(history: &[D3D12_AUTO_BREADCRUMB_OP], names: &[String], done: usize) -> String {
    let barrier = |op: &D3D12_AUTO_BREADCRUMB_OP| *op == D3D12_AUTO_BREADCRUMB_OP_RESOURCEBARRIER || *op == D3D12_AUTO_BREADCRUMB_OP_BARRIER;
    let marker = |op: &&D3D12_AUTO_BREADCRUMB_OP| **op == D3D12_AUTO_BREADCRUMB_OP_SETMARKER;
    let from = history[..done].iter().rposition(barrier).map_or(0, |b| b + 1);
    let to = history[done..].iter().position(barrier).map_or(history.len(), |b| (done + b).max(done + 1));
    // The marker in front of the first of them stands for it, wherever it is.
    let first = history[..from].iter().filter(marker).count().saturating_sub(1);
    let here = history[..=done].iter().filter(marker).count().saturating_sub(1);
    let last = history[..to].iter().filter(marker).count();
    let mut text = format!("commands {from} to {to} between barriers, it was at op {} of \"{}\"; there:", history[done].0, names.get(here).map_or("?", |n| n));
    for (i, name) in names.iter().enumerate().take(last).skip(first.max(here.saturating_sub(NAMES / 2))).take(NAMES) {
        let _ = write!(text, " [{i}{} {name}]", if i == here { " HERE" } else { "" });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_of_intels_gets_its_upper_bits_back() {
        assert_eq!(whole(0xb804_251f_a000), 0xffff_b804_251f_a000);
        assert_eq!([0x12_0000_0000, 0x7fff_ffff_f000, 0xffff_8004_040d_0000].map(whole), [0x12_0000_0000, 0x7fff_ffff_f000, 0xffff_8004_040d_0000]);
    }

    #[test]
    fn a_low_address_of_intels_is_looked_up_among_the_tiled_ones_too() {
        assert_eq!([0xa_0000_0000, 0x1e_0000_0000, 0xdbe_0000_0000].map(among_tiles), [Some(0xffff_f00a_0000_0000), Some(0xffff_f01e_0000_0000), Some(0xffff_fdbe_0000_0000)]);
        assert_eq!([1 << 44, 0xffff_b804_8e9a_e000, 0xffff_f001_0000_0000].map(among_tiles), [None; 3], "these have all their bits");
        let window = |va| (va == 0xffff_f00a_0000_0000).then(|| "a window".to_owned());
        assert_eq!(tiled(0xa_0000_0000, window), "; if its upper bits were cut off it would be 0xfffff00a00000000 among Intel's tiled addresses (a guess): a window");
        assert!(tiled(0x4000, window).ends_with("0xfffff00000004000 among Intel's tiled addresses (a guess): nothing this log knows"));
        assert_eq!(tiled(0xffff_b804_8e9a_e000, window), "");
        // What is said of the address itself comes first, and is not said of the other.
        let said = |intels| of_address(0xa_0000_0000, intels, window, None, || "windows".to_owned(), "; there now: nothing");
        assert!(said(true).starts_with(": in nothing this log knows") && said(true).ends_with("; addresses of the card's: windows; there now: nothing; if its upper bits were cut off it would be 0xfffff00a00000000 among Intel's tiled addresses (a guess): a window"), "{}", said(true));
        assert!(!said(false).contains("tiled"), "{}", said(false));
    }

    /// The log claims no more than it looked at. (It said "nothing of ours", and that was read as if the address were in no structure for rays, where it had not looked.)
    #[test]
    fn an_address_nobody_knows_is_said_to_be_that_and_no_more() {
        let all = || "windows at 0x1 to 0x2".to_owned();
        assert_eq!(placed(Some("a structure".into()), Some("behind a window".into()), all), ": a structure");
        let [near, far] = [Some("0x10 past the end of a window".to_owned()), None].map(|near| placed(None, near, all));
        for said in [&near, &far] {
            assert!(said.contains("in nothing this log knows") && said.contains("textures") && !said.contains("nothing of ours"), "{said}");
        }
        let ends = |far: [Option<u64>; 2]| nearest(far[0].map(|far| (far, "a window".to_owned())), Ok(far[1].map(|far| (far, "a buffer".to_owned()))));
        assert_eq!(nearest(Some((9, "a window".to_owned())), Err("nobody could look")).unwrap(), "nobody could look; 0x9 past the end of a window", "and that comes before the addresses");
        assert_eq!([[Some(9), Some(4)], [Some(3), Some(4)], [None, Some(4)], [None; 2]].map(ends), [Some("0x4 past the end of a buffer"), Some("0x3 past the end of a window"), Some("0x4 past the end of a buffer"), None].map(|said| said.map(str::to_owned)));
        assert!(near.contains("; 0x10 past the end of a window; ") && [&near, &far].iter().all(|said| said.ends_with("; addresses of the card's: windows at 0x1 to 0x2")), "{near} {far}");
    }

    #[test]
    fn a_list_is_found_again_by_its_name() {
        assert_eq!([0x1ef_78d8_9ff0, 1].map(|l| titled(&title(l))), [Some(0x1ef_78d8_9ff0), Some(1)]);
        assert_eq!(["", "sl.dlssg.list", "Mandy's list "].map(titled), [None; 3]);
    }

    #[test]
    fn the_record_is_on_when_asked_for_and_after_a_loss() {
        assert_eq!([wanted(None, false), wanted(None, true)], [[false; 2], [true; 2]]);
        assert_eq!([wanted(Some("0"), true), wanted(Some("faults"), true), wanted(Some("1"), false)], [[false; 2], [true, false], [true; 2]]);
    }

    #[test]
    fn the_size_of_a_draw_is_kept_from_the_cards_memory() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let from = super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
        let words: Vec<u8> = [7u32, 300, 2, 0, 0, 0, u32::MAX, u32::MAX, u32::MAX].iter().flat_map(|w| w.to_le_bytes()).collect();
        gpu.write_buffer(&from, 0, &words);
        let all = Sizes::new(&gpu.device).unwrap();
        let mut at = Vec::new();
        // SAFETY: a list of the test's own, run to its end.
        gpu.run(|l| at = [(1, 4), (3, 24), (2, 0)].map(|(kind, offset)| (unsafe { all.take(l, kind, &from, offset) }, kind)).to_vec());
        assert_eq!([all.says(at[0]), all.says(at[1]), all.says(at[2])], ["of 300 x 2", "of 4294967295 x 4294967295 x 4294967295 groups", "of 7 x 300 x 2 groups"]);
        // One whose list never ran.
        // SAFETY: as above.
        unsafe { all.at.add(9).cast::<u32>().write_volatile(UNWRITTEN) };
        assert_eq!(all.says((9, 3)), "of a size the card had not read yet");
        assert!(gpu.complaints().is_empty());
    }

    /// A card at work for ever never ends its list: what it came to has to be there before that.
    #[test]
    fn what_the_card_came_to_is_there_while_it_is_still_at_it() {
        use super::super::barriers_cost::signature;
        use super::super::pipelines::tests::compiled;
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        // (Each step hangs on the one before: nothing of it can be left out. The card needs a good part of a second for it.)
        let long = "RWStructuredBuffer<uint> o : register(u0); [numthreads(64, 1, 1)] void main(uint3 i : SV_DispatchThreadID) { uint x = i.x + 1; \
                    [loop] for (uint n = 0; n < 40000000; n++) { x ^= x << 13; x ^= x >> 17; x ^= x << 5; } o[i.x & 63] = x; }";
        let Some(code) = compiled("cs_6_6", long) else { return };
        let (d, root) = (&gpu.device, signature(&gpu.device));
        let written = super::super::testgpu::committed(d, D3D12_HEAP_TYPE_DEFAULT, 4096, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let all = Sizes::new(d).unwrap();
        // SAFETY: plain creations and a list of the test's own, which runs to its end before anything of it goes.
        unsafe {
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let state: ID3D12PipelineState = d.CreateComputePipelineState(&desc).unwrap();
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            let a: ID3D12CommandAllocator = d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let l: ID3D12GraphicsCommandList7 = d.CreateCommandList::<_, _, ID3D12GraphicsCommandList>(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &a, None).unwrap().cast().unwrap();
            let before = all.came(&l);
            l.SetComputeRootSignature(&root);
            l.SetPipelineState(&state);
            l.SetComputeRootUnorderedAccessView(0, written.GetGPUVirtualAddress());
            l.Dispatch(1, 1, 1);
            let behind = all.came(&l);
            l.Close().unwrap();
            assert_eq!([before, behind].map(|n| all.reached(n)), [false; 2]);
            let fence: ID3D12Fence = d.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            gpu.queue.ExecuteCommandLists(&[Some(l.cast().unwrap())]);
            gpu.queue.Signal(&fence, 1).unwrap();
            let (began, mut seen) = (std::time::Instant::now(), None);
            while fence.GetCompletedValue() == 0 {
                assert!(began.elapsed().as_secs() < 60, "the list never ends");
                if seen.is_none() && all.reached(before) {
                    seen = Some((began.elapsed(), all.reached(behind)));
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            println!("  it came to the dispatch after {seen:?} and ended after {:?}", began.elapsed());
            assert!(seen.is_some_and(|(_, behind)| !behind), "{seen:?}");
            assert_eq!([before, behind].map(|n| all.reached(n)), [true; 2]);
        }
    }

    #[test]
    fn the_last_step_the_card_came_to_is_told() {
        let steps = |all: &[(&str, Option<bool>)]| stands(&all.iter().map(|&(n, came)| (n.to_owned(), came)).collect::<Vec<_>>());
        let all = [("a", Some(true)), ("b", None), ("c", Some(true)), ("d", None), ("e", Some(false)), ("f", Some(false))];
        assert_eq!(steps(&all), "came to [2 c] and not to [4 e]; between them: [3 d]");
        assert_eq!(steps(&all[..4]), "came to its last step, [2 c]; behind it: [3 d]");
        assert_eq!(steps(&all[4..]), "came to none of its 2 steps, the first of them [0 e]");
        assert_eq!(steps(&all[1..2]), "has no step the card writes down, of 1 names");
        // A step the card wrote down late (copies may pass each other): the last one counts.
        assert_eq!(steps(&[("a", Some(false)), ("b", Some(true))]), "came to its last step, [1 b]");
    }

    /// D3DMetal makes several pieces of work of one call, and macOS ends the one that failed: the end of the call comes all the same.
    #[test]
    fn what_the_card_left_out_in_the_middle_is_told() {
        let steps = |all: &[(&str, Option<bool>)]| left(&all.iter().map(|&(n, came)| (n.to_owned(), came)).collect::<Vec<_>>());
        let all = [("a", Some(true)), ("b", None), ("c", Some(false)), ("d", None), ("e", Some(false)), ("f", Some(true)), ("g", None), ("h", Some(false))];
        assert_eq!(steps(&all).unwrap(), "came to [0 a] and left out [2 c] to [4 e]; between them: [1 b], came to [5 f] and left out [7 h] to [7 h]; between them: [6 g]");
        assert_eq!(steps(&all[4..6]).unwrap(), "left out [0 e] to [0 e] from the beginning");
        assert_eq!([steps(&all[..2]), steps(&all[1..2]), steps(&[])], [None, None, None], "nothing is missing");
    }

    #[test]
    fn a_call_of_far_too_many_groups_is_told() {
        assert_eq!([[8, 8, 1], [1 << 20, 1, 1], [0, u32::MAX, 1]].map(|g| too_many(&g)), [false; 3]);
        assert_eq!([[u32::MAX; 3], [(1 << 20) + 1, 1, 1], [1 << 12, 1 << 12, 1]].map(|g| too_many(&g)), [true; 3]);
    }

    #[test]
    #[ignore = "a measurement"]
    fn what_keeping_the_sizes_of_a_frame_costs() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let from = super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 1 << 20, D3D12_RESOURCE_FLAG_NONE);
        let all = Sizes::new(&gpu.device).unwrap();
        let nothing = (0..5).map(|_| time(&gpu, &|_| {})).min().unwrap();
        // SAFETY: a list of the test's own, run to its end.
        let taken = (0..5).map(|_| time(&gpu, &|l| (0..10_000).for_each(|i| unsafe { all.take(l, 3, &from, i * 20); }))).min().unwrap();
        println!("  10000 of them: {:.2} ms to record and run", (taken - nothing).as_secs_f64() * 1000.0);
    }

    fn time(gpu: &super::super::testgpu::Gpu, records: &dyn Fn(&ID3D12GraphicsCommandList7)) -> std::time::Duration {
        let began = std::time::Instant::now();
        gpu.run(|l| records(l));
        began.elapsed()
    }

    #[test]
    fn a_list_used_again_after_the_loss_keeps_its_names() {
        const LIST: usize = 1;
        let names = || lists().get(&LIST).map(|l| l.crumbs.iter().map(|c| c.name.clone()).collect::<Vec<_>>());
        let crumbs = |all: &[&str]| all.iter().map(|&n| Crumb { name: n.to_owned(), size: None }).collect::<Vec<_>>();
        keep(LIST, crumbs(&["cs=1"]));
        keep(LIST, crumbs(&["cs=2", "cs=3"]));
        stops();
        keep(LIST, Vec::new());
        let kept = names();
        GONE.store(false, Relaxed);
        lists().remove(&LIST);
        assert_eq!(kept.unwrap(), ["cs=2", "cs=3"]);
    }

    #[test]
    fn a_card_that_stood_between_two_lists_says_what_was_before_and_behind() {
        let sent = |turn, names: &[&str]| Sent { turn, crumbs: names.iter().map(|&n| Crumb { name: n.to_owned(), size: None }).collect() };
        let many: Vec<String> = (0..NAMES).map(|n| format!("cs={n}")).collect();
        let (before, behind) = (sent(7, &many.iter().map(String::as_str).collect::<Vec<_>>()), sent(8, &["ms=a", "cs=b"]));
        let says = between(Some(&before), Some(&behind));
        assert!(says.contains(&format!("[{} cs={}]", NAMES - 1, NAMES - 1)) && !says.contains("[0 cs=0]"), "{says}");
        assert!(says.ends_with("the first it did not begin was to do (number 8, 2 pieces of work): [0 ms=a] [1 cs=b]"), "{says}");
        assert_eq!(between(None, None), "");
    }

    #[test]
    fn an_option_is_blamed_only_for_the_program_the_card_was_at() {
        const M: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_SETMARKER;
        const D: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_DISPATCH;
        let names = ["cs=02737aba304c298a", "cs=888af37a584acf98", "cs=47608b6c13152cd1"].map(String::from);
        let blamed = [1, 3, 5].map(|done| to_blame(&at(&[M, D, M, D, M, D], &names, done)));
        assert_eq!(blamed.map(<[_]>::len), [0, 2, 0]);
        assert!(blamed[1].iter().flat_map(|row| row.split(' ')).all(|key| crate::settings::can_be_blamed(key)));
        assert!(to_blame("; no address it could not read").is_empty());
    }

    #[test]
    fn a_list_that_is_not_the_renderers_is_told_too() {
        const D: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_DISPATCH;
        const B: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_BARRIER;
        let says = other("theirs", "", &[B, D, B], 1);
        assert!(says.contains("(\"theirs\", on the queue without a name) stopped at command 1 of 3"), "{says}");
        assert!(says.ends_with(&format!("{}, {} HERE, {}", B.0, D.0, B.0)), "{says}");
    }

    #[test]
    fn the_name_of_the_command_the_card_was_at_is_found() {
        const M: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_SETMARKER;
        const D: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_DISPATCH;
        const B: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_BARRIER;
        let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let history = [M, D, B, M, D, M, D, D, B, M, D];
        // At the second dispatch of "c", which "b" may still run beside; the markers' own places count as what they stand for.
        for done in [6, 7] {
            let says = at(&history, &names, done);
            assert!(says.contains("commands 3 to 8") && says.contains("of \"c\"") && says.contains("[1 b] [2 HERE c]") && !says.contains(" d]"), "{says}");
        }
        assert!(at(&history, &names, 10).contains("[3 HERE d]"));
        // A barrier between a marker and its command: the name is still told.
        assert!(at(&[M, B, D, D], &names, 2).contains("[0 HERE a]"));
    }
}
