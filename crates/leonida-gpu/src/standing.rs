//! In which of the title's lists the card stood when it was lost.
//!
//! A card that stops answering (`DXGI_ERROR_DEVICE_HUNG`) may have read no memory that is not there: then no address
//! tells what it was. The report names the submissions that had not finished and what each of their lists binds, and not
//! which list ran: 392 to 926 programs in 32 or 33 lists for the oldest submission alone, at the five losses of a player's
//! log (#3846). `LEONIDA_D3D12_DRED=1` does, at a good part of the frame rate, so nobody plays with it.
//!
//! So the card itself writes a number as it
//! begins each of the title's lists and another once all of the list's work is done. The memory is ours, lent to the
//! device, and is still there when the device is not. The report then says of each list whether the card had begun it and
//! whether it had finished it: it stood in one that it had begun and not finished. Half of those lists bind nothing, the
//! largest 145 to 298 programs, so of that one the report also says the program the card went on with last: a third number,
//! written as each of the title's programs is bound, and at the layer's ray-tracing builds. The card's front end writes it
//! and stops at the first wait for the work before it: the program named is the one that stands, or one of the few that ran
//! beside it.
//!
//! An upscaler's library (XeSS, FSR, DLSS) records work of its own into one of these lists, and none of the title's programs
//! is bound for it: a card that stood in it was told as standing in the title's last program before it. So the card notes
//! that work too, a number as it comes to it and the same number once all of it is done: the front end is past the
//! library's last dispatch long before that has run.
//!
//! And XeSS generates pictures within the present, on this queue and in lists of its own: the card's front end is in the
//! title's next list by then, which was told as the one it stood in. So where Intel's swap chain presents, the card also notes
//! at the head of each list that all before it is done; without that number a list it has begun may only have been under
//! way, and the stop lies before it (`crate::host::removal` tells of the last presents, by these and by the mark of the list
//! that fills the window's picture).
//!
//! Three writes a list and one a program bound; two an upscale; one more a list where Intel's swap chain presents. The
//! layer's own lists (uploads, copies between card copies) have no mark.
//! Every PC has them, so that a first loss is told as well as a second one: a card that is lost once in hours is never lost in
//! the run after. They cost an RTX 4070 nothing that could be measured (35.3 frames a second with, 35.5 without).
//! `LEONIDA_CARD_MARKS=0`: none.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::core::Interface;

/// The memory of the marks: eight numbers a list, the last two not used.
const BYTES: usize = 256 << 10;
const LISTS: usize = BYTES / MARK as usize;
const MARK: u64 = 32;
/// A list's numbers: written as it begins, once it is done, and as it goes on with a program (0: with none yet).
const BEGUN: usize = 0;
const ENDED: usize = 1;
const PROGRAM: usize = 2;
/// Written once all that comes before the list on its queue is done, where that is asked for ([`Listed::asks_before`]).
const BEFORE: usize = 3;
/// The upscaler's work the card came to last, and the one it has done: by its number ([`Listed::upscales`]).
const UPSCALER: usize = 4;
const UPSCALED: usize = 5;

/// How the card stood to a list at the last look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stood {
    NotBegun,
    /// Begun, and not all of it done: the card stood in it, or in one of the others like it.
    In,
    Done,
}

impl Stood {
    fn words(self) -> &'static str {
        match self {
            Stood::NotBegun => "not begun by the card, ",
            Stood::In => "BEGUN BY THE CARD AND NOT FINISHED, ",
            Stood::Done => "finished by the card, ",
        }
    }

    /// The same, with the program the card went on with last (`program`, as [`number_of`] gives it) where it stood in the
    /// list.
    fn said(self, program: u32) -> String {
        match (self, program) {
            (Stood::In, 0) => format!("{}none of its programs begun, ", self.words()),
            (Stood::In, RT_BUILDS) => format!("{}the last it went on with: the layer's ray-tracing builds, ", self.words()),
            (Stood::In, _) => format!("{}the last program it went on with: {program:08x}..., ", self.words()),
            _ => self.words().to_owned(),
        }
    }
}

