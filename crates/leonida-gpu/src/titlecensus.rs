//! `LEONIDA_TITLE_REBAR_CENSUS=1` (diagnostics builds): what the layer still
//! does, each frame, for the title's write-combined heap. Counters only;
//! nothing changes how the heap is handled.
//!
//! It answers the questions a later stage of `LEONIDA_TITLE_REBAR` (the heap
//! as card memory the CPU maps) must have answered first: what the write
//! watch still asks there, what is copied, read and written there and by
//! whom, which plan its buffers' copies take, and whether the card refuses
//! copies. The heap's live and peak bytes, the card's memory, readback
//! objects, buffer-object uploads and open locks already have lines of their
//! own (`crate::hostmem`, `crate::host`, `crate::copyback`, `crate::bufobj`).
//!
//! Further counters, each for a question of that later stage:
//!
//! - buffer creations that allocate, by the kind predicted at the allocation,
//!   and how many were registered as predicted ([`creation`]);
//! - texture reads of the heap, by reader ([`texture_read`]);
//! - the textures uploaded at events, by shape ([`upload`]);
//! - taken buffers: uses by lists under an open write lock, write locks
//!   opened while work using the buffer had not finished on the card, and
//!   lock-close uploads by ring members and others ([`taken_used`],
//!   [`taken_lock_opened`], [`taken_lock_closed`]);
//! - texture events at an address whose previous upload's submission had
//!   not finished on the card ([`texture_event`]);
//! - the release path, since the start: the frees of a buffer's memory
//!   inside its release, and what the heap's free function returns
//!   ([`release_began`], [`release_ended`], [`heap_freed`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The counters, in report order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum K {
    WatchAsks,
    WatchPages,
    WatchUs,
    TitleCopies,
    TitleCopyBytes,
    KernelWrites,
    KernelWriteBytes,
    WriteLocks,
    WriteLockBytes,
    ReadLocks,
    ReadLockBytes,
    MadeUploaded,
    MadeUploadedBytes,
    MadeOwned,
    MadeOwnedBytes,
    MadeFed,
    MadeFedBytes,
    MadeMirrored,
    MadeMirroredBytes,
    RefusedNotReady,
    RefusedPcMemory,
    RefusedBudget,
    RefusedMost,
    RefusedNotMade,
    TakenUsedOpen,
    TakenLockInFlight,
    TakenLockRecent,
    TakenCloseRing,
    TakenCloseRingBytes,
    TakenCloseOther,
    TakenCloseOtherBytes,
    TexRace,
    TexRaceBytes,
}

const KINDS: usize = K::TexRaceBytes as usize + 1;
/// Read sites kept apart; reads from more places count as [`OTHER`].
pub(crate) const SITES_MOST: usize = 32;
/// The site the reads past [`SITES_MOST`] places are kept under.
pub(crate) const OTHER: &str = "other places";

/// Whether `value` turns the census on: `1` or `on`, spaces and case ignored.
pub(crate) fn parse(value: Option<&str>) -> bool {
    matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("1" | "on"))
}

/// `LEONIDA_TITLE_REBAR_CENSUS`, read once.
#[cfg(feature = "diagnostics")]
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| parse(std::env::var("LEONIDA_TITLE_REBAR_CENSUS").ok().as_deref()))
}

/// Counters and the layer's reads of the heap by call site.
pub(crate) struct Census {
    counts: [AtomicU64; KINDS],
    sites: Mutex<Vec<Site>>,
    /// By predicted kind: creations, bytes, creations registered as predicted.
    created: [[AtomicU64; 3]; crate::wcheap::KINDS],
    /// Creations not registered as predicted: with no resource registered, with one of another kind.
    not_agreed: [AtomicU64; 2],
    /// By reader: texture reads of the heap, their bytes.
    tex: [[AtomicU64; 2]; TEX_READERS],
    /// By shape: textures uploaded at events, their tiled bytes, their uploaded bytes.
    shapes: Mutex<Vec<(UploadShape, [u64; 3])>>,
}

/// The shape of a texture uploaded at an event: the host copy's format number,
/// the console swizzle mode's number, the dimension, the element's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UploadShape {
    pub(crate) format: i32,
    pub(crate) swizzle: u32,
    pub(crate) dimension: &'static str,
    pub(crate) element_bytes: u32,
}

/// Shapes kept apart; uploads of more shapes are not kept.
pub(crate) const SHAPES_MOST: usize = 32;

/// Who reads texture memory of the heap for detiling or hashing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum TexReader {
    /// The layer's texture thread, for a placed view.
    Thread = 0,
    /// A drain that reached a placed view's upload first.
    Drain,
    /// An Unmap of the title's after a write.
    Unmap,
    /// A lock of the title's that wrote a texture the host writes.
    Lock,
    /// The video write-back.
    Video,
    /// A host copy made after an event said the memory written.
    Made,
    /// The check's hash.
    Check,
}

/// How many [`TexReader`]s there are.
pub(crate) const TEX_READERS: usize = TexReader::Check as usize + 1;

/// Of the runs (offset, length) from `address`, those `inside` holds whole: how many and their bytes.
pub(crate) fn runs_in(address: usize, runs: &[(u64, u64)], inside: impl Fn(usize, usize) -> bool) -> (u64, u64) {
    runs.iter()
        .filter(|&&(at, len)| inside(address + at as usize, len as usize))
        .fold((0, 0), |(n, bytes), &(_, len)| (n + 1, bytes + len))
}

