
//! Streamed resources' physical chunks: written once by the loader, final from their placement to their release
//! (`LEONIDA_STREAMED_FINALS=1`, off by default). The mechanism is [`crate::finals`]; this module holds what the
//! pager says.
//!
//! The placement and release events and the pager's two windows. Pieces, texture events, the giving up of
//! loaded textures' pages and a vertex-copy fill are not part of this step.
//!
//! **What the title says.** Every streamed resource is placed by its store's place function on the streaming thread,
//! and every place function ends with `xmem_pager_writeback_ranges_if_unaliased_q(map)`: the walk of the map's
//! physical chunks that writes their cache lines back on the console when the pager's two windows are one. No place
//! function was found that writes a physical chunk and no code that writes one afterwards. A chunk goes back to the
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

/// A chunk under this many bytes is one of the tiny slab's (`leonida-loader`'s `streamed::TINY`).
pub(crate) const TINY: usize = 0x801;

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
///
/// Only the whole pages of a chunk (`crate::watch::PAGE`, the write watch's) are made final; its edges, and a
/// chunk with no whole page, are left to the write watch and the guards as before. A run with the check
/// (`LEONIDA_STREAMED_FINALS_CHECK`, RTX 3090, beta 9496ac556c) found 278 ranges changed while final, 64 B to
/// 192 KiB, median 5.9 KiB, 11 of them multiples of 4 KiB: chunks of the tiny slab and sub-allocations that share
/// their page with bytes handed out again without a release the hooks hear. Big chunks, where the saving is, keep
/// nearly all their bytes final.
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
        // The placement replaces what was final under any of its bytes, edges and sub-page chunks included: the
        // tiny slab hands a range to another resource with no release the hooks hear.
        crate::finals::replaced(start, end);
        let (from, to) = whole_pages(start, end);
        if from >= to {
            crate::finals::left_to_guards(size, true);
            continue;
        }
        if size != to - from {
            crate::finals::left_to_guards(size - (to - from), false);
        }
        crate::finals::make_chunk(from, to, (size, start % crate::watch::PAGE));
    }
}

/// The whole pages (`crate::watch::PAGE`) of `[start, end)`: empty (`from >= to`) if there is none.
fn whole_pages(start: usize, end: usize) -> (usize, usize) {
    let page = crate::watch::PAGE;
    (start.div_ceil(page).saturating_mul(page), end / page * page)
}

