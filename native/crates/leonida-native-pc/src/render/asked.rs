//! What Windows was asked for of memory and has not done yet, for the report on a card that stands still (`standing.rs`, `system/ending.rs`).
//!
//! An Arc A750 stood still with none of its lists begun, twice not even on the queue for copies, which waits for nobody. Memory that Windows or the driver moves
//! was thought of first, and the log could not say whether something of ours was on its way there. So whoever asks for memory
//! says so here before the call and when it is back ([`begins`]); of a request whose end a fence tells, as soon as somebody looks ([`follows`]).
//!
//! These are the requests in play: heaps, textures the engine draws into, the title's memory, what comes back to the card or leaves it, and memory behind
//! addresses. Not among them: small buffers of our own, the title's memory as it is opened once at the start (`system/pieces.rs`), and what the driver takes for
//! itself.
use std::fmt::Write;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Fence;
use windows::Win32::System::Threading::GetCurrentThreadId;

use super::stood::soon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum What {
    /// `CreateHeap`, `CreateCommittedResource`: memory of the card's, there when the call returns.
    Heap,
    Texture,
    /// The title's memory for the card where it lies (`OpenExistingHeapFromAddress`).
    Opened,
    /// `MakeResident`; the same with a fence, behind which it is there (`EnqueueMakeResident`); `Evict`.
    Resident,
    Later,
    Evicted,
    /// `UpdateTileMappings`: memory behind addresses, or none any more.
    Mapped,
}

impl What {
    const ALL: [What; 7] = [What::Heap, What::Texture, What::Opened, What::Resident, What::Later, What::Evicted, What::Mapped];

    fn name(self) -> &'static str {
        match self {
            What::Heap => "a new heap",
            What::Texture => "a new texture",
            What::Opened => "memory opened where it lies",
            What::Resident => "MakeResident",
            What::Later => "EnqueueMakeResident",
            What::Evicted => "Evict",
            What::Mapped => "UpdateTileMappings",
        }
    }
}

struct Request {
    number: u64,
    what: What,
    of: &'static str,
    bytes: u64,
    thread: (u32, Option<String>),
    begun: Instant,
    /// It is done once the fence has come so far; without one, once the call is back.
    until: Option<(ID3D12Fence, u64)>,
}

impl Request {
    fn says(&self) -> String {
        format!("{} for {} ({:.1} MiB)", self.what.name(), self.of, self.bytes as f64 / (1 << 20) as f64)
    }

    fn done(&self) -> bool {
        // SAFETY: a plain question to a live fence. (One of a device that is gone says it is through with everything.)
        self.until.as_ref().is_some_and(|(fence, value)| unsafe { fence.GetCompletedValue() } >= *value)
    }
}

/// So many are kept that nobody has seen the end of.
const KEPT: usize = 256;

struct Books {
    next: u64,
    open: Vec<Request>,
    /// The last whose end was seen, and when that was.
    last: Option<(Request, Instant)>,
    counts: [u64; What::ALL.len()],
    /// Left out for want of room.
    over: u64,
}

impl Books {
    const NEW: Books = Books { next: 1, open: Vec::new(), last: None, counts: [0; What::ALL.len()], over: 0 };

    fn begins(&mut self, what: What, of: &'static str, bytes: u64, until: Option<(ID3D12Fence, u64)>) -> u64 {
        self.look();
        // (One behind a fence was a call before, and is counted by that.)
        self.counts[what as usize] += u64::from(until.is_none());
        let number = self.next;
        self.next += 1;
        // (A call that is not back always finds room: there is one a thread, and it may be the one that stands.)
        if until.is_some() && self.open.len() >= KEPT {
            self.over += 1;
            return 0;
        }
        // SAFETY: a plain question.
        let thread = (unsafe { GetCurrentThreadId() }, std::thread::current().name().map(str::to_owned));
        self.open.push(Request { number, what, of, bytes, thread, begun: Instant::now(), until });
        number
    }

    fn ends(&mut self, number: u64) {
        if let Some(at) = self.open.iter().position(|r| r.number == number) {
            self.last = Some((self.open.remove(at), Instant::now()));
        }
    }

    /// Those whose fence has come so far are done.
    fn look(&mut self) {
        while let Some(at) = self.open.iter().position(Request::done) {
            self.last = Some((self.open.remove(at), Instant::now()));
        }
    }

