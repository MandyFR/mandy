//! The card for the renderer's tests: a device, a direct queue, and buffers read and written through it.
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_1;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
use windows::core::Interface;

use super::queues::Queue;

pub(crate) struct Gpu {
    pub(crate) device: ID3D12Device,
    pub(crate) queue: Queue,
}

/// How many tests have the card now, or `ALONE`.
static HAVE: (std::sync::Mutex<u32>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());
const ALONE: u32 = u32::MAX;

/// A test's turn on the card: beside others, or alone ([`Gpu::alone`]). It is its thread's, and goes with it: some tests keep what they made, the device
/// too, until the program ends.
struct Turn(u32);

thread_local! {
    static TURN: std::cell::RefCell<Option<Turn>> = const { std::cell::RefCell::new(None) };
}

impl Turn {
    fn take(alone: bool) {
        TURN.with_borrow_mut(|mine| {
            if mine.as_ref().is_some_and(|turn| turn.0 == ALONE || !alone) {
                return;
            }
            // (Its own beside others would be one to wait for.)
            *mine = None;
            // Those beside others wait for one that is alone, not for one that would like to be: a test's second thread would wait for its first.
            let busy = |have: &mut u32| if alone { *have > 0 } else { *have == ALONE };
            let mut have = HAVE.1.wait_while(HAVE.0.lock().unwrap_or_else(|e| e.into_inner()), busy).unwrap_or_else(|e| e.into_inner());
            *have = if alone { ALONE } else { *have + 1 };
            *mine = Some(Turn(if alone { ALONE } else { 1 }));
        });
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *HAVE.0.lock().unwrap_or_else(|e| e.into_inner()) -= self.0;
        HAVE.1.notify_all();
    }
}

/// Whether somebody has Windows' software card now. It has one user at a time: its compiler falls now and then where two tests have it make programs at once
/// (0xC0000005 in `d3d10warp!Task_CompileShader`, version 10.0.26100.10248, in 6 of 21 runs of two such tests, and in none where one came after the other).
static SOFTWARE: (std::sync::Mutex<bool>, std::sync::Condvar) = (std::sync::Mutex::new(false), std::sync::Condvar::new());

/// A thread's turn on that one. It goes with the thread, as [`Turn`] does.
struct Software;

thread_local! {
    static WITH_SOFTWARE: std::cell::RefCell<Option<Software>> = const { std::cell::RefCell::new(None) };
}

impl Drop for Software {
    fn drop(&mut self) {
        *SOFTWARE.0.lock().unwrap_or_else(|e| e.into_inner()) = false;
        SOFTWARE.1.notify_one();
    }
}

/// The test on this thread has the software card to itself from here on, until it ends. For whoever opens that one, before he does; twice is once.
///
/// So that nobody waits in a ring:
/// - for a [`Turn`]: who has the card alone wants no software card, and where that one stands for the card (`LEONIDA_NATIVE_TEST_CARD=software`) this comes
///   first ([`Gpu::with`]);
/// - for a lock of the tests' own: one that any test takes before it opens a card is taken before the card everywhere (`smooth::tests::ONE`), one that is taken
///   behind it is so everywhere (`rr::MEASURES`);
/// - and a test does not open it on a second thread, which would wait for the first.
pub(crate) fn software_turn() {
    WITH_SOFTWARE.with_borrow_mut(|mine| {
        if mine.is_none() {
            let had = SOFTWARE.0.lock().unwrap_or_else(|e| e.into_inner());
            *SOFTWARE.1.wait_while(had, |had| *had).unwrap_or_else(|e| e.into_inner()) = true;
            *mine = Some(Software);
        }
    });
}

#[test]
fn the_software_card_has_one_user_at_a_time() {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let now = &AtomicU32::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(move || {
                software_turn();
                software_turn();
                assert_eq!(now.fetch_add(1, SeqCst), 0);
                std::thread::sleep(std::time::Duration::from_millis(3));
                now.fetch_sub(1, SeqCst);
            });
        }
    });
}

/// Whether somebody said that tests may take a real card's device away.
fn loses_the_real_one() -> bool {
    std::env::var("LEONIDA_NATIVE_TEST_LOSES_THE_CARD").is_ok_and(|v| v.trim() == "1")
}

