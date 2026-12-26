//! Reads that lie one behind the other in a file, had with one read of the
//! drive (`LEONIDA_DSTORAGE_TOGETHER`).
//!
//! The title asks for most of what it streams in pieces of 64 KiB unpacked,
//! some 35 KiB in the file, one behind the other, and each was a read of its
//! own. A drive that is behind answers so many reads a second, and hardly fewer
//! where each has more. So a worker that takes a read while more wait than there
//! are workers takes those right behind it in the same queue and file with it
//! ([`super::Lanes::start_behind`]), up to [`TOGETHER`], has them with one read
//! ([`Span`]) and decodes each into its place. Each stays a request of its own:
//! its staging, its status, its failure. If the one read fails each is read by
//! itself, and one that does not decode is read again as ever
//! (`super::inflate_cache`).
//!
//! Not the textures packed the console's way: those are large by themselves and
//! may come from the store of decoded results. The bytes are read at the first
//! piece that wants them, from that one on: pieces the memory still holds
//! decoded read nothing.
//!
//! Measured outside the game (NVMe, RTX 4070 Laptop PC, bytes not in Windows'
//! cache, four threads as an 8 GB card has): 570 to 620 MB/s piece by piece, 900
//! to 1,000 with three to a read, 1,300 with seven.
//!
//! Adapted from a GPL-3.0-or-later port (`docs/credits.md`).

use std::cell::OnceCell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use super::{File, Instance, Job, Lanes, Request, Scratch, ZLIB, staging_bytes};

/// All of what one read of the drive has. One worker decodes it: not too much.
const TOGETHER: u64 = 256 << 10;
/// What lies between two pieces is read, too.
const GAP: u64 = 4 << 10;

/// `LEONIDA_DSTORAGE_TOGETHER`: off unless asked for. Can go by turns
/// (`LEONIDA_TURNS`).
static ON: leonida_gpu::turns::Switch = leonida_gpu::turns::Switch::off_by_default("LEONIDA_DSTORAGE_TOGETHER");

pub(super) fn on() -> bool {
    cfg!(test) || ON.on()
}

/// Which bytes of which file a request wants, if one read of the drive may have
/// them and others beside them.
fn piece(request: &Request) -> Option<(*mut Instance<File>, u64, u64)> {
    let fits = request.options & !ZLIB == 0 && request.source_size > 0 && request.destination_size > 0 && !request.destination.is_null();
    let end = request.offset.checked_add(u64::from(request.source_size))?;
    Some((request.file_source().filter(|_| fits)?, request.offset, end))
}

impl Lanes {
    /// Starts the reads that go with `first`, just started: the next ones of its
    /// queue as long as they lie right behind each other in its file, while more
    /// reads wait than there are workers and staging has room. Its worker runs
    /// them all, and is busy until the last ([`Job::more`]).
    pub(super) fn start_behind(&mut self, first: &mut Job) -> Vec<Job> {
        let mut all: Vec<Job> = Vec::new();
        let Some((file, from, mut end)) = piece(&first.request) else { return all };
        // (None goes before one that waits for staging.)
        if self.blocked.is_some() || self.lanes.values().map(|lane| lane.reads.len()).sum::<usize>() <= self.primary_workers {
            return all;
        }
        while let Some((_, next, ..)) = self.lanes.get(&first.lane).and_then(|lane| lane.reads.front()) {
            let Some((other, at, its_end)) = piece(next) else { break };
            let behind = other == file && (end..=end + GAP).contains(&at) && its_end - from <= TOGETHER;
            if !behind || self.staged.saturating_add(staging_bytes(next)) > self.staging {
                break;
            }
            let Some(mut job) = self.begin(first.lane, None) else { break };
            job.burst = first.burst;
            end = its_end;
            all.last_mut().unwrap_or(&mut *first).more = true;
            all.push(job);
        }
        all
    }
}

/// What reads started together ([`Lanes::start_behind`]) have with one read of
/// the drive.
pub(super) struct Span {
    /// The file's byte after the last of them.
    end: u64,
    /// The bytes from the first piece that wanted them on, and where they begin;
    /// none: they could not be read, and each piece is by itself.
    had: OnceCell<Option<(u64, Scratch)>>,
}

impl Span {
    pub(super) fn of(behind: &[Job]) -> Option<Span> {
        let (.., end) = piece(&behind.last()?.request)?;
        Some(Span { end, had: OnceCell::new() })
    }

    /// The bytes of `request`, one of them, as the file has them.
    pub(super) fn bytes(&self, request: &Request) -> Option<&[u8]> {
        let (file, at, end) = piece(request)?;
        let read = || {
            let mut bytes = Scratch::read(self.end.checked_sub(at)?.try_into().ok()?).ok()?;
            // SAFETY: a file object we created; `QueuedRequest` holds a reference on it until the request finishes.
            unsafe { &*file }.state.read_at(&mut bytes, at).ok()?;
            READS.fetch_add(1, Relaxed);
            BYTES.fetch_add(bytes.len() as u64, Relaxed);
            Some((at, bytes))
        };
        let (from, bytes) = self.had.get_or_init(read).as_ref()?;
        let part = bytes.get(at.checked_sub(*from)? as usize..(end - from) as usize)?;
        PIECES.fetch_add(1, Relaxed);
        Some(part)
    }
}

/// Since the last line: reads of the drive for several pieces, the pieces they
/// had, and their bytes.
static READS: AtomicU64 = AtomicU64::new(0);
static PIECES: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

/// The counts since the last line, `past` ago.
pub(super) fn say(past: Duration) {
    let [reads, pieces, bytes] = [&READS, &PIECES, &BYTES].map(|c| c.swap(0, Relaxed));
    if reads != 0 {
        tracing::info!(
            "dstorage: reads one behind the other had together over {:.1} s (LEONIDA_DSTORAGE_TOGETHER): {pieces} of them in {reads} \
             reads of the drive, {:.1} MB",
            past.as_secs_f64(),
            bytes as f64 / 1e6,
        );
    }
}
