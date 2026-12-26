//! What the card holds of the fed graphics heap where the feed is about to
//! copy a range over it (`LEONIDA_FED_SAME=1`, `crate::fedsame`): whether
//! the bytes the title writes back unchanged are still the card's.
//!
//! Every range of a mebibyte or more, and one in so many of the title's
//! transient pages, is asked about when it is announced ([`Ask`]). Ahead of the send that takes it, on the same queue, a
//! list of ours copies the range out of the card buffer, so it holds what
//! that send replaces: every send before it, and what shaders wrote since: the
//! copy queue is told to wait for the lists sent before
//! (`Host::copies_behind_lists`), which it is not otherwise. It is compared once our fence passed, on the thread of a later send. The
//! blocks the title did change are the control: there the card holds what
//! went up before, not what is about to.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

const BLOCK: usize = crate::fedsame::BLOCK;
/// The bytes one read-back holds.
const ROOM: usize = 32 << 20;
/// The read-backs on their way at once: a send's arrives a frame or more
/// later.
const READERS: usize = 4;

/// A range to read back ahead of its send.
pub(crate) struct Ask {
    /// Its offset in the heap.
    pub(crate) at: usize,
    /// What was announced of it before, and now.
    pub(crate) was: Vec<u8>,
    pub(crate) now: Vec<u8>,
    /// Per block of the range, from its first byte: whether what was
    /// announced before is known and had been sent.
    pub(crate) sent: Vec<bool>,
}

/// Blocks of one length's ranges: ranges, alike blocks the card holds, alike
/// blocks where it holds something else; of the changed ones, those where it
/// holds what was announced before, what is announced now, neither; last, the
/// blocks not compared (not known, or waiting for a send).
#[derive(Default, PartialEq, Eq, Debug, Clone)]
struct Found {
    counts: [u64; 7],
    /// Ranges asked about and not read back.
    missed: u64,
    /// Where the first alike blocks lie that the card holds otherwise.
    others: Vec<usize>,
}

struct Reader {
    list: ID3D12GraphicsCommandList,
    allocator: ID3D12CommandAllocator,
    fence: ID3D12Fence,
    /// Behind the lists of the graphics and the compute queue.
    lists: [ID3D12Fence; 2],
    value: u64,
    back: ID3D12Resource,
    /// The read-back buffer's memory, mapped for good.
    at: usize,
    /// The ranges on their way, each at its offset in the buffer.
    asked: Vec<(usize, Ask)>,
}

// SAFETY: D3D12's device children are free-threaded; the list, the allocator
// and the mapped memory are used under the lock around this alone.
unsafe impl Send for Reader {}

/// The ranges announced for the send to come, and those of the queue taken.
static ASKED: Mutex<(Vec<Ask>, Vec<Ask>)> = Mutex::new((Vec::new(), Vec::new()));
static READERS_MADE: Mutex<Vec<Reader>> = Mutex::new(Vec::new());
static FOUND: Mutex<BTreeMap<usize, Found>> = Mutex::new(BTreeMap::new());
/// The device made no read-back: not asked again.
static NONE: AtomicBool = AtomicBool::new(false);

/// Under the lock ranges are announced under.
pub(crate) fn ask(ask: Ask) {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).0.push(ask);
}

/// The queue was taken: the ranges asked about so far go with this send.
pub(crate) fn taken() {
    let (to_come, now) = &mut *ASKED.lock().unwrap_or_else(|e| e.into_inner());
    now.append(to_come);
}

/// Compares what the card held with what was announced.
fn compare(ask: &Ask, card: &[u8], found: &mut Found) {
    found.counts[0] += 1;
    for (i, sent) in ask.sent.iter().enumerate() {
        if !sent {
            found.counts[6] += 1;
            continue;
        }
        let block = i * BLOCK..((i + 1) * BLOCK).min(ask.was.len());
        let (was, now, card) = (&ask.was[block.clone()], &ask.now[block.clone()], &card[block.clone()]);
        let which = match (was == now, card == was, card == now) {
            (true, true, _) => 1,
            (true, false, _) => {
                if found.others.len() < 6 {
                    found.others.push(ask.at + block.start);
                }
                2
            }
            (false, true, _) => 3,
            (false, _, true) => 4,
            (false, false, false) => 5,
        };
        found.counts[which] += 1;
    }
}

/// Ranges of these lengths were asked about and not read back.
fn missed(lengths: impl IntoIterator<Item = usize>) {
    let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    for len in lengths {
        found.entry(len).or_default().missed += 1;
    }
}

