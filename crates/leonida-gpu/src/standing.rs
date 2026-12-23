//! In which of the title's lists the card stood when it was lost.
//!
//! A card that stops answering (`DXGI_ERROR_DEVICE_HUNG`) may have read no memory that is not there: then no address
//! tells what it was. The report names the submissions that had not finished and what each of their lists binds, and not
//! which list ran: 392 to 926 programs in 32 or 33 lists for the oldest submission alone, at the five losses of a player's
//! log (#3846). `LEONIDA_D3D12_DRED=1` does, at a good part of the frame rate, so nobody plays with it.
//!
//! So on a PC that lost its card in one of the last runs ([`crate::lostbefore`]) the card itself writes a number as it
//! begins each of the title's lists and another once all of the list's work is done. The memory is ours, lent to the
//! device, and is still there when the device is not. The report then says of each list whether the card had begun it and
//! whether it had finished it: it stood in one that it had begun and not finished. (Half of those lists bind nothing, the
//! largest 145 to 298 programs: where it is that one, a run with `LEONIDA_D3D12_DRED=1` is the next step.)
//!
//! Two writes a list. On any other PC nothing is written and nothing is asked but whether that is so. The layer's own
//! lists (uploads, copies between card copies) have no mark.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::core::Interface;

/// The memory of the marks: two numbers a list.
const BYTES: usize = 64 << 10;
const LISTS: usize = BYTES / 8;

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
}

struct Marks {
    words: *mut AtomicU32,
    /// Where the card sees them.
    gpu: u64,
    _held: (ID3D12Heap, ID3D12Resource),
    /// The kinds of lists the device takes such writes in, a bit each: in another its list would not close, and that ends
    /// the run.
    kinds: i32,
    /// By the list's address: its place, and the number of what is recorded into it now or was last.
    lists: Mutex<HashMap<usize, (usize, u32)>>,
    number: AtomicU32,
}
// SAFETY: the words are atomics in memory that stays for the life of the process; D3D12 objects are free-threaded.
unsafe impl Send for Marks {}
// SAFETY: as above.
unsafe impl Sync for Marks {}