/// What the later counters hold, taken ([`Census::take_more`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct More {
    /// By predicted kind: creations, bytes, creations registered as predicted.
    pub(crate) created: [[u64; 3]; crate::wcheap::KINDS],
    /// Not agreed: no resource was registered inside the creation; one was, as another kind.
    pub(crate) no_resource: u64,
    pub(crate) other_kind: u64,
    /// By reader ([`TexReader`]): texture reads of the heap, their bytes.
    pub(crate) tex: [[u64; 2]; TEX_READERS],
    /// By shape, most tiled bytes first: uploads at events, tiled bytes, uploaded bytes.
    pub(crate) shapes: Vec<(UploadShape, [u64; 3])>,
}

impl Census {
    pub(crate) const fn new() -> Self {
        Self {
            counts: [const { AtomicU64::new(0) }; KINDS],
            sites: Mutex::new(Vec::new()),
            created: [const { [const { AtomicU64::new(0) }; 3] }; crate::wcheap::KINDS],
            not_agreed: [const { AtomicU64::new(0) }; 2],
            tex: [const { [const { AtomicU64::new(0) }; 2] }; TEX_READERS],
            shapes: Mutex::new(Vec::new()),
        }
    }

    /// An upload of `shape`: `tiled` bytes of title memory, `uploaded` bytes of footprints.
    pub(crate) fn upload(&self, shape: UploadShape, tiled: u64, uploaded: u64) {
        let mut shapes = self.shapes.lock().unwrap_or_else(|e| e.into_inner());
        let at = match shapes.iter().position(|(s, _)| *s == shape) {
            Some(at) => at,
            None if shapes.len() < SHAPES_MOST => {
                shapes.push((shape, [0; 3]));
                shapes.len() - 1
            }
            None => return,
        };
        shapes[at].1[0] += 1;
        shapes[at].1[1] += tiled;
        shapes[at].1[2] += uploaded;
    }

    /// `reader` made `reads` reads of texture memory of the heap, of `bytes` in all.
    pub(crate) fn texture_read(&self, reader: TexReader, reads: u64, bytes: u64) {
        self.tex[reader as usize][0].fetch_add(reads, Relaxed);
        self.tex[reader as usize][1].fetch_add(bytes, Relaxed);
    }

    /// A creation predicted `predicted` allocated `bytes`; `made`: what was
    /// registered for it; `registered`: a resource was registered inside it.
    pub(crate) fn creation(&self, predicted: crate::wcheap::Kind, made: crate::wcheap::Kind, bytes: usize, registered: bool) {
        let c = &self.created[predicted as usize];
        c[0].fetch_add(1, Relaxed);
        c[1].fetch_add(bytes as u64, Relaxed);
        if predicted == made {
            c[2].fetch_add(1, Relaxed);
        } else {
            self.not_agreed[usize::from(registered)].fetch_add(1, Relaxed);
        }
    }

    /// The later counters since the last take.
    pub(crate) fn take_more(&self) -> More {
        More {
            created: std::array::from_fn(|k| std::array::from_fn(|i| self.created[k][i].swap(0, Relaxed))),
            no_resource: self.not_agreed[0].swap(0, Relaxed),
            other_kind: self.not_agreed[1].swap(0, Relaxed),
            tex: std::array::from_fn(|r| std::array::from_fn(|i| self.tex[r][i].swap(0, Relaxed))),
            shapes: {
                let mut s = std::mem::take(&mut *self.shapes.lock().unwrap_or_else(|e| e.into_inner()));
                s.sort_by(|a, b| b.1[1].cmp(&a.1[1]));
                s
            },
        }
    }

    pub(crate) fn add(&self, k: K, n: u64) {
        self.counts[k as usize].fetch_add(n, Relaxed);
    }

    /// The layer read `len` bytes of the heap at `site`.
    pub(crate) fn read(&self, site: &'static std::panic::Location<'static>, len: usize) {
        self.note(site.file(), site.line(), len);
    }

    /// A read of `len` bytes from `file`:`line`.
    pub(crate) fn note(&self, file: &'static str, line: u32, len: usize) {
        let mut sites = self.sites.lock().unwrap_or_else(|e| e.into_inner());
        let known = sites.iter().position(|s| s.line == line && s.file == file);
        let full = sites.iter().filter(|s| s.file != OTHER).count() >= SITES_MOST;
        let at = match known {
            Some(at) => at,
            None if !full => {
                sites.push(Site { file, line, reads: 0, bytes: 0 });
                sites.len() - 1
            }
            None => match sites.iter().position(|s| s.file == OTHER) {
                Some(at) => at,
                None => {
                    sites.push(Site { file: OTHER, line: 0, reads: 0, bytes: 0 });
                    sites.len() - 1
                }
            },
        };
        sites[at].reads += 1;
        sites[at].bytes += len as u64;
    }

    /// The counters since the last take, and the read sites by bytes, most first.
    pub(crate) fn take(&self) -> ([u64; KINDS], Vec<Site>) {
        let counts = std::array::from_fn(|k| self.counts[k].swap(0, Relaxed));
        let mut sites = std::mem::take(&mut *self.sites.lock().unwrap_or_else(|e| e.into_inner()));
        sites.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(b.reads.cmp(&a.reads)));
        (counts, sites)
    }
}