    fn told(&mut self) -> String {
        self.look();
        let seconds = |d: Duration| d.as_secs_f64();
        let mut text = "; memory asked of Windows: ".to_owned();
        if self.open.is_empty() {
            text += "every request noted here is done";
        } else {
            let _ = write!(text, "{} NOT DONE", self.open.len());
            for r in &self.open {
                let (id, name) = &r.thread;
                let who = name.as_ref().map_or_else(|| format!("thread {id}"), |name| format!("thread {id}, {name}"));
                let stands = if r.until.is_some() { "asked by" } else { "is in the call:" };
                let _ = write!(text, "; {}, for {:.1} s, {stands} {who}", r.says(), seconds(r.begun.elapsed()));
            }
        }
        if let Some((r, end)) = &self.last {
            let _ = write!(text, "; the last seen done: {}, {:.1} s ago, begun {:.4} s before that", r.says(), seconds(end.elapsed()), seconds(end.duration_since(r.begun)));
        }
        let counts: Vec<String> = What::ALL.iter().zip(self.counts).filter(|(_, n)| *n != 0).map(|(what, n)| format!("{} {n} times", what.name())).collect();
        if !counts.is_empty() {
            let _ = write!(text, "; since the start: {}", counts.join(", "));
        }
        if self.over != 0 {
            let _ = write!(text, "; {} more were not followed", self.over);
        }
        text
    }
}

static BOOKS: Mutex<Books> = Mutex::new(Books::NEW);

fn books() -> MutexGuard<'static, Books> {
    BOOKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A call to Windows for memory that is not back yet.
pub(super) struct Call {
    number: u64,
    what: What,
    of: &'static str,
    bytes: u64,
    begun: Instant,
}

impl Drop for Call {
    fn drop(&mut self) {
        books().ends(self.number);
        let [began, over] = [self.begun, Instant::now()].map(super::whose::clock);
        crate::engine::round::asked(self.what.name(), self.of, self.bytes, began, over);
    }
}

/// This thread asks Windows for so many bytes next; it is done when what comes back goes. (No lock is held meanwhile.)
#[must_use]
pub(super) fn begins(what: What, of: &'static str, bytes: u64) -> Call {
    #[cfg(test)]
    tests::HERE.with_borrow_mut(|here| here.push((what, of, bytes)));
    Call { number: books().begins(what, of, bytes, None), what, of, bytes, begun: Instant::now() }
}

/// This thread asked Windows for so many bytes, which are there once `fence` has come to `value`.
pub(super) fn follows(what: What, of: &'static str, bytes: u64, fence: &ID3D12Fence, value: u64) {
    books().begins(what, of, bytes, Some((fence.clone(), value)));
}