/// Which card Windows' software one is.
fn software_card() -> Option<LUID> {
    // SAFETY: plain questions.
    unsafe { Some(CreateDXGIFactory1::<IDXGIFactory4>().ok()?.EnumWarpAdapter::<IDXGIAdapter1>().ok()?.GetDesc1().ok()?.AdapterLuid) }
}

/// Whether the device of the card `own` may be taken away on purpose.
fn may_go(own: LUID, software: Option<LUID>, real_too: bool) -> bool {
    real_too || software == Some(own)
}

/// Takes a device away, as a driver or Windows does: whoever has it in this process has lost it. For tests alone, all of them ask here. It is Windows'
/// software card's ([`Gpu::to_lose`]), or the process ends before anything is lost. (It ends without a panic: this may be a thread that makes pipelines,
/// and who waits for one of those would wait for ever.)
pub(crate) fn take_away(device: &ID3D12Device) {
    // SAFETY: a plain question.
    let own = unsafe { device.GetAdapterLuid() };
    if !may_go(own, software_card(), loses_the_real_one()) {
        eprintln!("a test would have taken a real card's device away (LEONIDA_NATIVE_TEST_LOSES_THE_CARD=1 lets it)");
        std::process::exit(101);
    }
    // SAFETY: Direct3D's own way to try this: this device is gone, and no other process's.
    unsafe { device.cast::<ID3D12Device5>().expect("a newer device").RemoveDevice() };
}