/// The report's lines for `counts` and `sites` over `frames` frames.
pub(crate) fn lines(counts: &[u64; KINDS], sites: &[Site], frames: f64) -> Vec<String> {
    let n = |k: K| counts[k as usize] as f64 / frames;
    let mb = |k: K| counts[k as usize] as f64 / 1e6 / frames;
    let mut out = vec![
        format!(
            "title rebar census per frame, write-combined heap: write watch {:.1} asks, {:.1} 4-KiB pages found \
             written, {:.2} ms; title copies {:.1} ({:.2} MB); kernel writes {:.1} ({:.2} MB); write locks closed {:.1} \
             ({:.2} MB locked); read locks {:.1} ({:.2} MB)",
            n(K::WatchAsks),
            n(K::WatchPages),
            n(K::WatchUs) / 1e3,
            n(K::TitleCopies),
            mb(K::TitleCopyBytes),
            n(K::KernelWrites),
            mb(K::KernelWriteBytes),
            n(K::WriteLocks),
            mb(K::WriteLockBytes),
            n(K::ReadLocks),
            mb(K::ReadLockBytes),
        ),
        format!(
            "  copies planned (made or not), by plan: uploaded {:.1} ({:.2} MB), owned {:.1} ({:.2} MB), fed {:.1} \
             ({:.2} MB), mirrored {:.1} ({:.2} MB)",
            n(K::MadeUploaded),
            mb(K::MadeUploadedBytes),
            n(K::MadeOwned),
            mb(K::MadeOwnedBytes),
            n(K::MadeFed),
            mb(K::MadeFedBytes),
            n(K::MadeMirrored),
            mb(K::MadeMirroredBytes),
        ),
        format!(
            "  card copies refused (any memory): card not ready {:.1}, PC memory floor {:.1}, card budget {:.1}, \
             the layer's card-copy most {:.1}, not made {:.1}",
            n(K::RefusedNotReady),
            n(K::RefusedPcMemory),
            n(K::RefusedBudget),
            n(K::RefusedMost),
            n(K::RefusedNotMade),
        ),
    ];
    if sites.is_empty() {
        out.push("  layer reads: none".to_owned());
    }
    for s in sites {
        out.push(format!(
            "  layer reads at {}:{}: {:.1} ({:.2} MB)",
            s.file,
            s.line,
            s.reads as f64 / frames,
            s.bytes as f64 / 1e6 / frames
        ));
    }
    out
}

/// Whether work carried by submission `carried_by` at the earliest (0: none)
/// may not have finished on the card, with `finished` the last finished.
pub(crate) fn in_flight(carried_by: u64, finished: u64) -> bool {
    carried_by != 0 && finished < carried_by
}

#[derive(Clone, Copy, Default)]
struct Flight {
    /// Write locks open on the buffer.
    open: u32,
    /// The earliest submission that carries the last list that used it.
    carried_by: u64,
    /// The frame of that use.
    frame: u64,
}

/// Taken buffers' uses by lists and their write locks, by start.
#[derive(Default)]
pub(crate) struct Flights {
    by: std::collections::BTreeMap<usize, Flight>,
}

impl Flights {
    /// A list used the buffer's copy, with `started` the last submission
    /// started, in `frame`. Whether a write lock on it is open.
    pub(crate) fn used(&mut self, start: usize, started: u64, frame: u64) -> bool {
        let f = self.by.entry(start).or_default();
        (f.carried_by, f.frame) = (started + 1, frame);
        f.open > 0
    }

    /// A write lock opens, with `finished` the last submission finished, in
    /// `frame`: whether work that used the buffer may not have finished on
    /// the card, and whether a list used it in this frame or the one before.
    pub(crate) fn opened(&mut self, start: usize, finished: u64, frame: u64) -> (bool, bool) {
        let f = self.by.entry(start).or_default();
        f.open += 1;
        (in_flight(f.carried_by, finished), f.carried_by != 0 && frame <= f.frame + 1)
    }

    /// A write lock on the buffer closes.
    pub(crate) fn closed(&mut self, start: usize) {
        if let Some(f) = self.by.get_mut(&start) {
            f.open = f.open.saturating_sub(1);
        }
    }

    /// The buffer is released.
    pub(crate) fn gone(&mut self, start: usize) {
        self.by.remove(&start);
    }
}

/// The taken buffers' line.
pub(crate) fn taken_line(counts: &[u64; KINDS], frames: f64) -> String {
    let n = |k: K| counts[k as usize] as f64 / frames;
    let mb = |k: K| counts[k as usize] as f64 / 1e6 / frames;
    format!(
        "  taken buffers per frame: uses by lists under an open write lock {:.2}; write locks opened while work using \
         the buffer had not finished on the card {:.2}, opened within a frame of a use {:.2}; sent up at a write lock's \
         close: ring members {:.1} ({:.2} MB), others {:.1} ({:.2} MB)",
        n(K::TakenUsedOpen),
        n(K::TakenLockInFlight),
        n(K::TakenLockRecent),
        n(K::TakenCloseRing),
        mb(K::TakenCloseRingBytes),
        n(K::TakenCloseOther),
        mb(K::TakenCloseOtherBytes),
    )
}

/// The texture events' race line.
pub(crate) fn race_line(counts: &[u64; KINDS], frames: f64) -> String {
    format!(
        "  texture events per frame at an address whose previous upload's submission had not finished on the card: \
         {:.2} ({:.2} MB)",
        counts[K::TexRace as usize] as f64 / frames,
        counts[K::TexRaceBytes as usize] as f64 / 1e6 / frames
    )
}

/// Distinct return values kept apart ([`Returns`]); more count together.
pub(crate) const RETURNS_MOST: usize = 8;

/// What a function returned, by value: the first [`RETURNS_MOST`] distinct
/// values with their counts, the rest counted together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Returns {
    pub(crate) kept: Vec<(u64, u64)>,
    pub(crate) other: u64,
}

impl Returns {
    pub(crate) fn note(&mut self, value: u64) {
        match self.kept.iter().position(|(v, _)| *v == value) {
            Some(at) => self.kept[at].1 += 1,
            None if self.kept.len() < RETURNS_MOST => self.kept.push((value, 1)),
            None => self.other += 1,
        }
    }

