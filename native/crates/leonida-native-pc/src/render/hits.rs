//! The calls the card makes of what rays have hit ask for no more groups than a card does in time (`docs/PC_RENDER.md`, "Calls made of what rays hit").
//!
//! The engine sends rays, counts how many hit something of each kind of material, and one program ([`WRITES`]) makes calls of that for a few hundred others:
//! along x the groups for the most rays that hit one material, along y the materials. Nothing looks at these numbers after that. A group too many along x
//! looks and stops. One too many along y finds an old entry of its list, and if that material has rays does all of its work once more. So if a number is
//! wrong, for whatever reason, the card can be at it for seconds, and Windows takes it away: the report then names programs that did nothing wrong.
//!
//! So a small program of ours goes behind that one, once for each of its tables, and holds them to limits (`shaders/hits.hlsl`). A call within them stays
//! to the bit. The first cut of a game is told in the log, with the program it was for.
//!
//! **The limits are chosen by time, against numbers that are wrong** ([`ALL`]). A y too large has the card do a material's work again, so each group too many can
//! be a full one, and Windows takes a card away that stands at one piece of work for two seconds. On a card 3.5 times slower than an RTX 3090 a table at its
//! limit of 2^20 groups stays under that up to 545 ns a group (as the RTX 3090 counts). Of the programs with 200 groups or more in a call the dearest took
//! about 153 ns, by the middle one of 70 times: a table takes 0.16 s there by that. By the longest of the 70 it is 632 ns, with the call itself and its wait in
//! it: by that one a table at its limit takes 2.3 s on such a card, over the two seconds. (An order of magnitude: times and counts are from different runs, and 94 of the 318 programs were in the times. Those with fewer groups show more, those
//! with 2,500 and more 5 ns at the most.) It is a limit for a table, not for a frame, which has six or seven runs of that
//! program and up to ten tables. With all ten wrong an RTX 2080 has some 5.6 s of work by these figures: a loss is less likely then, and not ruled out.
//!
//! **An honest frame can be over them in theory, and is cut then too.** It would be in no danger: each ray is counted once, so an honest table has no more full
//! groups than its rays by [`A_GROUP`] and one for each material. All others look and stop: 57,600 x 140 groups are some 40 ms on an RTX 3090, at 5 ns each. But the numbers do
//! not say whether they are honest, and so its light is cut for safety against those that are not. The work of that call's last materials is missing then, in each
//! such frame: whoever stands still sees it for as long as he looks there. The largest call that was seen had 5,487 groups, 179 times less than the limit.
//!
//! Along x a call has what the one material with the most rays needs, along y all materials it is for. With all rays on one material there is room for so many
//! materials (by the size that is drawn, before an upscaler):
//!
//! | | 1920x1080 | 2560x1440 | 3840x2160 |
//! |---|---|---|---|
//! | the rays of the probes (four groups for each) | 30 | 17 | 7 |
//! | a ray for each point | 15 | 8 | 3 |
//!
//! With a fifth of a ray for each point on one material at 1920x1080 there is room for 75.
//!
//! Why no limit by the picture's size: each ray is counted once, so x is at the most the rays of a table by [`A_GROUP`]. How many rays there are hangs on
//! the engine's settings for each kind of light and mirror; at 3840x2160 with a ray for each point it is 259,200 groups. A limit worked out from the size of
//! the moment would have to guess at those settings, and would say nothing of the time the card takes. Nor 65,535: that is the most along an axis Direct3D 12 promises (for more,
//! along x alone, it has a question of its own since lately), and beyond it the runtime hands the numbers to the driver as they are. What the driver does is
//! its own affair. The engine does ask for more in large pictures (112,224 were seen, of another program), and the cards we know do it. That stays as it is.
//!
//! `LEONIDA_NATIVE_HITS_CUT=0`: the calls stay as the engine's program made them.
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

use super::clock;
use super::engine::Pipe;
use super::recorder::Recorder;
use super::records::Says;
use crate::d3d::err;

