//! What of the memory Windows counts as this process', on the card and beside it, is ours, by kind (`docs/PC_RENDER.md`, "What lies beside the card, and on it").
//!
//! Windows says how many bytes this process has on the card, and how many of the PC's for it, and not what they are. What we make is counted where it is made:
//! a small object of ours hangs on the one of Direct3D's ([`counted`]), which lets go of it when it goes itself, on whatever thread that is. So nobody
//! has to say when something goes, and the sum is right as long as every place that makes something names it (a test looks for those that do not). What
//! is left of Windows' number is the driver's, or a library's (DLSS, FSR, XeSS and Streamline make memory with the same device); and beside the card perhaps what
//! was made for the card and did not get there.
//!
//! What a driver takes for itself goes by what it is asked to keep. So command allocators, lists, pipelines and descriptor heaps are counted too, as
//! numbers: nobody but the driver knows their bytes.
//!
//! Where the card has a buffer that is counted is kept as well, as long as it is there: for the report on a card that stopped at an address ([`what_is`]).
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{GUID, IUnknown, IUnknown_Vtbl, Interface, implement, interface};

use super::card;

/// What something of ours is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The title's own memory, in the card's reach because it is shown it where it lies ([`super::space`]).
    Shown,
    /// The same that stays in reach from when it was new, shown or not ([`crate::system::pieces`]): what the card was shown since, and what it was not yet.
    KeptShown,
    Kept,
    /// Ordinary memory the processor writes in place and the card reads: the frames' data and tables, where the card's own cannot be written so.
    Written,
    /// Heaps of buffers there was no room for on the card.
    Buffers,
    /// Heaps of the files' textures there was no room for on the card.
    Textures,
    /// Pictures of the engine's that nobody writes any more and that left a full card ([`super::asleep`]).
    Asleep,
    /// Copies of textures that left the card.
    Snapshots,
    /// What the processor lays out for copies to the card.
    Copies,
    /// What the card writes for the processor.
    ReadBack,
    /// From here on made for the card: heaps for buffers, and the frames' data there.
    Heaps,
    Frames,
    /// Heaps of the files' textures.
    Files,
    /// Textures the engine makes, most of them to draw into.
    Drawn,
    /// Structures for rays, and what their builds and our light work in.
    Rays,
    /// Tables of ours that the processor writes in place.
    Tables,
    /// What our own programs read and write, for generated pictures too.
    Programs,
    /// What DLSS works in ([`super::dlss_memory`]).
    Upscaler,
    /// The window's buffers.
    Window,
    /// From here on without bytes of their own.
    Allocators,
    Lists,
    Pipelines,
    /// Descriptor heaps programs see, and the others.
    Seen,
    Unseen,
}

const KINDS: usize = Kind::Unseen as usize + 1;

/// Those with bytes beside the card, and what the log calls them. (Each by itself: a kind there is none of is not named, and who reads a log need not know
/// the program.)
const BESIDE: [(Kind, &str); 10] = [
    (Kind::Shown, "the title's memory shown to the card in place"),
    (Kind::KeptShown, "the title's memory kept in the card's reach from when it was new, shown to it since"),
    (Kind::Kept, "the title's memory kept in the card's reach from when it was new, not yet shown to it"),
    (Kind::Written, "ordinary memory the processor writes and the card reads in place"),
    (Kind::Buffers, "buffers there was no room for on the card"),
    (Kind::Textures, "textures there was no room for on the card"),
    (Kind::Asleep, "old pictures that left a full card"),
    (Kind::Snapshots, "snapshots of textures that left the card"),
    (Kind::Copies, "what is on its way to the card by copies"),
    (Kind::ReadBack, "what the card writes for the processor to read"),
];

/// Those made for the card.
const FOR_THE_CARD: [(Kind, &str); 9] = [
    (Kind::Heaps, "heaps for buffers"),
    (Kind::Frames, "the frames' data"),
    (Kind::Files, "heaps for the textures of the game's files"),
    (Kind::Drawn, "textures the engine makes itself"),
    (Kind::Rays, "structures for rays and what their builds work in"),
    (Kind::Tables, "tables of views and constants"),
    (Kind::Programs, "what our own programs read and write"),
    (Kind::Upscaler, "what DLSS works in"),
    (Kind::Window, "the window's pictures"),
];

