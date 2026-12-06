//! Streamed resources' physical chunks: written once by the loader, final from their placement to their release
//! (`LEONIDA_STREAMED_FINALS=1`, off by default). The mechanism is [`crate::finals`]; this module holds what the
//! pager says.
//!
//! Ported from CNF-Larp (GPL-3.0-or-later), `crates/larp-gpu/src/streamed.rs`, with Moon's leave: the placement and
//! release events and the pager's two windows. CNF's `pieces`, `texevents` and the giving up of loaded textures'
//! pages (`give_up`, `mips::placed_pages`) are not part of this step; nor is its vertex-copy `filled`.
//!
//! **What the title says.** Every streamed resource is placed by its store's place function on the streaming thread,
//! and every place function ends with `xmem_pager_writeback_ranges_if_unaliased_q(map)`: the walk of the map's
//! physical chunks that writes their cache lines back on the console when the pager's two windows are one. CNF found
//! no place function that writes a physical chunk and no code that writes one afterwards. A chunk goes back to the
//! pager through `xmem_stream_free_single_chunk_q(address, size, is_physical)`, or, below 0x801 bytes (a chunk of the
//! tiny slab) and for a map with a page count, through `xmem_resource_map_release_q`. A freed range can be handed
//! out again at once, also to owners that write it and are never placed. (`leonida-loader`'s `streamed` hooks the
//! three functions, per build, and calls [`placed`] and [`released`].)
//!
//! **Where the GPU reads a chunk.** The map names a chunk by its address in the pager's CPU window (window A); the
//! title moves an address `x` with `A <= x < A + size` to `x - A + B` in the GPU window (window B) when it hands one
//! to the GPU. The registry holds a range at the address the GPU is given ([`Windows::bound`]), which is where host
//! copies are keyed.
//!
//! What is not done here, and is for the steps that follow (see the commit): loaded textures' pages given up, the
//! buffers of a chunk read at their own address, the title's events for textures, the write-combined heap.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use crate::finals::Ended;

/// The pager's windows, as the title's globals hold them at a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Windows {
    /// Window A's base (`xmem_pager_cpu_window_A`).
    pub cpu: usize,
    /// The bytes of each window (`xmem_pager_window_size`).
    pub size: usize,
    /// Window B's base (`xmem_pager_gpu_window_B`).
    pub gpu: usize,
}

impl Windows {
    /// The address the GPU is given for title address `at`: moved from window A to window B; else itself.
    pub fn bound(&self, at: usize) -> usize {
        if at >= self.cpu && at - self.cpu < self.size {
            at - self.cpu + self.gpu
        } else {
            at
        }
    }
}

/// The windows last told ([`placed`], [`released`]): our own writes into window A are found in the registry
/// through them.
static WINDOWS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

fn windows() -> Option<Windows> {
    let w = Windows {
        cpu: WINDOWS[0].load(Relaxed),
        size: WINDOWS[1].load(Relaxed),
        gpu: WINDOWS[2].load(Relaxed),
    };
    (w.size != 0).then_some(w)
}

fn note_windows(w: Windows) {
    if WINDOWS[1].load(Relaxed) == w.size
        && WINDOWS[0].load(Relaxed) == w.cpu
        && WINDOWS[2].load(Relaxed) == w.gpu
    {
        return;
    }
    WINDOWS[0].store(w.cpu, Relaxed);
    WINDOWS[2].store(w.gpu, Relaxed);
    WINDOWS[1].store(w.size, Relaxed);
    tracing::info!(
        cpu = format_args!("{:#x}", w.cpu),
        gpu = format_args!("{:#x}", w.gpu),
        size = format_args!("{:#x}", w.size),
        "streamed chunks: the pager's windows (a chunk's range is kept at its window-B address, which the GPU is given)"
    );
}

/// The window-B address of title address `at` if it lies in window A (a write of ours there meets a chunk's final
/// range at that address).
pub(crate) fn alias(at: usize) -> Option<usize> {
    let w = windows()?;
    let bound = w.bound(at);
    (bound != at).then_some(bound)
}

/// The title placed a resource whose physical chunks are `chunks` (address in window A as its map names it,
/// bytes): each is final from now on, with a new generation, in place of any final range it overlaps. Called from
/// the hook of `xmem_pager_writeback_ranges_if_unaliased_q`, on the thread whose place constructors ran, before the
/// title's own function runs.
pub fn placed(windows: Windows, chunks: &[(usize, usize)]) {
    note_windows(windows);
    for &(title, size) in chunks {
        if title == 0 || size == 0 {
            continue;
        }
        let start = windows.bound(title);
        let Some(end) = start.checked_add(size) else {
            continue;
        };
        crate::finals::make(start, end, title);
    }
}