    /// The values, most often first, each with its count.
    pub(crate) fn words(&self) -> String {
        let mut kept = self.kept.clone();
        kept.sort_by(|a, b| b.1.cmp(&a.1));
        let mut words: Vec<String> = kept.iter().map(|(v, n)| format!("{v:#x} x {n}")).collect();
        if self.other > 0 {
            words.push(format!("other values x {}", self.other));
        }
        if words.is_empty() { "nothing".to_owned() } else { words.join(", ") }
    }
}

/// The releases of buffer memory under way on one thread, innermost last:
/// each record's memory (0: not followed) and the frees of it seen so far.
#[derive(Debug, Default)]
pub(crate) struct Releasing {
    open: Vec<(usize, u32)>,
}

impl Releasing {
    /// The title's release of a parts record begins; `memory`: the record's
    /// memory as read on entry, 0 for a release that is not followed.
    pub(crate) fn begin(&mut self, memory: usize) {
        self.open.push((memory, 0));
    }

    /// A free of `at` on the thread: whether it is of the memory of a
    /// release under way (the innermost such). `None` with no followed
    /// release under way.
    pub(crate) fn freed(&mut self, at: usize) -> Option<bool> {
        if let Some((_, frees)) = self.open.iter_mut().rev().find(|(memory, _)| *memory != 0 && *memory == at) {
            *frees += 1;
            return Some(true);
        }
        self.open.last().filter(|(memory, _)| *memory != 0).map(|_| false)
    }

    /// The innermost release returned: its memory and the frees of it seen.
    pub(crate) fn end(&mut self) -> Option<(usize, u32)> {
        self.open.pop()
    }
}

/// The release path's census, since the start: how the title's release of a
/// buffer's parts record and the heap's free function go together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReleasePath {
    /// Releases followed, and those with exactly one free of the record's
    /// memory inside, with none, with more than one.
    pub(crate) releases: u64,
    pub(crate) one: u64,
    pub(crate) none: u64,
    pub(crate) many: u64,
    /// Frees of other addresses inside a followed release.
    pub(crate) other_frees: u64,
    /// Releases not followed.
    pub(crate) apart: u64,
    /// Frees of heap addresses, and of addresses outside the heap.
    pub(crate) frees: u64,
    pub(crate) frees_elsewhere: u64,
    /// What the free function as it was returned: for heap addresses, and
    /// for the frees of a release's memory.
    pub(crate) returns: Returns,
    pub(crate) matching: Returns,
}

impl ReleasePath {
    /// The free function as it was returned `value` for an address in the
    /// heap or not (`in_heap`); `during`: [`Releasing::freed`]'s answer.
    pub(crate) fn freed(&mut self, value: u64, in_heap: bool, during: Option<bool>) {
        match during {
            Some(true) => self.matching.note(value),
            Some(false) => self.other_frees += 1,
            None => {}
        }
        if in_heap {
            self.frees += 1;
            self.returns.note(value);
        } else {
            self.frees_elsewhere += 1;
        }
    }

    /// A release returned ([`Releasing::end`]).
    pub(crate) fn released(&mut self, ended: Option<(usize, u32)>) {
        let Some((memory, frees)) = ended else { return };
        if memory == 0 {
            self.apart += 1;
            return;
        }
        self.releases += 1;
        match frees {
            0 => self.none += 1,
            1 => self.one += 1,
            _ => self.many += 1,
        }
    }
}

/// The release path's lines.
pub(crate) fn release_lines(p: &ReleasePath) -> Vec<String> {
    vec![
        format!(
            "  release path since the start, buffer memory of the heap's kinds: {} releases seen, {} with exactly one free \
             of the record's memory inside, {} with none, {} with more than one; {} frees of other addresses inside a \
             release; {} releases of other records (no memory, or another heap's kind) not followed",
            p.releases, p.one, p.none, p.many, p.other_frees, p.apart
        ),
        format!(
            "  release path since the start, the free function as it was: {} frees of heap addresses returned {}; those \
             of a release's memory returned {}; {} frees of addresses outside the heap",
            p.frees,
            p.returns.words(),
            p.matching.words(),
            p.frees_elsewhere
        ),
    ]
}

/// The lines of the later counters over `frames` frames.
pub(crate) fn more_lines(more: &More, frames: f64) -> Vec<String> {
    use crate::wcheap::Kind;
    let created = |k: Kind| {
        let [n, bytes, agreed] = more.created[k as usize];
        format!("{:.2} ({:.2} MB; {:.2})", n as f64 / frames, bytes as f64 / 1e6 / frames, agreed as f64 / frames)
    };
    let mut out = vec![format!(
        "  buffer creations that allocate, per frame, predicted at the allocation (bytes; agreed with what was \
         registered): taken ring members {}, other taken buffers {}, readback objects {}, buffer objects {}, mirrored \
         {}, textures {}; not agreed: no resource registered {:.2}, registered as another kind {:.2}",
        created(Kind::TakenRing),
        created(Kind::Taken),
        created(Kind::ReadbackObject),
        created(Kind::Object),
        created(Kind::Mirrored),
        created(Kind::Texture),
        more.no_resource as f64 / frames,
        more.other_kind as f64 / frames,
    )];
    let tex = |r: TexReader| {
        let [n, bytes] = more.tex[r as usize];
        format!("{:.1} ({:.2} MB)", n as f64 / frames, bytes as f64 / 1e6 / frames)
    };
    out.push(format!(
        "  texture reads of the heap per frame, by reader: texture thread {}, drain {}, unmap event {}, lock event {}, \
         video write-back {}, host copy made {}, check {}",
        tex(TexReader::Thread),
        tex(TexReader::Drain),
        tex(TexReader::Unmap),
        tex(TexReader::Lock),
        tex(TexReader::Video),
        tex(TexReader::Made),
        tex(TexReader::Check),
    ));
    for (s, [n, tiled, uploaded]) in &more.shapes {
        out.push(format!(
            "  texture uploads at events per frame, format {} swizzle {} {} {}-byte elements: {:.1} ({:.2} MB tiled, {:.2} \
             MB uploaded)",
            s.format,
            s.swizzle,
            s.dimension,
            s.element_bytes,
            *n as f64 / frames,
            *tiled as f64 / 1e6 / frames,
            *uploaded as f64 / 1e6 / frames
        ));
    }
    out
}