/// The program that makes the calls, and where its table of views has them. The engine runs it in five of its passes; in one of them it counts two kinds of rays
/// at once, and makes a second table of calls.
const WRITES: u64 = 0x8dd8_d739_047f_e557;
const TABLES: [(u8, u32); 2] = [(1, 4), (1, 6)];
/// Bytes of a call, and the most calls of a table. (363 were seen.)
const CALL: u64 = 32;
const CALLS: u64 = 1024;

/// Rays of a group.
#[cfg(test)]
const A_GROUP: u32 = 32;
/// The most groups along x: twice the rays of a picture of 3840x2160 with one for each point.
const ALONG_X: u32 = 1 << 19;
/// The most along y: materials of one kind that rays hit in a frame. (180 were seen. The engine has 16,385 entries for all kinds together.)
const ALONG_Y: u32 = 1 << 12;
/// The most groups of all calls of a table together, by time: see the module.
const ALL: u32 = 1 << 20;
/// And of one call. (One at its limit leaves the others three times what a whole table had, 19,441: with nothing left for them all would be held to the same
/// share, 2,888 of 363 calls, and honest ones are larger.)
const EACH: u32 = ALL - (1 << 16);

/// Words the card writes.
const SAID: usize = 16;

/// What the report on a lost card says of its count.
const MAY_BE_GONE: &str = " (as far as the card's count can still be read: it may be lost with the card)";

/// Whether the dispatches of a compute program are followed by a cut.
pub(super) fn makes_calls(compute: Option<u64>) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    compute == Some(WRITES) && *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_HITS_CUT"))
}

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hits.dxil"));

/// What was cut first: which call, what it asked for, what it got, how many calls there were, all groups they asked for, and where they lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cut {
    call: u32,
    asked: [u32; 3],
    got: [u32; 3],
    calls: u32,
    all: u32,
    at: u64,
}

/// One table of calls: where the card has it, where the engine has it, and how many there are.
type Calls = (u64, u64, u32);

/// How far the log is with it.
const NOTHING: u8 = 0;
/// The card has counted one; what it was may still be on its way.
const SEEN: u8 = 1;
/// It is told, and the program that the call is for is looked for.
const TOLD: u8 = 2;
const NAMED: u8 = 3;

struct Works {
    signature: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    /// Ordinary memory the card writes, which costs a frame nothing in which all is well.
    said: ID3D12Resource,
    words: usize,
    /// Tables it was recorded for.
    looked_at: AtomicU64,
}

// SAFETY: D3D12's objects are free-threaded; the words are read whole, and the card writes them.
unsafe impl Send for Works {}
// SAFETY: as above.
unsafe impl Sync for Works {}

/// Those of the renderer that was made last, for the report on a lost card.
static LAST: Mutex<Option<Arc<Works>>> = Mutex::new(None);
#[cfg(test)]
thread_local! {
    /// The same of a test's own thread: another test makes a renderer meanwhile.
    static LAST_HERE: std::cell::RefCell<Option<Arc<Works>>> = const { std::cell::RefCell::new(None) };
}

/// For the report on a card that is lost, or that nothing comes back from: for how many tables a cut was recorded, and what was cut, as far as the card had told.
/// (The log's own warning takes two frames more, and such a card has none.) The card's count lies in ordinary memory of the device, and whether that keeps its
/// words when the device is gone is not known. So the report says itself that no cut in it is no proof that there was none.
pub(super) fn told() -> String {
    #[cfg(test)]
    if let Some(works) = LAST_HERE.with_borrow(Option::clone) {
        return works.told();
    }
    LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or_else(String::new, |works| works.told())
}

/// See the module.
#[derive(Default)]
pub(crate) struct Hits {
    works: Option<Arc<Works>>,
    how_far: AtomicU8,
    /// Where the call is that was cut first.
    wanted: AtomicU64,
}

