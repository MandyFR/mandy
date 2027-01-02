//! The driver's new versions of programs are taken in beside the frame (`docs/PC_RENDER.md`, "New versions").
//!
//! For minutes after pipelines were made the driver compiles their programs again behind the game, better fitted to how they are used. A new version only
//! counts from the next time on that a list has the pipeline set, and whoever sets it then does the rest of the work: in a drive on an RTX 4070 Laptop 353
//! such calls took 2.6 ms each on average and 10.9 at the most, within forty seconds, on the threads that record a frame. One job had twelve of them one
//! behind the other, 37.6 ms, and the frame waited for it.
//!
//! So while the driver is at it a thread of ours sets every pipeline that was drawn with lately, again and again, in a list nobody runs. What is new it
//! meets first nearly always, for it comes round every few milliseconds and a frame takes thirty. It never is the first to set a pipeline at all
//! ([`super::pipelines::Made::set`] says why that is done alone).
//!
//! That first time is another piece of work the driver leaves to whoever does it: 147 of the calls in that drive, 305 ms. Whoever made the pipeline does it
//! now, before anybody else has it. That holds for every card.
//!
//! `LEONIDA_NATIVE_TAKEN_IN=0`: whoever draws does both, as it was. Nothing of this is done while lists are looked into ([`looked_into`]).
//!
//! To tell the driver that it has measured enough (`LEONIDA_NATIVE_RENDER_LEARN=enough`, [`super::driver`]) leaves as many such calls: 324 and 902 ms against 343 and
//! 883 in two drives with every call timed. Nothing here depends on that word.
//!
//! Whoever draws looks at the processor's clock before and after, so that the log says how many were left for him, and a long frame's line that it was this.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::slow::{self, On};

const SWITCH: &str = "LEONIDA_NATIVE_TAKEN_IN";
/// The driver is at it if its threads worked for so many milliseconds a second lately.
const AT_IT: f64 = 2.0;
/// And so long after that: how much they work is known every five seconds.
const AFTER: Duration = Duration::from_secs(6);
/// Which pipelines there are to set is asked again after so long.
const ASKED: Duration = Duration::from_secs(1);
/// Between two rounds, at the least and by what the last one took.
const REST: Duration = Duration::from_millis(2);
const RESTS: u32 = 4;
/// Whoever sets one for longer than this took something in. (Usually it is a fraction of a microsecond.)
const LONG: Duration = Duration::from_micros(500);

pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on(SWITCH))
}

/// Whether somebody looks into what lists do: one that is written down or timed, or a runtime that keeps their commands. What is set here would be among it.
pub(super) fn looked_into() -> bool {
    super::listing::on() || super::clock::running().is_some() || super::crash::on()
}

/// How many were taken in, for how long in all, and the longest (microseconds).
struct Count([AtomicU64; 3]);

impl Count {
    const fn new() -> Count {
        Count([const { AtomicU64::new(0) }; 3])
    }

    fn one(&self, took: Duration) {
        let us = took.as_micros() as u64;
        self.0[0].fetch_add(1, Relaxed);
        self.0[1].fetch_add(us, Relaxed);
        self.0[2].fetch_max(us, Relaxed);
    }

    /// Since the last time.
    fn take(&self) -> Option<String> {
        let [n, all, longest] = self.0.each_ref().map(|n| n.swap(0, Relaxed));
        let ms = |us: u64| us as f64 / 1000.0;
        (n > 0).then(|| format!("{n}, {:.1} ms in all, the longest {:.1}", ms(all), ms(longest)))
    }
}

static BESIDE: Count = Count::new();
static FIRST: Count = Count::new();
static BY_DRAWS: Count = Count::new();

/// A pipeline's state, and its root signature where it is a compute program's.
pub(crate) type InUse = (ID3D12PipelineState, Option<ID3D12RootSignature>);

