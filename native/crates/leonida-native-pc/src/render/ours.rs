//! What of the memory Windows counts as this process' beside the card is ours, by kind (`docs/PC_RENDER.md`, "What lies beside the card").
//!
//! Windows says how many bytes of the PC's memory this process has for the card, and not what they are. What we make there is counted where it is made:
//! a small object of ours hangs on the one of Direct3D's ([`counted`]), which lets go of it when it goes itself, on whatever thread that is. So nobody
//! has to say when something goes, and the sum is right as long as every place that makes something names it (a test looks for those that do not). What
//! is left of Windows' number is not ours: the driver's, or a library's (DLSS, FSR, XeSS and Streamline make memory with the same device).
//!
//! What a driver takes for itself goes by what it is asked to keep. So command allocators, lists, pipelines and descriptor heaps are counted too, as
//! numbers: nobody but the driver knows their bytes.
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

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

/// What hangs on an object that is counted, by [`TAG`]. An object has one: the next takes its place.
#[interface("8f0c6a3e-52d1-4b7e-9a64-c1f3e07d2b95")]
unsafe trait ITag: IUnknown {}

const TAG: GUID = ITag::IID;

#[implement(ITag)]
struct Tag {
    books: &'static Books,
    kind: Kind,
    what: [u64; 3],
}

impl ITag_Impl for Tag_Impl {}

impl Drop for Tag {
    fn drop(&mut self) {
        // (On whatever thread the object went, perhaps with a lock of Direct3D's held: nothing else is done here.)
        self.books.there[self.kind as usize].iter().zip(self.what).for_each(|(n, less)| _ = n.fetch_sub(less, Relaxed));
    }
}

pub(crate) struct Books {
    /// For each kind: how many there are, their bytes, and the descriptors in them.
    there: [[AtomicU64; 3]; KINDS],
    /// Things that did not take a [`Tag`]: they are counted nowhere.
    refused: AtomicU64,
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
        Books { there: [const { [const { AtomicU64::new(0) }; 3] }; KINDS], refused: AtomicU64::new(0) }
    }

    /// `object`, with so many bytes and descriptors, is one of a kind until it goes.
    fn counted(&'static self, kind: Kind, object: &impl Interface, bytes: u64, descriptors: u64) {
        let what = [1, bytes, descriptors];
        self.there[kind as usize].iter().zip(what).for_each(|(n, more)| _ = n.fetch_add(more, Relaxed));
        let tag: IUnknown = Tag { books: self, kind, what }.into();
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

    /// The bytes of all that lies beside the card.
    fn beside(&self) -> u64 {
        BESIDE.iter().map(|&(kind, _)| self.of(kind)[1]).sum()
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

/// A buffer in a heap of its own takes whole pages of these.
const PAGE: u64 = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64;

/// `object` is one of these until it goes, with so many bytes beside the card. Once more: it is that instead.
pub(crate) fn counted(kind: Kind, object: &impl Interface, bytes: u64) {
    books().counted(kind, object, bytes.next_multiple_of(PAGE), 0);
}

/// A buffer in a heap of its own, of one of Direct3D's kinds: those on the card do not count.
pub(crate) fn buffer(kind: D3D12_HEAP_TYPE, buffer: &ID3D12Resource, bytes: u64) {
    match kind {
        D3D12_HEAP_TYPE_UPLOAD => counted(Kind::Copies, buffer, bytes),
        D3D12_HEAP_TYPE_READBACK => counted(Kind::ReadBack, buffer, bytes),
        _ => {}
    }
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

/// The line for the log, with what Windows says. Kinds there are none of are not named.
fn said(windows: Option<u64>, books: &Books) -> String {
    let mib = |bytes: u64| bytes >> 20;
    let ours = books.beside();
    let mut line = String::from("beside the card: ");
    let _ = match windows {
        Some(windows) => write!(line, "{} MiB as Windows counts", mib(windows)),
        None => write!(line, "Windows does not say how much"),
    };
    let kinds: Vec<String> = BESIDE.iter().map(|&(kind, name)| (name, books.of(kind))).filter(|(_, [n, ..])| *n != 0).map(|(name, [n, bytes, _])| format!("{name} {} MiB ({n})", mib(bytes))).collect();
    let _ = match &kinds[..] {
        [] => write!(line, ". Nothing of ours"),
        _ => write!(line, ". Ours, with how many there are: {}; {} MiB in all", kinds.join(", "), mib(ours)),
    };
    if let Some(windows) = windows {
        let _ = match rest(windows, ours) {
            Some(rest) => write!(line, ". Not ours (the driver's, a library's or unknown): {} MiB", mib(rest)),
            None => write!(line, ", {} MiB more than Windows counts", mib(ours - windows)),
        };
    }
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

/// What lies beside the card, for the log.
pub(super) fn line() -> String {
    line_of(card::memory(), books())
}

/// The same with what Windows says: the bytes on the card, how many the game may have there, and those beside it.
fn line_of(memory: Option<[u64; 3]>, books: &Books) -> String {
    said(memory.map(|[_, _, beside]| beside), books)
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
    tracing::info!("PC renderer: {when}; {}", line());
}

/// Looks for the moments of a start, now and then, on a thread nobody waits for: with so many pipelines made, and so many asked for.
pub(super) fn follow(made: u64, waiting: u64) {
    static MOMENTS: Mutex<Moments> = Mutex::new(Moments { pipelines: false, world: false, over: false });
    let come = MOMENTS.lock().unwrap_or_else(PoisonError::into_inner).come(made, waiting, super::frames::world_drawn(), card::memory_used);
    come.into_iter().for_each(say);
}

#[cfg(test)]
#[path = "ours_tests.rs"]
pub(crate) mod tests;