/// What the log calls a kind.
fn name(kind: Kind) -> &'static str {
    BESIDE.iter().chain(&FOR_THE_CARD).find(|(of, _)| *of == kind).map_or("something of ours", |(_, name)| name)
}

/// Buffers by the address the card has them at: their bytes, what they are, and the number of the [`Tag`] that says so. (None lies inside another: whoever looks takes
/// the nearest that begins below. Buffers over parts of the title's memory are the space's to know.)
struct Places(Mutex<BTreeMap<u64, (u64, Kind, u64)>>);

impl Places {
    const fn new() -> Places {
        Places(Mutex::new(BTreeMap::new()))
    }

    // (Nothing of Direct3D's is ever called with this lock held. So whoever frees an object may wait for it, whatever locks of Direct3D's that one has.)
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, (u64, Kind, u64)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, at: u64, bytes: u64, kind: Kind, tag: u64) {
        self.lock().insert(at, (bytes, kind, tag));
    }

    /// What `tag` said is over. (Another may be at that address by now, or the same buffer is called something else.)
    fn gone(&self, at: u64, tag: u64) {
        let mut all = self.lock();
        if all.get(&at).is_some_and(|its| its.2 == tag) {
            all.remove(&at);
        }
    }

    /// (Nobody waits for long: this is asked when everything has stopped, perhaps with somebody in here. That nobody could look says [`Self::nearest_below`].)
    fn what_is(&self, va: u64) -> Option<String> {
        let all = super::stood::soon(&self.0)?;
        let (at, (bytes, kind, _)) = all.range(..=va).next_back()?;
        let into = va - at;
        (into < *bytes).then(|| format!("{into:#x} bytes into a buffer of {bytes:#x}: {}", name(*kind)))
    }

    /// How far behind the end of the nearest one below it an address lies, and what that is; or why nobody could look.
    fn nearest_below(&self, va: u64) -> Result<Option<(u64, String)>, &'static str> {
        let all = super::stood::soon(&self.0).ok_or("it was not looked for among our own buffers, for another thread has the books of them")?;
        let ends = all.iter().filter_map(|(at, (bytes, kind, _))| Some((va.checked_sub(at + bytes)?, *bytes, *kind)));
        Ok(ends.min_by_key(|(far, ..)| *far).map(|(far, bytes, kind)| (far, format!("a buffer of {bytes:#x}: {}", name(kind)))))
    }
}

/// Where the card has an object, if that is a buffer: nobody is told where a texture lies.
fn place_of(object: &impl Interface) -> Option<u64> {
    let buffer = object.cast::<ID3D12Resource>().ok()?;
    // SAFETY: plain questions of a live object.
    unsafe { (buffer.GetDesc().Dimension == D3D12_RESOURCE_DIMENSION_BUFFER).then(|| buffer.GetGPUVirtualAddress()) }.filter(|&at| at != 0)
}

/// What buffer of ours lies at one of the card's addresses. (Not here: buffers of addresses that get their memory later, [`super::space`] and [`super::field`] know
/// those; and textures.)
pub(crate) fn what_is(va: u64) -> Option<String> {
    books().places.what_is(va)
}

/// All of them, with what each is ([`super::behind`]).
pub(super) fn stretches() -> Vec<super::behind::Stretch> {
    books().places.lock().iter().map(|(&at, &(bytes, kind, _))| (at, bytes, name(kind))).collect()
}

/// Which of those buffers ends nearest below an address that nobody knows, and how far below it: for a read past the end of one.
pub(crate) fn nearest_below(va: u64) -> Result<Option<(u64, String)>, &'static str> {
    books().places.nearest_below(va)
}

/// What hangs on an object that is counted, by [`TAG`]. An object has one: the next takes its place.
#[interface("8f0c6a3e-52d1-4b7e-9a64-c1f3e07d2b95")]
unsafe trait ITag: IUnknown {}

