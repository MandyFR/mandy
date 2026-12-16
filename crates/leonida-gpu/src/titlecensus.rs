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
//! - buffer creations that allocate, by the kind predicted at the allocation:
//!   how many were registered as predicted, how many had no resource
//!   registered, how many one of another kind ([`creation`]);
//! - the runs of texture memory of the heap read, by reader
//!   ([`texture_read`]);
//! - the textures uploaded at events, by shape ([`upload`]);
//! - taken buffers ([`taken_used`], [`taken_lock_opened`],
//!   [`taken_lock_closed`]): the lists' asks for their copies (one list may
//!   ask many times; readback objects' copies, whose locks are not
//!   followed, are left out) and those made under an open write lock; the write
//!   locks opened, on ring members and on others, and how many of each were
//!   on a buffer a list had asked for (the control of the two counts that
//!   follow: with no ask seen for the locked buffers they cannot count);
//!   of those locks, how many opened while work using the buffer had not
//!   finished on the card, and how many in the frame of an ask or the one
//!   after; and the lock-close uploads by ring members and others;
//! - texture events at an address whose previous upload's submission may
//!   not have finished on the card ([`texture_event`]);
//! - the release path, since the start: the frees of a buffer's memory
//!   inside its release, the frees of other addresses inside one (null
//!   frees apart: the free function does nothing for them), and the heap's
//!   frees with no followed release under way ([`release_began`],
//!   [`release_ended`], [`heap_freed`]). What the heap's free function
//!   leaves in `rax` is said too, as information only: the function sets no
//!   return value, so it is a register's leftover and not a value the
//!   title reads.
//!
//! Each counter is added and taken on its own, so two counters of one event
//! (a creation and its agreement, a lock and its ask) can fall in two
//! successive reports: a line can show one more of the second than of the
//! first, and the one before one fewer. Nothing is lost or counted twice;
//! such pairs are compared on the sums over a run's lines.
//!
//! **The in-flight count is a lower bound.** An ask is noted when a list
//! records its use, and the list is submitted later, by a submission the ask
//! cannot know. The count holds the ask to the first submission that could
//! carry it (the one after the last started): a lock opened before that one
//! finished is counted, and one opened after it finished and before the
//! list's own submission finished is missed. It never counts a lock whose
//! buffer's work had finished. So a steady count above 0 shows a race, and a
//! count of 0 does not rule one out: read it with the count of locks opened
//! in the frame of an ask or the one after, which is what must be near 0
//! before live writes to card memory are taken as safe (that count is a
//! window of frames, not a bound either: the card may lag further).
//!
//! The texture count misses events in the same way, and it is not a strict
//! lower bound: its submission number is read after the upload was queued,
//! so it can be one too high when a submission starts between the two, and
//! an event is then counted one submission late.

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
    TakenUses,
    TakenUsedOpen,
    TakenLocksRing,
    TakenLocksRingAsked,
    TakenLocksOther,
    TakenLocksOtherAsked,
    TakenLockInFlight,
    TakenLockRecent,
    TakenCloseRing,
    TakenCloseRingBytes,
    TakenCloseOther,
    TakenCloseOtherBytes,
    /// Write locks closed on taken buffers in a card region (`crate::titleregion`), and the
    /// buffers' bytes: nothing is sent up for them.
    TakenCloseRegion,
    TakenCloseRegionBytes,
    TexRace,
    TexRaceBytes,
    /// The layer's reads of title memory in the card region (`crate::titleregion`), and their bytes.
    RegionReads,
    RegionReadBytes,
}

const KINDS: usize = K::RegionReadBytes as usize + 1;
/// Read sites kept apart; reads from more places count as [`OTHER`].
pub(crate) const SITES_MOST: usize = 32;
/// The site the reads past [`SITES_MOST`] places are kept under.
pub(crate) const OTHER: &str = "other places";

/// `LEONIDA_TITLE_REBAR_CENSUS`, read once (`crate::censuson`, which every
/// build has for the timer of texture events). (A test turns it on or off
/// for its own thread: [`forced`].)
#[cfg(feature = "diagnostics")]
pub(crate) fn on() -> bool {
    crate::censuson::on()
}

/// Counters and the layer's reads of the heap by call site.
pub(crate) struct Census {
    counts: [AtomicU64; KINDS],
    sites: Mutex<Vec<Site>>,
    /// By predicted kind: creations, bytes, creations registered as predicted.
    created: [[AtomicU64; 3]; crate::wcheap::KINDS],
    /// By predicted kind, creations not registered as predicted: with no resource registered, with one
    /// of another kind.
    not_agreed: [[AtomicU64; 2]; crate::wcheap::KINDS],
    /// By reader: runs of texture memory of the heap read, their bytes.
    tex: [[AtomicU64; 2]; TEX_READERS],
    /// By shape: textures uploaded at events, the tiled bytes read for them, their uploaded bytes.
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
    /// By predicted kind, not agreed: no resource was registered inside the creation; one was, as another kind.
    pub(crate) not_agreed: [[u64; 2]; crate::wcheap::KINDS],
    /// By reader ([`TexReader`]): runs of texture memory of the heap read, their bytes.
    pub(crate) tex: [[u64; 2]; TEX_READERS],
    /// By shape, most tiled bytes first: uploads at events, tiled bytes read, uploaded bytes.
    pub(crate) shapes: Vec<(UploadShape, [u64; 3])>,
}

impl Census {
    pub(crate) const fn new() -> Self {
        Self {
            counts: [const { AtomicU64::new(0) }; KINDS],
            sites: Mutex::new(Vec::new()),
            created: [const { [const { AtomicU64::new(0) }; 3] }; crate::wcheap::KINDS],
            not_agreed: [const { [const { AtomicU64::new(0) }; 2] }; crate::wcheap::KINDS],
            tex: [const { [const { AtomicU64::new(0) }; 2] }; TEX_READERS],
            shapes: Mutex::new(Vec::new()),
        }
    }

    /// An upload of `shape`: `tiled` bytes of title memory read for it, `uploaded` bytes of footprints.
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

