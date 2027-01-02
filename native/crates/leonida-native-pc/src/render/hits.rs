//! The calls the card makes of what rays have hit ask for no more groups than a card does in time (`docs/PC_RENDER.md`, "Calls made of what rays hit").
//!
//! The engine sends rays, counts how many hit something of each kind of material, and one program ([`WRITES`]) makes calls of that for a few hundred others:
//! along x the groups for the most rays that hit one material, along y the materials. Nothing looks at these numbers after that. A group too many along x
//! looks and stops. One too many along y finds an old entry of its list, and if that material has rays does all of its work once more. So if a number is
//! wrong, for whatever reason, the card can be at it for seconds, and Windows takes it away: the report then names programs that did nothing wrong.
//!
//! So a small program of ours holds each of its tables to limits before the first call is made (`shaders/hits.hlsl`). A call within them stays to the bit. The
//! first cut of a game is told in the log, with the program it was for.
//!
//! **It asks for no wait of its own where the engine has two.** Behind the program that makes the calls the engine runs one that writes the counts they were made
//! of ([`BESIDE`]), then others that use those, and only then the first call: 3 to 303 pieces of work further on, in three captured frames. So it waits twice
//! itself. What holds the calls goes behind the first of these waits, beside that program, which touches nothing of the calls; the second serves both. The first
//! form had a wait of its own in front, in which the card came to rest seven times a frame: with that wait it took 0.19 to 0.25 ms of a frame of 20 to 25 ms on an
//! RTX 3090 in play. The order is looked at in each frame and never taken for granted: where a wait is missing, or anything else comes there, one of ours is
//! laid, and the line `recorded` says how many there were ([`Recorder::settle_cuts`]).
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
//! **And no call may ask for more than was hit.** The first rule of this one: it must never cut a call the engine's program made of what was hit, at any size of
//! the picture. So it takes only what holds for each such call. The program goes through a count of rays for each of 16,385 materials ([`COUNTS`]); for each that
//! is not nought its call is for one material more, and for as many groups as those rays fill, if no other of that call fills more. So no call is for more
//! materials than have rays, and none asks for more groups along x than the most rays of one material fill. Ours goes through the same counts beside it (`shaders/hits_counted.hlsl`),
//! with the engine's own number for the rays of a group, and each call is held to these two. Which call a material belongs to it does not ask: that would be the
//! engine's program once more, and each slip in it would cut light that is right. Where the counts are not there, or say nothing that can be, the limits by time
//! are all there is. If the counts themselves are wrong these two say nothing, and the limits by time hold as before.
//!
//! What it finds is above all a y that was left from another frame: 2,000 where 180 materials were hit is far within the time of one table, and does each
//! material's work eleven times. All calls of a table together are for exactly the materials that were hit: where that is not so the table is counted, and nothing
//! is cut for it. The card reads 64 KiB more for each table, eight to ten times a frame. (It takes 0.025 ms of a frame of 19.7 ms on an RTX 3090.)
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
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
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
/// And where the same table of views has the rays that hit each material, for either: what the program makes the calls of.
const COUNTS: [(u8, u32); 2] = [(1, 1), (1, 0)];
/// The one of its root constants that says how many rays fill a group. (The first is the number of calls, the third whether it counts two kinds, the fourth the
/// number of materials.)
const RAYS_OF_A_GROUP: usize = 1;
/// The program that comes right behind it in every frame that was seen. It writes the counts the calls were made of, and nothing of the calls themselves.
const BESIDE: u64 = 0xcc6c_9f45_e334_afb7;
/// Bytes of a call, and the most calls of a table. (363 were seen.)
const CALL: u64 = 32;
const CALLS: u64 = 1024;

/// Rays of a group.
#[cfg(test)]
const A_GROUP: u32 = 32;
/// The most groups along x: twice the rays of a picture of 3840x2160 with one for each point.
const ALONG_X: u32 = 1 << 19;
/// The most along y: materials of one kind that rays hit in a frame. (180 were seen. The engine has 16,385 entries for all kinds together, or 16,386.)
const ALONG_Y: u32 = 1 << 12;
/// The most groups of all calls of a table together, by time: see the module.
const ALL: u32 = 1 << 20;
/// And of one call. (One at its limit leaves the others three times what a whole table had, 19,441: with nothing left for them all would be held to the same
/// share, 2,888 of 363 calls, and honest ones are larger.)
const EACH: u32 = ALL - (1 << 16);

