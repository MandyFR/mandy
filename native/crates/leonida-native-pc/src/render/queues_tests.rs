use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::TryLockError;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{GUID, HRESULT, IUnknown_Vtbl};

use super::super::testgpu::Gpu;
use super::*;

#[test]
fn only_one_thing_is_done_at_a_time() {
    let (now, most) = (&AtomicU32::new(0), &AtomicU32::new(0));
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(move || {
                for _ in 0..4 {
                    alone(|| {
                        most.fetch_max(now.fetch_add(1, SeqCst) + 1, SeqCst);
                        std::thread::sleep(Duration::from_millis(1));
                        now.fetch_sub(1, SeqCst);
                    });
                }
            });
        }
    });
    assert_eq!(most.load(SeqCst), 1);
}

/// The card, or Windows' software one where tests may not use it: every run looks at the lock.
fn any() -> Gpu {
    Gpu::get().unwrap_or_else(Gpu::software)
}

/// It is made only when no other goes, and goes only when no other is made: the last who has it waits for that, and nobody before.
#[test]
fn a_queue_is_made_and_goes_alone() {
    let gpu = any();
    let device = &gpu.device;
    let queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
    let other = queue.clone();
    let [first, last, made] = &[const { AtomicBool::new(false) }; 3];
    let now = || [first, last, made].map(|done| done.load(SeqCst));
    std::thread::scope(|s| {
        let busy = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        s.spawn(move || {
            drop(other);
            first.store(true, SeqCst);
            drop(queue);
            last.store(true, SeqCst);
        });
        s.spawn(move || {
            let _queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
            made.store(true, SeqCst);
        });
        let until = Instant::now() + Duration::from_secs(20);
        while !first.load(SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        // (What does not wait is done by then.)
        std::thread::sleep(Duration::from_millis(50));
        let early = now();
        drop(busy);
        assert_eq!(early, [true, false, false], "the first who had it, the last, another one: while somebody else is at it");
    });
    assert_eq!(now(), [true; 3]);
}

/// Lies with a queue as its private data, and is let go of as the queue goes.
#[repr(C)]
struct Witness {
    _table: *const IUnknown_Vtbl,
    had: AtomicU32,
    /// Whether the lock was held then.
    saw: Mutex<Option<bool>>,
}

impl Witness {
    const TABLE: &IUnknown_Vtbl = &IUnknown_Vtbl { QueryInterface: Witness::asked, AddRef: Witness::taken, Release: Witness::gone };

    unsafe extern "system" fn asked(this: *mut c_void, _: *const GUID, into: *mut *mut c_void) -> HRESULT {
        // SAFETY (here and below): Direct3D's calls on what the test gave it, which lives as long as the program.
        unsafe {
            Witness::taken(this);
            *into = this;
        }
        HRESULT(0)
    }

    unsafe extern "system" fn taken(this: *mut c_void) -> u32 {
        unsafe { &*this.cast::<Witness>() }.had.fetch_add(1, SeqCst) + 1
    }

    unsafe extern "system" fn gone(this: *mut c_void) -> u32 {
        let own = unsafe { &*this.cast::<Witness>() };
        let left = own.had.fetch_sub(1, SeqCst) - 1;
        if left == 0 {
            *own.saw.lock().unwrap() = Some(matches!(ONE.try_lock(), Err(TryLockError::WouldBlock)));
        }
        left
    }
}

/// Not only what is ours of it goes under the lock: Direct3D's own object does. (A dozen times: another test may be the one that has the lock.)
#[test]
fn the_lock_is_held_as_the_queue_itself_goes() {
    let gpu = any();
    for _ in 0..12 {
        let queue = Queue::of_kind(&gpu.device, D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
        let witness: &Witness = Box::leak(Box::new(Witness { _table: Witness::TABLE, had: AtomicU32::new(1), saw: Mutex::new(None) }));
        // SAFETY: an object as Direct3D takes it, with one reference, which goes at the end of this.
        unsafe {
            let own = IUnknown::from_raw(std::ptr::from_ref(witness).cast_mut().cast());
            queue.SetPrivateDataInterface(&GUID::from_u128(0x6b1f_0c52_9d0e_4c1b_8a55_31e0_7a42_9f10), &own).expect("it lies there");
        }
        let saw = || *witness.saw.lock().unwrap();
        assert_eq!((witness.had.load(SeqCst), saw()), (1, None), "the queue has it");
        drop(queue);
        assert_eq!(saw(), Some(true), "whether the lock was held as the queue went");
    }
}

/// How many have it: Windows' own count.
fn had(queue: &Queue) -> u32 {
    let own: IUnknown = queue.cast().expect("what everything is");
    // SAFETY: a live object; what is taken is given back. (One is `own`.)
    unsafe {
        (own.vtable().AddRef)(own.as_raw());
        (own.vtable().Release)(own.as_raw()) - 1
    }
}

/// Somebody kept Direct3D's own object behind our back: the end of the last `Queue` is not the queue's, and that shows.
#[test]
fn a_queue_that_somebody_keeps_is_noticed() {
    let gpu = any();
    let queue = Queue::of_kind(&gpu.device, D3D12_COMMAND_LIST_TYPE_COPY).expect("a queue");
    let kept: ID3D12CommandQueue = (*queue).clone();
    let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(queue)));
    alone(|| drop(kept));
    let why = went.expect_err("nobody noticed");
    assert!(why.downcast_ref::<String>().is_some_and(|why| why.contains("1 still have it")), "{why:?}");
}

