//! Buffers the GPU writes and the title's CPU reads.
//!
//! **Readback objects** ([`Readback`](readbacks::Readback)): the buffers the title creates with the readback mark and
//! a GPU-write bind, in either heap (the readback rings). Each is taken as the GPU's at its creation
//! (`crate::wcheap::registering`): one card buffer, never refreshed, asked about, snapshotted or compared. The ranges
//! a list declares written in it (shader writes, copies into it: `crate::shadow::Shadow::gpu_writes`) are copied
//! behind the submission, in a list of this module's, and land at the title's address once it has run. The title's
//! read lock waits for nothing: it finds the newest copy landed. A lock's close compares title memory with what the
//! layer last left there: a CPU write (the particle triangle collection's seed) goes up whole to the card.

use windows::Win32::Graphics::Direct3D12::*;

use crate::host::{Host, HostList};

pub(crate) mod readbacks;

// ----- The copies -----

/// The list behind submission `number` of `runs` that copies the readback objects' ranges they wrote (`readbacks`)
/// into their read-back buffers.
pub(crate) fn behind(host: &Host, runs: &[&HostList], number: u64) -> Option<ID3D12CommandList> {
    let last = runs.last()?;
    // The readback objects the runs' lists wrote, and the check's compares.
    let buffer_copies = readbacks::copies(host, runs, number);
    if buffer_copies.is_empty() {
        return None;
    }
    let frame = crate::frame::current();
    let list = last.record_behind(|list| {
        readbacks::record(list, &buffer_copies);
    });
    let Some(list) = list else {
        readbacks::not_recorded(&buffer_copies);
        return None;
    };
    readbacks::recorded(last, buffer_copies, frame);
    Some(list)
}

// ----- The report -----

/// The frame lines (diagnostics; `crate::copystat`).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    readbacks::report(frames);
}