/// A test behind one that took the software card away is red, and not green without having looked at anything. (In a process of its own, for that card is gone there.)
#[test]
fn a_test_behind_a_lost_card_is_red() {
    const CHILD: &str = "LEONIDA_NATIVE_TEST_BEHIND_A_LOST_CARD";
    if std::env::var_os(CHILD).is_none() {
        if !crate::d3d::tests::may_draw() || software_card().is_none() {
            return;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", "render::testgpu::a_test_behind_a_lost_card_is_red", "--nocapture", "--test-threads=1"]);
        let ended = child.env(CHILD, "1").env("LEONIDA_NATIVE_TEST_CARD", "software").output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(ended.status.success() && said.contains("the next one was red"), "{said} {}", String::from_utf8_lossy(&ended.stderr));
        return;
    }
    // (Somebody has the lost device still, as tests do that keep what they made.)
    let lost = Gpu::get().expect("the software card");
    take_away(&lost.device);
    let why = std::panic::catch_unwind(|| Gpu::get().is_some()).expect_err("green without a card");
    let why = why.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(why.contains("run this one alone"), "{why}");
    println!("the next one was red");
    // (Nothing of a device that is gone is given back in order.)
    std::process::exit(0);
}

#[test]
fn only_the_software_card_is_taken_away() {
    let [software, card] = [1, 2].map(|n| LUID { LowPart: n, HighPart: 0 });
    assert!(may_go(software, Some(software), false));
    assert!(!may_go(card, Some(software), false) && !may_go(card, None, false), "a real card, with or without a software one");
    assert!(may_go(card, Some(software), true), "somebody said so");
    // And it is told by what Windows says of a device, not by how that was asked for.
    let device = crate::d3d::tests::software_device();
    // SAFETY: a plain question.
    assert_eq!(Some(unsafe { device.GetAdapterLuid() }), software_card());
}

/// Whether the test on this thread has the card alone.
pub(super) fn is_alone() -> bool {
    TURN.with_borrow(|mine| mine.as_ref().is_some_and(|turn| turn.0 == ALONE))
}

thread_local! {
    /// What lists that are [`watched`] were asked for on this thread: `T` rows or a part of a texture copied, `B` bytes, `R` a whole resource, `D` a dispatch,
    /// `I` work whose numbers the card has, `|` a barrier, `.` the end; and a queue ([`watched_queue`]): how many lists it got in one call.
    static CALLS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The calls into lists that are [`watched`] since the last time, on this thread.
pub(super) fn calls() -> String {
    CALLS.take()
}

/// Has Direct3D's own list say what it is asked for: the table of its functions is a copy with ours in it, which call the list's own.
pub(super) fn watched(list: &ID3D12GraphicsCommandList7) {
    // SAFETY: a live list.
    unsafe { watch::over(list.as_raw()) };
}

/// The same for a queue.
pub(super) fn watched_queue(queue: &ID3D12CommandQueue) {
    // SAFETY: a live queue.
    unsafe { watch::over_queue(queue.as_raw()) };
}

mod watch {
    use std::ffi::c_void;
    use std::mem::{offset_of, transmute};
    use std::sync::Mutex;

    // (The table of a queue's functions. Nobody here has a queue of his own: `super::queues`.)
    use windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue_Vtbl as QueueTable;
    use windows::core::HRESULT;

    use super::*;

    /// More than any list's table has: what Windows itself calls through it is copied along.
    const LONG: usize = 192;
    type Table = [usize; LONG];
    /// The lists' own tables, and our copies: by where they are. (Direct3D has some for each kind of list, and gives it another when it is closed or begun
    /// again. The copies stay until the program ends.)
    static TABLES: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

    type First = ID3D12GraphicsCommandList_Vtbl;
    const TO_FIRST: usize = offset_of!(ID3D12GraphicsCommandList7_Vtbl, base__)
        + offset_of!(ID3D12GraphicsCommandList6_Vtbl, base__)
        + offset_of!(ID3D12GraphicsCommandList5_Vtbl, base__)
        + offset_of!(ID3D12GraphicsCommandList4_Vtbl, base__)
        + offset_of!(ID3D12GraphicsCommandList3_Vtbl, base__)
        + offset_of!(ID3D12GraphicsCommandList2_Vtbl, base__)
        + offset_of!(ID3D12GraphicsCommandList1_Vtbl, base__);
    // Which entry of the table.
    const CLOSE: usize = (TO_FIRST + offset_of!(First, Close)) / 8;
    const RESET: usize = (TO_FIRST + offset_of!(First, Reset)) / 8;
    const BYTES: usize = (TO_FIRST + offset_of!(First, CopyBufferRegion)) / 8;
    const TEXTURE: usize = (TO_FIRST + offset_of!(First, CopyTextureRegion)) / 8;
    const WHOLE: usize = (TO_FIRST + offset_of!(First, CopyResource)) / 8;
    const DISPATCH: usize = (TO_FIRST + offset_of!(First, Dispatch)) / 8;
    const INDIRECT: usize = (TO_FIRST + offset_of!(First, ExecuteIndirect)) / 8;
    const BARRIER: usize = offset_of!(ID3D12GraphicsCommandList7_Vtbl, Barrier) / 8;

    /// # Safety
    /// `list` is a live one, which begins with where its table is; the table lies among Direct3D's constants, with more behind it.
    pub(super) unsafe fn over(list: *mut c_void) {
        let ours = [
            (CLOSE, close as *const () as usize),
            (RESET, reset as *const () as usize),
            (BYTES, bytes as *const () as usize),
            (TEXTURE, texture as *const () as usize),
            (WHOLE, whole as *const () as usize),
            (DISPATCH, dispatch as *const () as usize),
            (INDIRECT, indirect as *const () as usize),
            (BARRIER, barrier as *const () as usize),
        ];
        unsafe { takes(list, &ours) }
    }

    /// # Safety
    /// As for [`over`], a queue.
    pub(super) unsafe fn over_queue(queue: *mut c_void) {
        unsafe { takes(queue, &[(HANDED_IN, handed_in as *const () as usize)]) }
    }

    /// Gives an object a copy of its table with these entries instead.
    unsafe fn takes(object: *mut c_void, entries: &[(usize, usize)]) {
        let mut all = TABLES.lock().unwrap();
        unsafe {
            let at = object.cast::<usize>();
            let own = *at;
            if all.iter().any(|t| t.1 == own) {
                return;
            }
            let known = all.iter().find(|t| t.0 == own).map(|t| t.1);
            *at = known.unwrap_or_else(|| {
                let mut table = std::ptr::read_volatile(own as *const Table);
                entries.iter().for_each(|&(entry, ours)| table[entry] = ours);
                let ours = std::ptr::from_ref(Box::leak(Box::new(table))) as usize;
                all.push((own, ours));
                ours
            });
        }
    }

    /// Notes a call, and has the list do it with its own table in place, which it may change by that.
    unsafe fn does<T>(list: *mut c_void, entry: usize, said: &str, call: impl FnOnce(usize) -> T) -> T {
        unsafe { done_by(list, entry, said, over, call) }
    }

    unsafe fn done_by<T>(object: *mut c_void, entry: usize, said: &str, again: unsafe fn(*mut c_void), call: impl FnOnce(usize) -> T) -> T {
        CALLS.with_borrow_mut(|all| all.push_str(said));
        unsafe {
            let at = object.cast::<usize>();
            let own = TABLES.lock().unwrap().iter().find(|t| t.1 == *at).expect("a table of ours").0;
            *at = own;
            let done = call((*(own as *const Table))[entry]);
            again(object);
            done
        }
    }

    unsafe extern "system" fn dispatch(list: *mut c_void, x: u32, y: u32, z: u32) {
        type Own = unsafe extern "system" fn(*mut c_void, u32, u32, u32);
        // SAFETY: Direct3D's own function, with what it was called with.
        unsafe { does(list, DISPATCH, "D", |own| transmute::<usize, Own>(own)(list, x, y, z)) }
    }

    unsafe extern "system" fn indirect(list: *mut c_void, signature: *mut c_void, most: u32, from: *mut c_void, at: u64, count: *mut c_void, count_at: u64) {
        type Own = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, u64, *mut c_void, u64);
        // SAFETY: as above.
        unsafe { does(list, INDIRECT, "I", |own| transmute::<usize, Own>(own)(list, signature, most, from, at, count, count_at)) }
    }

    const HANDED_IN: usize = offset_of!(QueueTable, ExecuteCommandLists) / 8;
    unsafe extern "system" fn handed_in(queue: *mut c_void, many: u32, lists: *const *mut c_void) {
        type Own = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);
        // SAFETY: Direct3D's own function, with what it was called with.
        unsafe { done_by(queue, HANDED_IN, &many.to_string(), over_queue, |own| transmute::<usize, Own>(own)(queue, many, lists)) }
    }

    /// # Safety
    /// As for [`over`], a queue.
    pub(super) unsafe fn fails(queue: *mut c_void, many: u32) {
        const SIGNAL: usize = offset_of!(QueueTable, Signal) / 8;
        thread_local! {
            static OWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
            static LEFT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        unsafe extern "system" fn signal(queue: *mut c_void, _fence: *mut c_void, _value: u64) -> HRESULT {
            LEFT.set(LEFT.get() - 1);
            if LEFT.get() == 0 {
                unsafe { *queue.cast::<usize>() = OWN.get() };
            }
            windows::Win32::Foundation::E_FAIL
        }
        unsafe {
            let at = queue.cast::<usize>();
            OWN.set(*at);
            LEFT.set(many);
            let mut table = std::ptr::read_volatile(*at as *const Table);
            table[SIGNAL] = signal as *const () as usize;
            *at = std::ptr::from_ref(Box::leak(Box::new(table))) as usize;
        }
    }

    type Place = D3D12_TEXTURE_COPY_LOCATION;
    // SAFETY (each of them): Direct3D's own function out of the same place of its table, with what it was called with.
    unsafe extern "system" fn close(list: *mut c_void) -> HRESULT {
        unsafe { does(list, CLOSE, ".", |own| transmute::<usize, unsafe extern "system" fn(*mut c_void) -> HRESULT>(own)(list)) }
    }
    unsafe extern "system" fn reset(list: *mut c_void, memory: *mut c_void, state: *mut c_void) -> HRESULT {
        unsafe { does(list, RESET, "", |own| transmute::<usize, unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT>(own)(list, memory, state)) }
    }
    unsafe extern "system" fn bytes(list: *mut c_void, to: *mut c_void, to_at: u64, from: *mut c_void, from_at: u64, many: u64) {
        type Own = unsafe extern "system" fn(*mut c_void, *mut c_void, u64, *mut c_void, u64, u64);
        unsafe { does(list, BYTES, "B", |own| transmute::<usize, Own>(own)(list, to, to_at, from, from_at, many)) }
    }
    unsafe extern "system" fn texture(list: *mut c_void, to: *const Place, x: u32, y: u32, z: u32, from: *const Place, part: *const D3D12_BOX) {
        type Own = unsafe extern "system" fn(*mut c_void, *const Place, u32, u32, u32, *const Place, *const D3D12_BOX);
        unsafe { does(list, TEXTURE, "T", |own| transmute::<usize, Own>(own)(list, to, x, y, z, from, part)) }
    }
    unsafe extern "system" fn whole(list: *mut c_void, to: *mut c_void, from: *mut c_void) {
        unsafe { does(list, WHOLE, "R", |own| transmute::<usize, unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void)>(own)(list, to, from)) }
    }
    unsafe extern "system" fn barrier(list: *mut c_void, many: u32, groups: *const D3D12_BARRIER_GROUP) {
        unsafe { does(list, BARRIER, "|", |own| transmute::<usize, unsafe extern "system" fn(*mut c_void, u32, *const D3D12_BARRIER_GROUP)>(own)(list, many, groups)) }
    }
}