/// A call the card would read its numbers of, as the engine's are: three noughts. And heaps, for a signature that opens both has to find some.
struct Calls {
    signature: ID3D12CommandSignature,
    noughts: ID3D12Resource,
    heaps: [Option<ID3D12DescriptorHeap>; 2],
}

/// Whether each compute program is called too, not only set (`LEONIDA_NATIVE_TAKEN_IN_CALLS`: `1`, or `noughts`).
fn calls_too() -> bool {
    how() != 0
}

/// Nought: no calls. 1: with nothing set but the program. 2: with what the last call of whoever draws had set ([`Said`]).
fn how() -> u8 {
    static HOW: OnceLock<u8> = OnceLock::new();
    *HOW.get_or_init(|| match std::env::var("LEONIDA_NATIVE_TAKEN_IN_CALLS").as_deref().map(str::trim) {
        Ok("noughts") => 1,
        Ok("1") => 2,
        _ => 0,
    })
}

/// What a real call had set.
pub(super) struct Said {
    at: Instant,
    heaps: [Option<ID3D12DescriptorHeap>; 2],
    signature: usize,
    /// Which parameters, of which kind (constants, a shader's, unordered, a table: the recorder's order) and where.
    sets: (u64, [u8; 64], [u64; 64]),
    /// The root constants: at which parameter and how many, and the words.
    words: ([(u32, u32); 2], [[u32; 64]; 2]),
}

static SAID: std::sync::Mutex<std::collections::BTreeMap<usize, std::sync::Arc<Said>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

#[inline]
pub(super) fn says_too() -> bool {
    how() == 2
}

/// A pipeline was called with these. (Not those of the thread beside, and each twice a second at the most.)
pub(super) fn said(state: usize, what: impl FnOnce() -> Said) {
    if std::thread::current().name() == Some("pc-noted") {
        return;
    }
    let mut all = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if all.get(&state).is_none_or(|s| s.at.elapsed() >= Duration::from_millis(500)) {
        all.insert(state, std::sync::Arc::new(what()));
    }
}

impl Said {
    pub(super) fn new(heaps: [Option<ID3D12DescriptorHeap>; 2], signature: usize, sets: (u64, [u8; 64], [u64; 64]), words: ([(u32, u32); 2], [[u32; 64]; 2])) -> Said {
        Said { at: Instant::now(), heaps, signature, sets, words }
    }

    /// The one of a pipeline with this root signature, if it is of these last two seconds: what it names is there still.
    fn of(state: &ID3D12PipelineState, root: &ID3D12RootSignature) -> Option<std::sync::Arc<Said>> {
        use windows::core::Interface;
        let said = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&(state.as_raw() as usize)).cloned()?;
        (said.signature == root.as_raw() as usize && said.at.elapsed() < Duration::from_secs(2)).then_some(said)
    }

    /// # Safety
    /// The list records, and has the root signature these were set for.
    unsafe fn set(&self, list: &ID3D12GraphicsCommandList) {
        let (valid, kinds, values) = &self.sets;
        for param in (0..64u32).filter(|p| valid & 1 << p != 0) {
            let value = values[param as usize];
            // SAFETY: as they were set for the card.
            unsafe {
                match kinds[param as usize] {
                    0 => list.SetComputeRootConstantBufferView(param, value),
                    1 => list.SetComputeRootShaderResourceView(param, value),
                    2 => list.SetComputeRootUnorderedAccessView(param, value),
                    _ => list.SetComputeRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: value }),
                }
            }
        }
        for (&(param, n), words) in self.words.0.iter().zip(&self.words.1) {
            // (Those behind a view are among the above.)
            if n != 0 && param < 64 && valid & 1 << param == 0 {
                // SAFETY: as above; `n` of the words are there.
                unsafe { list.SetComputeRoot32BitConstants(param, n, words.as_ptr().cast(), 0) };
            }
        }
    }
}