const TAG: GUID = ITag::IID;

#[implement(ITag)]
struct Tag {
    books: &'static Books,
    kind: Kind,
    what: [u64; 3],
    /// Where the card has it, if anybody may ask, and the number of this.
    at: Option<u64>,
    number: u64,
}

impl ITag_Impl for Tag_Impl {}

impl Drop for Tag {
    fn drop(&mut self) {
        // (On whatever thread the object went, perhaps with a lock of Direct3D's held: nothing is done here that could wait for one, [`Places::lock`].)
        self.books.there[self.kind as usize].iter().zip(self.what).for_each(|(n, less)| _ = n.fetch_sub(less, Relaxed));
        if let Some(at) = self.at {
            self.books.places.gone(at, self.number);
        }
    }
}

pub(crate) struct Books {
    /// For each kind: how many there are, their bytes, and the descriptors in them.
    there: [[AtomicU64; 3]; KINDS],
    /// Things that did not take a [`Tag`]: they are counted nowhere.
    refused: AtomicU64,
    places: Places,
    /// How many tags there were.
    tags: AtomicU64,
}

static OURS: Books = Books::new();

#[cfg(test)]
thread_local! {
    /// Where what this thread makes is counted (tests).
    pub(super) static TEST_BOOKS: std::cell::Cell<Option<&'static Books>> = const { std::cell::Cell::new(None) };
}

impl Kind {
    /// A piece of the title's memory that the card is shown now, if it `stayed` in the card's reach from when it was new.
    pub(crate) fn of_shown(stayed: bool) -> Kind {
        if stayed { Kind::KeptShown } else { Kind::Shown }
    }
}

impl Books {
    pub(super) const fn new() -> Books {
        Books { there: [const { [const { AtomicU64::new(0) }; 3] }; KINDS], refused: AtomicU64::new(0), places: Places::new(), tags: AtomicU64::new(0) }
    }

    /// `object`, with so many bytes and descriptors, is one of a kind until it goes.
    fn counted(&'static self, kind: Kind, object: &impl Interface, bytes: u64, descriptors: u64) {
        self.hangs(kind, object, [1, bytes, descriptors], bytes);
    }

    /// `what` counts until `object` goes, and where the card has its `bytes` is known as long, if it is a buffer.
    fn hangs(&'static self, kind: Kind, object: &impl Interface, what: [u64; 3], bytes: u64) {
        self.there[kind as usize].iter().zip(what).for_each(|(n, more)| _ = n.fetch_add(more, Relaxed));
        let (at, number) = (if bytes == 0 { None } else { place_of(object) }, self.tags.fetch_add(1, Relaxed));
        if let Some(at) = at {
            self.places.put(at, bytes, kind, number);
        }
        let tag: IUnknown = Tag { books: self, kind, what, at, number }.into();
        // SAFETY: a live object, and one of ours it holds from here on. The reference that one was made with goes back once: what is said then is how
        // many others hold it. (If nobody does, for the object did not take it, it is gone now and nothing is counted.)
        let held = unsafe {
            let _ = object.cast::<ID3D12Object>().and_then(|object| object.SetPrivateDataInterface(&TAG, &tag));
            let release = Interface::vtable(&tag).Release;
            release(tag.into_raw())
        };
        if held == 0 {
            self.refused.fetch_add(1, Relaxed);
        }
    }

    /// The bytes of all of these.
    fn bytes(&self, kinds: &[(Kind, &str)]) -> u64 {
        kinds.iter().map(|&(kind, _)| self.of(kind)[1]).sum()
    }

    /// These in words, but for those there are none of; `more` is said behind a kind.
    fn named(&self, kinds: &[(Kind, &str)], more: impl Fn(Kind) -> String) -> Vec<String> {
        let there = kinds.iter().map(|&(kind, name)| (kind, name, self.of(kind))).filter(|(_, _, [n, ..])| *n != 0);
        there.map(|(kind, name, [n, bytes, _])| format!("{name} {} MiB ({n}){}", mib(bytes), more(kind))).collect()
    }