/// Has the queue's next signal fail and so the second try at it, as where the device goes between a list and its signal: those two alone, and the queue never
/// hears of them.
pub(super) fn next_signal_fails(queue: &ID3D12CommandQueue) {
    // SAFETY: a live queue.
    unsafe { watch::fails(queue.as_raw(), 2) };
}

/// Every call is heard once and in its order, also behind the list's end and in its next run, and the list does it all the same.
#[test]
fn a_watched_list_says_what_it_is_asked_for() {
    let gpu = Gpu::software();
    let [from, to] = [0, 1].map(|_| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE));
    gpu.write_buffer(&from, 0, &[7; 256]);
    // SAFETY: a list of our own, run to its end before it is begun again; buffers that live as long.
    unsafe {
        let memory: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("allocator");
        let list: ID3D12GraphicsCommandList7 = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &memory, None).expect("list");
        watched(&list);
        watched(&list);
        watched_queue(&gpu.queue);
        list.Close().expect("closed");
        calls();
        for half in [0, 128] {
            memory.Reset().expect("its memory again");
            list.Reset(&memory, None).expect("the list again");
            let b = [D3D12_GLOBAL_BARRIER { SyncBefore: D3D12_BARRIER_SYNC_COPY, SyncAfter: D3D12_BARRIER_SYNC_COPY, AccessBefore: D3D12_BARRIER_ACCESS_COPY_DEST, AccessAfter: D3D12_BARRIER_ACCESS_COPY_DEST }];
            let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: b.as_ptr() } };
            list.CopyBufferRegion(&to, half, &from, half, 64);
            list.Barrier(&[group]);
            list.CopyBufferRegion(&to, half + 64, &from, half + 64, 64);
            list.Close().expect("closed");
            gpu.execute(&list);
        }
    }
    assert_eq!((calls().as_str(), calls().as_str()), ("B|B.1B|B.1", ""));
    assert_eq!(gpu.read_buffer(&to, 0, 256), [7; 256]);
}