impl Calls {
    fn new(device: &ID3D12Device) -> windows::core::Result<Calls> {
        let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
        let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
        let of = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
        let bytes = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 256,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let (mut signature, mut noughts) = (None::<ID3D12CommandSignature>, None::<ID3D12Resource>);
        // SAFETY: plain creations. (Memory that is made so is nought.)
        unsafe {
            device.CreateCommandSignature(&desc, None, &mut signature)?;
            device.CreateCommittedResource(&of, D3D12_HEAP_FLAG_NONE, &bytes, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut noughts)?;
            let heap = |kind| device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 64, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 });
            let heaps = [Some(heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)?), Some(heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)?)];
            let nothing = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
            Ok(Calls { signature: signature.ok_or_else(nothing)?, noughts: noughts.ok_or_else(nothing)?, heaps })
        }
    }
}

/// A list that is never run.
pub(super) struct Lane {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    calls: Option<Calls>,
}

impl Lane {
    pub(super) fn new(device: &ID3D12Device) -> windows::core::Result<Lane> {
        // SAFETY: plain calls; the list is closed as [`Self::round`] finds it.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            super::ours::recording(&allocator, &list);
            list.Close()?;
            Ok(Lane { allocator, list, calls: None })
        }
    }

    /// Sets one that nobody else has yet.
    pub(super) fn first(&self, state: &ID3D12PipelineState) -> windows::core::Result<Duration> {
        self.round(&[(state.clone(), None)], &mut |took| FIRST.one(took))
    }

    /// Sets each of them once. `long` hears of those that took long.
    fn round(&self, states: &[InUse], long: &mut dyn FnMut(Duration)) -> windows::core::Result<Duration> {
        // SAFETY: a list of our own that the card never gets, so it is through with it; the states live meanwhile.
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            if let Some(calls) = &self.calls {
                self.list.SetDescriptorHeaps(&calls.heaps);
            }
            let began = Instant::now();
            let (mut last, mut heaps) = (began, [None; 2]);
            for (state, root) in states {
                self.list.SetPipelineState(state);
                if let (Some(calls), Some(root)) = (&self.calls, root) {
                    let said = says_too().then(|| Said::of(state, root));
                    if matches!(said, Some(None)) {
                        continue;
                    }
                    if let Some(Some(said)) = &said {
                        // (Before the signature, which opens them.)
                        let now = said.heaps.each_ref().map(|h| h.as_ref().map(windows::core::Interface::as_raw));
                        if std::mem::replace(&mut heaps, now) != now {
                            self.list.SetDescriptorHeaps(&said.heaps);
                        }
                    }
                    self.list.SetComputeRootSignature(root);
                    if let Some(Some(said)) = &said {
                        said.set(&self.list);
                    }
                    self.list.ExecuteIndirect(&calls.signature, 1, &calls.noughts, 0, None, 0);
                }
                let now = Instant::now();
                let took = now.saturating_duration_since(std::mem::replace(&mut last, now));
                if took >= LONG {
                    long(took);
                }
            }
            self.list.Close()?;
            Ok(began.elapsed())
        }
    }
}

/// Only what was in use the last time, too, is called: two threads that had a new state set at once have brought NVIDIA's driver down, and nobody knows that of
/// its first call. What is not stays to be set alone.
fn not_new(now: &mut [InUse], before: &[InUse]) {
    let known: std::collections::HashSet<*mut std::ffi::c_void> = before.iter().map(|(state, _)| windows::core::Interface::as_raw(state)).collect();
    for (state, root) in now {
        if !known.contains(&windows::core::Interface::as_raw(state)) {
            *root = None;
        }
    }
}