/// Of a list the card stood in, what [`Stood::said`] does not say: that the work before it was not done (`before`), and how
/// the card stood to the upscalers recorded into it.
fn said_besides(before: Option<bool>, upscales: &[(&'static str, Stood)]) -> String {
    let mut text = String::new();
    if before == Some(false) {
        text.push_str("the work before the list NOT FINISHED (this list may only have been under way), ");
    }
    for (name, stood) in upscales {
        let words = match stood {
            Stood::NotBegun => "not begun",
            Stood::In => "BEGUN AND NOT FINISHED",
            Stood::Done => "finished",
        };
        text.push_str(&format!("{} {words}, ", name.trim_start_matches("layer: ")));
    }
    text
}

/// What the layer's own ray-tracing builds are called where a list binds them.
pub(crate) const RT_BUILDS_NAME: &str = "[layer: host ray-tracing builds]";
/// Their number: no title program's (the least is 16).
const RT_BUILDS: u32 = 1;

/// The number of a program by the name the report gives it (`[compute 0123456789abcdef]`, `[mesh ..., pixel ...]`): the first
/// eight digits of its last shader's hash, so that the number alone finds it among the list's.
fn number_of(name: &str) -> u32 {
    if name == RT_BUILDS_NAME {
        return RT_BUILDS;
    }
    let last = name.trim_end_matches(']').rsplit(' ').next().unwrap_or_default();
    last.get(..8).and_then(|digits| u32::from_str_radix(digits, 16).ok()).unwrap_or(0).max(16)
}

struct Marks {
    words: *mut AtomicU32,
    /// Where the card sees them.
    gpu: u64,
    _held: (ID3D12Heap, ID3D12Resource),
    /// The kinds of lists the device takes such writes in, a bit each: in another its list would not close, and that ends
    /// the run.
    kinds: i32,
    /// By the list's address.
    lists: Mutex<HashMap<usize, Listed>>,
    number: AtomicU32,
}

/// A list as it was recorded once: its place in the marks, its number then, and whether the card notes when all before it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    place: usize,
    number: u32,
    asks_before: bool,
}

struct Listed {
    place: usize,
    /// The number of what is recorded into it now or was last; 0: it has no mark.
    number: u32,
    /// The card notes when all before it is done.
    asks_before: bool,
    /// The upscalers' work in that recording, in order: a number of its own, no list's and no other's, and the name.
    upscales: Vec<(u32, &'static str)>,
}
// SAFETY: the words are atomics in memory that stays for the life of the process; D3D12 objects are free-threaded.
unsafe impl Send for Marks {}
// SAFETY: as above.
unsafe impl Sync for Marks {}

/// Memory of the process (`OpenExistingHeapFromAddress`), all zeros, that the card can write into and that a lost device does not take with it. It is never
/// given back: the card may write into it as long as the process lives.
pub(crate) fn memory(device: &ID3D12Device, bytes: usize) -> windows::core::Result<(*mut AtomicU32, ID3D12Heap, ID3D12Resource)> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    // (A heap takes whole pieces of 64 KiB.)
    let whole = bytes.next_multiple_of(64 << 10);
    // SAFETY: fresh memory, zeros.
    let memory = unsafe { VirtualAlloc(std::ptr::null(), whole, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    if memory.is_null() {
        return Err(windows::core::Error::from_thread());
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: bytes as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        // (What such a heap asks of a buffer in it.)
        Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
    };
    // SAFETY: a whole allocation of VirtualAlloc's; the out pointer is ours.
    unsafe {
        let heap: ID3D12Heap = device.cast::<ID3D12Device3>()?.OpenExistingHeapFromAddress(memory)?;
        let mut buffer: Option<ID3D12Resource> = None;
        device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)?;
        Ok((memory.cast(), heap, buffer.ok_or_else(windows::core::Error::empty)?))
    }
}

impl Marks {
    fn new(device: &ID3D12Device) -> windows::core::Result<Marks> {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
        // SAFETY: the out pointer is ours.
        unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS3, (&raw mut options).cast(), size_of_val(&options) as u32)? };
        let (words, heap, buffer) = memory(device, BYTES)?;
        Ok(Marks {
            words,
            // SAFETY: a plain query.
            gpu: unsafe { buffer.GetGPUVirtualAddress() },
            _held: (heap, buffer),
            kinds: options.WriteBufferImmediateSupportFlags.0,
            lists: Mutex::default(),
            number: AtomicU32::new(0),
        })
    }

    /// The number `which` ([`BEGUN`], [`ENDED`], [`PROGRAM`]) of the list at `place`.
    fn word(&self, place: usize, which: usize) -> &AtomicU32 {
        // SAFETY: inside the memory: `place` is below `LISTS`.
        unsafe { &*self.words.add(MARK as usize / 4 * place + which) }
    }

    /// Whether the device takes the marks in `list`.
    fn takes(&self, list: &ID3D12GraphicsCommandList7) -> bool {
        // SAFETY: a plain query.
        takes(self.kinds, unsafe { list.GetType() })
    }

    /// A number no list and no upscaler's work has. (0 is what a word holds before the card ever wrote it.)
    fn fresh(&self) -> u32 {
        self.number.fetch_add(1, Relaxed).wrapping_add(1).max(1)
    }

    /// The list at `address` is open: the number the card writes as it begins it. `None`: no place left.
    fn opens(&self, address: usize, asks_before: bool) -> Option<(u64, u32)> {
        let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        let next = lists.len();
        let listed = lists.entry(address).or_insert(Listed { place: next, number: 0, asks_before, upscales: Vec::new() });
        if listed.place >= LISTS {
            return None;
        }
        listed.number = self.fresh();
        listed.asks_before = asks_before;
        listed.upscales.clear();
        Some((self.gpu + MARK * listed.place as u64, listed.number))
    }

    /// `look` at the list at `address`, where it has a mark.
    fn at<T>(&self, address: usize, look: impl FnOnce(&mut Listed) -> T) -> Option<T> {
        let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        lists.get_mut(&address).filter(|l| l.place < LISTS && l.number != 0).map(look)
    }

    fn of(&self, address: usize) -> Option<(usize, u32)> {
        self.at(address, |l| (l.place, l.number))
    }

    /// A new list is at `address`, maybe where one was that is gone: it has no mark until it is opened again.
    fn made(&self, address: usize) {
        self.at(address, |l| l.number = 0);
    }

    /// How the card stood to `list`, and the number of the program it went on with last.
    fn stood(&self, list: &ID3D12GraphicsCommandList7) -> Option<(Stood, u32)> {
        let (place, number) = self.of(list.as_raw() as usize)?;
        let wrote = |which| self.word(place, which).load(Relaxed) == number;
        let stood = match (wrote(BEGUN), wrote(ENDED)) {
            (_, true) => Stood::Done,
            (true, false) => Stood::In,
            (false, false) => Stood::NotBegun,
        };
        Some((stood, self.word(place, PROGRAM).load(Relaxed)))
    }

    /// Where the card writes the program `list` goes on with; `None`: the list has no mark. `before`: it also notes when all
    /// before the list is done, where that is a list for the graphics queue.
    fn begins(&self, list: &ID3D12GraphicsCommandList7, before: bool) -> Option<u64> {
        if !self.takes(list) {
            return None;
        }
        // SAFETY: a plain query.
        let before = before && unsafe { list.GetType() } == D3D12_COMMAND_LIST_TYPE_DIRECT;
        let (at, number) = self.opens(list.as_raw() as usize, before)?;
        if before {
            writes(list, at + 4 * BEFORE as u64, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
        }
        let program = at + 4 * PROGRAM as u64;
        // Both written once what comes before them in the queue has begun: no program of this recording yet, then the list.
        writes(list, program, 0, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
        writes(list, at + 4 * BEGUN as u64, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
        Some(program)
    }

    /// The work of the upscaler `name` comes next in `list`.
    fn upscales(&self, list: &ID3D12GraphicsCommandList7, name: &'static str) -> Option<Upscale> {
        let work = self.fresh();
        let place = self.at(list.as_raw() as usize, |l| {
            l.upscales.push((work, name));
            l.place
        })?;
        let at = self.gpu + MARK * place as u64;
        writes(list, at + 4 * UPSCALER as u64, work, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
        Some((at + 4 * UPSCALED as u64, work))
    }

    /// How the card stood to the upscalers' work in `list`: each it had come to and not finished, for the front end may be at
    /// the second before the first is done; else the last it finished, or its first where it came to none.
    fn upscales_told(&self, list: &ID3D12GraphicsCommandList7) -> Vec<(&'static str, Stood)> {
        let told = self.at(list.as_raw() as usize, |l| {
            // (In the order of the list: the end of one is the end of all before it.)
            let come = |which| {
                let work = self.word(l.place, which).load(Relaxed);
                l.upscales.iter().position(|u| u.0 == work).map_or(0, |i| i + 1)
            };
            let (begun, done) = (come(UPSCALER), come(UPSCALED));
            let named = |upscales: &[(u32, &'static str)], stood| upscales.iter().map(|u| (u.1, stood)).collect::<Vec<_>>();
            match (begun, done) {
                (0, _) => named(&l.upscales[..l.upscales.len().min(1)], Stood::NotBegun),
                (begun, done) if done < begun => named(&l.upscales[done..begun], Stood::In),
                (begun, _) => named(&l.upscales[begun - 1..begun], Stood::Done),
            }
        });
        told.unwrap_or_default()
    }

    fn mark(&self, list: &ID3D12GraphicsCommandList7) -> Option<Mark> {
        self.at(list.as_raw() as usize, |l| Mark { place: l.place, number: l.number, asks_before: l.asks_before })
    }

    /// How the card stood to that recording, also once the list is recorded anew: the numbers of a place only go up.
    fn told(&self, mark: Mark) -> (Stood, Option<bool>) {
        let wrote = |which| self.word(mark.place, which).load(Relaxed).wrapping_sub(mark.number) < 1 << 31;
        let stood = match (wrote(BEGUN), wrote(ENDED)) {
            (_, true) => Stood::Done,
            (true, false) => Stood::In,
            (false, false) => Stood::NotBegun,
        };
        (stood, mark.asks_before.then(|| wrote(BEFORE)))
    }

    /// Whether all before `list` on its queue was done; `None`: that was not asked for.
    fn before(&self, list: &ID3D12GraphicsCommandList7) -> Option<bool> {
        self.at(list.as_raw() as usize, |l| l.asks_before.then(|| self.word(l.place, BEFORE).load(Relaxed) == l.number))?
    }

    fn ends(&self, list: &ID3D12GraphicsCommandList7) {
        if let Some((place, number)) = self.of(list.as_raw() as usize) {
            // Written once all that comes before it is done.
            let at = self.gpu + MARK * place as u64 + 4 * ENDED as u64;
            writes(list, at, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
        }
    }
}

fn writes(list: &ID3D12GraphicsCommandList7, at: u64, number: u32, mode: D3D12_WRITEBUFFERIMMEDIATE_MODE) {
    #[cfg(test)]
    tests::WRITTEN.with(|w| w.set(w.get() + 1));
    let write = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at, Value: number };
    // SAFETY: an open list that this thread records; four bytes of the marks' buffer.
    unsafe { list.WriteBufferImmediate(1, &write, Some(&mode)) }
}

/// Whether a device that takes the writes in lists of `kinds` (a bit for each kind, by its number) does in one of `kind`.
fn takes(kinds: i32, kind: D3D12_COMMAND_LIST_TYPE) -> bool {
    (0..31).contains(&kind.0) && kinds & (1 << kind.0) != 0
}

fn device_of(list: &ID3D12GraphicsCommandList7) -> windows::core::Result<ID3D12Device> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a plain query with a valid out pointer.
    unsafe { list.GetDevice(&mut device) }?;
    device.ok_or_else(windows::core::Error::empty)
}

/// Whether the card marks the title's lists on this PC, for what is kept beside the marks ([`crate::stoodin`]).
pub(crate) fn marks_lists() -> bool {
    wanted()
}

/// Whether the lists are marked. (Of the tests, whose lists are not all D3D12's, in one alone.)
fn wanted() -> bool {
    #[cfg(test)]
    return tests::MARKED.load(Relaxed);
    #[cfg(not(test))]
    {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| asked(std::env::var_os("LEONIDA_CARD_MARKS").as_deref(), || {
            by_itself(std::env::var_os("LEONIDA_D3D12_DRED").as_deref()) || crate::lostbefore::lately()
        }))
    }
}

/// Whether the marks are there with no loss before: they are, but where `LEONIDA_D3D12_DRED` says to keep nothing.
fn by_itself(dred: Option<&std::ffi::OsStr>) -> bool {
    dred.filter(|v| !v.to_string_lossy().trim().is_empty()).is_none_or(|v| leonida_core::switch::value_on("LEONIDA_D3D12_DRED", Some(v)))
}

/// `LEONIDA_CARD_MARKS`: on or off on any PC, or unset, as `lately` says.
fn asked(value: Option<&std::ffi::OsStr>, lately: impl FnOnce() -> bool) -> bool {
    match value.filter(|v| !v.to_string_lossy().trim().is_empty()) {
        Some(value) => leonida_core::switch::value_on("LEONIDA_CARD_MARKS", Some(value)),
        None => lately(),
    }
}

static MARKS: OnceLock<Option<Marks>> = OnceLock::new();

/// The marks, where there are any.
fn marks(list: &ID3D12GraphicsCommandList7) -> Option<&'static Marks> {
    if !wanted() {
        return None;
    }
    MARKS
        .get_or_init(|| {
            // (The list's device: the layer's own may still be in the making, and wait for this.)
            let made = device_of(list).and_then(|device| Marks::new(&device));
            match &made {
                Ok(_) => tracing::info!(
                    "the card notes in which of the title's lists and at which program it is, for the report should it be \
                     lost (LEONIDA_CARD_MARKS=0: it does not)"
                ),
                Err(e) => tracing::warn!(error = %e, "no memory for the card to note in which of the title's lists it is"),
            }
            made.ok()
        })
        .as_ref()
}

/// `list` is new.
#[inline]
pub(crate) fn made(list: &ID3D12GraphicsCommandList7) {
    if let Some(marks) = marks(list) {
        marks.made(list.as_raw() as usize);
    }
}

/// `list` was opened, and nothing is recorded into it yet: where the card writes the program it goes on with
/// ([`program`]), 0 where the list has no mark.
#[inline]
pub(crate) fn begins(list: &ID3D12GraphicsCommandList7) -> u64 {
    marks(list).and_then(|marks| marks.begins(list, crate::xefg::presents())).unwrap_or(0)
}

/// The list whose program is written at `at` ([`begins`]) goes on with the program `name`: what is to be written, by
/// [`goes_on`] when the list's turn comes.
#[inline]
pub(crate) fn program(at: u64, name: &str) -> Option<(u64, u32)> {
    (at != 0).then(|| (at, number_of(name)))
}

/// Has the card write what [`program`] gave, once it begins what comes next in `list`, by the thread that records it.
#[inline]
pub(crate) fn goes_on(list: &ID3D12GraphicsCommandList7, (at, number): (u64, u32)) {
    writes(list, at, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
}

/// What [`upscales`] gave: where the card notes the end of an upscaler's work, and that work's number.
pub(crate) type Upscale = (u64, u32);

/// An upscaler's library, `name` ([`crate::cardzones`]' name for it), records into `list` next.
pub(crate) fn upscales(list: &ID3D12GraphicsCommandList7, name: &'static str) -> Option<Upscale> {
    marks(list).and_then(|marks| marks.upscales(list, name))
}

/// The library has recorded all of it: the card writes that number once it is done.
pub(crate) fn upscaled(list: &ID3D12GraphicsCommandList7, (at, work): Upscale) {
    writes(list, at, work, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
}

/// `list` is about to be closed, by the thread that calls.
#[inline]
pub(crate) fn ends(list: &ID3D12GraphicsCommandList7) {
    if let Some(marks) = marks(list) {
        marks.ends(list);
    }
}

/// For the report on a lost card: how it stood to `list`, as words ahead of what the list binds.
pub(crate) fn said(list: &ID3D12GraphicsCommandList7) -> String {
    let Some(marks) = marks(list) else { return String::new() };
    match marks.stood(list) {
        Some((Stood::In, program)) => Stood::In.said(program) + &said_besides(marks.before(list), &marks.upscales_told(list)),
        Some((stood, program)) => stood.said(program),
        None => String::new(),
    }
}

/// `list` as it is recorded now, to be told of when it is not at hand, or recorded anew.
pub(crate) fn mark(list: &ID3D12GraphicsCommandList7) -> Option<Mark> {
    marks(list).and_then(|marks| marks.mark(list))
}

/// How the card stood to that recording, and whether all before it was done where that was asked for.
pub(crate) fn told(mark: Mark) -> Option<(Stood, Option<bool>)> {
    MARKS.get()?.as_ref().map(|marks| marks.told(mark))
}

/// How the card stood to `list`, and whether all before it was done where that was asked for.
pub(crate) fn stood(list: &ID3D12GraphicsCommandList7) -> Option<(Stood, Option<bool>)> {
    marks(list).and_then(|marks| Some((marks.stood(list)?.0, marks.before(list))))
}

/// Whether the card had begun `list` and not finished it.
pub(crate) fn stands_in(list: &ID3D12GraphicsCommandList7) -> bool {
    marks(list).and_then(|marks| marks.stood(list)).is_some_and(|(stood, _)| stood == Stood::In)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::*;

    pub(super) static MARKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    thread_local! {
        /// The numbers this thread has had the card write.
        pub(super) static WRITTEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// On `adapter`: a list the card ran whole, one it began and never ended (its second mark left out: the card cannot be
    /// made to stand in one here), one never sent and one never marked; the same once the device is gone (`lose`: the
    /// device is one for the process and the adapter, and every other test of the process that has it loses it too).
    fn told(adapter: &IDXGIAdapter, lose: bool) -> windows::core::Result<()> {
        // SAFETY: plain D3D12 calls with valid out pointers; the lists have run before they are let go.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device)?;
            let device = device.expect("a device");
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())?;
            let list = || -> windows::core::Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7)> {
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                Ok((allocator, list))
            };
            let (ran, stands, waits, unmarked) = (list()?, list()?, list()?, list()?);
            let marks = Marks::new(&device_of(&ran.1)?)?;
            const NAME: &str = "[mesh 0123456789abcdef, pixel a1b2c3d4e5f60718]";
            for l in [&ran, &stands, &waits] {
                let at = marks.begins(&l.1, false).expect("a direct list has marks");
                goes_on(&l.1, program(at, "[compute 1111111122222222]").unwrap());
                goes_on(&l.1, program(at, NAME).unwrap());
            }
            for l in [&ran, &waits] {
                marks.ends(&l.1);
            }
            for l in [&ran, &stands, &waits, &unmarked] {
                l.1.Close()?;
            }
            queue.ExecuteCommandLists(&[Some(ran.1.cast()?), Some(stands.1.cast()?), Some(unmarked.1.cast()?)]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            queue.Signal(&fence, 1)?;
            fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default())?;
            let all = || [&ran, &stands, &waits, &unmarked].map(|l| marks.stood(&l.1));
            // The last of the two programs it went on with; the list never sent went on with none.
            let last = number_of(NAME);
            let told = [Some((Stood::Done, last)), Some((Stood::In, last)), Some((Stood::NotBegun, 0)), None];
            assert_eq!(all(), told);
            // Recorded again: what the card wrote for the time before counts no more.
            ran.0.Reset()?;
            ran.1.Reset(&ran.0, None)?;
            assert!(marks.begins(&ran.1, false).is_some());
            marks.ends(&ran.1);
            ran.1.Close()?;
            assert_eq!(marks.stood(&ran.1).map(|s| s.0), Some(Stood::NotBegun));
            queue.ExecuteCommandLists(&[Some(ran.1.cast()?)]);
            queue.Signal(&fence, 2)?;
            fence.SetEventOnCompletion(2, windows::Win32::Foundation::HANDLE::default())?;
            // This time it went on with no program: that of the time before counts no more either.
            let told = [Some((Stood::Done, 0)), told[1], told[2], None];
            assert_eq!(all(), told);
            marks.made(waits.1.as_raw() as usize);
            assert_eq!(marks.stood(&waits.1), None, "another list at its address");
            let told = [told[0], told[1], None, None];
            assert_eq!(all(), told);
            if lose {
                // The device is lost: its memory with it, not the marks.
                crate::cardwrite::tests::take_away(&device);
                assert!(device.GetDeviceRemovedReason().is_err());
                assert_eq!(all(), told, "after the loss");
            }
        }
        Ok(())
    }

    const XESS: &str = "layer: XeSS upscaling";
    const DLSS: &str = "layer: DLSS upscaling";

    /// On the software device: how the card stood to the upscalers of a list, and whether all before a list was done.
    /// (It cannot be made to stand in one here: what it would not have written then is left out, or taken back.)
    fn told_of_upscalers(adapter: &IDXGIAdapter) -> windows::core::Result<()> {
        // SAFETY: plain D3D12 calls with valid out pointers; the lists have run before they are recorded again or let go.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device)?;
            let device = device.expect("a device");
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let mut value = 0;
            let mut runs = |list: &ID3D12GraphicsCommandList7| -> windows::core::Result<()> {
                queue.ExecuteCommandLists(&[Some(list.cast()?)]);
                value += 1;
                queue.Signal(&fence, value)?;
                fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default())
            };
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList7 = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            let marks = Marks::new(&device_of(&list)?)?;
            let again = |list: &ID3D12GraphicsCommandList7| -> windows::core::Result<()> {
                allocator.Reset()?;
                list.Reset(&allocator, None)
            };
            assert_eq!(marks.upscales(&list, XESS), None, "a list without a mark has none for its upscaler");
            assert_eq!((marks.upscales_told(&list), marks.before(&list)), (vec![], None));
            assert_eq!(marks.mark(&list), None);

            // One the card runs whole: not begun, then finished.
            marks.begins(&list, true).expect("a direct list has marks");
            let work = marks.upscales(&list, XESS).expect("and so has its upscaler");
            upscaled(&list, work);
            marks.ends(&list);
            list.Close()?;
            let whole = marks.mark(&list).expect("its mark");
            assert_eq!((marks.upscales_told(&list), marks.told(whole)), (vec![(XESS, Stood::NotBegun)], (Stood::NotBegun, Some(false))));
            assert_eq!(marks.before(&list), Some(false));
            runs(&list)?;
            assert_eq!((marks.upscales_told(&list), marks.told(whole)), (vec![(XESS, Stood::Done)], (Stood::Done, Some(true))));
            assert_eq!(marks.before(&list), Some(true));

            // Recorded again with none: what the card wrote for the time before counts no more.
            again(&list)?;
            marks.begins(&list, false);
            marks.ends(&list);
            list.Close()?;
            assert_eq!((marks.upscales_told(&list), marks.before(&list)), (vec![], None));
            let bare = marks.mark(&list).expect("its mark");
            assert_eq!(marks.told(bare), (Stood::NotBegun, None));
            runs(&list)?;
            assert_eq!((marks.upscales_told(&list), marks.before(&list)), (vec![], None));
            // The recording before is still told as it was, now that its list has another's numbers.
            assert_eq!((marks.told(whole), marks.told(bare)), ((Stood::Done, Some(true)), (Stood::Done, None)));

            // Two in one list (DLSS a second time, where ray reconstruction failed), the first through and the second not.
            again(&list)?;
            marks.begins(&list, true);
            let first = marks.upscales(&list, XESS).unwrap();
            upscaled(&list, first);
            let second = marks.upscales(&list, DLSS).unwrap();
            assert_ne!(first, second);
            list.Close()?;
            runs(&list)?;
            assert_eq!(marks.upscales_told(&list), [(DLSS, Stood::In)], "the second is begun and not finished");
            assert_eq!(marks.stood(&list), Some((Stood::In, 0)));
            // As it is where the card was given the list and stands in what came before it.
            let (place, _) = marks.of(list.as_raw() as usize).expect("its place");
            marks.word(place, BEFORE).store(0, Relaxed);
            assert_eq!(marks.before(&list), Some(false));
            // And where the second was not begun: the first is what is told.
            marks.word(place, UPSCALER).store(first.1, Relaxed);
            assert_eq!(marks.upscales_told(&list), [(XESS, Stood::Done)]);
            // The front end is at the second and the first is not done: there is no wait between them. Both are told.
            marks.word(place, UPSCALER).store(second.1, Relaxed);
            marks.word(place, UPSCALED).store(0, Relaxed);
            assert_eq!(marks.upscales_told(&list), [(XESS, Stood::In), (DLSS, Stood::In)]);
            marks.word(place, UPSCALED).store(second.1, Relaxed);
            assert_eq!(marks.upscales_told(&list), [(DLSS, Stood::Done)]);
            device.GetDeviceRemovedReason()
        }
    }

    #[test]
    fn the_report_knows_the_upscaler_the_card_began_and_did_not_finish() {
        let _one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain DXGI calls.
        let warp = unsafe { CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|f| f.EnumWarpAdapter()) };
        told_of_upscalers(&warp.expect("the software device")).unwrap();
    }

    /// The same through the layer's own lists, their calls made where they are and noted for a thread of ours, down to what
    /// the report says. In a process of its own, whose host is on the software device.
    #[test]
    fn an_upscaler_is_told_of_in_the_layers_own_lists() {
        const CHILD: &str = "LEONIDA_TEST_UPSCALER_TOLD";
        if crate::cardwrite::tests::software_adapter().is_none() {
            return;
        }
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "standing::tests::an_upscaler_is_told_of_in_the_layers_own_lists", "--nocapture"])
                .envs([(CHILD, "1"), ("LEONIDA_DEFERRED_RECORD", "1")])
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && said.contains("told of in both"), "{said}");
            return;
        }
        MARKED.store(true, Relaxed);
        crate::host::ON_SOFTWARE.store(true, Relaxed);
        let host = crate::host::host().expect("the software device");
        // SAFETY: plain D3D12 calls with valid out pointers; each list has run before it is let go.
        unsafe {
            let queue: ID3D12CommandQueue = host.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let [from, to] = [0, 1].map(|_| host.uav_buffer(crate::hostmem::Pool::Textures, 1 << 16).expect("a buffer"));
            for (n, (title, intel)) in [(false, false), (true, false), (true, true)].into_iter().enumerate() {
                crate::xefg::PRESENTS.store(intel, Relaxed);
                let mut list = host.new_list().unwrap();
                if title {
                    list.mark_title();
                }
                // (The first recording of a new list may have no mark.)
                list.close();
                list.reset();
                list.list.CopyBufferRegion(&to, 0, &from, 0, 1 << 16);
                assert_eq!(list.list.noting(), title, "the title's calls are noted here");
                assert!(!title || list.list.upscales(XESS).is_none(), "not beside a thread that records the list");
                let direct = list.list.section();
                let work = list.list.upscales(XESS);
                assert!(work.is_some(), "title {title}");
                list.list.raw().CopyBufferRegion(&to, 0, &from, 0, 1 << 16);
                list.list.upscaled(work);
                drop(direct);
                list.list.CopyBufferRegion(&to, 0, &from, 0, 1 << 16);
                list.close();
                queue.ExecuteCommandLists(&[Some(list.list.to_send().expect("a closed list"))]);
                let value = 1 + n as u64;
                queue.Signal(&fence, value).unwrap();
                fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default()).unwrap();
                assert_eq!(list.list.stood(), "finished by the card, ", "title {title}");
                let raw: ID3D12GraphicsCommandList7 = list.list.cast().expect("the list");
                let marks = marks(&raw).expect("the marks");
                assert_eq!(marks.upscales_told(&raw), [(XESS, Stood::Done)], "title {title}");
                let mark = list.list.mark().expect("its mark");
                assert_eq!(super::told(mark), Some((Stood::Done, intel.then_some(true))), "title {title}, Intel's {intel}");
                // As it is where the card stands in the library's work.
                let (place, _) = marks.of(raw.as_raw() as usize).expect("its place");
                for which in [ENDED, UPSCALED] {
                    marks.word(place, which).store(0, Relaxed);
                }
                assert_eq!(
                    list.list.stood(),
                    "BEGUN BY THE CARD AND NOT FINISHED, none of its programs begun, XeSS upscaling BEGUN AND NOT FINISHED, ",
                    "title {title}"
                );
                // Asked for where Intel's swap chain presents alone.
                assert_eq!(list.list.stood_as(), Some((Stood::In, intel.then_some(true))), "title {title}, Intel's {intel}");
                if intel {
                    marks.word(place, BEFORE).store(0, Relaxed);
                    assert!(list.list.stood().contains("the work before the list NOT FINISHED"), "{}", list.list.stood());
                }
            }
            host.device.GetDeviceRemovedReason().expect("the device is well");
        }
        eprintln!("told of in both");
    }

    /// What a card that is not lost is given more than before: nothing for a list, but one number where XeSS generates
    /// pictures, and two for an upscale.
    #[test]
    fn the_numbers_the_card_writes_are_counted() {
        let _one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain D3D12 calls with valid out pointers; the list is never sent.
        unsafe {
            let warp = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|f| f.EnumWarpAdapter::<IDXGIAdapter>());
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&warp.expect("the software device"), D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.expect("a device");
            let count = |f: &mut dyn FnMut()| {
                let before = WRITTEN.with(std::cell::Cell::get);
                f();
                WRITTEN.with(std::cell::Cell::get) - before
            };
            for (kind, waits) in [(D3D12_COMMAND_LIST_TYPE_DIRECT, 3), (D3D12_COMMAND_LIST_TYPE_COMPUTE, 2)] {
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).unwrap();
                let list: ID3D12GraphicsCommandList7 = device.CreateCommandList(0, kind, &allocator, None).unwrap();
                let marks = Marks::new(&device).unwrap();
                assert_eq!(count(&mut || _ = marks.begins(&list, false)), 2, "a list begun, as it was");
                assert_eq!(count(&mut || marks.ends(&list)), 1, "and ended");
                assert_eq!(count(&mut || _ = marks.begins(&list, true)), waits, "the present is on the graphics queue");
                let mut work = None;
                assert_eq!(count(&mut || work = marks.upscales(&list, XESS)), 1, "an upscale begun");
                assert_eq!(count(&mut || upscaled(&list, work.unwrap())), 1, "and ended");
                list.Close().expect("the device takes them all");
            }
        }
    }

    #[test]
    fn the_upscaler_and_the_work_before_the_list_are_said() {
        assert_eq!(said_besides(None, &[]), "", "a list as before");
        assert_eq!(said_besides(Some(true), &[]), "", "nothing to say");
        assert_eq!(said_besides(None, &[(XESS, Stood::In)]), "XeSS upscaling BEGUN AND NOT FINISHED, ");
        assert_eq!(said_besides(None, &[(DLSS, Stood::Done)]), "DLSS upscaling finished, ");
        assert_eq!(said_besides(None, &[("layer: FSR upscaling", Stood::NotBegun)]), "FSR upscaling not begun, ");
        assert_eq!(said_besides(None, &[(crate::dlssnr::CARD, Stood::In)]), "DLSS 5 BEGUN AND NOT FINISHED, ");
        assert_eq!(
            said_besides(Some(false), &[(XESS, Stood::NotBegun)]),
            "the work before the list NOT FINISHED (this list may only have been under way), XeSS upscaling not begun, "
        );
    }

    /// The library's own call is all that stands between the two notes, inside the part where the list is used directly.
    #[test]
    fn each_upscalers_library_records_between_its_two_notes() {
        for (file, source, call, sites) in [
            ("xess.rs", include_str!("xess.rs"), "runtime.record(raw,", 1),
            ("fsr.rs", include_str!("fsr.rs"), "context.record(", 1),
            ("dlss.rs", include_str!("dlss.rs"), "(ngx.evaluate)(raw,", 1),
        ] {
            let source = source.replace("\r\n", "\n");
            assert_eq!(source.matches(call).count(), sites, "{file}: another place where it records");
            let at = source.find(call).unwrap();
            let begun = source[..at].rfind(".upscales(").unwrap_or_else(|| panic!("{file}: no note before it"));
            let ended = at + source[at..].find(".upscaled(").unwrap_or_else(|| panic!("{file}: no note behind it"));
            assert!(source[..begun].contains("let _direct = list.list.section();"), "{file}: the list is used directly by then");
            let between = &source[begun..ended];
            assert!(!between.contains("after_foreign("), "{file}: the note behind it comes first");
            assert!(between.lines().count() < 14, "{file}: more than its call stands between them:\n{between}");
        }
    }

    #[test]
    fn the_program_said_is_found_among_the_lists_own() {
        // As `say_flights` names them, and as the report then says where the card stood.
        for (name, digits) in [
            ("[compute 38a52b258e5d26bb]", "38a52b25"),
            ("[mesh b7a81f5b96f4ca93, pixel 0ee78da686236452]", "0ee78da6"),
            ("[mesh db875f50a166bd91]", "db875f50"),
        ] {
            assert!(name.contains(digits));
            assert_eq!(
                Stood::In.said(number_of(name)),
                format!("BEGUN BY THE CARD AND NOT FINISHED, the last program it went on with: {digits}..., ")
            );
        }
        assert_eq!(Stood::In.said(number_of(RT_BUILDS_NAME)).matches("ray-tracing builds").count(), 1);
        assert!(Stood::In.said(0).contains("none of its programs begun"));
        assert_eq!(Stood::Done.said(0x38a5_2b25), "finished by the card, ", "only where it stood");
        assert_ne!(number_of("[compute 0000000000000000]"), 0, "0 is none");
        assert_ne!(number_of("no hash at all"), RT_BUILDS);
        assert_eq!(program(0, "[compute 38a52b258e5d26bb]"), None, "a list without a mark");
    }

    #[test]
    fn a_list_is_marked_after_a_loss_or_where_it_is_asked_for() {
        use std::ffi::OsStr;
        assert!(asked(None, || true) && !asked(None, || false));
        assert!(asked(Some(OsStr::new(" ")), || true), "empty is unset");
        assert!(asked(Some(OsStr::new("1 ")), || panic!("the last runs do not matter")));
        assert!(!asked(Some(OsStr::new("0")), || panic!("nor here")));
    }

    #[test]
    fn they_are_there_by_themselves_but_where_nothing_is_to_be_kept() {
        use std::ffi::OsStr;
        assert!([None, Some(OsStr::new("")), Some(OsStr::new("1"))].iter().all(|&dred| by_itself(dred)));
        assert!(!by_itself(Some(OsStr::new("0"))));
    }

    #[test]
    fn a_list_the_device_takes_no_such_write_in_has_no_mark() {
        let kinds = D3D12_COMMAND_LIST_SUPPORT_FLAG_DIRECT.0 | D3D12_COMMAND_LIST_SUPPORT_FLAG_COMPUTE.0;
        assert!(takes(kinds, D3D12_COMMAND_LIST_TYPE_DIRECT) && takes(kinds, D3D12_COMMAND_LIST_TYPE_COMPUTE));
        assert!(!takes(kinds, D3D12_COMMAND_LIST_TYPE_COPY));
        assert!(takes(D3D12_COMMAND_LIST_SUPPORT_FLAG_COPY.0, D3D12_COMMAND_LIST_TYPE_COPY));
        assert!(!takes(-1, D3D12_COMMAND_LIST_TYPE_NONE), "no kind at all");
    }

    #[test]
    fn the_report_knows_the_list_the_card_began_and_did_not_finish() {
        let _one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain DXGI calls.
        let warp = unsafe { CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|f| f.EnumWarpAdapter()) };
        told(&warp.expect("the software device"), false).unwrap();
    }

    /// On the software device, and once that is lost; with `LEONIDA_TEST_LOSES_THE_CARD=1` on the card before it.
    #[test]
    #[ignore = "requires its own process, whose devices it removes"]
    fn the_report_knows_it_once_the_device_is_lost() {
        let _one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain DXGI calls.
        unsafe {
            let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let card = crate::cardwrite::tests::loses_the_real_one().then(|| factory.EnumAdapters(0).unwrap());
            for adapter in card.into_iter().chain(crate::cardwrite::tests::software_adapter()) {
                let name = adapter.GetDesc().unwrap().Description;
                eprintln!("{}", String::from_utf16_lossy(&name).trim_end_matches('\0'));
                told(&adapter, true).unwrap();
            }
        }
    }

    /// The layer's own lists, opened, recorded and closed as the title's are in play: with their calls made where they are,
    /// and noted for a thread of ours (`crate::deferrec`). Each closes (one that does not ends the run), runs, and is told
    /// apart before and after, time after time. (The first recording of a list that is new has no mark where its calls are
    /// not noted.)
    #[test]
    #[ignore = "requires a D3D12 device and its own process"]
    fn the_layers_lists_close_and_run_with_their_marks() {
        MARKED.store(true, Relaxed);
        const NAME: &str = "[mesh 0123456789abcdef, pixel a1b2c3d4e5f60718]";
        crate::stoodin::first_asked(crate::frame::current(), || NAME.to_owned());
        let names = std::collections::BTreeSet::from([NAME.to_owned()]);
        let host = crate::host::host().expect("a D3D12 device");
        eprintln!("NVIDIA {}, calls noted {}", host.is_discrete_nvidia(), crate::deferrec::on());
        let (not_begun, done) = (Stood::NotBegun.words(), Stood::Done.words());
        // SAFETY: plain D3D12 calls with valid out pointers; each list has run before it is opened again.
        unsafe {
            let queue: ID3D12CommandQueue = host.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let [from, to] = [0, 1].map(|_| host.uav_buffer(crate::hostmem::Pool::Textures, 1 << 16).expect("a buffer"));
            let mut value = 0;
            for title in [false, true] {
                let mut list = host.new_list().unwrap();
                if title {
                    list.mark_title();
                }
                for round in 0..3 {
                    for _ in 0..600 {
                        list.list.CopyBufferRegion(&to, 0, &from, 0, 1 << 16);
                    }
                    list.list.asks_groups(1, 7 + round, || NAME.to_owned());
                    list.close();
                    let send = list.list.to_send().expect("a closed list");
                    let unmarked = round == 0 && !(title && crate::deferrec::on());
                    assert_eq!(list.list.stood(), if unmarked { "" } else { not_begun }, "title {title}, round {round}");
                    queue.ExecuteCommandLists(&[Some(send)]);
                    value += 1;
                    queue.Signal(&fence, value).unwrap();
                    fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default()).unwrap();
                    assert_eq!(list.list.stood(), if unmarked { "" } else { done }, "title {title}, round {round}");
                    // What it asked for is said where the card stood in it alone: as if it had not written the end.
                    assert_eq!(list.list.asked_in(&names), None);
                    if !unmarked {
                        let raw: ID3D12GraphicsCommandList7 = list.list.cast().expect("the list");
                        let marks = marks(&raw).expect("the marks");
                        let (place, _) = marks.of(raw.as_raw() as usize).expect("its place");
                        marks.word(place, ENDED).store(0, Relaxed);
                        let text = list.list.asked_in(&names).expect("the card stands in it");
                        assert!(text.contains(&format!("each asked for: {NAME} [{}];", 7 + round)), "{text}");
                        assert!(text.ends_with(&format!("before this list: {NAME} 0")), "{text}");
                    }
                    list.reset();
                }
            }
            host.device.GetDeviceRemovedReason().expect("the device is well");
        }
    }
}