fn made(device: &ID3D12Device) -> windows::core::Result<Reader> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: ROOM as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let (mut back, mut at): (Option<ID3D12Resource>, _) = (None, std::ptr::null_mut());
    // SAFETY: plain object creation; a read-back buffer may stay mapped.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)?;
        let back = back.expect("made");
        back.Map(0, None, Some(&mut at))?;
        crate::hostmem::committed(crate::hostmem::Pool::Diagnostics, &heap, &back);
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
        list.Close()?;
        let fence = || device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE);
        Ok(Reader { list, allocator, fence: fence()?, lists: [fence()?, fence()?], value: 0, back, at: at as usize, asked: Vec::new() })
    }
}

impl Reader {
    /// The ranges on their way are compared, if they arrived; whether none
    /// is on its way any more.
    fn collect(&mut self) -> bool {
        if self.asked.is_empty() {
            return true;
        }
        // SAFETY: a plain query.
        let done = unsafe { self.fence.GetCompletedValue() };
        if done == u64::MAX || done < self.value {
            return false;
        }
        let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
        for (offset, ask) in self.asked.drain(..) {
            // SAFETY: the range's bytes in memory mapped for good, which the
            // card wrote ahead of the fence's value and writes no more.
            let card = unsafe { std::slice::from_raw_parts((self.at + offset) as *const u8, ask.was.len()) };
            compare(&ask, card, found.entry(ask.was.len()).or_default());
        }
        true
    }

    fn read(&mut self, host: &crate::host::Host, card: &ID3D12Resource, asks: Vec<Ask>) -> windows::core::Result<()> {
        // SAFETY: neither runs any more ([`Reader::collect`]); the ranges
        // lie in the card buffer, which is the heap's length, and in the
        // read-back buffer; both buffers live while the list runs (the card
        // buffer is the heap's, for good).
        let (_, queue, _) = host.copy_parts();
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            let mut offset = 0;
            for ask in asks {
                let len = ask.was.len();
                if offset + len > ROOM {
                    missed([len]);
                    continue;
                }
                self.list.CopyBufferRegion(&self.back, offset as u64, card, ask.at as u64, len as u64);
                self.asked.push((offset, ask));
                offset += len;
            }
            self.list.Close()?;
            self.value += 1;
            host.copies_behind_lists(&self.lists, self.value)?;
            // pagein: not gated: buffers alone, no texture
            queue.ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>()?)]);
            queue.Signal(&self.fence, self.value)
        }
    }
}

/// Ahead of the send of the queue taken, whose copies go to the card buffer
/// `card`, on the thread that sends it.
pub(crate) fn before_send(card: &ID3D12Resource) {
    if !crate::fedsame::on() {
        return;
    }
    let asks = std::mem::take(&mut ASKED.lock().unwrap_or_else(|e| e.into_inner()).1);
    let Some(host) = crate::host::host_if_initialized() else { return };
    let mut readers = READERS_MADE.lock().unwrap_or_else(|e| e.into_inner());
    // All of them, so that none keeps what arrived.
    let free = readers.iter_mut().map(Reader::collect).enumerate().filter_map(|(i, free)| free.then_some(i)).last();
    if asks.is_empty() {
        return;
    }
    let lengths: Vec<usize> = asks.iter().map(|ask| ask.was.len()).collect();
    let free = free.or_else(|| {
        if readers.len() == READERS || NONE.load(Ordering::Relaxed) {
            return None;
        }
        let made = made(host.copy_parts().0).inspect_err(|e| tracing::warn!("no read-back of the fed heap: {e}"));
        NONE.store(made.is_err(), Ordering::Relaxed);
        readers.extend(made);
        readers.len().checked_sub(1).filter(|_| !NONE.load(Ordering::Relaxed))
    });
    let Some(free) = free else { return missed(lengths) };
    if let Err(e) = readers[free].read(host, card, asks) {
        tracing::warn!("the fed heap was not read back: {e}");
        readers[free].asked.clear();
        missed(lengths);
    }
}

fn said(found: &BTreeMap<usize, Found>) -> String {
    let each: Vec<String> = found
        .iter()
        .rev()
        .map(|(len, f)| {
            let [ranges, held, other, before, now, neither, left] = f.counts;
            let at: Vec<String> = f.others.iter().map(|at| format!("{at:#x}")).collect();
            format!(
                "{len} bytes: {ranges} ranges and {} missed, blocks unchanged {held} held and {other} not [{}], changed {before} as before, {now} as now, {neither} neither, {left} not compared",
                f.missed,
                at.join(" ")
            )
        })
        .collect();
    format!(
        "the fed graphics heap read back from the card ahead of its sends (LEONIDA_FED_SAME), since the start: {}",
        each.join("; ")
    )
}