/// A swap chain (one without a window) has the queue it is made on, and does not any more when it is gone.
#[test]
fn a_swap_chain_has_its_queue_as_long_as_it_is_there() {
    // (Wine makes none without a window.)
    let Some(gpu) = Gpu::get().filter(|_| !crate::panels::on_wine()) else { return };
    let queue = Queue::of_kind(&gpu.device, D3D12_COMMAND_LIST_TYPE_DIRECT).expect("a queue");
    assert_eq!(had(&queue), 1);
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: 64,
        Height: 64,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..Default::default()
    };
    // SAFETY: plain creations.
    let buffers = unsafe { CreateDXGIFactory2::<IDXGIFactory2>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|factory| factory.CreateSwapChainForComposition(&**queue, &desc, None)) };
    let buffers = buffers.expect("buffers for no window");
    assert!(had(&queue) > 1);
    drop(buffers);
    assert_eq!(had(&queue), 1);
}

fn sources(folder: &Path, into: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(folder).expect("the sources") {
        let path = entry.expect("a file").path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source");
            into.push((path, text));
        }
    }
}

/// A line without its texts and without what is said behind `//`. (One that ends or begins in the middle of a text is taken whole.)
fn code(line: &str) -> String {
    if line.trim_start().starts_with("//") {
        return String::new();
    }
    let line = line.replace(r"\\", "").replace(r#"\""#, "").replace(r#"'"'"#, "");
    if line.matches('"').count() % 2 == 1 {
        return line;
    }
    let code: String = line.split('"').step_by(2).collect();
    code.split("//").next().unwrap_or_default().to_owned()
}

/// What is wrong with a line outside this module: it makes a queue, or it has one of Direct3D's that is not only lent to it (whoever has such a one last
/// would let go of it beside others).
fn wrong(line: &str) -> Option<&'static str> {
    const NAME: &str = "ID3D12CommandQueue";
    let code = &code(line);
    if code.contains("CreateCommandQueue") {
        return Some("makes a queue");
    }
    if code.trim_start().starts_with("use ") && !code.contains("ID3D12CommandQueue as ") {
        return None;
    }
    code.match_indices(NAME)
        .any(|(at, _)| {
            // (`&`, `&'a ` or `&mut `: it is lent.)
            let before = code[..at].trim_end();
            let lent = before.ends_with('&') || before.ends_with("&mut") || before.rsplit_once("&'").is_some_and(|(_, life)| life.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            !lent
        })
        .then_some("has a queue of its own that is no `Queue`")
}

#[test]
fn a_line_that_makes_or_has_a_queue_is_seen() {
    for line in [
        "let queue: ID3D12CommandQueue = device.CreateCommandQueue(&desc)?;",
        "    .CreateCommandQueue::<ID3D12CommandQueue>(&desc)",
        "let queue = ID3D12Device::CreateCommandQueue(&device, &desc)?;",
        "let queue = call!(device, CreateCommandQueue, &desc)?;",
        "let (page, queue) = (\"https://a.b\", device.CreateCommandQueue(&desc)?);",
        r#"let (quote, queue) = ('"', device.CreateCommandQueue(&desc)?);"#,
        r#"    of a text", device.CreateCommandQueue(&desc)?);"#,
        "use windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue as Raw;",
        "    queue: ID3D12CommandQueue,",
        "    _gear: (ID3D12CommandQueue, ID3D12CommandAllocator),",
        "fn new(graphics: ID3D12CommandQueue) -> Self {",
        "let queue = front.cast::<ID3D12CommandQueue>()?;",
        "fn send<'a>(list: &'a List, queue: ID3D12CommandQueue) {",
    ] {
        assert!(wrong(line).is_some(), "{line}");
    }
    for line in [
        "fn send(queue: &ID3D12CommandQueue) {",
        "fn queue(&self) -> Option<&'static ID3D12CommandQueue> {",
        "use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device};",
        "// device.CreateCommandQueue makes one",
        "let one = other(); // not device.CreateCommandQueue(&desc)",
        r#"assert!(seen("device.CreateCommandQueue(&desc)"));"#,
        "    queue: Queue,",
    ] {
        assert_eq!(wrong(line), None, "{line}");
    }
}

/// Nobody makes a queue, or has one, but through [`Queue`]: in the Native's crates and programs, their tests, and the files of the usual engine that this one
/// takes over. (A reference taken from one that is only lent, with no word of its type, is not seen here but where it outlives the `Queue`: [`Held`]'s end.
/// `leonida-native-shader` is left out: its tests, programs of their own, do all they do on a card under one lock, `GPU_TEST_LOCK`.)
#[test]
fn every_queue_is_made_and_let_go_of_here() {
    let (mut all, own) = (Vec::new(), Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the Native"));
    ["apps", "crates", "pack/crates"].iter().for_each(|folder| sources(&own.join(folder), &mut all));
    let whole = all.len();
    all.retain(|(path, _)| !path.starts_with(own.join("pack/crates/leonida-native-shader")));
    assert!(all.len() < whole, "the converter is elsewhere");
    let ours = all.len();
    sources(&Path::new(env!("OUT_DIR")).join("classic"), &mut all);
    assert!(ours > 100 && all.len() > ours, "{ours} files of ours, {} in all", all.len());
    let here = |path: &Path| path.ends_with("render/queues.rs") || path.ends_with("render/queues_tests.rs");
    assert_eq!(all.iter().filter(|(path, _)| here(path)).count(), 2);
    let mut found = Vec::new();
    for (path, text) in all.iter().filter(|(path, _)| !here(path)) {
        let name = path.strip_prefix(own).unwrap_or(path).to_string_lossy().replace('\\', "/");
        found.extend(text.lines().zip(1..).filter_map(|(line, n)| wrong(line).map(|why| format!("{name}:{n} {why}: {}", line.trim()))));
    }
    assert!(found.is_empty(), "outside render/queues.rs:\n{}", found.join("\n"));
}

/// By hand, and never while a game runs or somebody measures: without the lock it loses the card, for everybody who is on it, and the screen goes black for a
/// moment. One thread makes queues, another lets go of them, and nothing else is done. `LEONIDA_NATIVE_QUEUES_BESIDE=1`: without the lock. (RTX 3090, driver
/// 621.40: 2,087 and 2,112 queues in 30 s, and nothing happened. Without the lock it was never run. What was lost, after 19, 350 and 718 queues in 1 to 14 s,
/// were two programs it is made from, which made five kinds of queues, one of them of a high priority, where this one makes three.)
#[test]
#[ignore = "by hand: it may lose the card"]
fn queues_alone() {
    const LASTS: Duration = Duration::from_secs(30);
    let beside = std::env::var_os("LEONIDA_NATIVE_QUEUES_BESIDE").is_some();
    let Some(device) = crate::d3d::tests::open(windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_1) else { return };
    let (device, began, made) = (&device, Instant::now(), &AtomicU64::new(0));
    // SAFETY: a plain question.
    let lost = || unsafe { device.GetDeviceRemovedReason() }.err();
    let (give, take) = std::sync::mpsc::sync_channel::<Queue>(8);
    std::thread::scope(|s| {
        s.spawn(move || {
            let kinds = [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY];
            for kind in kinds.into_iter().cycle().take_while(|_| began.elapsed() < LASTS) {
                let queue = if beside {
                    // SAFETY: a plain creation.
                    unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() }) }.map(Queue::of)
                } else {
                    Queue::of_kind(device, kind)
                };
                let Ok(queue) = queue else { break };
                if lost().is_some() || give.send(queue).is_err() {
                    break;
                }
                made.fetch_add(1, SeqCst);
            }
        });
        s.spawn(move || {
            for queue in take {
                match Arc::try_unwrap(queue.0) {
                    Ok(held) if beside => {
                        let mut held = ManuallyDrop::new(held);
                        // SAFETY: once: what holds it is not dropped.
                        unsafe { ManuallyDrop::drop(&mut held.0) };
                    }
                    held => drop(held),
                }
            }
        });
    });
    let lost = lost();
    println!("{} queues in {:.1} s, {}: the card is {}", made.load(SeqCst), began.elapsed().as_secs_f64(), if beside { "beside each other" } else { "one at a time" }, lost.as_ref().map_or("there".into(), |e| format!("lost: {e}")));
    assert!(beside || lost.is_none(), "one at a time, and the card is lost: {lost:?}");
}