impl Works {
    fn new(device: &ID3D12Device) -> Result<Works, String> {
        // SAFETY: plain creations; a program of ours, whose root signature stands in it; a buffer that stays mapped for as long as it lives.
        unsafe {
            let signature: ID3D12RootSignature = device.CreateRootSignature(0, PROGRAM).map_err(err("the root signature for the calls of rays"))?;
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: PROGRAM.as_ptr().cast(), BytecodeLength: PROGRAM.len() },
                ..Default::default()
            };
            let pipeline = device.CreateComputePipelineState(&desc);
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            let pipeline: ID3D12PipelineState = pipeline.inspect(super::ours::pipeline).map_err(err("the program for the calls of rays"))?;
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            };
            let bytes = 4 * SAID as u64;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut said: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut said).map_err(err("what the card says of its calls"))?;
            let said = said.ok_or("nothing for what the card says of its calls")?;
            super::ours::counted(super::ours::Kind::ReadBack, &said, bytes);
            let mut words = std::ptr::null_mut();
            said.Map(0, None, Some(&mut words)).map_err(err("what the card says of its calls, for the processor"))?;
            std::ptr::write_bytes(words.cast::<u8>(), 0, bytes as usize);
            Ok(Works { signature, pipeline, said, words: words as usize, looked_at: AtomicU64::new(0) })
        }
    }

    fn word(&self, n: usize) -> u32 {
        debug_assert!(n < SAID);
        // SAFETY: a word of the mapping, which lives as long as we do.
        unsafe { (self.words as *const u32).add(n).read_volatile() }
    }

    fn cut(&self) -> Cut {
        let w = |n| self.word(n);
        Cut { call: w(1), asked: [w(2), w(3), w(4)], got: [w(5), w(6), w(7)], calls: w(8), all: w(9), at: u64::from(w(10)) | u64::from(w(11)) << 32 }
    }

    fn told(&self) -> String {
        let (all, cut, first) = (self.looked_at.load(Relaxed), self.word(0), self.cut());
        if (all, cut) == (0, 0) {
            return String::new();
        }
        // (Its words come behind the count: a card that fell in between has told no more than that.)
        let first = if cut != 0 && first.calls != 0 { format!(", first {}", first.held()) } else { String::new() };
        format!("; tables of calls made of what rays hit: {all} recorded, {cut} cut{first}{MAY_BE_GONE}")
    }

    /// Records it for these tables. What was written before has to be waited for already, and what comes next has to wait for it. (They do not wait for each
    /// other: each is held by itself, and which was the first to be cut the card counts.)
    fn records(&self, list: &ID3D12GraphicsCommandList7, tables: &[Calls]) {
        // SAFETY: an open list; objects and memory that live as long as the renderer; the caller's calls.
        unsafe {
            list.SetComputeRootSignature(&self.signature);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootUnorderedAccessView(2, self.said.GetGPUVirtualAddress());
            for &(va, at, count) in tables {
                let constants = [count, ALONG_X, ALONG_Y, EACH, ALL, at as u32, (at >> 32) as u32];
                list.SetComputeRoot32BitConstants(0, constants.len() as u32, constants.as_ptr().cast(), 0);
                list.SetComputeRootUnorderedAccessView(1, va);
                list.Dispatch(1, 1, 1);
            }
        }
    }
}

impl Hits {
    /// (Where it cannot be the calls stay as they are, and the log says why.)
    pub(super) fn new(device: &ID3D12Device) -> Hits {
        let works = Works::new(device).inspect_err(|why| tracing::warn!("PC renderer: the calls made of what rays hit are not looked at: {why}")).ok();
        let works = works.map(Arc::new);
        #[cfg(test)]
        LAST_HERE.set(works.clone());
        LAST.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&works);
        Hits { works, ..Default::default() }
    }

    /// A frame ended: what was cut is told, once.
    pub(super) fn frame(&self) {
        let Some(works) = &self.works else { return };
        match self.how_far.load(Relaxed) {
            NOTHING if works.word(0) != 0 => self.how_far.store(SEEN, Relaxed),
            SEEN => {
                let cut = works.cut();
                self.wanted.store(cut.at + CALL * u64::from(cut.call), Relaxed);
                self.how_far.store(TOLD, Relaxed);
                tracing::warn!("PC renderer: {}", cut.in_words());
            }
            _ => {}
        }
    }

    /// Whether it is still to be told which program the call is for that was cut.
    #[inline]
    pub(super) fn asks(&self) -> bool {
        self.how_far.load(Relaxed) == TOLD
    }

    /// The program `names` is called with the numbers at `address`.
    #[cold]
    pub(super) fn called(&self, address: u64, names: impl FnOnce() -> String) {
        if address == self.wanted.load(Relaxed) && self.how_far.compare_exchange(TOLD, NAMED, Relaxed, Relaxed).is_ok() {
            tracing::warn!("PC renderer: the call that was cut is one of {}", names());
        }
    }

    /// For the log's line; nothing where there was no such table.
    pub(super) fn line(&self) -> String {
        match self.works.as_ref().map_or((0, 0), |w| (w.looked_at.load(Relaxed), w.word(0))) {
            (0, 0) => String::new(),
            (all, cut) => format!("; {all} tables of calls made of what rays hit looked at, {cut} of them cut"),
        }
    }
}