/// Which of the title's releases a [`released`] is.
#[derive(Clone, Copy, Debug)]
pub enum Release {
    /// `xmem_stream_free_single_chunk_q` of a physical chunk.
    Chunk,
    /// A physical chunk of a map `xmem_resource_map_release_q` releases other than through that function.
    InMap,
}

/// The title gives the physical chunk at `title` (window A), `size` bytes, back to the pager: what is final there
/// stops being so. Called before the title's function runs, so before the range can be handed out again.
pub fn released(windows: Windows, title: usize, size: usize, _how: Release) {
    note_windows(windows);
    let start = windows.bound(title);
    crate::finals::end(start, start.saturating_add(size.max(1)), Ended::Released);
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: usize = 0x7100_0000_0000;
    const B: usize = 0x7200_0000_0000;
    const WINDOWS: Windows = Windows {
        cpu: A,
        size: 0x1000_0000,
        gpu: B,
    };

    #[test]
    fn an_address_of_window_a_is_given_to_the_gpu_in_window_b() {
        assert_eq!(WINDOWS.bound(A + 0x123), B + 0x123);
        assert_eq!(
            WINDOWS.bound(A + 0x1000_0000),
            A + 0x1000_0000,
            "past the window"
        );
        assert_eq!(WINDOWS.bound(A - 1), A - 1, "before it");
        assert_eq!(WINDOWS.bound(B + 8), B + 8, "an address of window B stays");
    }

    #[test]
    fn placed_chunks_are_final_at_the_address_the_gpu_is_given() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        placed(
            WINDOWS,
            &[
                (A + 0x10000, 0x8000),
                (0, 0x100),
                (A + 0x40000, 0),
                (A + 0x50000, 0x1000),
            ],
        );
        // Window B holds them; empty and null chunks were left out.
        assert!(crate::finals::covers(B + 0x10000, B + 0x18000));
        assert!(crate::finals::covers(B + 0x50000, B + 0x51000));
        assert!(!crate::finals::covers(A + 0x10000, A + 0x18000));
        assert_eq!(crate::finals::stats().ranges, 2);
    }

    #[test]
    fn a_release_ends_the_chunks_range_and_not_its_neighbours() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        placed(WINDOWS, &[(A + 0x10000, 0x8000), (A + 0x18000, 0x8000)]);
        released(WINDOWS, A + 0x10000, 0x8000, Release::Chunk);
        assert!(!crate::finals::covers(B + 0x10000, B + 0x10001));
        assert!(crate::finals::covers(B + 0x18000, B + 0x20000));
    }

    /// The registry's span holds window B only (as in a run: `clear_for_tests` narrows it again). Before the fix
    /// `finals::written` tested the window-A address against that span and stopped there; this test passed only
    /// when run after others that had widened the span.
    #[test]
    fn our_write_into_window_a_ends_the_range_kept_at_window_b() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        placed(WINDOWS, &[(A + 0x10000, 0x8000)]);
        assert!(!crate::finals::touches(A + 0x12000, A + 0x12010), "window A lies outside the span");
        crate::finals::written(A + 0x12000, 0x10);
        assert!(!crate::finals::covers(B + 0x10000, B + 0x10001));
        assert_eq!(crate::finals::stats().ranges, 0);
    }

    #[test]
    fn a_copy_that_held_a_chunk_takes_it_again_after_our_write_into_window_a() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        placed(WINDOWS, &[(A + 0x10000, 0x8000)]);
        let held = crate::finals::Held::default();
        for (a, b, f) in crate::finals::plan(&held, B + 0x10000, B + 0x18000).unwrap().take {
            held.mark(&f, a, b);
        }
        assert!(crate::finals::all_held(&held, B + 0x10000, B + 0x18000));
        // A file read of ours lands in the chunk at the address the title's map names (window A).
        crate::finals::written(A + 0x17ff0, 0x10);
        assert!(
            !crate::finals::all_held(&held, B + 0x10000, B + 0x18000),
            "the copy must not pass over bytes we just wrote"
        );
        assert!(crate::finals::plan(&held, B + 0x10000, B + 0x18000).is_none());
    }

    #[test]
    fn a_release_of_a_range_that_was_never_placed_is_nothing() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        released(WINDOWS, A + 0x30000, 0x1000, Release::InMap);
        assert_eq!(crate::finals::stats().ranges, 0);
    }
}