#[test]
fn who_has_the_card_alone_has_it_alone() {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    let now = &AtomicU32::new(0);
    std::thread::scope(|s| {
        for i in 0..12 {
            s.spawn(move || {
                let alone = i % 3 == 0;
                // Twice is once, and who had it beside others may have it alone.
                Turn::take(alone && i % 2 == 0);
                Turn::take(alone);
                let others = now.fetch_add(1, SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(5));
                if alone {
                    assert_eq!((others, now.load(SeqCst)), (0, 1));
                }
                now.fetch_sub(1, SeqCst);
            });
        }
    });
    assert_eq!(now.load(SeqCst), 0);
}

/// A plain texture on the card, for copies and DirectStorage to fill.
pub(crate) fn texture_2d(device: &ID3D12Device, width: u64, height: u32, mips: u16, format: u32) -> ID3D12Resource {
    let mut r: Option<ID3D12Resource> = None;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: width,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: mips,
        Format: DXGI_FORMAT(format as i32),
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_NONE,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    // SAFETY: a plain committed texture.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r) }.expect("a texture");
    r.expect("a texture")
}

pub(crate) fn committed(device: &ID3D12Device, heap: D3D12_HEAP_TYPE, bytes: u64, flags: D3D12_RESOURCE_FLAGS) -> ID3D12Resource {
    let mut r: Option<ID3D12Resource> = None;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let state = match heap {
        D3D12_HEAP_TYPE_READBACK => D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_HEAP_TYPE_UPLOAD => D3D12_RESOURCE_STATE_GENERIC_READ,
        _ => D3D12_RESOURCE_STATE_COMMON,
    };
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut r) }
        .expect("a buffer");
    r.expect("a buffer")
}