impl Marks {
    /// In memory of the process (`OpenExistingHeapFromAddress`), which a lost device does not take with it.
    fn new(device: &ID3D12Device) -> windows::core::Result<Marks> {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        // SAFETY: fresh memory, zeros, never given back: the card may write into it as long as the process lives.
        let memory = unsafe { VirtualAlloc(std::ptr::null(), BYTES, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        if memory.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: 0,
            Width: BYTES as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            // (What such a heap asks of a buffer in it.)
            Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
        };
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
        // SAFETY: a whole allocation of VirtualAlloc's; the out pointers are ours.
        unsafe {
            device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS3, (&raw mut options).cast(), size_of_val(&options) as u32)?;
            let heap: ID3D12Heap = device.cast::<ID3D12Device3>()?.OpenExistingHeapFromAddress(memory)?;
            let mut buffer: Option<ID3D12Resource> = None;
            device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)?;
            let buffer = buffer.ok_or_else(windows::core::Error::empty)?;
            Ok(Marks {
                words: memory.cast(),
                gpu: buffer.GetGPUVirtualAddress(),
                _held: (heap, buffer),
                kinds: options.WriteBufferImmediateSupportFlags.0,
                lists: Mutex::default(),
                number: AtomicU32::new(0),
            })
        }
    }

    fn word(&self, place: usize, end: bool) -> &AtomicU32 {
        // SAFETY: inside the memory: `place` is below `LISTS`.
        unsafe { &*self.words.add(2 * place + usize::from(end)) }
    }

    /// Whether the device takes the marks in `list`.
    fn takes(&self, list: &ID3D12GraphicsCommandList7) -> bool {
        // SAFETY: a plain query.
        takes(self.kinds, unsafe { list.GetType() })
    }

    /// The list at `address` is open: the number the card writes as it begins it. `None`: no place left.
    fn opens(&self, address: usize) -> Option<(u64, u32)> {
        let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        let next = lists.len();
        let (place, number) = lists.entry(address).or_insert((next, 0));
        if *place >= LISTS {
            return None;
        }
        // (0 is what a word holds before the card ever wrote it.)
        *number = self.number.fetch_add(1, Relaxed).wrapping_add(1).max(1);
        Some((self.gpu + 8 * *place as u64, *number))
    }

    fn of(&self, address: usize) -> Option<(usize, u32)> {
        let lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        lists.get(&address).copied().filter(|&(place, number)| place < LISTS && number != 0)
    }

    /// A new list is at `address`, maybe where one was that is gone: it has no mark until it is opened again.
    fn made(&self, address: usize) {
        if let Some((_, number)) = self.lists.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&address) {
            *number = 0;
        }
    }

    fn stood(&self, list: &ID3D12GraphicsCommandList7) -> Option<Stood> {
        let (place, number) = self.of(list.as_raw() as usize)?;
        let wrote = |end| self.word(place, end).load(Relaxed) == number;
        Some(match (wrote(false), wrote(true)) {
            (_, true) => Stood::Done,
            (true, false) => Stood::In,
            (false, false) => Stood::NotBegun,
        })
    }

    fn write(list: &ID3D12GraphicsCommandList7, at: u64, number: u32, mode: D3D12_WRITEBUFFERIMMEDIATE_MODE) {
        let write = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at, Value: number };
        // SAFETY: an open list that this thread records; four bytes of the marks' buffer.
        unsafe { list.WriteBufferImmediate(1, &write, Some(&mode)) }
    }

    fn begins(&self, list: &ID3D12GraphicsCommandList7) {
        if self.takes(list)
            && let Some((at, number)) = self.opens(list.as_raw() as usize) {
            // Written once what comes before it in the queue has begun.
            Marks::write(list, at, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
        }
    }

    fn ends(&self, list: &ID3D12GraphicsCommandList7) {
        if let Some((place, number)) = self.of(list.as_raw() as usize) {
            // Written once all that comes before it is done.
            Marks::write(list, self.gpu + 8 * place as u64 + 4, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
        }
    }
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

/// Whether the lists are marked. (Of the tests, whose lists are not all D3D12's, in one alone.)
fn wanted() -> bool {
    #[cfg(test)]
    return tests::MARKED.load(Relaxed);
    #[cfg(not(test))]
    crate::lostbefore::lately()
}

/// The marks, where one of the last runs lost the card.
fn marks(list: &ID3D12GraphicsCommandList7) -> Option<&'static Marks> {
    static MARKS: OnceLock<Option<Marks>> = OnceLock::new();
    if !wanted() {
        return None;
    }
    MARKS
        .get_or_init(|| {
            // (The list's device: the layer's own may still be in the making, and wait for this.)
            let made = device_of(list).and_then(|device| Marks::new(&device));
            match &made {
                Ok(_) => tracing::info!(
                    "one of the last runs lost the card: it notes in which of the title's lists it is, for the report \
                     should it be lost again (LEONIDA_D3D12_DRED=0: it does not)"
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

/// `list` was opened, and nothing is recorded into it yet.
#[inline]
pub(crate) fn begins(list: &ID3D12GraphicsCommandList7) {
    if let Some(marks) = marks(list) {
        marks.begins(list);
    }
}

/// `list` is about to be closed, by the thread that calls.
#[inline]
pub(crate) fn ends(list: &ID3D12GraphicsCommandList7) {
    if let Some(marks) = marks(list) {
        marks.ends(list);
    }
}

/// For the report on a lost card: how it stood to `list`, as words ahead of what the list binds.
pub(crate) fn said(list: &ID3D12GraphicsCommandList7) -> &'static str {
    marks(list).and_then(|marks| marks.stood(list)).map_or("", Stood::words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::*;

    pub(super) static MARKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
            for l in [&ran, &stands, &waits] {
                marks.begins(&l.1);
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
            let told = [Some(Stood::Done), Some(Stood::In), Some(Stood::NotBegun), None];
            assert_eq!(all(), told);
            // Recorded again: what the card wrote for the time before counts no more.
            ran.0.Reset()?;
            ran.1.Reset(&ran.0, None)?;
            marks.begins(&ran.1);
            marks.ends(&ran.1);
            ran.1.Close()?;
            assert_eq!(marks.stood(&ran.1), Some(Stood::NotBegun));
            queue.ExecuteCommandLists(&[Some(ran.1.cast()?)]);
            queue.Signal(&fence, 2)?;
            fence.SetEventOnCompletion(2, windows::Win32::Foundation::HANDLE::default())?;
            assert_eq!(all(), told);
            marks.made(waits.1.as_raw() as usize);
            assert_eq!(marks.stood(&waits.1), None, "another list at its address");
            let told = [told[0], told[1], None, None];
            assert_eq!(all(), told);
            if lose {
                // The device is lost: its memory with it, not the marks.
                device.cast::<ID3D12Device5>()?.RemoveDevice();
                assert!(device.GetDeviceRemovedReason().is_err());
                assert_eq!(all(), told, "after the loss");
            }
        }
        Ok(())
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

    /// On the card and on the software device, and once each is lost.
    #[test]
    #[ignore = "requires a D3D12 card and its own process, whose devices it removes"]
    fn the_report_knows_it_once_the_device_is_lost() {
        let _one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain DXGI calls.
        unsafe {
            let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            for adapter in [factory.EnumAdapters(0).unwrap(), factory.EnumWarpAdapter().unwrap()] {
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
                    list.close();
                    let send = list.list.to_send().expect("a closed list");
                    let unmarked = round == 0 && !(title && crate::deferrec::on());
                    assert_eq!(list.list.stood(), if unmarked { "" } else { not_begun }, "title {title}, round {round}");
                    queue.ExecuteCommandLists(&[Some(send)]);
                    value += 1;
                    queue.Signal(&fence, value).unwrap();
                    fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default()).unwrap();
                    assert_eq!(list.list.stood(), if unmarked { "" } else { done }, "title {title}, round {round}");
                    list.reset();
                }
            }
            host.device.GetDeviceRemovedReason().expect("the device is well");
        }
    }
}