/// The title finished writing the vertices of a vertex-buffer editor copy
/// whose vertex buffer is `len` bytes at `memory` (0 if the owner has no
/// copy): its bytes go up into the buffer's piece (`crate::pieces`). Called
/// by the loader's detours of the three fill functions, after each returns.
pub fn filled(windows: Windows, memory: usize, len: usize) {
    if memory == 0 || len == 0 {
        return;
    }
    note_windows(windows);
    crate::pieces::filled(memory, len);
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
                (A + 0x100000, 0x80000),
                (0, 0x100),
                (A + 0x400000, 0),
                (A + 0x500000, 0x10000),
            ],
        );
        // Window B holds them; empty and null chunks were left out.
        assert!(crate::finals::covers(B + 0x100000, B + 0x180000));
        assert!(crate::finals::covers(B + 0x500000, B + 0x510000));
        assert!(!crate::finals::covers(A + 0x100000, A + 0x180000));
        assert_eq!(crate::finals::stats().ranges, 2);
    }

    #[test]
    fn a_release_ends_the_chunks_range_and_not_its_neighbours() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        placed(WINDOWS, &[(A + 0x100000, 0x80000), (A + 0x180000, 0x80000)]);
        released(WINDOWS, A + 0x100000, 0x80000, Release::Chunk);
        assert!(!crate::finals::covers(B + 0x100000, B + 0x100010));
        assert!(crate::finals::covers(B + 0x180000, B + 0x200000));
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
        placed(WINDOWS, &[(A + 0x100000, 0x80000)]);
        assert!(!crate::finals::touches(A + 0x120000, A + 0x120100), "window A lies outside the span");
        crate::finals::written(A + 0x120000, 0x10);
        assert!(!crate::finals::covers(B + 0x100000, B + 0x100010));
        assert_eq!(crate::finals::stats().ranges, 0);
    }

    #[test]
    fn a_copy_that_held_a_chunk_takes_it_again_after_our_write_into_window_a() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        placed(WINDOWS, &[(A + 0x100000, 0x80000)]);
        let held = crate::finals::Held::default();
        for (a, b, f) in crate::finals::plan(&held, B + 0x100000, B + 0x180000).unwrap().take {
            held.mark(&f, a, b);
        }
        assert!(crate::finals::all_held(&held, B + 0x100000, B + 0x180000));
        // A file read of ours lands in the chunk at the address the title's map names (window A).
        crate::finals::written(A + 0x17ff00, 0x10);
        assert!(
            !crate::finals::all_held(&held, B + 0x100000, B + 0x180000),
            "the copy must not pass over bytes we just wrote"
        );
        assert!(crate::finals::plan(&held, B + 0x100000, B + 0x180000).is_none());
    }

    #[test]
    fn a_release_of_a_range_that_was_never_placed_is_nothing() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        released(WINDOWS, A + 0x300000, 0x10000, Release::InMap);
        assert_eq!(crate::finals::stats().ranges, 0);
    }

    #[test]
    fn only_the_whole_pages_of_a_chunk_are_final_and_the_rest_is_left_to_the_guards() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        let page = crate::watch::PAGE;
        // The sizes the check found changed (1 408, 960, 3 712 bytes, a 5.9 KiB one): no whole page, not final.
        placed(WINDOWS, &[(A + 0x100, 1408), (A + 2 * page, 960), (A + 3 * page + 0x40, 3712), (A + 4 * page, 6042)]);
        assert_eq!(crate::finals::stats().ranges, 0);
        assert!(!crate::finals::touches(B, B + 5 * page));
        // A chunk from mid-page over two pages and a half: the two whole pages inside it.
        placed(WINDOWS, &[(A + 8 * page + page / 2, 2 * page + page / 2)]);
        assert!(crate::finals::covers(B + 9 * page, B + 11 * page));
        assert!(!crate::finals::covers(B + 9 * page - 1, B + 9 * page), "the edge before it");
        assert!(!crate::finals::covers(B + 11 * page, B + 11 * page + 1), "past its end");
        assert_eq!(crate::finals::stats().ranges, 1);
        // An aligned chunk of whole pages stays whole.
        placed(WINDOWS, &[(A + 16 * page, 4 * page)]);
        assert!(crate::finals::covers(B + 16 * page, B + 20 * page));
        let line = crate::finals::line().unwrap();
        let edges = 1408 + 960 + 3712 + 6042 + page / 2;
        assert!(
            line.contains(&format!("4 chunks and {:.1} MB left to the guards (sub-page)", edges as f64 / 1_048_576.0)),
            "{line}"
        );
    }

    #[test]
    fn a_tiny_chunk_rewritten_in_place_without_a_release_is_never_passed_over() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        // The tiny slab hands the bytes of a chunk to another owner with no release the hooks hear: whatever a
        // copy holds of that page, the refresh asks the write watch about it as before.
        placed(WINDOWS, &[(A + 0x300, 1024)]);
        let held = crate::finals::Held::default();
        assert!(crate::finals::plan(&held, B, B + crate::watch::PAGE).is_none());
        assert!(!crate::finals::all_held(&held, B + 0x300, B + 0x700));
    }

    #[test]
    fn a_sub_page_placement_over_a_final_range_ends_it() {
        let _t = crate::finals::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::finals::clear_for_tests();
        let page = crate::watch::PAGE;
        placed(WINDOWS, &[(A + page, 2 * page)]);
        assert!(crate::finals::covers(B + page, B + 3 * page));
        // The tiny slab places 1 KiB inside it, with no release: nothing of the old range stays final.
        placed(WINDOWS, &[(A + page + 0x300, 1024)]);
        assert!(!crate::finals::covers(B + page, B + page + 1));
        assert!(!crate::finals::covers(B + 2 * page, B + 2 * page + 1));
        assert_eq!(crate::finals::stats().ranges, 0);
        // A chunk that overlaps an edge only (no whole page of its own over the range) ends it too.
        placed(WINDOWS, &[(A + 4 * page, page)]);
        placed(WINDOWS, &[(A + 5 * page - 0x100, 0x200)]);
        assert_eq!(crate::finals::stats().ranges, 0);
    }
}