/// The thread's work. `in_use`: the pipelines drawn with lately.
pub(super) fn work(device: &ID3D12Device, in_use: &dyn Fn() -> Vec<InUse>) {
    clock_runs();
    if !on() {
        return;
    }
    let mut lane = match Lane::new(device) {
        Ok(lane) => lane,
        Err(e) => return tracing::warn!("PC renderer: the driver's new versions are taken in by whoever draws: {e}"),
    };
    if calls_too() {
        lane.calls = Calls::new(device).inspect_err(|e| tracing::warn!("PC renderer: no calls beside the frame: {e}")).ok();
    }
    tracing::info!("PC renderer: the driver's new versions of programs are taken in beside the frame ({SWITCH}), each compute program {}", if says_too() && lane.calls.is_some() { "called too, with what the last call had set" } else if lane.calls.is_some() { "called too" } else { "set" });
    let (mut states, mut asked, mut at_it) = (Vec::<InUse>::new(), None::<Instant>, None::<Instant>);
    loop {
        if super::driver::lately() >= AT_IT {
            at_it = Some(Instant::now());
        }
        if at_it.is_none_or(|at| at.elapsed() >= AFTER) || looked_into() || !super::frames::world_drawn() {
            (states, asked) = (Vec::new(), None);
            std::thread::sleep(ASKED / 4);
            continue;
        }
        if asked.is_none_or(|at| at.elapsed() >= ASKED) {
            let mut now = in_use();
            not_new(&mut now, &states);
            (states, asked) = (now, Some(Instant::now()));
        }
        match lane.round(&states, &mut |took| BESIDE.one(took)) {
            Ok(took) => std::thread::sleep((took * RESTS).max(REST)),
            Err(e) => return tracing::warn!("PC renderer: the driver's new versions are taken in by whoever draws from here on: {e}"),
        }
    }
}

// ---- Whoever draws -------------------------------------------------------------------------------------------------------------------------

/// Ticks of the processor's clock in [`LONG`] (nought: not known yet).
static TICKS: AtomicU64 = AtomicU64::new(0);

fn clock() -> u64 {
    // SAFETY: every processor of this kind has it.
    unsafe { std::arch::x86_64::_rdtsc() }
}

fn clock_runs() {
    let (at, from) = (Instant::now(), clock());
    std::thread::sleep(Duration::from_millis(20));
    let ticks = (clock() - from) as f64 / at.elapsed().as_secs_f64();
    TICKS.store((ticks * LONG.as_secs_f64()) as u64, Relaxed);
}

/// A draw is about to set its pipeline.
#[inline]
pub(super) fn begins() -> u64 {
    clock()
}

/// It has. `told`: somebody else notes how long that took.
#[inline]
pub(super) fn is_over(began: u64, told: bool) {
    let (gone, long) = (clock().saturating_sub(began), TICKS.load(Relaxed));
    if long != 0 && gone >= long {
        took_in(gone as f64 / long as f64, told);
    }
}

/// A call whose numbers the card reads is over. Shorter than this (a sixteenth of [`LONG`]) it is a usual one.
static CALLED: Count = Count::new();
/// Whose calls took long since the last line: how many, their time and the longest.
static BY_NAME: std::sync::Mutex<std::collections::BTreeMap<String, (u32, Duration, Duration)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

#[inline]
pub(super) fn called(began: u64, name: &dyn Fn() -> String) {
    let (gone, long) = (clock().saturating_sub(began), TICKS.load(Relaxed));
    if long != 0 && gone >= long / 16 {
        called_long(gone as f64 / long as f64, name);
    }
}

#[cold]
fn called_long(times: f64, name: &dyn Fn() -> String) {
    let took = LONG.mul_f64(times);
    CALLED.one(took);
    // (By name from four times that on: a name is a few words to write.)
    if took >= LONG / 4 {
        let mut by = BY_NAME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (n, all, longest) = by.entry(format!("{}{}", name(), if std::thread::current().name() == Some("pc-noted") { " (beside)" } else { "" })).or_default();
        (*n, *all, *longest) = (*n + 1, *all + took, took.max(*longest));
    }
    if let Some(began) = Instant::now().checked_sub(took) {
        slow::spent(On::Driver, began);
    }
}