/// Words the card writes.
const SAID: usize = 16;
/// The one with how many tables were of other materials than were hit.
const OTHERS: usize = 12;
/// The most materials whose counts are gone through. (The engine has 16,385, and 16,386 where it counts two kinds of rays.)
const MATERIALS_AT_MOST: u64 = 1 << 16;

/// What the report on a lost card says of its count.
const MAY_BE_GONE: &str = " (as far as the card's count can still be read: it may be lost with the card)";

/// Whether the dispatches of a compute program are followed by a cut.
pub(super) fn makes_calls(compute: Option<u64>) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    compute == Some(WRITES) && *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_HITS_CUT"))
}

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hits.dxil"));
const COUNTS_IT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hits_counted.dxil"));

/// What was cut first: which call, what it asked for, what it got, how many calls there were, all groups they asked for, and where they lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cut {
    call: u32,
    asked: [u32; 3],
    got: [u32; 3],
    calls: u32,
    all: u32,
    at: u64,
    /// The materials that were hit, and the most rays of one; `None`: the card was not told what was hit.
    hit: Option<[u32; 2]>,
}

/// One table of calls: where the card has it, where the engine has it, and how many there are.
type Calls = (u64, u64, u32);

/// What a table was made of: where the card has the rays of each material, of how many materials (0: nobody knows), and how many rays fill a group.
///
/// How many materials: as many as that buffer has counts. The engine's program goes by a number of its own. Were that one smaller, the limits here would be looser than
/// they could be; were it read wrong and taken for this, honest calls would be cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Hit {
    va: u64,
    materials: u32,
    group: u32,
}

/// A table that is to be held once the program that made it is waited for ([`Recorder::settle_cuts`]), and which of the notes has what was hit for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Due {
    calls: Calls,
    hit: Hit,
    note: u32,
}

/// Notes there is room for: two numbers each. (Ten tables a frame, and a few frames are under way at the most.)
const NOTES: u32 = 256;
const NOTE: u32 = 8;

/// How far the log is with it.
const NOTHING: u8 = 0;
/// The card has counted one; what it was may still be on its way.
const SEEN: u8 = 1;
/// It is told, and the program that the call is for is looked for.
const TOLD: u8 = 2;
const NAMED: u8 = 3;

