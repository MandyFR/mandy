//! In which of our lists the card stood when it was lost, and at which program: known at the first loss, on every card.
//!
//! What the runtime can keep of that ([`super::crash`]) has the card take about a fifth longer for a frame, so it is on in the start after a loss alone.
//! A card that is lost once in two hours is never lost in that one: of 27 reports of lost cards none from an NVIDIA or an AMD card named a program.
//!
//! So the card itself writes a number as it begins a list, another once all of the list is done, and one as each program (or piece of work of ours) is
//! begun. The memory is this process's, lent to the device, and is still there when the device is not. The card's front end writes the last of them and
//! stops at the first wait for what is before it: the program named is the one the card stood at, or one of the few that ran beside it. Which of a
//! list's programs were in use for the first time is told as well: the one that all losses of a kind have in common was, each time.
//! (`LEONIDA_NATIVE_CARD_MARKS=0`: nothing is written. As the usual engine's marks are, `leonida-gpu` `standing.rs`.)
use std::fmt::Write;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
use windows::core::Interface;

use super::recorder::Open;

/// Lists that have marks, by their number.
const LISTS: usize = 2048;
/// Numbers of a list: written as it begins, once it is done, and as it goes on with a program (the fourth is not used).
const WORDS: usize = 4;
const BEGUN: usize = 0;
const ENDED: usize = 1;
const PROGRAM: usize = 2;
/// Programs have numbers from here on; below are the kinds of our own work ([`super::clock`]).
const FIRST: u32 = 16;
const OURS: [&str; 8] =
    ["", "the way back to the layouts between lists", "copies", "clears", "lists of our own", "structures for rays", "rows for the title's processor", "dots taken out of traced fog"];
/// So many lists the card stood in are told of, and so many programs of each, the last begun first.
const TOLD: usize = 6;
const NAMES: usize = 40;

/// What a list has of this while it is recorded.
#[derive(Default)]
pub(crate) struct Stood {
    /// Where the card writes for it; 0: it has no marks.
    at: u64,
    number: u32,
    /// What it goes on with, in order.
    programs: Vec<u32>,
}

/// A list as it went to the card.
struct Sent {
    number: u32,
    queue: D3D12_COMMAND_LIST_TYPE,
    programs: Vec<u32>,
}

/// A program that some list was set to.
struct Known {
    name: String,
    /// The number of the first list that was.
    first: u32,
}

struct Marks {
    words: *const AtomicU32,
    /// Where the card sees them.
    card: u64,
    _held: (ID3D12Heap, ID3D12Resource),
    /// The kinds of lists the device takes such writes in, a bit each.
    kinds: i32,
    /// By the lists' numbers.
    sent: Mutex<Vec<Option<Sent>>>,
    next: AtomicU32,
    /// Lists the driver takes no such writes in, or for which there was no place.
    unmarked: AtomicU32,
}
// SAFETY: the words are atomics in memory that stays as long as the process; D3D12's objects are free-threaded.
unsafe impl Send for Marks {}
// SAFETY: as above.
unsafe impl Sync for Marks {}

static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Memory of this process's, all noughts, that the card can write into and that is still there when the device is not: where it is, and what holds it. (It is
/// never given back.)
pub(super) fn memory(device: &ID3D12Device, bytes: usize) -> windows::core::Result<(usize, ID3D12Heap, ID3D12Resource)> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        // (What such a heap asks of a buffer in it.)
        Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
        ..Default::default()
    };
    // SAFETY: fresh memory; a heap over all of it and a buffer from its beginning; out pointers of ours.
    unsafe {
        // (A heap takes whole pieces of 64 KiB.)
        let whole = bytes.next_multiple_of(1 << 16);
        let memory = VirtualAlloc(None, whole, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if memory.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        let heap: ID3D12Heap = device.cast::<ID3D12Device3>()?.OpenExistingHeapFromAddress(memory)?;
        super::ours::counted(super::ours::Kind::ReadBack, &heap, whole as u64);
        let mut buffer: Option<ID3D12Resource> = None;
        device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)?;
        Ok((memory as usize, heap, buffer.ok_or_else(windows::core::Error::empty)?))
    }
}

