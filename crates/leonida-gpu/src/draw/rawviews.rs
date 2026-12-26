//! The raw views a list makes in single slots of its own for its tables'
//! constants and its lists' chunks: a view made once a list for the same
//! bytes of the same buffer (`LEONIDA_TABLE_RAW_CACHE`), and the buffer held
//! once by the list, not by every slot that shows it
//! (`LEONIDA_RAW_VIEW_HOLD`). Ported from a GPL-3.0 port (see
//! docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use super::{HeldResource, State};

pub(crate) static TABLE_CONST_RAW_HITS: AtomicU64 = AtomicU64::new(0);
pub(crate) static TABLE_CONST_RAW_MADE: AtomicU64 = AtomicU64::new(0);

/// Constants of the title's tables a list fills on the processor.
pub(crate) static CONSTANTS_FILLED: AtomicU64 = AtomicU64::new(0);

#[inline]
pub(super) fn constants_filled() {
    crate::counts::add(crate::counts::Of::ConstantsFilled);
}

/// Where the constants of the title's tables were read, a frame: every copy the
/// card makes of them for not lying on 256 bytes is in it. (A diagnostics build
/// says the same counts with its own lines, by their reasons.)
#[cfg(not(feature = "diagnostics"))]
fn constants_line(frames: f64) {
    use crate::host::{CARD_CONSTANTS, CONSTANTS_IN_PLACE, FILL_LATE};
    let take = |count: &AtomicU64| count.swap(0, Ordering::Relaxed) as f64 / frames;
    let card: [f64; 12] = std::array::from_fn(|i| take(&CARD_CONSTANTS[i]));
    let [in_place, filled] = [&CONSTANTS_IN_PLACE, &CONSTANTS_FILLED].map(take);
    let [fills, preludes] = [0, 5].map(|i| take(&FILL_LATE[i]));
    if in_place + filled + card[0] + card[3] != 0.0 {
        tracing::info!(
            "constants of the title's tables, per frame over {frames:.0} frames: {in_place:.1} read in the fed heap where \
             they lie, {:.1} where they lie in a buffer on the card, {:.1} filled on the processor; copied on the card, a \
             barrier or more each: {:.1} in their list, {:.1} root views in theirs, {fills:.1} in {preludes:.1} preludes",
            card[0] + card[3],
            filled + card[9],
            card[1] + card[2] + card[4] + card[5],
            card[6],
        );
    }
}

/// Views found and made, a frame, with the logged report.
pub(crate) fn line(frames: f64) {
    #[cfg(not(feature = "diagnostics"))]
    if frames > 0.0 {
        constants_line(frames);
    }
    let hits = TABLE_CONST_RAW_HITS.swap(0, Ordering::Relaxed);
    let made = TABLE_CONST_RAW_MADE.swap(0, Ordering::Relaxed);
    if frames > 0.0 && hits + made != 0 {
        tracing::info!(
            "raw views of tables' constants (LEONIDA_TABLE_RAW_CACHE), per frame over {frames:.0} frames: {:.1} used \
             again in their list, {:.1} made",
            hits as f64 / frames,
            made as f64 / frames,
        );
    }
    crate::descriptor::host::memo_line(frames);
    crate::shadow::asks_line(frames);
    crate::copyback::line(frames);
}

/// Only the pointer index is bounded. The owning references in `State::held`
/// survive eviction and list cuts until the submission retires; the index is
/// forgotten whenever `held` is emptied.
#[derive(Default)]
pub(super) struct HeldRawBufs {
    ids: [usize; 4],
    next: usize,
}

impl HeldRawBufs {
    #[inline]
    pub(super) fn hold(&mut self, id: usize, retain: impl FnOnce()) {
        debug_assert_ne!(id, 0);
        if !self.ids.contains(&id) {
            retain();
            self.ids[self.next] = id;
            self.next = (self.next + 1) & 3;
        }
    }
}

impl State {
    /// Makes single slot `slot` of the list a raw view of `len` bytes of
    /// `buffer` from `offset` on (`HostHeap::raw_at`).
    #[inline]
    pub(super) fn write_raw_srv(
        &mut self,
        host: &crate::descriptor::host::HostHeap,
        slot: u32,
        buffer: &ID3D12Resource,
        offset: u64,
        len: u64,
    ) {
        if !crate::perf_flags::raw_view_hold() {
            host.raw_at(slot, buffer, offset, len);
            return;
        }
        // State owns both the dynamic allocation and its COM reference: the
        // two are given back together (`State::tables_done`, `State::clear`).
        self.held_raw_bufs.hold(buffer.as_raw() as usize, || self.held.push(HeldResource(buffer.clone())));
        host.raw_at_fast(slot, buffer, offset, len, false);
    }

    /// Cache only the descriptor. Always resolve the source, request its
    /// refresh or take a fresh card snapshot first. Writes to the same
    /// buffer do not change what the view describes, and the list holds the
    /// buffer for as long as the slot. The slot, and whether `make` made it.
    #[inline]
    pub(super) fn table_raw_slot(
        &mut self,
        key: (usize, usize, u64, u64),
        make: impl FnOnce(&mut Self) -> Option<u32>,
    ) -> Option<(u32, bool)> {
        if !crate::perf_flags::table_raw_cache() {
            return Some((make(self)?, true));
        }
        self.table_raw_kept(key, make)
    }

    #[inline]
    fn table_raw_kept(
        &mut self,
        key: (usize, usize, u64, u64),
        make: impl FnOnce(&mut Self) -> Option<u32>,
    ) -> Option<(u32, bool)> {
        if let Some(&slot) = self.table_const_raw_srv.get(&key) {
            crate::counts::add(crate::counts::Of::RawAgain);
            return Some((slot, false));
        }
        let slot = make(self)?;
        crate::counts::add(crate::counts::Of::RawMade);
        self.table_const_raw_srv.insert(key, slot);
        Some((slot, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_raw_buffers_retain_once_until_evicted() {
        let mut held = HeldRawBufs::default();
        let mut count = 0;
        for id in [1, 1, 2, 3, 4, 1, 2, 5, 1, 2] {
            held.hold(id, || count += 1);
        }
        // 1, 2, 3, 4, then 5 in the place of 1, then 1 in that of 2, 2 in 3's.
        assert_eq!(count, 7);
    }

    #[test]
    fn table_const_raw_srv_is_found_by_its_whole_key_and_goes_with_the_slots() {
        let mut state = State::default();
        state.singles = (7, (9..32).rev().collect());
        let key = (7, 0x1004, 256, 256);
        let bind = |s: &mut State, key| s.table_raw_kept(key, |s| s.singles.1.pop()).unwrap();
        assert_eq!(bind(&mut state, key), (9, true));
        assert_eq!(bind(&mut state, key), (9, false));
        for other in [(8, 0x1004, 256, 256), (7, 0x2004, 256, 256), (7, 0x1004, 512, 256), (7, 0x1004, 256, 64)] {
            assert!(state.table_raw_kept(other, |_| None).is_none());
        }
        assert_eq!(bind(&mut state, (7, 0x1004, 512, 256)), (10, true));
        assert_eq!(bind(&mut state, key), (9, false));
        state.tables_done();
        assert!(state.table_const_raw_srv.is_empty());
        state.table_const_raw_srv.insert(key, 9);
        state.clear();
        assert!(state.table_const_raw_srv.is_empty());
    }
}