struct Works {
    /// What holds the calls, and what counts what was hit.
    holds: (ID3D12RootSignature, ID3D12PipelineState),
    counts: (ID3D12RootSignature, ID3D12PipelineState),
    /// What was hit, for each table of the last frames ([`NOTES`]), and the next place.
    notes: ID3D12Resource,
    next: AtomicU32,
    /// Waits for this that only we asked for.
    alone: AtomicU64,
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
            let made = |code: &'static [u8]| -> Result<(ID3D12RootSignature, ID3D12PipelineState), String> {
                let signature: ID3D12RootSignature = device.CreateRootSignature(0, code).map_err(err("the root signature for the calls of rays"))?;
                let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                };
                let pipeline = device.CreateComputePipelineState(&desc);
                std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
                Ok((signature, pipeline.inspect(super::ours::pipeline).map_err(err("the program for the calls of rays"))?))
            };
            let notes = super::rays::own_buffer(device, u64::from(NOTES * NOTE)).map_err(|e| format!("room for what rays hit: {e:?}"))?;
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
            Ok(Works {
                holds: made(PROGRAM)?,
                counts: made(COUNTS_IT)?,
                notes,
                next: AtomicU32::new(0),
                alone: AtomicU64::new(0),
                said,
                words: words as usize,
                looked_at: AtomicU64::new(0),
            })
        }
    }

    fn word(&self, n: usize) -> u32 {
        debug_assert!(n < SAID);
        // SAFETY: a word of the mapping, which lives as long as we do.
        unsafe { (self.words as *const u32).add(n).read_volatile() }
    }

    fn cut(&self) -> Cut {
        let w = |n| self.word(n);
        Cut { call: w(1), asked: [w(2), w(3), w(4)], got: [w(5), w(6), w(7)], calls: w(8), all: w(9), at: u64::from(w(10)) | u64::from(w(11)) << 32, hit: (w(13) != 0).then(|| [w(14), w(15)]) }
    }

    fn told(&self) -> String {
        let (all, cut, first) = (self.looked_at.load(Relaxed), self.word(0), self.cut());
        if (all, cut) == (0, 0) {
            return String::new();
        }
        // (Its words come behind the count: a card that fell in between has told no more than that.)
        let first = if cut != 0 && first.calls != 0 { format!(", first {}", first.held()) } else { String::new() };
        let others = self.word(OTHERS);
        format!("; tables of calls made of what rays hit: {all} recorded, {cut} cut{first}, {others} of other materials than were hit{MAY_BE_GONE}")
    }

    /// The next place for a note.
    fn place(&self) -> u32 {
        self.next.fetch_add(1, Relaxed) % NOTES
    }

    /// Counts what was hit for the tables where that is known. It may run beside the program that makes their calls, with no wait between: that one reads the
    /// same counts and writes other buffers, and Direct3D 12 asks for a barrier only where one of two pieces of work writes what the other reads or writes.
    /// What comes next has to wait for it.
    fn counts(&self, list: &ID3D12GraphicsCommandList7, tables: &[Due]) {
        // SAFETY: an open list; objects and memory that live as long as the renderer; the caller's counts.
        unsafe {
            list.SetComputeRootSignature(&self.counts.0);
            list.SetPipelineState(&self.counts.1);
            list.SetComputeRootUnorderedAccessView(2, self.notes.GetGPUVirtualAddress());
            for due in tables.iter().filter(|due| due.hit.materials != 0) {
                let constants = [due.hit.materials, due.note * NOTE];
                list.SetComputeRoot32BitConstants(0, constants.len() as u32, constants.as_ptr().cast(), 0);
                list.SetComputeRootShaderResourceView(1, due.hit.va);
                list.Dispatch(1, 1, 1);
            }
        }
    }

    /// Holds these tables. The program that made their calls and [`Self::counts`] have to be waited for already, and what comes next has to wait for this. (They do
    /// not wait for each other: each is held by itself, and which was the first to be cut the card counts.)
    fn records(&self, list: &ID3D12GraphicsCommandList7, tables: &[Due]) {
        // SAFETY: an open list; objects and memory that live as long as the renderer; the caller's calls.
        unsafe {
            list.SetComputeRootSignature(&self.holds.0);
            list.SetPipelineState(&self.holds.1);
            list.SetComputeRootUnorderedAccessView(2, self.said.GetGPUVirtualAddress());
            list.SetComputeRootUnorderedAccessView(3, self.notes.GetGPUVirtualAddress());
            for &Due { calls: (va, at, count), hit, note } in tables {
                let note = if hit.materials == 0 { u32::MAX } else { note * NOTE };
                let constants = [count, ALONG_X, ALONG_Y, EACH, ALL, at as u32, (at >> 32) as u32, note, hit.group];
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
        let Some(w) = &self.works else { return String::new() };
        match (w.looked_at.load(Relaxed), w.word(0), w.word(OTHERS), w.alone.load(Relaxed)) {
            (0, 0, 0, _) => String::new(),
            (all, cut, others, alone) => format!(
                "; {all} tables of calls made of what rays hit looked at, {cut} of them cut, {others} of them of other materials than were hit, with {alone} waits the engine did not ask for"
            ),
        }
    }

    /// A wait went into a list that only this asked for.
    pub(super) fn waited_alone(&self) {
        if let Some(works) = &self.works {
            works.alone.fetch_add(1, Relaxed);
        }
    }
}

impl Cut {
    fn held(&self) -> String {
        let of = |g: [u32; 3]| format!("{} x {} x {} = {}", g[0], g[1], g[2], g.iter().map(|&n| u128::from(n)).product::<u128>());
        format!("call {} of {} asked for {} groups and gets {}", self.call, self.calls, of(self.asked), of(self.got))
    }

    fn in_words(&self) -> String {
        let hit = self.hit.map_or_else(String::new, |[hit, most]| format!(" {hit} materials were hit, the most rays of one {most}."));
        format!(
            "a call the card makes of what rays hit was held: {}. (All calls of its table, each held by itself: {}{}.){hit} Light may be missing in each such frame. Please \
             send this log: the card might have been lost here, or the limit is too low for this picture (LEONIDA_NATIVE_HITS_CUT)",
            self.held(),
            if self.all == u32::MAX { "more than " } else { "" },
            self.all
        )
    }
}

impl Recorder {
    /// The program right before has made calls: which tables of them there are is seen here, for its table of views is still what it was, and what was hit is counted
    /// beside it ([`Works::counts`]). The tables are held as soon as that program is waited for ([`Self::settle_cuts`]).
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], behind it.
    pub(super) unsafe fn note_calls(&mut self, pipe: Pipe) {
        let r = self.shared();
        let Some(works) = &r.hits.works else { return };
        let first = self.due.len();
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
            // SAFETY: the caller's.
            let hit = unsafe { self.what_was_hit(pipe, COUNTS[which]) }.unwrap_or_else(|| {
                r.why("calls made of what rays hit, and what was hit is not known");
                Hit::default()
            });
            r.space.card_writes(at, bytes);
            self.due.push(Due { calls: (va, at, count as u32), hit, note: works.place() });
        }
        let due = self.due[first..].to_vec();
        if due.is_empty() {
            return;
        }
        works.looked_at.fetch_add(due.len() as u64, Relaxed);
        let counted = due.iter().filter(|due| due.hit.materials != 0).count() as u32;
        if counted != 0 {
            self.behind(clock::HITS, "what rays hit, counted", |list| works.counts(list, &due));
        }
        // (For the cards whose lists are cut by their length: no test is red without it.)
        self.units += super::recorder::DRAW * counted;
        self.tracker.memory_for_us();
    }

    /// The tables that are due are held, in front of whatever is recorded next, and behind the wait [`Self::note_calls`] asked for. In every frame that was seen
    /// the engine has one there itself, for its next program writes the counts the last one read. That is not taken for granted: where it asks for none, or
    /// where anything but that program comes next, the wait is ours, and the log counts it ([`Hits::waited_alone`]).
    ///
    /// `beside`: what comes next is [`BESIDE`], which touches none of what this reads and writes. So the two may run side by side, and what comes behind them
    /// waits for both.
    pub(super) fn settle_cuts(&mut self, beside: bool) {
        if self.due.is_empty() {
            return;
        }
        let r = self.shared();
        let due = std::mem::take(&mut self.due);
        let Some(works) = &r.hits.works else { return };
        self.rest();
        self.emit_here();
        self.units += super::recorder::DRAW * due.len() as u32;
        self.behind(clock::HITS, "calls made of what rays hit, counted or held", |list| works.records(list, &due));
        if beside {
            self.held_beside = true;
        } else {
            self.tracker.memory_for_us();
        }
        self.worked = true;
    }

    /// What was held beside the engine's last program has to be waited for by all that comes now.
    #[inline]
    pub(super) fn settle_beside(&mut self) {
        if std::mem::take(&mut self.held_beside) {
            self.tracker.memory_for_us();
        }
    }

    /// Whether the engine's next dispatch may run beside what holds the calls.
    pub(super) fn runs_beside(&self, indirect: bool) -> bool {
        !indirect && self.hashes()[0] == Some(BESIDE)
    }

    /// The rays of each material that the last dispatch made calls of. They are still what it read: nothing was recorded since. `None`: nobody knows them, and
    /// then the calls are held to the limits by time alone.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], behind it.
    unsafe fn what_was_hit(&mut self, pipe: Pipe, (param, entry): (u8, u32)) -> Option<Hit> {
        let r = self.shared();
        // SAFETY: the caller's.
        let (at, bytes) = unsafe { self.bytes_said(pipe, param, entry) }?;
        let (va, materials) = (r.space.va(at), bytes / 4);
        let there = va != 0 && (1..=MATERIALS_AT_MOST).contains(&materials) && va.is_multiple_of(4) && r.space.backed(at, bytes);
        // SAFETY: the engine's root constants, in its context.
        there.then(|| Hit { va, materials: materials as u32, group: unsafe { self.constant(pipe, RAYS_OF_A_GROUP) } })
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