#[cold]
fn took_in(times: f64, told: bool) {
    let took = LONG.mul_f64(times);
    BY_DRAWS.one(took);
    if !told && let Some(began) = Instant::now().checked_sub(took) {
        slow::spent(On::Driver, began);
    }
}

/// The sixteen that took the most, in words.
fn by_name() -> String {
    let mut all: Vec<_> = std::mem::take(&mut *BY_NAME.lock().unwrap_or_else(std::sync::PoisonError::into_inner)).into_iter().collect();
    all.sort_by_key(|(_, (_, took, _))| std::cmp::Reverse(*took));
    let each: Vec<String> = all.iter().take(16).map(|(name, (n, took, longest))| format!("{name} {n}x {:.2} ms (longest {:.2})", took.as_secs_f64() * 1e3, longest.as_secs_f64() * 1e3)).collect();
    if each.is_empty() { String::new() } else { format!("; over {:?}, {} programs: {}", LONG / 4, all.len(), each.join(", ")) }
}

/// What was taken in since the last line, for the log.
pub(crate) fn line() -> Option<String> {
    let all = [&BESIDE, &FIRST, &BY_DRAWS, &CALLED].map(Count::take);
    all.iter().any(Option::is_some).then(|| {
        let [beside, first, by_draws, called] = all.map(|count| count.unwrap_or_else(|| "none".to_owned()));
        format!("PC renderer: the driver's work left to who sets a pipeline, calls over {LONG:?}: of new versions beside the frame {beside}; of new pipelines by who made them {first}; by whoever drew {by_draws}; calls the card reads the numbers of, over {:?}: {called}{}", LONG / 16, by_name())
    })
}