    /// `reader` read `reads` runs of texture memory of the heap, of `bytes` in all.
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
            self.not_agreed[predicted as usize][usize::from(registered)].fetch_add(1, Relaxed);
        }
    }

    /// The later counters since the last take.
    pub(crate) fn take_more(&self) -> More {
        More {
            created: std::array::from_fn(|k| std::array::from_fn(|i| self.created[k][i].swap(0, Relaxed))),
            not_agreed: std::array::from_fn(|k| std::array::from_fn(|i| self.not_agreed[k][i].swap(0, Relaxed))),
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
    /// The earliest submission that can carry the list that asked for it
    /// last (0: no list has): the one after the last started at the ask.
    /// The list's own submission is that one or a later one.
    carried_by: u64,
    /// The frame of that ask.
    frame: u64,
}

/// What [`Flights::opened`] says of a write lock that opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Opened {
    /// A list has asked for the buffer's copy since the buffer was made.
    pub(crate) asked: bool,
    /// The first submission that could carry the last ask had not finished:
    /// the work using the buffer had not finished on the card. (False does
    /// not say it had: the list's own submission may be a later one.)
    pub(crate) flying: bool,
    /// The last ask was in this frame or the one before.
    pub(crate) recent: bool,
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

    /// A write lock opens, with `finished` the last submission finished, in `frame`.
    pub(crate) fn opened(&mut self, start: usize, finished: u64, frame: u64) -> Opened {
        let f = self.by.entry(start).or_default();
        f.open += 1;
        let asked = f.carried_by != 0;
        Opened { asked, flying: in_flight(f.carried_by, finished), recent: asked && frame <= f.frame + 1 }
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

/// A list asked for the copy of the taken buffer at `start`, with `started`
/// the last submission started, in `frame`.
pub(crate) fn note_used(census: &Census, flights: &mut Flights, start: usize, started: u64, frame: u64) {
    census.add(K::TakenUses, 1);
    if flights.used(start, started, frame) {
        census.add(K::TakenUsedOpen, 1);
    }
}

/// A write lock opened on the taken buffer at `start` (`ring`: a ring
/// member), with `finished` the last submission finished, in `frame`.
pub(crate) fn note_lock_opened(census: &Census, flights: &mut Flights, start: usize, ring: bool, finished: u64, frame: u64) {
    let opened = flights.opened(start, finished, frame);
    let (locks, asked) =
        if ring { (K::TakenLocksRing, K::TakenLocksRingAsked) } else { (K::TakenLocksOther, K::TakenLocksOtherAsked) };
    census.add(locks, 1);
    census.add(asked, u64::from(opened.asked));
    census.add(K::TakenLockInFlight, u64::from(opened.flying));
    census.add(K::TakenLockRecent, u64::from(opened.recent));
}

/// A write lock closed on the taken buffer at `start` (`len` bytes sent up; `ring`: a ring member).
/// `region`: the buffer lies in a card region, where its copy is its own bytes and nothing is sent
/// up: counted apart, ring member or not.
pub(crate) fn note_lock_closed(census: &Census, flights: &mut Flights, start: usize, len: usize, ring: bool, region: bool) {
    flights.closed(start);
    let (n, bytes) = match (region, ring) {
        (true, _) => (K::TakenCloseRegion, K::TakenCloseRegionBytes),
        (false, true) => (K::TakenCloseRing, K::TakenCloseRingBytes),
        (false, false) => (K::TakenCloseOther, K::TakenCloseOtherBytes),
    };
    census.add(n, 1);
    census.add(bytes, len as u64);
}

/// A texture event of `bytes` tiled bytes at an address whose previous
/// upload was carried by submission `carried_by` at the earliest (0: none),
/// with `started` and `finished` the last submissions started and finished:
/// counted if that one had not finished. Returns the earliest submission
/// that can carry this event's upload.
pub(crate) fn note_texture_event(census: &Census, carried_by: u64, bytes: u64, started: u64, finished: u64) -> u64 {
    if in_flight(carried_by, finished) {
        census.add(K::TexRace, 1);
        census.add(K::TexRaceBytes, bytes);
    }
    started + 1
}

/// The taken buffers' lines: the asks, the write locks, the two counts of
/// those locks that say a race, the lock-close uploads.
pub(crate) fn taken_lines(counts: &[u64; KINDS], frames: f64) -> Vec<String> {
    let n = |k: K| counts[k as usize] as f64 / frames;
    let mb = |k: K| counts[k as usize] as f64 / 1e6 / frames;
    vec![
        format!(
            "  taken buffers per frame: asks by lists for their copies {:.1}, {:.2} of them under an open write lock",
            n(K::TakenUses),
            n(K::TakenUsedOpen),
        ),
        format!(
            "  taken buffers per frame: write locks opened on ring members {:.1} ({:.1} on a buffer a list had asked \
             for), on others {:.1} ({:.1})",
            n(K::TakenLocksRing),
            n(K::TakenLocksRingAsked),
            n(K::TakenLocksOther),
            n(K::TakenLocksOtherAsked),
        ),
        format!(
            "  taken buffers per frame, of those write locks: at least {:.2} opened while work using the buffer had not \
             finished on the card (a lower bound), {:.2} opened in the frame of an ask or the one after",
            n(K::TakenLockInFlight),
            n(K::TakenLockRecent),
        ),
        format!(
            "  taken buffers per frame, sent up at a write lock's close: ring members {:.1} ({:.2} MB), others {:.1} \
             ({:.2} MB); not sent, in the card region: {:.1} ({:.2} MB)",
            n(K::TakenCloseRing),
            mb(K::TakenCloseRingBytes),
            n(K::TakenCloseOther),
            mb(K::TakenCloseOtherBytes),
            n(K::TakenCloseRegion),
            mb(K::TakenCloseRegionBytes),
        ),
    ]
}

/// The texture events' race line.
pub(crate) fn race_line(counts: &[u64; KINDS], frames: f64) -> String {
    format!(
        "  texture events per frame at an address whose previous upload's submission may not have finished on the \
         card: {:.2} ({:.2} MB)",
        counts[K::TexRace as usize] as f64 / frames,
        counts[K::TexRaceBytes as usize] as f64 / 1e6 / frames
    )
}

/// The card region's line: the layer's reads of title memory there, each of which crosses the bus.
pub(crate) fn region_line(counts: &[u64; KINDS], frames: f64) -> String {
    format!(
        "  card region per frame: layer reads {:.1} ({:.2} MB) (expected 0)",
        counts[K::RegionReads as usize] as f64 / frames,
        counts[K::RegionReadBytes as usize] as f64 / 1e6 / frames
    )
}

/// Distinct values kept apart ([`Leftovers`]); more count together.
pub(crate) const LEFT_MOST: usize = 8;

/// What a function left in `rax`, by value: the first [`LEFT_MOST`]
/// distinct values with their counts, the rest counted together. (Of the
/// heap's free function: a register's leftover, not a value the title
/// reads. Kept as information only; no decision reads it.)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Leftovers {
    pub(crate) kept: Vec<(u64, u64)>,
    pub(crate) other: u64,
}

impl Leftovers {
    pub(crate) fn note(&mut self, value: u64) {
        match self.kept.iter().position(|(v, _)| *v == value) {
            Some(at) => self.kept[at].1 += 1,
            None if self.kept.len() < LEFT_MOST => self.kept.push((value, 1)),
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

/// What a free made on a thread with a followed release under way is
/// ([`Releasing::freed`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum During {
    /// Of the memory of a release under way.
    Its,
    /// Of another address.
    Other,
    /// Of no address (null): the free function does nothing for it.
    Null,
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

    /// A free of `at` on the thread: what it is to the followed releases
    /// under way, at whatever depth (of the memory of one of them, the
    /// innermost such; of another address; a null free). `None` with no
    /// followed release under way.
    pub(crate) fn freed(&mut self, at: usize) -> Option<During> {
        if let Some((_, frees)) = self.open.iter_mut().rev().find(|(memory, _)| *memory != 0 && *memory == at) {
            *frees += 1;
            return Some(During::Its);
        }
        let followed = self.open.iter().any(|(memory, _)| *memory != 0);
        followed.then_some(if at == 0 { During::Null } else { During::Other })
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
    /// Frees of other addresses inside a followed release, null ones left out.
    pub(crate) other_frees: u64,
    /// Null frees inside a followed release.
    pub(crate) null_frees: u64,
    /// Releases not followed.
    pub(crate) apart: u64,
    /// Frees of heap addresses, and of addresses outside the heap.
    pub(crate) frees: u64,
    pub(crate) frees_elsewhere: u64,
    /// Of the frees of heap addresses, those made with no followed release
    /// under way on the thread.
    pub(crate) frees_outside: u64,
    /// What the free function as it was left in `rax` (information only):
    /// after frees of heap addresses, and after the frees of a release's
    /// memory.
    pub(crate) left: Leftovers,
    pub(crate) matching: Leftovers,
}

impl ReleasePath {
    /// The free function as it was left `value` in `rax` after a free of an
    /// address in the heap or not (`in_heap`); `during`:
    /// [`Releasing::freed`]'s answer.
    pub(crate) fn freed(&mut self, value: u64, in_heap: bool, during: Option<During>) {
        match during {
            Some(During::Its) => self.matching.note(value),
            Some(During::Other) => self.other_frees += 1,
            Some(During::Null) => self.null_frees += 1,
            None => {}
        }
        if in_heap {
            self.frees += 1;
            self.frees_outside += u64::from(during.is_none());
            self.left.note(value);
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

/// The release path's lines: the counts first (the followed releases by
/// the frees of their memory, the frees of other addresses inside one, the
/// heap's frees with none under way), then what the free function left in
/// `rax`, said as what it is: not a value the title reads.
pub(crate) fn release_lines(p: &ReleasePath) -> Vec<String> {
    const LEFT: &str = "rax left by the free function (not a value the title reads; information only)";
    vec![
        format!(
            "  release path since the start, buffer memory of the heap's kinds: {} releases seen, {} with exactly one free \
             of the record's memory inside, {} with none, {} with more than one",
            p.releases, p.one, p.none, p.many
        ),
        format!(
            "  release path since the start: {} frees of other addresses inside a followed release (null frees there, \
             counted apart: {}); {} releases of other records (no memory, or another heap's kind) not followed",
            p.other_frees, p.null_frees, p.apart
        ),
        format!(
            "  release path since the start: {} frees of heap addresses, {} of them with no followed release under way on \
             the thread; {} frees of addresses outside the heap",
            p.frees, p.frees_outside, p.frees_elsewhere
        ),
        format!("  release path since the start, {LEFT} after frees of heap addresses: {}", p.left.words()),
        format!("  release path since the start, {LEFT} after frees of a release's memory: {}", p.matching.words()),
    ]
}

/// The lines of the later counters over `frames` frames.
pub(crate) fn more_lines(more: &More, frames: f64) -> Vec<String> {
    use crate::wcheap::Kind;
    // One line per kind predicted at the allocation.
    let created = |k: Kind, name: &str| {
        let [n, bytes, agreed] = more.created[k as usize];
        let [no_resource, other_kind] = more.not_agreed[k as usize];
        format!(
            "  buffer creations that allocate, per frame, predicted {name}: {:.2} ({:.2} MB; {:.2} registered as \
             predicted, {:.2} with no resource registered, {:.2} registered as another kind)",
            n as f64 / frames,
            bytes as f64 / 1e6 / frames,
            agreed as f64 / frames,
            no_resource as f64 / frames,
            other_kind as f64 / frames
        )
    };
    let mut out = vec![
        created(Kind::TakenRing, "taken ring members"),
        created(Kind::Taken, "other taken buffers"),
        created(Kind::ReadbackObject, "readback objects"),
        created(Kind::Object, "buffer objects"),
        created(Kind::Mirrored, "mirrored"),
        created(Kind::Texture, "textures"),
    ];
    let tex = |r: TexReader| {
        let [n, bytes] = more.tex[r as usize];
        format!("{:.1} ({:.2} MB)", n as f64 / frames, bytes as f64 / 1e6 / frames)
    };
    out.push(format!(
        "  runs of texture memory of the heap read per frame at events, by reader: unmap event {}, lock event {}, video \
         write-back {}, host copy made {}",
        tex(TexReader::Unmap),
        tex(TexReader::Lock),
        tex(TexReader::Video),
        tex(TexReader::Made),
    ));
    out.push(format!(
        "  runs of texture memory of the heap read per frame otherwise, by reader: texture thread {}, drain {}, check {}",
        tex(TexReader::Thread),
        tex(TexReader::Drain),
        tex(TexReader::Check),
    ));
    for (s, [n, tiled, uploaded]) in &more.shapes {
        out.push(format!(
            "  texture uploads at events per frame, format {} swizzle {} {} {}-byte elements: {:.1} ({:.2} MB of tiled \
             bytes read, {:.2} MB uploaded)",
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

/// The taken buffers' flights, in parts by start so that the lists' asks on
/// several threads seldom wait for one another.
#[cfg(feature = "diagnostics")]
const FLIGHT_PARTS: usize = 16;

#[cfg(feature = "diagnostics")]
static FLIGHTS: [Mutex<Flights>; FLIGHT_PARTS] =
    [const { Mutex::new(Flights { by: std::collections::BTreeMap::new() }) }; FLIGHT_PARTS];

/// The part that holds the buffer at `start` (buffers start on 4 KiB lines at least).
#[cfg(feature = "diagnostics")]
fn flights(start: usize) -> std::sync::MutexGuard<'static, Flights> {
    let part = ((start as u64 >> 12).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 60) as usize;
    FLIGHTS[part % FLIGHT_PARTS].lock().unwrap_or_else(|e| e.into_inner())
}

/// A list asked for the copy of the buffer at `start`. Noted for a taken
/// buffer of the write-combined heap only (`taken`, and not `readback`: a
/// readback object's copy is taken too, in either heap, but its locks are
/// never followed here, so its asks would join nothing).
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_used(taken: bool, readback: bool, start: u64) {
    if taken && !readback && on() && crate::regions::in_wc_heap(start as usize, 1) {
        let start = start as usize;
        note_used(&CENSUS, &mut flights(start), start, crate::host::started(), crate::frame::current());
    }
}

/// A write lock opened on the taken buffer at `start` (`ring`: a ring member).
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_lock_opened(start: usize, ring: bool) {
    if on() {
        note_lock_opened(&CENSUS, &mut flights(start), start, ring, crate::host::finished(), crate::frame::current());
    }
}

/// A write lock closed on the taken buffer at `start` (`len` bytes sent up; `ring`: a ring member;
/// `region`: in a card region, nothing sent up).
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_lock_closed(start: usize, len: usize, ring: bool, region: bool) {
    if on() {
        note_lock_closed(&CENSUS, &mut flights(start), start, len, ring, region);
    }
}

/// The taken buffer at `start` is released.
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_gone(start: usize) {
    if on() {
        flights(start).gone(start);
    }
}

/// A texture event at an address whose previous upload was carried by
/// submission `carried_by` at the earliest: counted if that may not have
/// finished (`bytes`: the event's tiled bytes). Returns the earliest
/// submission that can carry this event's upload (asked after the upload
/// was queued: one too high if a submission started between the two). With
/// the census off nothing is read and `carried_by` comes back as given.
#[cfg(feature = "diagnostics")]
pub(crate) fn texture_event(carried_by: u64, bytes: u64) -> u64 {
    if !on() {
        return carried_by;
    }
    note_texture_event(&CENSUS, carried_by, bytes, crate::host::started(), crate::host::finished())
}

#[cfg(feature = "diagnostics")]
static RELEASE_PATH: Mutex<ReleasePath> = Mutex::new(ReleasePath {
    releases: 0,
    one: 0,
    none: 0,
    many: 0,
    other_frees: 0,
    null_frees: 0,
    apart: 0,
    frees: 0,
    frees_elsewhere: 0,
    frees_outside: 0,
    left: Leftovers { kept: Vec::new(), other: 0 },
    matching: Leftovers { kept: Vec::new(), other: 0 },
});

/// Frees of addresses outside the heap with no followed release under way
/// on the thread (the function is shared with other allocators): counted
/// here, without the lock of [`RELEASE_PATH`].
#[cfg(feature = "diagnostics")]
static FREES_ELSEWHERE: AtomicU64 = AtomicU64::new(0);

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
        // (A thread whose locals are gone already follows nothing.)
        let _ = RELEASING.try_with(|r| r.borrow_mut().begin(if followed { memory } else { 0 }));
    }
}

/// That release returned.
#[cfg(feature = "diagnostics")]
pub(crate) fn release_ended() {
    if on() {
        let ended = RELEASING.try_with(|r| r.borrow_mut().end()).ok().flatten();
        release_path().released(ended);
    }
}

/// The heap's free function as it was ran for `at` and left `left` in `rax`.
#[cfg(feature = "diagnostics")]
pub(crate) fn heap_freed(at: usize, left: u64) {
    if on() {
        // (A free while the thread's locals are being dropped: one with no release under way.)
        let during = RELEASING.try_with(|r| r.borrow_mut().freed(at)).ok().flatten();
        let in_heap = crate::regions::in_wc_heap(at, 1);
        if !in_heap && during.is_none() {
            FREES_ELSEWHERE.fetch_add(1, Relaxed);
            return;
        }
        release_path().freed(left, in_heap, during);
    }
}

/// The release path's census as it stands.
#[cfg(feature = "diagnostics")]
fn release_path_now() -> ReleasePath {
    let mut path = release_path().clone();
    path.frees_elsewhere += FREES_ELSEWHERE.load(Relaxed);
    path
}

/// The census on or off for the tests' threads, whatever the environment says.
#[cfg(all(test, feature = "diagnostics"))]
pub(crate) mod forced {
    use std::sync::{Mutex, MutexGuard};

    use super::*;

    /// One test at a time counts in the process's census.
    static ONE: Mutex<()> = Mutex::new(());

    /// Until dropped: the census as forced for this thread.
    pub(crate) struct Held {
        _forced: crate::censuson::forced::Held,
        _one: Option<MutexGuard<'static, ()>>,
    }

    /// The census on (or off) for this thread until the answer is dropped,
    /// with every count of the process's census started again. One holder
    /// at a time: the others' threads have it off (the environment's word,
    /// unset in tests), so the counts are this test's alone.
    pub(crate) fn hold(on: bool) -> Held {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let forced = crate::censuson::forced::hold(on);
        let _ = seen();
        for part in &FLIGHTS {
            part.lock().unwrap_or_else(|e| e.into_inner()).by.clear();
        }
        Held { _forced: forced, _one: Some(one) }
    }

    /// The census on for a thread the holder of [`hold`] started.
    pub(crate) fn within() -> Held {
        Held { _forced: crate::censuson::forced::hold(true), _one: None }
    }

    /// The process's census, taken: the counters, the later counters, the
    /// release path (started again too).
    pub(crate) fn seen() -> ([u64; KINDS], More, ReleasePath) {
        let path = release_path_now();
        *release_path() = ReleasePath::default();
        FREES_ELSEWHERE.store(0, Relaxed);
        (CENSUS.take().0, CENSUS.take_more(), path)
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
    for line in taken_lines(&counts, frames) {
        tracing::debug!("{line}");
    }
    tracing::debug!("{}", race_line(&counts, frames));
    tracing::debug!("{}", region_line(&counts, frames));
    for line in release_lines(&release_path_now()) {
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
    if on() && crate::regions::meets_card_region(at, len.max(1)) {
        CENSUS.add(K::RegionReads, 1);
        CENSUS.add(K::RegionReadBytes, len as u64);
    }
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

    /// The creations' lines come first in [`more_lines`]: one per kind said.
    const CREATION_LINES: usize = 6;

    /// The log form: no line much past 200 characters.
    fn short<S: AsRef<str>>(lines: &[S]) {
        for line in lines {
            assert!(line.as_ref().len() <= 200, "{} characters: {}", line.as_ref().len(), line.as_ref());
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
        // Not as predicted: twice with no resource registered, once with one of another kind.
        census.creation(Kind::TakenRing, Kind::Mirrored, 1 << 20, false);
        census.creation(Kind::TakenRing, Kind::Mirrored, 0, false);
        census.creation(Kind::TakenRing, Kind::Taken, 0, true);
        census.creation(Kind::Object, Kind::Mirrored, 4096, true);
        let more = census.take_more();
        assert_eq!(more.created[Kind::TakenRing as usize], [4, 3 << 20, 1]);
        assert_eq!(more.not_agreed[Kind::TakenRing as usize], [2, 1]);
        assert_eq!(more.created[Kind::Object as usize], [1, 4096, 0]);
        assert_eq!(more.not_agreed[Kind::Object as usize], [0, 1]);
        let lines = more_lines(&more, 1.0);
        let nothing = "0.00 (0.00 MB; 0.00 registered as predicted, 0.00 with no resource registered, 0.00 registered as \
                       another kind)";
        assert_eq!(
            lines[..CREATION_LINES],
            [
                "  buffer creations that allocate, per frame, predicted taken ring members: 4.00 (3.15 MB; 1.00 registered \
                 as predicted, 2.00 with no resource registered, 1.00 registered as another kind)"
                    .to_owned(),
                format!("  buffer creations that allocate, per frame, predicted other taken buffers: {nothing}"),
                format!("  buffer creations that allocate, per frame, predicted readback objects: {nothing}"),
                "  buffer creations that allocate, per frame, predicted buffer objects: 1.00 (0.00 MB; 0.00 registered as \
                 predicted, 0.00 with no resource registered, 1.00 registered as another kind)"
                    .to_owned(),
                format!("  buffer creations that allocate, per frame, predicted mirrored: {nothing}"),
                format!("  buffer creations that allocate, per frame, predicted textures: {nothing}"),
            ]
        );
        short(&lines);
        let again = census.take_more();
        assert_eq!(again.created, [[0; 3]; crate::wcheap::KINDS]);
        assert_eq!(again.not_agreed, [[0; 2]; crate::wcheap::KINDS]);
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
        let lines = more_lines(&more, 1.0);
        assert_eq!(
            lines[CREATION_LINES..],
            [
                "  runs of texture memory of the heap read per frame at events, by reader: unmap event 14.0 (0.77 MB), lock \
                 event 0.0 (0.00 MB), video write-back 0.0 (0.00 MB), host copy made 0.0 (0.00 MB)",
                "  runs of texture memory of the heap read per frame otherwise, by reader: texture thread 0.0 (0.00 MB), \
                 drain 0.0 (0.00 MB), check 60.0 (0.40 MB)",
            ]
        );
        short(&lines);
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
        let lines = &more_lines(&more, 1.0)[CREATION_LINES + 2..];
        short(lines);
        assert_eq!(
            lines[0],
            "  texture uploads at events per frame, format 42 swizzle 5 3D 4-byte elements: 1.0 (0.15 MB of tiled bytes read, \
             0.15 MB uploaded)"
        );
        assert_eq!(
            lines[1],
            "  texture uploads at events per frame, format 71 swizzle 5 2D 8-byte elements: 2.0 (0.13 MB of tiled bytes read, \
             0.11 MB uploaded)"
        );
        assert!(census.take_more().shapes.is_empty());
    }

    #[test]
    fn uploads_of_shapes_past_the_table_are_not_kept() {
        let census = Census::new();
        let shape = |format: i32| UploadShape { format, swizzle: 5, dimension: "2D", element_bytes: 4 };
        for format in 0..SHAPES_MOST as i32 + 2 {
            census.upload(shape(format), 100, 100);
        }
        // A shape kept already still counts.
        census.upload(shape(0), 100, 100);
        let more = census.take_more();
        assert_eq!(more.shapes.len(), SHAPES_MOST);
        assert_eq!(more.shapes[0], (shape(0), [2, 200, 200]));
        assert!(more.shapes.iter().all(|(s, _)| s.format < SHAPES_MOST as i32), "{:?}", more.shapes);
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
        assert_eq!(f.opened(0x1000, 7, 100), Opened { asked: true, flying: true, recent: true });
        // A list uses it while that lock is open.
        assert!(f.used(0x1000, 8, 100));
        f.closed(0x1000);
        assert!(!f.used(0x1000, 9, 101));
        // Submission 10 finished: not in flight. The frame after the ask is recent, the one after that is not.
        assert_eq!(f.opened(0x1000, 10, 102), Opened { asked: true, flying: false, recent: true });
        f.closed(0x1000);
        assert_eq!(f.opened(0x1000, 10, 103), Opened { asked: true, flying: false, recent: false });
        f.closed(0x1000);
        // Submission 9 has not finished, three frames later: in flight, not recent.
        assert_eq!(f.opened(0x1000, 9, 104), Opened { asked: true, flying: true, recent: false });
        f.closed(0x1000);
        f.gone(0x1000);
        assert_eq!(f.opened(0x1000, 0, 104), Opened::default(), "a new buffer at the address: no list asked for it");
    }

    /// What the hooks do once the census is on, with the clocks given: each event reaches its own counter.
    #[test]
    fn taken_buffer_events_reach_their_counters() {
        let census = Census::new();
        let mut f = Flights::default();
        // A ring member: asked for with submission 7 the last started (carried by 8 at the earliest).
        note_used(&census, &mut f, 0x1000, 7, 100);
        // Its write lock opens the frame after, submission 8 finished: recent, not in flight.
        note_lock_opened(&census, &mut f, 0x1000, true, 8, 101);
        // Asked for under that lock (carried by 9 at the earliest).
        note_used(&census, &mut f, 0x1000, 8, 101);
        note_lock_closed(&census, &mut f, 0x1000, 4096, true, false);
        // Another taken buffer no list asked for: its lock is neither.
        note_lock_opened(&census, &mut f, 0x2000, false, 8, 101);
        note_lock_closed(&census, &mut f, 0x2000, 100, false, false);
        // The ring member again, two frames after its ask, submission 9 not finished: in flight, not recent.
        note_lock_opened(&census, &mut f, 0x1000, true, 8, 103);
        // The other one asked for, then locked the frame after with its work finished: recent only.
        note_used(&census, &mut f, 0x2000, 20, 103);
        note_lock_opened(&census, &mut f, 0x2000, false, 30, 104);
        let (counts, _) = census.take();
        let n = |k: K| counts[k as usize];
        assert_eq!((n(K::TakenUses), n(K::TakenUsedOpen)), (3, 1));
        assert_eq!((n(K::TakenLocksRing), n(K::TakenLocksRingAsked)), (2, 2));
        assert_eq!((n(K::TakenLocksOther), n(K::TakenLocksOtherAsked)), (2, 1));
        assert_eq!((n(K::TakenLockInFlight), n(K::TakenLockRecent)), (1, 2));
        assert_eq!((n(K::TakenCloseRing), n(K::TakenCloseRingBytes)), (1, 4096));
        assert_eq!((n(K::TakenCloseOther), n(K::TakenCloseOtherBytes)), (1, 100));
        // The lock closed: an ask after it is not under an open lock.
        note_used(&census, &mut f, 0x2000, 30, 104);
        note_used(&census, &mut f, 0x2000, 30, 104);
        note_lock_closed(&census, &mut f, 0x2000, 100, false, false);
        note_used(&census, &mut f, 0x2000, 30, 104);
        let (counts, _) = census.take();
        assert_eq!((counts[K::TakenUses as usize], counts[K::TakenUsedOpen as usize]), (3, 2));
    }

    /// A close on a buffer in a card region sends nothing up: counted apart from the bytes sent,
    /// whether a ring member or not, and the lock is closed for the asks all the same.
    #[test]
    fn a_lock_closed_in_the_card_region_is_counted_apart_from_the_bytes_sent_up() {
        let census = Census::new();
        let mut f = Flights::default();
        note_lock_opened(&census, &mut f, 0x1000, true, 8, 101);
        note_lock_closed(&census, &mut f, 0x1000, 4096, true, true);
        note_lock_opened(&census, &mut f, 0x2000, false, 8, 101);
        note_lock_closed(&census, &mut f, 0x2000, 100, false, true);
        // (The locks closed: an ask after them is not under an open lock.)
        note_used(&census, &mut f, 0x1000, 9, 101);
        let (counts, _) = census.take();
        let n = |k: K| counts[k as usize];
        assert_eq!((n(K::TakenCloseRegion), n(K::TakenCloseRegionBytes)), (2, 4196));
        assert_eq!((n(K::TakenCloseRing), n(K::TakenCloseRingBytes)), (0, 0));
        assert_eq!((n(K::TakenCloseOther), n(K::TakenCloseOtherBytes)), (0, 0));
        assert_eq!((n(K::TakenUses), n(K::TakenUsedOpen)), (1, 0));
    }

    #[test]
    fn taken_buffers_line() {
        let census = Census::new();
        census.add(K::TakenUses, 900);
        census.add(K::TakenUsedOpen, 1);
        census.add(K::TakenLocksRing, 8);
        census.add(K::TakenLocksRingAsked, 7);
        census.add(K::TakenLocksOther, 4);
        census.add(K::TakenLocksOtherAsked, 3);
        census.add(K::TakenLockInFlight, 2);
        census.add(K::TakenLockRecent, 5);
        census.add(K::TakenCloseRing, 8);
        census.add(K::TakenCloseRingBytes, 7_790_000);
        census.add(K::TakenCloseRegion, 6);
        census.add(K::TakenCloseRegionBytes, 5_500_000);
        let (counts, _) = census.take();
        let lines = taken_lines(&counts, 1.0);
        assert_eq!(
            lines,
            [
                "  taken buffers per frame: asks by lists for their copies 900.0, 1.00 of them under an open write lock",
                "  taken buffers per frame: write locks opened on ring members 8.0 (7.0 on a buffer a list had asked for), on \
                 others 4.0 (3.0)",
                "  taken buffers per frame, of those write locks: at least 2.00 opened while work using the buffer had not \
                 finished on the card (a lower bound), 5.00 opened in the frame of an ask or the one after",
                "  taken buffers per frame, sent up at a write lock's close: ring members 8.0 (7.79 MB), others 0.0 (0.00 \
                 MB); not sent, in the card region: 6.0 (5.50 MB)",
            ]
        );
        short(&lines);
    }

    #[test]
    fn a_texture_event_is_counted_while_the_previous_upload_may_not_have_finished() {
        let census = Census::new();
        // The previous upload carried by submission 8 at the earliest, 7 finished: counted. With 11 the last
        // started, this event's upload is carried by 12 at the earliest.
        assert_eq!(note_texture_event(&census, 8, 1000, 11, 7), 12);
        // Submission 8 finished: not counted.
        assert_eq!(note_texture_event(&census, 8, 500, 11, 8), 12);
        // The address's first event.
        assert_eq!(note_texture_event(&census, 0, 500, 0, 0), 1);
        let (counts, _) = census.take();
        assert_eq!((counts[K::TexRace as usize], counts[K::TexRaceBytes as usize]), (1, 1000));
    }

    #[test]
    fn texture_race_line() {
        let census = Census::new();
        census.add(K::TexRace, 3);
        census.add(K::TexRaceBytes, 165_000);
        let (counts, _) = census.take();
        assert_eq!(
            race_line(&counts, 1.0),
            "  texture events per frame at an address whose previous upload's submission may not have finished on the \
             card: 3.00 (0.17 MB)"
        );
    }

    #[test]
    fn release_path_counts_the_frees_of_each_release_and_what_the_free_left() {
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
        // A release not followed inside a followed one: a free of another address is still one made inside
        // a followed release, not one with none under way.
        open.begin(0xA000);
        open.begin(0);
        assert_eq!(open.freed(0xB000), Some(During::Other));
        path.freed(1, true, Some(During::Other));
        path.released(open.end());
        path.released(open.end());
        // A null free inside a followed release (the free function does nothing for it): counted apart,
        // not as a free of another address.
        open.begin(0xC000);
        assert_eq!(open.freed(0), Some(During::Null));
        path.freed(9, false, Some(During::Null));
        path.freed(1, true, open.freed(0xC000));
        path.released(open.end());
        // A null free with no release under way.
        assert_eq!(open.freed(0), None);
        path.freed(9, false, None);
        // An end with no beginning counts nothing.
        assert_eq!(open.end(), None);
        path.released(None);
        assert_eq!((path.releases, path.one, path.none, path.many), (7, 3, 3, 1));
        assert_eq!((path.other_frees, path.null_frees, path.apart), (2, 1, 2));
        assert_eq!((path.frees, path.frees_elsewhere), (9, 3));
        // Of the 9 frees of heap addresses: the first one, and the one inside the release not followed.
        assert_eq!(path.frees_outside, 2);
        assert_eq!(path.left.kept, vec![(1, 8), (0, 1)]);
        assert_eq!(path.matching.kept, vec![(1, 4), (0, 1)]);
        let lines = release_lines(&path);
        assert_eq!(
            lines,
            [
                "  release path since the start, buffer memory of the heap's kinds: 7 releases seen, 3 with exactly one free \
                 of the record's memory inside, 3 with none, 1 with more than one",
                "  release path since the start: 2 frees of other addresses inside a followed release (null frees there, \
                 counted apart: 1); 2 releases of other records (no memory, or another heap's kind) not followed",
                "  release path since the start: 9 frees of heap addresses, 2 of them with no followed release under way on \
                 the thread; 3 frees of addresses outside the heap",
                "  release path since the start, rax left by the free function (not a value the title reads; information \
                 only) after frees of heap addresses: 0x1 x 8, 0x0 x 1",
                "  release path since the start, rax left by the free function (not a value the title reads; information \
                 only) after frees of a release's memory: 0x1 x 4, 0x0 x 1",
            ]
        );
        short(&lines);
    }

    #[test]
    fn leftover_values_past_the_table_are_counted_as_other() {
        let mut r = Leftovers::default();
        assert_eq!(r.words(), "nothing");
        for value in 0..LEFT_MOST as u64 + 3 {
            r.note(value);
        }
        r.note(3);
        assert_eq!(r.kept.len(), LEFT_MOST);
        assert_eq!((r.kept[3], r.other), ((3, 2), 3));
        // Most often first; the values past the table together.
        assert!(r.words().starts_with("0x3 x 2, 0x0 x 1, "), "{}", r.words());
        assert!(r.words().ends_with(", 0x7 x 1, other values x 3"), "{}", r.words());
    }

    /// Each hook counts with the census on and counts nothing with it off.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn hooks_count_only_with_the_census_on() {
        use crate::wcheap::Kind;
        const BASE: usize = 0x7000_4000_0000;
        crate::regions::reserved(BASE, 0x1_0000, 0x2000_3000, 0x283, 0x2404, false);
        let shape = UploadShape { format: 1, swizzle: 5, dimension: "2D", element_bytes: 4 };
        let all = || {
            creation(Kind::Taken, Kind::Taken, 100, true);
            texture_read(TexReader::Unmap, BASE as u64, &[(0, 0x100)]);
            upload(shape, 100, 100);
            taken_used(true, false, BASE as u64 + 0x1000);
            taken_lock_opened(BASE + 0x1000, true);
            taken_lock_closed(BASE + 0x1000, 100, true, false);
            taken_gone(BASE + 0x1000);
            // An event whose address's previous upload cannot have finished (no submission has).
            texture_event(u64::MAX, 100);
            release_began(BASE, true);
            heap_freed(BASE, 1);
            release_ended();
        };
        {
            let _off = forced::hold(false);
            all();
            let seen = forced::seen();
            assert_eq!(seen.0, [0; KINDS]);
            assert_eq!(seen.1, More::default());
            assert_eq!(seen.2, ReleasePath::default());
        }
        let _on = forced::hold(true);
        all();
        let (counts, more, path) = forced::seen();
        let n = |k: K| counts[k as usize];
        assert_eq!(more.created[Kind::Taken as usize], [1, 100, 1]);
        assert_eq!(more.tex[TexReader::Unmap as usize], [1, 0x100]);
        assert_eq!(more.shapes, vec![(shape, [1, 100, 100])]);
        assert_eq!((n(K::TakenUses), n(K::TakenLocksRing), n(K::TakenLocksRingAsked), n(K::TakenCloseRing)), (1, 1, 1, 1));
        assert_eq!((n(K::TexRace), n(K::TexRaceBytes)), (1, 100));
        assert_eq!((path.releases, path.one, path.frees), (1, 1, 1));
    }

    /// A list's ask is noted for a taken buffer only, by the buffer's start.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn an_ask_is_noted_for_a_taken_buffer_only() {
        const BASE: usize = 0x7000_7000_0000;
        crate::regions::reserved(BASE, 0x1_0000, 0x2000_3000, 0x283, 0x2404, false);
        let _on = forced::hold(true);
        taken_used(false, false, BASE as u64);
        assert_eq!(forced::seen().0[K::TakenUses as usize], 0);
        // A readback object's copy is taken too: its locks are never followed, and its asks are not either.
        taken_used(true, true, BASE as u64);
        assert_eq!(forced::seen().0[K::TakenUses as usize], 0, "a readback object's copy");
        // Nor are those of a taken copy of memory outside the write-combined heap.
        taken_used(true, false, 0x5000);
        assert_eq!(forced::seen().0[K::TakenUses as usize], 0, "memory outside the heap");
        taken_used(true, false, BASE as u64);
        taken_lock_opened(BASE, false);
        let counts = forced::seen().0;
        assert_eq!(
            (counts[K::TakenUses as usize], counts[K::TakenLocksOther as usize], counts[K::TakenLocksOtherAsked as usize]),
            (1, 1, 1)
        );
    }

    /// The release path through the hooks: the releases are followed per thread, the frees of each one's
    /// memory are its own, and what the free function left in `rax` is kept as given.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn release_path_hooks_follow_each_thread_s_releases() {
        const BASE: usize = 0x7000_5000_0000;
        crate::regions::reserved(BASE, 0x1_0000, 0x2000_3000, 0x283, 0x2404, false);
        let _on = forced::hold(true);
        // A followed release with one free of its memory and one of another address.
        release_began(BASE, true);
        heap_freed(BASE, 0x11);
        heap_freed(BASE + 0x1000, 0x22);
        release_ended();
        // A release not followed: its free is one with no followed release under way.
        release_began(BASE + 0x2000, false);
        heap_freed(BASE + 0x2000, 0x33);
        release_ended();
        // A free of the memory of a release under way here, made by another thread: not this release's.
        release_began(BASE + 0x3000, true);
        std::thread::scope(|s| {
            s.spawn(|| {
                let _on = forced::within();
                heap_freed(BASE + 0x3000, 0x44);
            });
        });
        release_ended();
        // Frees outside the heap with no release under way.
        heap_freed(0x9000, 0x55);
        heap_freed(0x9000, 0x55);
        let path = forced::seen().2;
        assert_eq!((path.releases, path.one, path.none, path.many, path.apart), (2, 1, 1, 0, 1));
        assert_eq!((path.other_frees, path.frees, path.frees_outside, path.frees_elsewhere), (1, 4, 2, 2));
        assert_eq!(path.matching.kept, vec![(0x11, 1)]);
        assert_eq!(path.left.kept, vec![(0x11, 1), (0x22, 1), (0x33, 1), (0x44, 1)]);
    }

    /// With the census off a texture event reads no submission number and leaves the address's as it was.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_texture_event_changes_nothing_with_the_census_off() {
        let _off = forced::hold(false);
        assert_eq!(texture_event(7, 100), 7);
        assert_eq!(forced::seen().0, [0; KINDS]);
    }

    /// A read of the heap is kept at the place in the layer that asked for the bytes, through both of the
    /// reader's entries: the one that fills a slice and the one given the destination's first byte (what a
    /// write in place calls, `crate::cardwrite`). Neither is kept at the reader itself, where every read
    /// would be one site.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_read_of_title_memory_is_kept_at_the_place_that_asked() {
        const BASE: usize = 0x7000_8000_0000;
        crate::regions::reserved(BASE, 0x1_0000, 0x2000_3000, 0x283, 0x2404, false);
        let _on = forced::hold(true);
        let _ = CENSUS.take();
        // Nothing is mapped there: the reads fail, and are counted before they are tried.
        let mut into = [0u8; 16];
        let slice = std::panic::Location::caller();
        let _ = crate::host::read_title(BASE as *const u8, &mut into);
        let first_byte = std::panic::Location::caller();
        let _ = unsafe { crate::host::read_title_to((BASE + 0x100) as *const u8, into.as_mut_ptr(), 8) };
        let sites = CENSUS.take().1;
        assert_eq!(
            sites.iter().map(|s| (s.file, s.line, s.reads, s.bytes)).collect::<Vec<_>>(),
            vec![(slice.file(), slice.line() + 1, 1, 16), (first_byte.file(), first_byte.line() + 1, 1, 8)]
        );
    }

    #[test]
    fn region_reads_line() {
        let census = Census::new();
        census.add(K::RegionReads, 2);
        census.add(K::RegionReadBytes, 8192);
        let (counts, _) = census.take();
        assert_eq!(region_line(&counts, 1.0), "  card region per frame: layer reads 2.0 (0.01 MB) (expected 0)");
        assert_eq!(region_line(&[0; KINDS], 4.0), "  card region per frame: layer reads 0.0 (0.00 MB) (expected 0)");
    }

    /// A read of title memory by the layer that lies in the card region is counted there (and at its
    /// place, as any read of the heap); a read of the title's own reservation is not.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_layer_read_of_the_card_region_is_counted() {
        const HEAP: usize = 0x7001_8000_0000;
        const CARD: usize = 0x7001_9000_0000;
        crate::regions::reserved(HEAP, 0x1_0000, 0x2000_3000, 0x283, 0x2404, false);
        crate::regions::card_region(CARD, 0x1_0000);
        let _on = forced::hold(true);
        // Nothing is mapped at either: the reads fail, and are counted before they are tried.
        let mut into = [0u8; 16];
        let _ = crate::host::read_title(HEAP as *const u8, &mut into);
        let _ = crate::host::read_title((CARD + 0x100) as *const u8, &mut into);
        let _ = crate::host::read_title((CARD + 0x200) as *const u8, &mut into[..8]);
        // A read across the region's end: it reads bytes of the region.
        let _ = crate::host::read_title((CARD + 0x1_0000 - 4) as *const u8, &mut into[..12]);
        let (counts, sites) = CENSUS.take();
        assert_eq!((counts[K::RegionReads as usize], counts[K::RegionReadBytes as usize]), (3, 36), "the region's three");
        let kept: Vec<(u64, u64)> = sites.iter().map(|s| (s.reads, s.bytes)).collect();
        assert_eq!(kept, vec![(1, 16), (1, 16), (1, 12), (1, 8)], "all four are reads of the heap, each at its place");
    }

    #[test]
    fn lines_say_when_the_layer_read_nothing_of_the_heap() {
        let said = lines(&[0; KINDS], &[], 1.0);
        assert_eq!(said.last().map(String::as_str), Some("  layer reads: none"));
    }
}