pub(crate) fn line() {
    let found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    tracing::info!("{}", said(&found));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_card_held_is_told_by_what_was_announced() {
        let was = vec![1u8; 9 * BLOCK + 10];
        let mut now = was.clone();
        let mut card = was.clone();
        now[2 * BLOCK] = 2; // The card holds the old.
        now[3 * BLOCK] = 3;
        card[3 * BLOCK] = 3; // The new.
        now[4 * BLOCK] = 4;
        card[4 * BLOCK + 1] = 9; // Neither.
        card[5 * BLOCK + 63] = 9; // Unchanged, and not the card's.
        card[6 * BLOCK] = 9; // Not known.
        now[7 * BLOCK] = 7; // The old again.
        card[9 * BLOCK + 9] = 9; // The last, short.
        let sent = vec![true, true, true, true, true, true, false, true, true, true];
        let ask = Ask { at: 0x1000, was, now, sent };
        let mut found = Found::default();
        compare(&ask, &card, &mut found);
        assert_eq!(found, Found { counts: [1, 3, 2, 2, 1, 1, 1], missed: 0, others: vec![0x1000 + 5 * BLOCK, 0x1000 + 9 * BLOCK] });
        for _ in 0..9 {
            compare(&ask, &card, &mut found);
        }
        assert_eq!((found.counts[0], found.others.len()), (10, 6));
        found.missed = 3;
        let line = said(&[(586, found)].into());
        assert!(line.contains("586 bytes: 10 ranges and 3 missed, blocks unchanged 30 held and 20 not [0x1140 0x1240 "), "{line}");
        assert!(line.contains("], changed 20 as before, 10 as now, 10 neither, 10 not compared"), "{line}");
    }

    /// The ranges go with the send that takes their copies: moved under the
    /// feed's lock with its queue, read ahead of the copies.
    #[test]
    fn the_read_back_is_ahead_of_the_copies() {
        let feed = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let body = |name: &str| {
            let from = feed.find(name).unwrap_or_else(|| panic!("{name}"));
            &feed[from..from + feed[from..].find("\n}\n").expect("its end")]
        };
        for send in ["\npub(crate) fn take_for_send(", "\npub(crate) fn send("] {
            let send = body(send);
            assert!(send.find("drained(").unwrap() < send.find("crate::fedback::before_send(&buffer);").expect("read"), "{send}");
        }
        let send = body("\npub(crate) fn send(");
        assert!(send.find("fedback::before_send(").unwrap() < send.find("host.copy_send_refs(").unwrap());
        // Behind the lists sent before, or what they write is not seen.
        let mine = include_str!("fedback.rs").replace("\r\n", "\n");
        let read = &mine[mine.find("\n    fn read(").unwrap()..];
        assert!(read.find("copies_behind_lists(").unwrap() < read.find("queue.ExecuteCommandLists(").unwrap());
        let same = include_str!("fedsame.rs").replace("\r\n", "\n");
        let taken = &same[same.find("\npub(crate) fn taken()").unwrap()..];
        assert!(taken[..taken.find("\n}\n").unwrap()].contains("crate::fedback::taken();"));
    }

    /// On the card: a range copied out of a buffer the copy queue wrote.
    #[test]
    #[ignore = "needs a graphics card"]
    fn the_card_gives_back_what_it_holds() {
        let host = crate::host::host().expect("a card");
        let (device, ..) = host.copy_parts();
        let mut reader = made(device).expect("made");
        // The buffer read is another of the kind; its bytes are the card's,
        // one of them altered in a block the title left unchanged.
        let mut source: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
        let mut at = std::ptr::null_mut();
        // SAFETY: plain creation; the mapped bytes are the buffer's.
        let source = unsafe {
            let desc = reader.back.GetDesc();
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut source)
                .expect("a buffer");
            let source = source.unwrap();
            source.Map(0, None, Some(&mut at)).expect("mapped");
            for i in 0..4 * BLOCK {
                at.cast::<u8>().add(i).write((i / BLOCK) as u8);
            }
            at.cast::<u8>().add(3 * BLOCK + 5).write(99);
            source
        };
        let was: Vec<u8> = (BLOCK..4 * BLOCK).map(|i| (i / BLOCK) as u8).collect();
        let mut now = was.clone();
        now[0] = 77;
        FOUND.lock().unwrap().clear();
        reader.read(host, &source, vec![Ask { at: BLOCK, was, now, sent: vec![true; 3] }]).expect("sent");
        while !reader.collect() {
            std::thread::yield_now();
        }
        let found = Found { counts: [1, 1, 1, 1, 0, 0, 0], missed: 0, others: vec![3 * BLOCK] };
        assert_eq!(FOUND.lock().unwrap()[&(3 * BLOCK)], found);
    }
}