/// `LEONIDA_NATIVE_TEST_UNLOCKER`: MFG Unlocker's file, for an RTX 20 or 30. Before Streamline and the device.
pub(crate) fn unlocker() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Some(file) = std::env::var_os("LEONIDA_NATIVE_TEST_UNLOCKER") {
            println!("MFG Unlocker: {:?}", super::streamline::tests::unlock(file.as_ref()));
        }
    });
}

/// The test that loses the card is the one that fails, not only those behind it. (Declared first, this goes last: behind what the test made.)
impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: a plain query.
        let lost = unsafe { self.device.GetDeviceRemovedReason() };
        assert!(std::thread::panicking() || lost.is_ok(), "this test lost the card: {lost:?}");
    }
}

impl Gpu {
    /// `None` without a card, or where it may not be used (the test passes by).
    pub(crate) fn get() -> Option<Gpu> {
        Gpu::with(false)
    }

    /// The same for a test that has the card wait until the test says so, and with nobody beside it: what others hand in stands in the card's line then, and
    /// where Windows moves memory for them it waits for that line with the driver's lock held. The test that would let the card go on waits for that lock:
    /// all stood still, once in some twenty runs. (Of those that hand batches in every one has it: which of them waits is hard to see.)
    pub(crate) fn alone() -> Option<Gpu> {
        Gpu::with(true)
    }

    fn with(alone: bool) -> Option<Gpu> {
        if crate::d3d::tests::on_software() {
            software_turn();
        }
        Turn::take(alone);
        unlocker();
        let device = crate::d3d::tests::open(D3D_FEATURE_LEVEL_12_1)?;
        super::cvv::tried(&device);
        // (Who has a device and gets no queue of it has lost it since.)
        let queue = Queue::of_kind(&device, D3D12_COMMAND_LIST_TYPE_DIRECT).expect("no queue: a test of this process took the card away, run this one alone");
        Some(Gpu { device, queue })
    }

    /// Windows' own, which works everywhere, for one test at a time ([`software_turn`]).
    pub(crate) fn software() -> Gpu {
        software_turn();
        // SAFETY: plain creations.
        unsafe {
            let adapter: IDXGIAdapter1 = CreateDXGIFactory1::<IDXGIFactory4>().unwrap().EnumWarpAdapter().unwrap();
            let device = crate::d3d::tests::create(Some(&adapter.cast().unwrap()), D3D_FEATURE_LEVEL_12_1).unwrap();
            let queue = Queue::of_kind(&device, D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            Gpu { device, queue }
        }
    }

    /// The same for a test that needs the processor to see the card's memory: without Resizable BAR it says so and passes by.
    pub(crate) fn seen() -> Option<Gpu> {
        let gpu = Gpu::get()?;
        if super::cvv::has(&gpu.device) {
            return Some(gpu);
        }
        println!("skipped: no Resizable BAR");
        None
    }

    /// The card of a test that takes its device away on purpose ([`take_away`]), in every process of it: Windows' software one, whatever card
    /// `LEONIDA_NATIVE_TEST_CARD` names (without it the test passes by, as others do). Where there is no software card it says so and passes by, too: a real
    /// one never stands in for it. That one is for who asks for this in so many words, `LEONIDA_NATIVE_TEST_LOSES_THE_CARD=1` beside the other.
    pub(crate) fn to_lose() -> Option<Gpu> {
        if !crate::d3d::tests::may_draw() || loses_the_real_one() {
            return Gpu::get();
        }
        if software_card().is_some() {
            return Some(Gpu::software());
        }
        // (Past what the test program keeps to itself of a test that is green.)
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "SKIPPED a test that loses its card: there is no software card here");
        None
    }