    /// How many of a kind there are, their bytes, and the descriptors in them.
    pub(crate) fn of(&self, kind: Kind) -> [u64; 3] {
        self.there[kind as usize].each_ref().map(|n| n.load(Relaxed))
    }
}

fn books() -> &'static Books {
    #[cfg(test)]
    if let Some(books) = TEST_BOOKS.get() {
        return books;
    }
    &OURS
}

/// The bytes there are of a kind.
pub(super) fn has(kind: Kind) -> u64 {
    books().of(kind)[1]
}

/// A buffer in a heap of its own takes whole pages of these.
const PAGE: u64 = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64;

fn mib(bytes: u64) -> u64 {
    bytes >> 20
}

/// `object` is one of these until it goes, with so many bytes. Once more: it is that instead.
pub(crate) fn counted(kind: Kind, object: &impl Interface, bytes: u64) {
    books().counted(kind, object, bytes.next_multiple_of(PAGE), 0);
}

/// `buffer` lies in a heap that is counted itself: only where the card has it is kept ([`what_is`]).
pub(crate) fn lies(kind: Kind, buffer: &ID3D12Resource, bytes: u64) {
    books().hangs(kind, buffer, [0; 3], bytes);
}

/// `object` is put out of the card's reach (`Evict`): Windows does not count it, and nor do we until somebody calls it something again.
pub(crate) fn away(object: &impl Interface) {
    // SAFETY: a live object; what hung on it goes.
    let _ = object.cast::<ID3D12Object>().and_then(|object| unsafe { object.SetPrivateDataInterface(&TAG, None::<&IUnknown>) });
}

/// A buffer in a heap of its own, of one of Direct3D's kinds.
pub(crate) fn buffer(kind: D3D12_HEAP_TYPE, buffer: &ID3D12Resource, bytes: u64) {
    match kind {
        D3D12_HEAP_TYPE_UPLOAD => counted(Kind::Copies, buffer, bytes),
        D3D12_HEAP_TYPE_READBACK => counted(Kind::ReadBack, buffer, bytes),
        _ => counted(Kind::Programs, buffer, bytes),
    }
}

/// A texture in a heap of its own on the card, or a buffer of the window's, with what it takes there.
pub(crate) fn texture(kind: Kind, texture: &ID3D12Resource) {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: plain questions; the description lives for the call.
    let bytes = unsafe {
        let _ = texture.GetDevice(&mut device);
        device.map(|device| device.GetResourceAllocationInfo(0, &[texture.GetDesc()]).SizeInBytes)
    };
    // (For a description it does not take it says all ones.)
    counted(kind, texture, bytes.filter(|&bytes| bytes != u64::MAX).unwrap_or(0));
}

/// A list and the memory for what is recorded into it.
pub(crate) fn recording(allocator: &ID3D12CommandAllocator, list: &impl Interface) {
    books().counted(Kind::Allocators, allocator, 0, 0);
    books().counted(Kind::Lists, list, 0, 0);
}

pub(crate) fn pipeline(state: &ID3D12PipelineState) {
    books().counted(Kind::Pipelines, state, 0, 0);
}

/// A descriptor heap. (Its bytes are an estimate: so many descriptors of the size the card gives them. Where they lie the driver decides.)
pub(crate) fn views(device: &ID3D12Device, heap: &ID3D12DescriptorHeap) {
    // SAFETY: plain questions.
    let (of, each) = unsafe {
        let of = heap.GetDesc();
        (of, device.GetDescriptorHandleIncrementSize(of.Type))
    };
    let kind = if of.Flags.contains(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE) { Kind::Seen } else { Kind::Unseen };
    let count = u64::from(of.NumDescriptors);
    books().counted(kind, heap, count * u64::from(each), count);
}

/// What of Windows' number is not ours. `None`: it does not count all of ours, and nobody knows what else is in it.
fn rest(windows: u64, ours: u64) -> Option<u64> {
    windows.checked_sub(ours)
}