#[cfg(feature = "diagnostics")]
static CENSUS: Census = Census::new();

/// A creation that allocated ended well ([`Census::creation`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn creation(predicted: crate::wcheap::Kind, made: crate::wcheap::Kind, bytes: usize, registered: bool) {
    if on() {
        CENSUS.creation(predicted, made, bytes, registered);
    }
}

/// `reader` read the runs (offset, length) of texture memory from `address`.
#[cfg(feature = "diagnostics")]
pub(crate) fn texture_read(reader: TexReader, address: u64, runs: &[(u64, u64)]) {
    if on() {
        let (reads, bytes) = runs_in(address as usize, runs, crate::regions::in_wc_heap);
        if reads > 0 {
            CENSUS.texture_read(reader, reads, bytes);
        }
    }
}

#[cfg(feature = "diagnostics")]
static FLIGHTS: Mutex<Flights> = Mutex::new(Flights { by: std::collections::BTreeMap::new() });

#[cfg(feature = "diagnostics")]
fn flights() -> std::sync::MutexGuard<'static, Flights> {
    FLIGHTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A list used the copy of the taken buffer at `start`.
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_used(start: usize) {
    if on() && flights().used(start, crate::host::started(), crate::frame::current()) {
        CENSUS.add(K::TakenUsedOpen, 1);
    }
}

/// A write lock opened on the taken buffer at `start`.
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_lock_opened(start: usize) {
    if on() {
        let (flying, recent) = flights().opened(start, crate::host::finished(), crate::frame::current());
        CENSUS.add(K::TakenLockInFlight, u64::from(flying));
        CENSUS.add(K::TakenLockRecent, u64::from(recent));
    }
}

/// A write lock closed on the taken buffer at `start` (`len` bytes sent up; `ring`: a ring member).
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_lock_closed(start: usize, len: usize, ring: bool) {
    if on() {
        flights().closed(start);
        let (n, bytes) =
            if ring { (K::TakenCloseRing, K::TakenCloseRingBytes) } else { (K::TakenCloseOther, K::TakenCloseOtherBytes) };
        CENSUS.add(n, 1);
        CENSUS.add(bytes, len as u64);
    }
}

/// The taken buffer at `start` is released.
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_gone(start: usize) {
    if on() {
        flights().gone(start);
    }
}

/// A texture event at an address whose previous upload was carried by
/// submission `carried_by` at the earliest: counted if that may not have
/// finished (`bytes`: the event's tiled bytes). Returns the earliest
/// submission that carries this event's upload.
#[cfg(feature = "diagnostics")]
pub(crate) fn texture_event(carried_by: u64, bytes: u64) -> u64 {
    if on() && in_flight(carried_by, crate::host::finished()) {
        CENSUS.add(K::TexRace, 1);
        CENSUS.add(K::TexRaceBytes, bytes);
    }
    crate::host::started() + 1
}

#[cfg(feature = "diagnostics")]
static RELEASE_PATH: Mutex<ReleasePath> = Mutex::new(ReleasePath {
    releases: 0,
    one: 0,
    none: 0,
    many: 0,
    other_frees: 0,
    apart: 0,
    frees: 0,
    frees_elsewhere: 0,
    returns: Returns { kept: Vec::new(), other: 0 },
    matching: Returns { kept: Vec::new(), other: 0 },
});

#[cfg(feature = "diagnostics")]
thread_local! {
    static RELEASING: std::cell::RefCell<Releasing> = const { std::cell::RefCell::new(Releasing { open: Vec::new() }) };
}

#[cfg(feature = "diagnostics")]
fn release_path() -> std::sync::MutexGuard<'static, ReleasePath> {
    RELEASE_PATH.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title's release of a buffer's parts record begins on this thread;
/// `memory`: the record's memory field as read on entry; `followed`: memory
/// of the heap's kinds.
#[cfg(feature = "diagnostics")]
pub(crate) fn release_began(memory: usize, followed: bool) {
    if on() {
        RELEASING.with(|r| r.borrow_mut().begin(if followed { memory } else { 0 }));
    }
}

/// That release returned.
#[cfg(feature = "diagnostics")]
pub(crate) fn release_ended() {
    if on() {
        let ended = RELEASING.with(|r| r.borrow_mut().end());
        release_path().released(ended);
    }
}

/// The heap's free function as it was returned `returned` for `at`.
#[cfg(feature = "diagnostics")]
pub(crate) fn heap_freed(at: usize, returned: u64) {
    if on() {
        let during = RELEASING.with(|r| r.borrow_mut().freed(at));
        release_path().freed(returned, crate::regions::in_wc_heap(at, 1), during);
    }
}

/// A texture of `shape` was uploaded at an event ([`Census::upload`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn upload(shape: UploadShape, tiled: u64, uploaded: u64) {
    if on() {
        CENSUS.upload(shape, tiled, uploaded);
    }
}

/// Logs the census per frame and starts it again (with `crate::copystat`'s lines).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if !on() || frames <= 0.0 {
        return;
    }
    let (counts, sites) = CENSUS.take();
    for line in lines(&counts, &sites, frames) {
        tracing::debug!("{line}");
    }
    tracing::debug!("{}", taken_line(&counts, frames));
    tracing::debug!("{}", race_line(&counts, frames));
    let path = release_path().clone();
    for line in release_lines(&path) {
        tracing::debug!("{line}");
    }
    for line in more_lines(&CENSUS.take_more(), frames) {
        tracing::debug!("{line}");
    }
}