    /// Records with `f`, runs it and waits for it.
    pub(crate) fn run(&self, f: impl FnOnce(&ID3D12GraphicsCommandList7)) {
        // SAFETY: a list of our own, run to its end before its allocator goes.
        unsafe {
            let a: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("allocator");
            let l: ID3D12GraphicsCommandList = self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &a, None).expect("list");
            let l: ID3D12GraphicsCommandList7 = l.cast().expect("list 7");
            f(&l);
            l.Close().expect("the list closes");
            self.execute(&l);
        }
    }

    /// Runs a closed list and waits for it.
    pub(crate) fn execute(&self, l: &ID3D12GraphicsCommandList7) {
        // SAFETY: the caller's list; nothing goes before it has run.
        super::mapper::tests::before(&self.device, &self.queue);
        unsafe {
            self.queue.ExecuteCommandLists(&[Some(l.cast().expect("a list"))]);
            let fence: ID3D12Fence = self.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence");
            self.queue.Signal(&fence, 1).expect("signal");
            fence.SetEventOnCompletion(1, Default::default()).expect("wait");
            self.device.GetDeviceRemovedReason().expect("the device is there");
        }
    }

    /// What the debug layer has said since the last call (warnings and errors), and why the device went if it did. Without the layer that alone, which the
    /// run says once ([`crate::d3d::tests::unwatched`]).
    pub(crate) fn complaints(&self) -> Vec<String> {
        let mut all = Vec::new();
        // SAFETY: plain queries of the info queue; a message is read into memory of the size it asks for, aligned for it.
        unsafe {
            if let Ok(q) = self.device.cast::<ID3D12InfoQueue>() {
                for i in 0..q.GetNumStoredMessages() {
                    let mut len = 0usize;
                    let _ = q.GetMessage(i, None, &mut len);
                    let mut memory = vec![0u64; len.div_ceil(8)];
                    let m = memory.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    if q.GetMessage(i, Some(m), &mut len).is_ok() && (*m).Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0 {
                        let said = std::slice::from_raw_parts((*m).pDescription, (*m).DescriptionByteLength.saturating_sub(1));
                        all.push(String::from_utf8_lossy(said).chars().take(900).collect());
                    }
                }
                q.ClearStoredMessages();
            } else {
                crate::d3d::tests::unwatched();
            }
            if let Err(e) = self.device.GetDeviceRemovedReason() {
                all.push(format!("the device is gone: {e}"));
            }
        }
        all
    }

    /// Copies rows of `pitch` bytes from a buffer into a texture at home, or from it.
    pub(crate) fn copy_rows(&self, texture: &ID3D12Resource, buffer: &ID3D12Resource, format: DXGI_FORMAT, size: [u32; 2], pitch: u32, into: bool) {
        self.run(|list| Gpu::records_rows(list, texture, buffer, format, size, pitch, into));
    }

    /// The same in an open list.
    pub(crate) fn records_rows(list: &ID3D12GraphicsCommandList7, texture: &ID3D12Resource, buffer: &ID3D12Resource, format: DXGI_FORMAT, size: [u32; 2], pitch: u32, into: bool) {
        let whole = |r: &ID3D12Resource, kind, what| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer nobody releases.
            pResource: unsafe { std::mem::transmute_copy(r) },
            Type: kind,
            Anonymous: what,
        };
        let rows = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: size[0], Height: size[1], Depth: 1, RowPitch: pitch },
        };
        let t = whole(texture, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 });
        let b = whole(buffer, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows });
        let (to, from) = if into { (&t, &b) } else { (&b, &t) };
        // SAFETY: the caller's rows lie inside the buffer.
        unsafe { list.CopyTextureRegion(to, 0, 0, 0, from, None) };
    }

    /// What the card has at an address of the engine's: also where the processor does not see its memory.
    pub(crate) fn word_at(&self, space: &super::space::Space, address: u64) -> u32 {
        let (window, at) = space.place(address).expect("memory of the card's");
        u32::from_le_bytes(self.read_buffer(window, at, 4).try_into().unwrap())
    }

    pub(crate) fn read_buffer(&self, from: &ID3D12Resource, at: u64, len: u64) -> Vec<u8> {
        let to = committed(&self.device, D3D12_HEAP_TYPE_READBACK, len, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: a copy inside both buffers; read when it has run.
        unsafe {
            self.run(|l| l.CopyBufferRegion(&to, 0, from, at, len));
            let mut p = std::ptr::null_mut();
            to.Map(0, None, Some(&mut p)).expect("mapped");
            std::slice::from_raw_parts(p.cast::<u8>(), len as usize).to_vec()
        }
    }

    pub(crate) fn write_buffer(&self, to: &ID3D12Resource, at: u64, bytes: &[u8]) {
        let from = committed(&self.device, D3D12_HEAP_TYPE_UPLOAD, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: as above.
        unsafe {
            let mut p = std::ptr::null_mut();
            from.Map(0, None, Some(&mut p)).expect("mapped");
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
            self.run(|l| l.CopyBufferRegion(to, at, &from, 0, bytes.len() as u64));
        }
    }
}
