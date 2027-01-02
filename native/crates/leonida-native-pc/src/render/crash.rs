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
            Ok(Self { at: at.cast(), buffer, next: AtomicU32::new(0) })
        }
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
            list.CopyBufferRegion(&self.buffer, u64::from(n) * size_of::<[u32; WORDS]>() as u64, from, offset, [16, 20, 12, 12][kind]);
        }
        n
    }

    fn says(&self, (n, kind): (u32, usize)) -> String {
        // SAFETY: a place inside our memory.
        let w = unsafe { self.at.add(n as usize).read_volatile() };
        match kind {
            _ if w[0] == UNWRITTEN => "of a size the card had not read yet".to_owned(),
            0 | 1 => format!("of {} x {}", w[0], w[1]),
            _ => format!("of {} x {} x {} groups", w[0], w[1], w[2]),
        }
    }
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
    if let (Some(crumb), Some(sizes)) = (open.crumbs.last_mut(), sizes(Some(&open.list))) {
        // SAFETY: the caller's.
        crumb.size = Some((unsafe { sizes.take(&open.list, kind, from, offset) }, kind));
    }
}

impl Crumb {
    fn says(&self) -> String {
        match self.size.zip(sizes(None)) {
            Some((size, all)) => format!("{} {}", self.name, all.says(size)),
            None => self.name.clone(),
        }
    }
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