impl Cut {
    fn held(&self) -> String {
        let of = |g: [u32; 3]| format!("{} x {} x {} = {}", g[0], g[1], g[2], g.iter().map(|&n| u128::from(n)).product::<u128>());
        format!("call {} of {} asked for {} groups and gets {}", self.call, self.calls, of(self.asked), of(self.got))
    }

    fn in_words(&self) -> String {
        format!(
            "a call the card makes of what rays hit was held: {}. (All calls of its table, each held by itself: {}{}.) Light may be missing in each such frame. Please \
             send this log: the card might have been lost here, or the limit is too low for this picture (LEONIDA_NATIVE_HITS_CUT)",
            self.held(),
            if self.all == u32::MAX { "more than " } else { "" },
            self.all
        )
    }
}

impl Recorder {
    /// The calls the program right before has made are held to the limits. In its list: its table of views is still what it was.
    ///
    /// It waits for that program. Whoever calls this sees to it that what comes next waits for the tables, if there were any: their number is what it gives.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], behind it.
    pub(super) unsafe fn cut_calls(&mut self, pipe: Pipe) -> u32 {
        let r = self.shared();
        let Some(works) = &r.hits.works else { return 0 };
        let (mut tables, mut n) = ([Calls::default(); TABLES.len()], 0);
        for (which, (param, entry)) in TABLES.into_iter().enumerate() {
            // SAFETY: the caller's.
            let (shown, empty) = unsafe { (self.bytes_said(pipe, param, entry), self.left_empty(pipe, param, entry)) };
            // (Where only one kind is counted the engine leaves the second's place empty. A buffer that is gone is something else.)
            if which != 0 && empty {
                continue;
            }
            let (at, bytes) = shown.unwrap_or_default();
            let (va, count) = (r.space.va(at), bytes / CALL);
            if va == 0 || !(1..=CALLS).contains(&count) || !va.is_multiple_of(4) || !r.space.backed(at, bytes) {
                r.why_of("calls made of what rays hit that are not looked at", || format!("table {which}: {at:#x}, {bytes} bytes"));
                continue;
            }
            tables[n] = (va, at, count as u32);
            n += 1;
        }
        if n != 0 {
            works.looked_at.fetch_add(n as u64, Relaxed);
            self.behind(clock::HITS, "calls made of what rays hit, cut", |list| {
                super::rays::barrier(list);
                works.records(list, &tables[..n]);
            });
        }
        n as u32
    }

    /// Whether the engine left an entry of a table of the last dispatch empty: no view there, one of no elements, or one of nothing.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], behind it.
    unsafe fn left_empty(&mut self, pipe: Pipe, param: u8, entry: u32) -> bool {
        // SAFETY: the caller's; a record the engine wrote.
        unsafe {
            let Some(record) = self.record_of(pipe, param, entry) else { return true };
            match self.shared().views.read(record) {
                Some(Says::Unordered { resource, desc }) => desc.map_or(resource.object == 0, |desc| desc[4] == 0),
                _ => false,
            }
        }
    }
}

#[cfg(test)]
#[path = "hits_tests.rs"]
mod tests;