#[cfg(feature = "diagnostics")]
fn heap(at: usize, len: usize) -> bool {
    on() && crate::regions::meets_wc_heap(at, len.max(1))
}

/// The write watch asked about `[from, to)` and found `pages` written, in `us`.
#[cfg(feature = "diagnostics")]
pub(crate) fn watch_asked(from: usize, to: usize, pages: usize, us: u64) {
    if heap(from, to.saturating_sub(from)) {
        CENSUS.add(K::WatchAsks, 1);
        CENSUS.add(K::WatchPages, pages as u64);
        CENSUS.add(K::WatchUs, us);
    }
}

/// A copy step of the title's from `src` to `dst`.
#[cfg(feature = "diagnostics")]
pub(crate) fn title_copy(dst: usize, src: usize, len: usize) {
    if heap(dst, len) || heap(src, len) {
        CENSUS.add(K::TitleCopies, 1);
        CENSUS.add(K::TitleCopyBytes, len as u64);
    }
}

/// The runtime wrote title memory `[at, at + len)` (a file or DirectStorage read).
#[cfg(feature = "diagnostics")]
pub(crate) fn kernel_wrote(at: usize, len: usize) {
    if heap(at, len) {
        CENSUS.add(K::KernelWrites, 1);
        CENSUS.add(K::KernelWriteBytes, len as u64);
    }
}

/// A write lock over `[at, at + len)` closes.
#[cfg(feature = "diagnostics")]
pub(crate) fn write_lock_closed(at: usize, len: usize) {
    if heap(at, len) {
        CENSUS.add(K::WriteLocks, 1);
        CENSUS.add(K::WriteLockBytes, len as u64);
    }
}

/// A read lock over `[at, at + len)` opens.
#[cfg(feature = "diagnostics")]
pub(crate) fn read_locked(at: usize, len: usize) {
    if heap(at, len) {
        CENSUS.add(K::ReadLocks, 1);
        CENSUS.add(K::ReadLockBytes, len as u64);
    }
}

/// A copy of `[at, at + len)` is planned by `shadow::lookup` with plan `made` (one of the `Made*` counters;
/// `bytes` its bytes counter): counted when planned, so a copy that is then not made, a fed plan that
/// falls back to a mirrored copy, or a lost race counts too.
#[cfg(feature = "diagnostics")]
pub(crate) fn copy_made(made: K, bytes: K, at: usize, len: usize) {
    if heap(at, len) {
        CENSUS.add(made, 1);
        CENSUS.add(bytes, len as u64);
    }
}

/// A card copy was refused, for the reason `why` (one of the `Refused*` counters).
#[cfg(feature = "diagnostics")]
pub(crate) fn card_refused(why: K) {
    if on() {
        CENSUS.add(why, 1);
    }
}

/// The layer read `len` bytes of title memory at `at`, from `site`.
#[cfg(feature = "diagnostics")]
pub(crate) fn read(at: usize, len: usize, site: &'static std::panic::Location<'static>) {
    if heap(at, len) {
        CENSUS.read(site, len);
    }
}