/// So many rounds over these, while `others` do something on another thread. How long they took.
#[cfg(test)]
pub(super) fn rounds(device: &ID3D12Device, states: &[ID3D12PipelineState], n: u32, others: impl FnOnce() + Send) -> Duration {
    let lane = Lane::new(device).expect("a list");
    std::thread::scope(|s| {
        s.spawn(others);
        let states: Vec<InUse> = states.iter().map(|s| (s.clone(), None)).collect();
        (0..n).map(|_| lane.round(&states, &mut |_| ()).expect("a round")).sum()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_took_long_is_counted_once() {
        let count = Count::new();
        assert_eq!(count.take(), None);
        [700, 2_600, 1_000].into_iter().for_each(|us| count.one(Duration::from_micros(us)));
        assert_eq!(count.take().as_deref(), Some("3, 4.3 ms in all, the longest 2.6"));
        assert_eq!(count.take(), None);
    }

    /// Programs of some size, each other than the rest. The first set of one's state is the long one, and whoever made it has done it: the next takes next to
    /// nothing. Another thread records meanwhile, as in the game: its own sets, of states there long before, are not held up by it.
    #[test]
    fn the_first_set_is_the_makers_and_holds_nobody_up() {
        use super::super::{ahead::tests::memory, barriers_cost::signature, pipelines::tests::compiled, testgpu::Gpu};
        /// What of a program is there at all depends on all of it.
        fn program(n: u32) -> String {
            let steps: String = (0..1500).map(|i| format!("x = x * {}u + (y >> {}); y ^= x * {}u;\n", 3 + 2 * (i * 7 + n * 131), 1 + (i + n) % 13, 5 + 2 * (i * 11 + n * 257))).collect();
            format!("RWStructuredBuffer<uint> o : register(u0); [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) {{ uint x = i.x + o[i.y & 63], y = i.y; {steps} o[i.x & 4095] = x ^ y; }}")
        }
        const NEW: u32 = 48;
        // (What others take in memory would be among it.)
        if !crate::engine::mapped::alone() {
            return;
        }
        let Some(gpu) = Gpu::alone() else { return };
        let root = signature(&gpu.device);
        let all: Vec<_> = (0..=NEW).collect();
        let codes: Vec<Option<Vec<u8>>> = std::thread::scope(|s| {
            let some: Vec<_> = all.chunks(8).map(|some| s.spawn(move || some.iter().map(|&n| compiled("cs_6_6", &program(n))).collect::<Vec<_>>())).collect();
            some.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        let made = |n: u32| -> Option<ID3D12PipelineState> {
            let code = codes[n as usize].as_ref()?;
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            // SAFETY: a description whose parts live through the call, and its own reference given back behind it.
            unsafe {
                let state = gpu.device.CreateComputePipelineState(&desc).expect("a state");
                std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
                Some(state)
            }
        };
        let Some(old) = made(NEW) else { return };
        let new: Vec<_> = (0..NEW).map(|n| made(n).unwrap()).collect();
        let (makers, draws) = (Lane::new(&gpu.device).unwrap(), Lane::new(&gpu.device).unwrap());
        draws.first(&old).unwrap();
        makers.first(&old).unwrap();
        let old = vec![old; 64];
        let over = std::sync::atomic::AtomicBool::new(false);
        // The longest round of 64 sets of the other thread's while nobody else is at it, and while the new ones are set.
        let longest = |while_: &dyn Fn()| {
            over.store(false, Relaxed);
            std::thread::scope(|s| {
                let (draws, old, over) = (&draws, &old, &over);
                let other = s.spawn(move || {
                    let mut most = Duration::ZERO;
                    while !over.load(Relaxed) {
                        most = most.max(draws.round(old, &mut |_| ()).unwrap());
                    }
                    most
                });
                while_();
                over.store(true, Relaxed);
                other.join().unwrap()
            })
        };
        let alone = longest(&|| std::thread::sleep(Duration::from_millis(20)));
        let firsts = std::cell::RefCell::new(Vec::new());
        // (What the driver's own threads still do behind the making is not the first sets'.)
        let quiet = || {
            let mut last = memory(&gpu.device);
            for _ in 0..40 {
                std::thread::sleep(Duration::from_millis(250));
                let now = memory(&gpu.device);
                if (now.0 - std::mem::replace(&mut last, now).0).abs() < 0.1 {
                    break;
                }
            }
            last
        };
        let (ours, cards) = quiet();
        let beside = longest(&|| new.iter().for_each(|state| firsts.borrow_mut().push(makers.first(state).unwrap())));
        let (ours_now, cards_now) = quiet();
        let again: Vec<_> = new.iter().map(|state| makers.first(state).unwrap()).collect();
        let sum = |of: &[Duration]| of.iter().sum::<Duration>();
        let firsts = firsts.into_inner();
        println!(
            "{NEW} first sets of programs of {} KiB: {:?} in all, the longest {:?}; the same again: {:?}; another thread's 64 sets: {alone:?} at the most alone, {beside:?} beside them; memory: {:+.1} MiB, {:+.1} on the card",
            codes[0].as_ref().unwrap().len() >> 10,
            sum(&firsts),
            firsts.iter().max().unwrap(),
            sum(&again),
            ours_now - ours,
            cards_now - cards
        );
        // (That a later one is no longer than the first holds for any card; how long the first is, is the driver's affair.)
        assert!(sum(&again) <= sum(&firsts) + Duration::from_millis(1));
    }

    #[test]
    fn a_draw_that_takes_long_is_known_by_the_clock() {
        clock_runs();
        let of_driver = || slow::sums()[On::Driver as usize];
        let (before, began) = (of_driver(), begins());
        std::thread::sleep(4 * LONG);
        is_over(began, false);
        assert!(of_driver() - before >= 3 * LONG.as_nanos() as u64);
        let times = 1_000_000u32;
        let at = Instant::now();
        (0..times).for_each(|_| is_over(begins(), false));
        println!("a draw's look at the clock: {:.1} ns", at.elapsed().as_nanos() as f64 / f64::from(times));
    }
}