/// What is not counted here, in the log.
const THE_REST: &str = "The rest (the driver's, a library's or unknown)";

/// What Windows says.
#[derive(Clone, Copy, Default)]
struct Told {
    /// Bytes on the card, how many the game may have there (by Windows, or less by the player), and bytes beside it.
    memory: Option<[u64; 3]>,
    /// Bytes of the PC's memory that are ours for the card beyond those beside it ([`super::strayed`]).
    moved: u64,
    /// The card has no memory but the PC's: all of it counts as on the card.
    shares: bool,
    /// What nobody has of the heaps for buffers on the card, and of those for the textures of the game's files.
    free_for_buffers: u64,
    free_for_textures: u64,
}

/// The line for the log of what lies beside the card. Kinds there are none of are not named.
fn said(told: Told, books: &Books) -> String {
    let ours = books.bytes(&BESIDE);
    let mut line = String::from("beside the card: ");
    let _ = match told.memory {
        Some([_, _, beside]) => write!(line, "{} MiB as Windows counts", mib(beside)),
        None => write!(line, "Windows does not say how much"),
    };
    let kinds = books.named(&BESIDE, |_| String::new());
    let _ = match &kinds[..] {
        [] => write!(line, ". Nothing of ours"),
        _ => write!(line, ". Ours, with how many there are: {}; {} MiB in all", kinds.join(", "), mib(ours)),
    };
    let _ = match told.memory {
        _ if told.shares => write!(line, ", which Windows counts on the card (it shares the PC's memory)"),
        Some([used, _, beside]) => match rest(beside, ours) {
            Some(rest) => {
                // (What was made for the card and is not on it lies somewhere: here, as far as anybody knows.)
                let made = books.bytes(&FOR_THE_CARD).saturating_sub(used).min(rest);
                let of_it = if mib(made) == 0 { String::new() } else { format!(", up to {} MiB of it ours, made for the card", mib(made)) };
                write!(line, ". {THE_REST}: {} MiB{of_it}", mib(rest))
            }
            None => write!(line, ", {} MiB more than Windows counts", mib(ours - beside)),
        },
        None => Ok(()),
    };
    let [allocators, lists, pipelines] = [Kind::Allocators, Kind::Lists, Kind::Pipelines].map(|kind| books.of(kind)[0]);
    let [[seen, its, holds], [others, theirs, hold]] = [Kind::Seen, Kind::Unseen].map(|kind| books.of(kind));
    let _ = write!(
        line,
        ". There are {allocators} command allocators, {lists} lists, {pipelines} pipelines, {seen} descriptor heaps programs see with {holds} descriptors \
         ({} MiB by estimate, in no sum) and {others} others with {hold} ({} MiB)",
        mib(its),
        mib(theirs)
    );
    let refused = books.refused.load(Relaxed);
    if refused != 0 {
        let _ = write!(line, ". {refused} things of ours could not be counted: they are in the rest, here or on the card");
    }
    line
}

/// The same of what is made for the card.
fn said_of_the_card(told: Told, books: &Books) -> String {
    let ours = books.bytes(&FOR_THE_CARD);
    let others = if told.shares { books.bytes(&BESIDE) } else { 0 };
    let mut line = String::from("on the card: ");
    let _ = match told.memory {
        Some([used, room, _]) => write!(line, "{} MiB as Windows counts, of {} the game may have{}", mib(used), mib(room), card::more_of_the_pcs(told.moved)),
        None => write!(line, "Windows does not say how much"),
    };
    let kinds = books.named(&FOR_THE_CARD, |kind| match kind {
        Kind::Heaps => format!(", {} MiB of them free", mib(told.free_for_buffers)),
        Kind::Files => format!(", {} MiB of them free", mib(told.free_for_textures)),
        _ => String::new(),
    });
    let _ = match &kinds[..] {
        [] => write!(line, ". Nothing of ours"),
        _ => write!(line, ". Made for it, with how many there are: {}; {} MiB in all", kinds.join(", "), mib(ours)),
    };
    if others != 0 {
        let _ = write!(line, ", and {} MiB of ours from the line before", mib(others));
    }
    if let Some([used, ..]) = told.memory {
        let _ = match rest(used, ours + others) {
            Some(rest) => write!(line, ". {THE_REST}: {} MiB", mib(rest)),
            None if told.shares => write!(line, ", {} MiB more than Windows counts", mib(ours + others - used)),
            // (Where it lies instead nobody says, nor whether it was ever there.)
            None => write!(line, ", and at least {} MiB of that are not on the card", mib(ours - used)),
        };
    }
    line
}