/// Reads of the heap from one place in the layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) file: &'static str,
    pub(crate) line: u32,
    pub(crate) reads: u64,
    pub(crate) bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_on_only_for_one_or_on() {
        for on in ["1", "on", " ON ", "On"] {
            assert!(parse(Some(on)), "{on:?}");
        }
        for off in [None, Some(""), Some("0"), Some("off"), Some("yes"), Some("2")] {
            assert!(!parse(off), "{off:?}");
        }
    }

    #[test]
    fn take_returns_the_counts_since_the_last_take() {
        let census = Census::new();
        census.add(K::WatchAsks, 2);
        census.add(K::WatchAsks, 1);
        census.add(K::RefusedBudget, 5);
        let (counts, _) = census.take();
        assert_eq!((counts[K::WatchAsks as usize], counts[K::RefusedBudget as usize]), (3, 5));
        assert_eq!(counts.iter().sum::<u64>(), 8);
        assert_eq!(census.take().0, [0; KINDS], "taken: the next take starts from zero");
    }

    #[test]
    fn reads_are_kept_by_site_most_bytes_first() {
        let census = Census::new();
        let here = std::panic::Location::caller();
        let there = {
            #[track_caller]
            fn at() -> &'static std::panic::Location<'static> {
                std::panic::Location::caller()
            }
            at()
        };
        census.read(here, 100);
        census.read(there, 4096);
        census.read(here, 100);
        let (_, sites) = census.take();
        assert_eq!(sites.len(), 2);
        assert_eq!((sites[0].line, sites[0].reads, sites[0].bytes), (there.line(), 1, 4096));
        assert_eq!((sites[1].line, sites[1].reads, sites[1].bytes), (here.line(), 2, 200));
        assert!(census.take().1.is_empty());
    }

    #[test]
    fn sites_are_told_apart_by_file_and_line_not_by_address() {
        let census = Census::new();
        let site = std::panic::Location::caller();
        let copy: &'static std::panic::Location<'static> = Box::leak(Box::new(*site));
        census.read(site, 1);
        census.read(copy, 2);
        let (_, sites) = census.take();
        assert_eq!(sites.len(), 1, "{sites:?}");
        assert_eq!((sites[0].reads, sites[0].bytes), (2, 3));
    }

    #[test]
    fn reads_past_the_site_table_are_kept_as_one_other_site() {
        let census = Census::new();
        for line in 1..=SITES_MOST as u32 + 3 {
            census.note("a.rs", line, 10);
        }
        let (_, sites) = census.take();
        assert_eq!(sites.len(), SITES_MOST + 1, "{sites:?}");
        let other = sites.iter().find(|s| s.file == OTHER).expect("the other places");
        assert_eq!((other.reads, other.bytes), (3, 30));
    }

    #[test]
    fn lines_say_each_count_per_frame() {
        let mut counts = [0; KINDS];
        counts[K::WatchAsks as usize] = 20;
        counts[K::WatchPages as usize] = 400;
        counts[K::WatchUs as usize] = 3000;
        counts[K::TitleCopies as usize] = 10;
        counts[K::TitleCopyBytes as usize] = 2_000_000;
        counts[K::KernelWrites as usize] = 4;
        counts[K::KernelWriteBytes as usize] = 1_000_000;
        counts[K::WriteLocks as usize] = 30;
        counts[K::WriteLockBytes as usize] = 6_000_000;
        counts[K::ReadLocks as usize] = 2;
        counts[K::ReadLockBytes as usize] = 8192;
        counts[K::MadeMirrored as usize] = 6;
        counts[K::MadeMirroredBytes as usize] = 12_000_000;
        counts[K::RefusedBudget as usize] = 2;
        let sites = vec![Site { file: "src/host.rs", line: 14421, reads: 40, bytes: 4_000_000 }];
        assert_eq!(
            lines(&counts, &sites, 2.0),
            vec![
                "title rebar census per frame, write-combined heap: write watch 10.0 asks, 200.0 4-KiB pages found \
                 written, 1.50 ms; title copies 5.0 (1.00 MB); kernel writes 2.0 (0.50 MB); write locks closed 15.0 (3.00 MB \
                 locked); read locks 1.0 (0.00 MB)"
                    .to_owned(),
                "  copies planned (made or not), by plan: uploaded 0.0 (0.00 MB), owned 0.0 (0.00 MB), fed 0.0 \
                 (0.00 MB), mirrored 3.0 (6.00 MB)"
                    .to_owned(),
                "  card copies refused (any memory): card not ready 0.0, PC memory floor 0.0, card budget 1.0, \
                 the layer's card-copy most 0.0, not made 0.0"
                    .to_owned(),
                "  layer reads at src/host.rs:14421: 20.0 (2.00 MB)".to_owned(),
            ]
        );
    }

    #[test]
    fn creations_are_counted_by_predicted_kind_with_their_agreement() {
        use crate::wcheap::Kind;
        let census = Census::new();
        census.creation(Kind::TakenRing, Kind::TakenRing, 2 << 20, true);
        census.creation(Kind::TakenRing, Kind::Mirrored, 1 << 20, false);
        census.creation(Kind::Object, Kind::Mirrored, 4096, true);
        let more = census.take_more();
        assert_eq!(more.created[Kind::TakenRing as usize], [2, 3 << 20, 1]);
        assert_eq!(more.created[Kind::Object as usize], [1, 4096, 0]);
        assert_eq!((more.no_resource, more.other_kind), (1, 1));
        let lines = more_lines(&more, 1.0);
        assert_eq!(
            lines[0],
            "  buffer creations that allocate, per frame, predicted at the allocation (bytes; agreed with what was \
             registered): taken ring members 2.00 (3.15 MB; 1.00), other taken buffers 0.00 (0.00 MB; 0.00), readback \
             objects 0.00 (0.00 MB; 0.00), buffer objects 1.00 (0.00 MB; 0.00), mirrored 0.00 (0.00 MB; 0.00), textures \
             0.00 (0.00 MB; 0.00); not agreed: no resource registered 1.00, registered as another kind 1.00"
        );
        assert_eq!(census.take_more().created, [[0; 3]; crate::wcheap::KINDS]);
    }

    #[test]
    fn texture_reads_are_split_by_reader_and_counted_only_inside() {
        // Runs (offset, length) from an address; only what lies in [0x1000, 0x3000) counts.
        let inside = |at: usize, len: usize| at >= 0x1000 && at + len <= 0x3000;
        assert_eq!(runs_in(0x1000, &[(0, 0x800), (0x1000, 0x800), (0x2800, 0x800)], inside), (2, 0x1000));
        let census = Census::new();
        census.texture_read(TexReader::Unmap, 14, 770_000);
        census.texture_read(TexReader::Check, 60, 400_000);
        let more = census.take_more();
        assert_eq!(more.tex[TexReader::Unmap as usize], [14, 770_000]);
        assert_eq!(
            more_lines(&more, 1.0)[1],
            "  texture reads of the heap per frame, by reader: texture thread 0.0 (0.00 MB), drain 0.0 (0.00 MB), unmap \
             event 14.0 (0.77 MB), lock event 0.0 (0.00 MB), video write-back 0.0 (0.00 MB), host copy made 0.0 (0.00 MB), \
             check 60.0 (0.40 MB)"
        );
    }

    #[test]
    fn uploads_are_kept_by_shape_most_bytes_first() {
        let census = Census::new();
        let small = UploadShape { format: 71, swizzle: 5, dimension: "2D", element_bytes: 8 };
        let thick = UploadShape { format: 42, swizzle: 5, dimension: "3D", element_bytes: 4 };
        census.upload(small, 65_536, 55_000);
        census.upload(small, 65_536, 55_000);
        census.upload(thick, 147_456, 147_456);
        let more = census.take_more();
        assert_eq!(more.shapes.len(), 2);
        assert_eq!(more.shapes[0], (thick, [1, 147_456, 147_456]));
        let lines = more_lines(&more, 1.0);
        assert_eq!(
            lines[2],
            "  texture uploads at events per frame, format 42 swizzle 5 3D 4-byte elements: 1.0 (0.15 MB tiled, 0.15 MB uploaded)"
        );
        assert_eq!(
            lines[3],
            "  texture uploads at events per frame, format 71 swizzle 5 2D 8-byte elements: 2.0 (0.13 MB tiled, 0.11 MB uploaded)"
        );
        assert!(census.take_more().shapes.is_empty());
    }

    #[test]
    fn taken_buffers_flights_and_open_uses() {
        // The earliest submission that can carry a use is the one after the last started.
        assert!(!in_flight(0, 10), "never used");
        assert!(in_flight(8, 7));
        assert!(!in_flight(8, 8));
        let mut f = Flights::default();
        // Used by a list while no lock is open, with submission 7 the last started.
        assert!(!f.used(0x1000, 7, 100));
        // A write lock opens while submission 8 has not finished, in the same frame.
        assert_eq!(f.opened(0x1000, 7, 100), (true, true));
        // A list uses it while that lock is open.
        assert!(f.used(0x1000, 8, 100));
        f.closed(0x1000);
        assert!(!f.used(0x1000, 9, 101));
        // Submission 10 finished, three frames later: neither in flight nor recent.
        assert_eq!(f.opened(0x1000, 10, 104), (false, false));
        f.closed(0x1000);
        f.gone(0x1000);
        assert_eq!(f.opened(0x1000, 0, 104), (false, false), "a new buffer at the address");
        let census = Census::new();
        census.add(K::TakenUsedOpen, 1);
        census.add(K::TakenLockInFlight, 2);
        census.add(K::TakenLockRecent, 3);
        census.add(K::TakenCloseRing, 8);
        census.add(K::TakenCloseRingBytes, 7_790_000);
        let (counts, _) = census.take();
        assert_eq!(
            taken_line(&counts, 1.0),
            "  taken buffers per frame: uses by lists under an open write lock 1.00; write locks opened while work using \
             the buffer had not finished on the card 2.00, opened within a frame of a use 3.00; sent up at a write lock's \
             close: ring members 8.0 (7.79 MB), others 0.0 (0.00 MB)"
        );
    }

    #[test]
    fn texture_race_line() {
        let census = Census::new();
        census.add(K::TexRace, 3);
        census.add(K::TexRaceBytes, 165_000);
        let (counts, _) = census.take();
        assert_eq!(
            race_line(&counts, 1.0),
            "  texture events per frame at an address whose previous upload's submission had not finished on the card: \
             3.00 (0.17 MB)"
        );
    }

    #[test]
    fn release_path_counts_the_frees_of_each_release_and_what_the_free_returned() {
        let mut open = Releasing::default();
        let mut path = ReleasePath::default();
        // A free of heap memory with no release open on the thread, and one of memory elsewhere.
        path.freed(1, true, open.freed(0x5000));
        path.freed(7, false, open.freed(0x9000));
        // A release with exactly one free of its record's memory, and a free of another address inside.
        open.begin(0x1000);
        path.freed(1, true, open.freed(0x1000));
        path.freed(1, true, open.freed(0x2000));
        path.released(open.end());
        // One with none.
        open.begin(0x3000);
        path.released(open.end());
        // One with two, the first returning another value.
        open.begin(0x4000);
        path.freed(0, true, open.freed(0x4000));
        path.freed(1, true, open.freed(0x4000));
        path.released(open.end());
        // One not followed (no memory, or another heap's kind): its frees are not counted as inside a release.
        open.begin(0);
        path.freed(1, true, open.freed(0x6000));
        path.released(open.end());
        // A release inside a release: a free of the outer one's memory is the outer one's.
        open.begin(0x7000);
        open.begin(0x8000);
        path.freed(1, true, open.freed(0x7000));
        path.released(open.end());
        path.released(open.end());
        // An end with no beginning counts nothing.
        assert_eq!(open.end(), None);
        path.released(None);
        assert_eq!((path.releases, path.one, path.none, path.many), (5, 2, 2, 1));
        assert_eq!((path.other_frees, path.apart, path.frees, path.frees_elsewhere), (1, 1, 7, 1));
        assert_eq!(path.returns.kept, vec![(1, 6), (0, 1)]);
        assert_eq!(path.matching.kept, vec![(1, 3), (0, 1)]);
        assert_eq!(
            release_lines(&path),
            vec![
                "  release path since the start, buffer memory of the heap's kinds: 5 releases seen, 2 with exactly one free \
                 of the record's memory inside, 2 with none, 1 with more than one; 1 frees of other addresses inside a \
                 release; 1 releases of other records (no memory, or another heap's kind) not followed"
                    .to_owned(),
                "  release path since the start, the free function as it was: 7 frees of heap addresses returned 0x1 x 6, \
                 0x0 x 1; those of a release's memory returned 0x1 x 3, 0x0 x 1; 1 frees of addresses outside the heap"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn return_values_past_the_table_are_counted_as_other() {
        let mut r = Returns::default();
        assert_eq!(r.words(), "nothing");
        for value in 0..RETURNS_MOST as u64 + 3 {
            r.note(value);
        }
        r.note(3);
        assert_eq!(r.kept.len(), RETURNS_MOST);
        assert_eq!((r.kept[3], r.other), ((3, 2), 3));
        // Most often first; the values past the table together.
        assert!(r.words().starts_with("0x3 x 2, 0x0 x 1, "), "{}", r.words());
        assert!(r.words().ends_with(", 0x7 x 1, other values x 3"), "{}", r.words());
    }

    #[test]
    fn lines_say_when_the_layer_read_nothing_of_the_heap() {
        let said = lines(&[0; KINDS], &[], 1.0);
        assert_eq!(said.last().map(String::as_str), Some("  layer reads: none"));
    }
}