/// The same where nobody waits for long: a thread that is at work gives it back in a moment, and one that stands keeps it.
pub(super) fn soon<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    for _ in 0..50 {
        match m.try_lock() {
            Ok(it) => return Some(it),
            Err(TryLockError::Poisoned(it)) => return Some(it.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    None
}

impl Marks {
    fn new(device: &ID3D12Device) -> windows::core::Result<Marks> {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
        // SAFETY: an out pointer of ours.
        unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS3, (&raw mut options).cast(), size_of_val(&options) as u32)? };
        let (words, heap, buffer) = memory(device, LISTS * WORDS * size_of::<u32>())?;
        Ok(Marks {
            words: words as *const AtomicU32,
            // SAFETY: a plain question.
            card: unsafe { buffer.GetGPUVirtualAddress() },
            _held: (heap, buffer),
            kinds: options.WriteBufferImmediateSupportFlags.0,
            sent: Mutex::default(),
            next: AtomicU32::new(0),
            unmarked: AtomicU32::new(0),
        })
    }

    fn word(&self, list: usize, which: usize) -> u32 {
        // SAFETY: inside the memory: `list` is below `LISTS` wherever it comes from.
        unsafe { &*self.words.add(WORDS * list + which) }.load(Relaxed)
    }

    fn begins(&self, open: &mut Open) {
        open.stood.at = 0;
        open.stood.programs.clear();
        // SAFETY: a plain question.
        let kind = unsafe { open.list.GetType() }.0;
        if open.number >= LISTS || !(0..31).contains(&kind) || self.kinds & (1 << kind) == 0 {
            return;
        }
        // (0 is what a word holds before the card ever wrote it.)
        let number = self.next.fetch_add(1, Relaxed).wrapping_add(1).max(1);
        let at = self.card + (WORDS * open.number * size_of::<u32>()) as u64;
        (open.stood.at, open.stood.number) = (at, number);
        // Both once what is before them in the queue has begun: no program of this time yet, then the list.
        writes(open, PROGRAM, 0, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
        writes(open, BEGUN, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
    }

    fn sent(&self, open: &mut Open) {
        if open.stood.at == 0 {
            self.unmarked.fetch_add(1, Relaxed);
            return;
        }
        // SAFETY: a plain question.
        let queue = unsafe { open.list.GetType() };
        let mut sent = held(&self.sent);
        if sent.len() <= open.number {
            sent.resize_with(open.number + 1, || None);
        }
        // (The one it had goes back: a list of thousands of draws need not find room each time.)
        let programs = std::mem::take(&mut open.stood.programs);
        let before = sent[open.number].replace(Sent { number: open.stood.number, queue, programs });
        open.stood.programs = before.map(|s| s.programs).unwrap_or_default();
    }

    /// How the card stood to all of them, for the report on a lost one.
    fn told(&self) -> String {
        self.says(&held(&self.sent), &held(&KNOWN))
    }

    /// The same for a game that stands still, whose threads may stand with a lock in their hands.
    fn told_at_once(&self) -> String {
        match (soon(&self.sent), soon(&KNOWN)) {
            (Some(sent), Some(known)) => self.says(&sent, &known),
            _ => "; in which of its lists the card stands is not said: another thread has our notes of them".into(),
        }
    }

    fn says(&self, sent: &[Option<Sent>], known: &[Known]) -> String {
        if sent.iter().all(Option::is_none) {
            return NO_MARKS.into();
        }
        let name = |n: u32| match n {
            0 => "none of its programs".to_owned(),
            n if n < FIRST => OURS.get(n as usize).map_or_else(|| format!("work of kind {n}"), |&n| n.to_owned()),
            n => known.get((n - FIRST) as usize).map_or_else(|| format!("program {n}"), |k| k.name.clone()),
        };
        let mut stood = Vec::new();
        let (mut done, mut not_begun) = (0, 0);
        for (i, s) in sent.iter().enumerate().filter_map(|(i, s)| Some((i, s.as_ref()?))) {
            match (self.word(i, BEGUN) == s.number, self.word(i, ENDED) == s.number) {
                (_, true) => done += 1,
                (true, false) => stood.push((s, self.word(i, PROGRAM))),
                (false, false) => not_begun += 1,
            }
        }
        stood.sort_by_key(|(s, _)| s.number);
        let mut text = format!("; of the lists it had, the card had finished {done}, begun and not finished {}, and not begun {not_begun}", stood.len());
        let unmarked = self.unmarked.load(Relaxed);
        if stood.is_empty() && not_begun == 0 {
            text += if unmarked == 0 { ": it was not at our work" } else { ": it was at none of them" };
        } else if stood.is_empty() {
            // (A list is noted as it is closed. Who gives it to a queue comes later.)
            text += ": it is in none of them. Those not begun may wait behind something, or no queue was given them yet; or the card is at work that has no marks (the \
                     window's, textures, copies)";
        }
        if unmarked != 0 {
            let _ = write!(text, "; lists without marks: {unmarked}, where the card stands to them is not known");
        }
        if stood.len() > 1 {
            text += "; in the order they were recorded";
        }
        for (s, last) in stood.iter().take(TOLD) {
            let queue = if s.queue == D3D12_COMMAND_LIST_TYPE_COMPUTE { "compute" } else { "graphics" };
            let _ = write!(text, "; list {} ({queue} queue) BEGUN AND NOT FINISHED, the last it went on with: {}", s.number, name(*last));
            let is_new = |n: u32| n >= FIRST && known.get((n - FIRST) as usize).is_some_and(|k| k.first == s.number);
            let mut new: Vec<u32> = s.programs.iter().copied().filter(|&n| is_new(n)).collect();
            new.sort_unstable();
            new.dedup();
            if !new.is_empty() {
                let _ = write!(text, "; IN USE FOR THE FIRST TIME in it: {}", new.iter().map(|&n| name(n)).collect::<Vec<_>>().join(", "));
            }
            // What comes behind the last is not begun; what is before it may still have been at work.
            let until = s.programs.iter().rposition(|n| n == last).map_or(0, |i| i + 1);
            let before: Vec<String> = s.programs[..until].iter().rev().take(NAMES).map(|&n| name(n)).collect();
            let _ = write!(text, "; {} of its {} pieces of work begun, the last first{}: {}", until, s.programs.len(), if before.len() > 1 { NOT_SURELY } else { "" }, before.join(", "));
        }
        text
    }
}

fn writes(open: &Open, which: usize, number: u32, mode: D3D12_WRITEBUFFERIMMEDIATE_MODE) {
    let write = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: open.stood.at + (which * size_of::<u32>()) as u64, Value: number };
    // SAFETY: a list that is open, recorded by this thread; four bytes of the marks' buffer.
    unsafe { open.list.WriteBufferImmediate(1, &write, Some(&mode)) }
}

/// Whether lists are marked. (Of the tests, which have more than one device in a process and lists that are not Direct3D's, only in who says so.)
fn on() -> bool {
    #[cfg(test)]
    return tests::MARKED.get();
    #[cfg(not(test))]
    {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_CARD_MARKS").map_or(true, |v| v.trim() != "0"))
    }
}

static MARKS: OnceLock<Option<Marks>> = OnceLock::new();

/// `open` begins, and nothing is recorded into it yet.
pub(super) fn begins(open: &mut Open) {
    if !on() {
        return;
    }
    let marks = MARKS.get_or_init(|| {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain question.
        let made = unsafe { open.list.GetDevice(&mut device) }.and_then(|()| Marks::new(device.as_ref().ok_or_else(windows::core::Error::empty)?));
        match &made {
            Ok(_) => tracing::info!("PC renderer: the card notes in which of our lists and at which program it is, for the report should it be lost (LEONIDA_NATIVE_CARD_MARKS)"),
            Err(e) => tracing::warn!(error = %e, "PC renderer: no memory for the card to note in which of our lists it is"),
        }
        made.ok()
    });
    if let Some(marks) = marks {
        marks.begins(open);
    }
}

/// `open` goes on with the program of this number ([`number`]), or with work of ours of a kind below [`FIRST`].
#[inline]
pub(super) fn goes_on(open: &mut Open, number: u32) {
    if open.stood.at != 0 && open.stood.programs.last() != Some(&number) {
        open.stood.programs.push(number);
        writes(open, PROGRAM, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
    }
}

/// The same for a kind of our own work, if it is one.
#[inline]
pub(super) fn goes_on_with_ours(open: &mut Open, kind: u64) {
    if kind != 0 && kind < u64::from(FIRST) {
        goes_on(open, kind as u32);
    }
}

/// The number of a program that `open` is the first list to be set to.
pub(super) fn number(open: &Open, name: impl FnOnce() -> String) -> u32 {
    let mut known = held(&KNOWN);
    known.push(Known { name: name(), first: open.stood.number });
    FIRST + known.len() as u32 - 1
}

/// `open` is closed next.
#[inline]
pub(super) fn ends(open: &Open) {
    if open.stood.at != 0 {
        // Once all that is before it is done.
        writes(open, ENDED, open.stood.number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
    }
}

/// `open` is about to run. (Not once the device is gone: what was sent before stays as it was.)
#[inline]
pub(super) fn sent(open: &mut Open) {
    if let Some(Some(marks)) = MARKS.get()
        && !super::crash::gone()
    {
        marks.sent(open);
    }
}

/// For the report on a game that stands still, whose card may well be there.
pub(super) fn told_at_once() -> String {
    MARKS.get().and_then(Option::as_ref).map_or_else(|| NO_MARKS.into(), Marks::told_at_once)
}

const NOT_SURELY: &str = " (each is noted in front of what it waits for: the card may still be at the second or the third)";
/// Said where the card noted nothing of our lists: they are off, or its driver takes none.
const NO_MARKS: &str = "; none of its lists has marks: where it stands is not known";

/// For the report on a lost card.
pub(super) fn told() -> String {
    told_of(MARKS.get().and_then(Option::as_ref))
}

fn told_of(marks: Option<&Marks>) -> String {
    marks.map_or_else(|| NO_MARKS.into(), Marks::told)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;

    thread_local! {
        /// Whether the calling thread's lists are marked. One test alone may say so: all marks are of the first device that asks.
        pub(crate) static MARKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// For lists that all ran: what the card wrote last for each is what it went on with last. How many of them went on with anything.
    pub(crate) fn all_came_to_their_last_program() -> usize {
        let marks = MARKS.get().and_then(Option::as_ref).expect("marks");
        let sent = held(&marks.sent);
        let with_any = sent.iter().enumerate().filter_map(|(i, s)| Some((i, *s.as_ref()?.programs.last()?)));
        with_any.inspect(|&(i, last)| assert_eq!(marks.word(i, PROGRAM), last, "list {i}")).count()
    }

    fn open(gpu: &Gpu, number: usize) -> (ID3D12CommandAllocator, Open) {
        // SAFETY: plain calls on a live device.
        unsafe {
            let memory: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList7 = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &memory, None).unwrap();
            (memory, Open { list, number, name: 0, marks: Vec::new(), crumbs: Vec::new(), stood: Stood::default() })
        }
    }

    /// A driver may take no marks in a kind of list, and they can be off: nothing is known then, and nothing else is said.
    #[test]
    fn without_marks_the_place_is_not_known() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks { kinds: 0, ..Marks::new(&gpu.device).expect("marks") };
        let (_memory, mut l) = open(&gpu, 0);
        marks.begins(&mut l);
        ends(&l);
        marks.sent(&mut l);
        assert_eq!((marks.told(), marks.told_at_once()), (NO_MARKS.into(), NO_MARKS.into()));
        // It takes them in some kinds of lists alone: those it takes none in are counted.
        let marks = Marks { kinds: 1 << D3D12_COMMAND_LIST_TYPE_DIRECT.0, ..marks };
        let (_other, mut marked) = open(&gpu, 1);
        marks.begins(&mut marked);
        ends(&marked);
        marks.sent(&mut marked);
        // SAFETY: the lists are ours and complete.
        unsafe { l.list.Close().and_then(|()| marked.list.Close()) }.unwrap();
        gpu.execute(&marked.list);
        let one = "; of the lists it had, the card had finished 1, begun and not finished 0, and not begun 0: it was at none of them; lists without marks: 1, where the \
                   card stands to them is not known";
        assert_eq!(marks.told(), one);
        // (There may be no memory for marks, or they are off.)
        assert_eq!(told_of(None), NO_MARKS);
    }

    /// One list the card ran whole, one it began and never ended (its last mark left out: a card cannot be made to stand in one here), and one that waits.
    #[test]
    fn a_lost_cards_report_names_the_list_the_program_and_what_was_new() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks::new(&gpu.device).expect("marks");
        let mut all: Vec<_> = (0..3).map(|n| open(&gpu, n)).collect();
        let mut old = 0;
        for (i, (_, l)) in all.iter_mut().enumerate() {
            marks.begins(l);
            assert!(l.stood.at != 0, "a direct list has marks");
            if i == 0 {
                old = number(l, || "cs 1111111122222222".into());
            }
            goes_on(l, old);
            goes_on(l, old);
            goes_on_with_ours(l, super::super::clock::COPIES);
            goes_on_with_ours(l, 0x7ff0_1234_5678);
            if i == 1 {
                let new = number(l, || "ms 3333333344444444 with ps 5555555566666666".into());
                goes_on(l, new);
                assert_eq!(l.stood.programs, [old, 2, new]);
            } else {
                ends(l);
            }
            marks.sent(l);
            // SAFETY: the list is ours and complete.
            unsafe { l.list.Close() }.unwrap();
        }
        all[..2].iter().for_each(|(_, l)| gpu.execute(&l.list));
        let told = marks.told();
        assert!(told.starts_with("; of the lists it had, the card had finished 1, begun and not finished 1, and not begun 1; list "), "{told}");
        // The same of a card that is still there, in a game that stands still. A thread that stands with our notes in its hands keeps them: the report says
        // so, and does not stand there too.
        assert_eq!(marks.told_at_once(), told);
        let elsewhere = || std::thread::scope(|s| s.spawn(|| marks.told_at_once()).join().unwrap());
        let not_said = "; in which of its lists the card stands is not said: another thread has our notes of them";
        let lists = held(&marks.sent);
        assert_eq!(elsewhere(), not_said);
        drop(lists);
        let programs = held(&KNOWN);
        assert_eq!(elsewhere(), not_said);
        drop(programs);
        assert_eq!(elsewhere(), told);
        let at = "BEGUN AND NOT FINISHED, the last it went on with: ms 3333333344444444 with ps 5555555566666666; \
                  IN USE FOR THE FIRST TIME in it: ms 3333333344444444 with ps 5555555566666666; \
                  3 of its 3 pieces of work begun, the last first (each is noted in front of what it waits for: the card may still be at the second or the third): ms 3333333344444444 with ps 5555555566666666, copies, cs 1111111122222222";
        assert!(told.ends_with(at), "{told}");
        // Recorded again, what the card wrote for the time before counts no more.
        let (memory, l) = &mut all[1];
        // SAFETY: the card is through with both.
        unsafe { memory.Reset().and_then(|()| l.list.Reset(&*memory, None)) }.unwrap();
        marks.begins(l);
        ends(l);
        marks.sent(l);
        // SAFETY: as above.
        unsafe { l.list.Close() }.unwrap();
        // In none of them: that alone does not say that it waits in front of one.
        let in_none = "; of the lists it had, the card had finished 1, begun and not finished 0, and not begun 2: it is in none of them. Those not begun may \
                       wait behind something, or no queue was given them yet; or the card is at work that has no marks (the window's, textures, copies)";
        assert_eq!((marks.told(), marks.told_at_once()), (in_none.into(), in_none.into()));
        all[1..].iter().for_each(|(_, l)| gpu.execute(&l.list));
        assert_eq!(marks.told(), "; of the lists it had, the card had finished 3, begun and not finished 0, and not begun 0: it was not at our work");
        assert!(gpu.complaints().is_empty());
    }
}