/// What lies beside the card and what is on it, for the log.
pub(super) fn lines() -> [String; 2] {
    let mut lines = lines_of(
        Told {
            memory: card::memory(),
            moved: super::strayed::bytes(),
            shares: card::shares_memory(),
            free_for_buffers: super::hooks::free_for_buffers().unwrap_or(0),
            free_for_textures: super::handles::files().map_or(0, |files| files.memory().1),
        },
        books(),
    );
    lines[1] += &behind_the_rest(super::drivers_own::pieces(), super::driver::together(), super::hooks::pipelines_met());
    lines
}

/// What is known of the driver, behind its share of the card: which pieces of its own are to stay there, how long its own threads worked since the start
/// ([`super::driver::together`]), and how many of the engine's pipelines were met. (The rest was seen to grow while those threads work and where the game meets new
/// pipelines: `docs/PC_RENDER.md`.) What there is none of is not named: no thread of theirs may be found by its name.
fn behind_the_rest(pieces: Option<[u32; 2]>, threads: Duration, met: u64) -> String {
    let mut line = String::new();
    if let Some([given, refused]) = pieces {
        let _ = write!(line, ". Of the driver's own, {given} pieces are to stay there, {refused} were refused that");
    }
    if !threads.is_zero() {
        let _ = write!(line, ". The driver's own threads worked {:.1} s since the start", threads.as_secs_f64());
    }
    if met != 0 {
        let _ = write!(line, ". {met} of the engine's pipelines were met");
    }
    line
}

/// The same with these numbers.
fn lines_of(told: Told, books: &Books) -> [String; 2] {
    [said(told, books), said_of_the_card(told, books)]
}

/// The moments of a start at which it is said once.
#[derive(Default)]
struct Moments {
    pipelines: bool,
    world: bool,
    over: bool,
}

impl Moments {
    /// What has come since the last call, with so many pipelines made and so many asked for; `used`: the bytes on the card, and how many the game may have there, by Windows or by the
    /// player.
    fn come(&mut self, made: u64, waiting: u64, world: bool, used: impl FnOnce() -> Option<[u64; 2]>) -> Vec<&'static str> {
        let mut all = Vec::new();
        if !self.pipelines && made > 0 && waiting == 0 {
            self.pipelines = true;
            all.push("the first pipelines are there");
        }
        if !self.world && world {
            self.world = true;
            all.push("the world is up");
        }
        if !self.over && used().is_some_and(|[used, room]| used > room) {
            self.over = true;
            all.push("the card is over its budget for the first time");
        }
        all
    }
}

/// Says it for this moment.
pub(super) fn say(when: &str) {
    lines().iter().for_each(|line| tracing::info!("PC renderer: {when}; {line}"));
}

/// Looks for the moments of a start, now and then, on a thread nobody waits for: with so many pipelines made, and so many asked for.
pub(super) fn follow(made: u64, waiting: u64) {
    static MOMENTS: Mutex<Moments> = Mutex::new(Moments { pipelines: false, world: false, over: false });
    let come = MOMENTS.lock().unwrap_or_else(PoisonError::into_inner).come(made, waiting, super::frames::world_drawn(), card::memory_used);
    if come.contains(&"the world is up")
        && let Some(line) = super::hooks::behind_the_noughts()
    {
        tracing::info!("PC renderer: {line}");
    }
    come.into_iter().for_each(say);
}

#[cfg(test)]
#[path = "ours_tests.rs"]
pub(crate) mod tests;