/// For the report on a card that stands still. (Nobody is waited for: a thread that stands may have the books in its hands.)
pub(super) fn told() -> String {
    soon(&BOOKS).map_or_else(|| "; what memory was asked of Windows is not said: another thread has the books of it".into(), |mut books| books.told())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;
    use windows::Win32::Graphics::Direct3D12::*;

    thread_local! {
        /// The calls this thread made.
        pub(in crate::render) static HERE: std::cell::RefCell<Vec<(What, &'static str, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// How many requests that end with this fence are not done, and their bytes.
    pub(in crate::render) fn open_behind(fence: &ID3D12Fence) -> (usize, u64) {
        let mut books = books();
        books.look();
        let of = || books.open.iter().filter(|r| r.until.as_ref().is_some_and(|(its, _)| its == fence));
        (of().count(), of().map(|r| r.bytes).sum())
    }

    /// What a recording job asked Windows for is in a long frame's line.
    #[test]
    fn a_long_frame_hears_of_what_took_long() {
        let line = crate::engine::round::tests::noted_in(|| {
            let _call = begins(What::Evicted, "a test", 3 << 20);
            std::thread::sleep(Duration::from_millis(3));
        });
        assert!(line.starts_with("; in it asking Windows for memory ") && line.contains(" ms (1), the longest it asked Windows for was Evict for a test (3.0 MiB), "), "{line}");
    }

    #[test]
    fn what_was_not_done_is_told_of_with_who_asked_and_what_was_done_last() {
        let Some(gpu) = Gpu::get() else { return };
        // SAFETY: a plain creation.
        let fence: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let mut books = Books::NEW;
        assert_eq!(books.told(), "; memory asked of Windows: every request noted here is done");
        let heap = books.begins(What::Heap, "structures for rays", 2 << 20, None);
        let told = books.told();
        assert!(told.starts_with("; memory asked of Windows: 1 NOT DONE; a new heap for structures for rays (2.0 MiB), for 0.0 s, is in the call: thread "), "{told}");
        assert!(told.ends_with("; since the start: a new heap 1 times") && !told.contains("the last seen done"), "{told}");
        books.ends(heap);
        // One behind a fence is done when the fence says it, and not when the call is back.
        books.begins(What::Mapped, "addresses", 64 << 20, Some((fence.clone(), 5)));
        let told = books.told();
        assert!(told.contains("1 NOT DONE; UpdateTileMappings for addresses (64.0 MiB), for 0.0 s, asked by thread "), "{told}");
        assert!(told.contains("; the last seen done: a new heap for structures for rays (2.0 MiB), 0.0 s ago"), "{told}");
        // SAFETY: a live fence.
        unsafe { fence.Signal(4) }.unwrap();
        assert!(books.told().contains("1 NOT DONE"), "{}", books.told());
        // SAFETY: as above.
        unsafe { fence.Signal(5) }.unwrap();
        let told = books.told();
        assert!(told.starts_with("; memory asked of Windows: every request noted here is done; the last seen done: UpdateTileMappings for addresses (64.0 MiB)"), "{told}");
        assert!(told.ends_with("; since the start: a new heap 1 times"), "it was a call before: {told}");
        // They are not kept without end, and that is said.
        (0..KEPT + 3).for_each(|_| _ = books.begins(What::Later, "textures of the files", 1, Some((fence.clone(), 9))));
        assert_eq!((books.open.len(), books.over), (KEPT, 3));
        assert!(books.told().ends_with("; 3 more were not followed"), "{}", books.told());
        books.begins(What::Heap, "structures for rays", 1, None);
        assert_eq!((books.open.len(), books.over), (KEPT + 1, 3), "a call is always followed");
    }

    /// Memory the processor writes in place, and what builds work in: neither is made where the other heaps are.
    #[test]
    fn heaps_made_by_themselves_are_noted_too() {
        let Some(gpu) = Gpu::get() else { return };
        const BYTES: u64 = 4 << 20;
        HERE.take();
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: BYTES,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
            ..Default::default()
        };
        // (Whether the card has such memory is not the question: it is asked for.)
        let _ = crate::render::cvv::heap(&gpu.device, &desc, crate::render::ours::Kind::Tables);
        assert_eq!(HERE.take(), [(What::Heap, "buffers the processor writes", BYTES)]);
        crate::render::rays::own_buffer(&gpu.device, BYTES).unwrap();
        assert_eq!(HERE.take(), [(What::Heap, "room for builds", BYTES)]);
    }

    #[test]
    fn a_call_is_done_when_it_is_back_and_a_thread_with_the_books_is_not_waited_for() {
        const OF: &str = "a test of its own";
        let ours = || books().open.iter().filter(|r| r.of == OF).count();
        let call = begins(What::Evicted, OF, 7);
        assert_eq!(ours(), 1);
        assert!(told().contains("Evict for a test of its own (0.0 MiB)"), "{}", told());
        assert!(crate::render::how_far().contains("Evict for a test of its own (0.0 MiB)"), "it is in the report on a card that stands");
        drop(call);
        assert_eq!(ours(), 0);
        let held = books();
        let said = std::thread::scope(|s| s.spawn(told).join().unwrap());
        drop(held);
        assert_eq!(said, "; what memory was asked of Windows is not said: another thread has the books of it");
    }

    #[test]
    #[ignore = "a measurement"]
    fn what_a_note_of_a_request_costs() {
        const MANY: u32 = 100_000;
        let began = Instant::now();
        (0..MANY).for_each(|_| drop(begins(What::Heap, "a measurement", 1)));
        println!("a request begun and done: {:.0} ns", began.elapsed().as_nanos() as f64 / f64::from(MANY));
    }
}
