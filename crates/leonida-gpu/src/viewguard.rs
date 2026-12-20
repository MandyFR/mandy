//! Guards on the views a draw or dispatch binds (`LEONIDA_VIEW_GUARDS`, on
//! by default; `0`, `off`, `false` or `no` turn them off):
//!
//! - a root view the title never set, or a root constant buffer view no host
//!   copy backs, reads the buffer of zeros (`crate::shadow::zeros`) instead of
//!   being left unbound: a root view left unset is undefined, and a card may
//!   read whatever address the slot last held (stretched or flickering
//!   triangles, or a page fault that removes the device);
//! - the stride and shift tables of a shader that picks buffers by view heap
//!   slot read a buffer of zeros as long as a table
//!   (`crate::shadow::heap_table_zeros`) when no view heap is set;
//! - a vertex or index buffer view is cut to the bytes its host copy has from
//!   the view's address: a view longer than its buffer is invalid on the host.
//!   An index view with no bytes behind it drops the draw; a vertex slot is
//!   left unbound.
//!
//! What they did is counted and said in an INFO line, at most one a minute.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// Whether the guards are on. Read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_VIEW_GUARDS");
        tracing::info!(
            on,
            source = crate::perf_flags::source(set),
            "views: unset root views read zeros, vertex and index views cut to their copy (LEONIDA_VIEW_GUARDS)"
        );
        on
    })
}

/// What a guard did, an index of [`COUNTS`].
#[derive(Clone, Copy)]
pub(crate) enum Acted {
    /// A root constant buffer view the title did not set bound to zeros.
    UnsetCbv,
    /// A root constant buffer view with no host copy bound to zeros.
    UncopiedCbv,
    /// A view heap's stride or shift table bound to zeros.
    HeapTable,
    /// A vertex buffer view cut to its copy.
    VertexCut,
    /// A vertex buffer view left unbound: no bytes of its copy at its address.
    VertexUnbound,
    /// An index buffer view cut to its copy.
    IndexCut,
    /// A draw dropped: no bytes of its index buffer's copy at the view's address.
    IndexDropped,
}

const KINDS: usize = 7;

/// Per [`Acted`], since the start.
static COUNTS: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];

/// Counts what a guard did, and says the counts at most once a minute.
pub(crate) fn acted(what: Acted) {
    COUNTS[what as usize].fetch_add(1, Ordering::Relaxed);
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    // The minute of the last line, plus one (0: none yet).
    static SAID: AtomicU64 = AtomicU64::new(0);
    let minute = START.get_or_init(std::time::Instant::now).elapsed().as_secs() / 60 + 1;
    let said = SAID.load(Ordering::Relaxed);
    if said < minute && SAID.compare_exchange(said, minute, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        let c = COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed));
        tracing::info!(
            unset_cbv = c[0],
            uncopied_cbv = c[1],
            heap_tables = c[2],
            vertex_cut = c[3],
            vertex_unbound = c[4],
            index_cut = c[5],
            index_dropped = c[6],
            "views: guards acted since the start (LEONIDA_VIEW_GUARDS)"
        );
    }
}

/// The address a root view reads: `resolved`, where the title's view came to
/// in a host copy, or with none what `zeros` gives (asked only then).
pub(crate) fn root_source(resolved: Option<u64>, zeros: impl FnOnce() -> Option<u64>) -> Option<u64> {
    resolved.or_else(zeros)
}

/// The bytes a vertex or index buffer view of `size` bytes is bound with
/// when its host copy has `left` bytes from the view's address: all of
/// them, unless the copy ends first. 0: nothing to read.
pub(crate) fn backed_size(size: u32, left: u64) -> u32 {
    u32::try_from(left).map_or(size, |left| size.min(left))
}

/// The size an index buffer view of `size` bytes is bound with
/// ([`backed_size`]), or `None` when the copy has no bytes at the view's
/// address, whatever size the title set (the address may lie past the
/// copy's end): no indexed draw can read it. A view of no bytes at an
/// address inside the copy stays one.
pub(crate) fn index_size(size: u32, left: u64) -> Option<u32> {
    (left != 0).then(|| backed_size(size, left))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_is_cut_where_its_copy_ends_and_never_wraps() {
        // (the title's size, the copy's bytes from the address, the size bound)
        for (size, left, bound) in [
            (96, 1 << 20, 96),
            (96, 97, 96),
            (96, 96, 96),
            (96, 95, 95),
            (96, 2, 2),
            (96, 0, 0),
            (0, 512, 0),
            (u32::MAX, u64::from(u32::MAX) - 3, u32::MAX - 3),
            (u32::MAX, u64::from(u32::MAX) + 7, u32::MAX),
            (40, 1 << 36, 40),
            (40, u64::MAX, 40),
        ] {
            assert_eq!(backed_size(size, left), bound, "size {size}, left {left}");
        }
    }

    #[test]
    fn an_index_view_with_nothing_behind_it_is_refused() {
        assert_eq!(index_size(96, 1 << 20), Some(96));
        assert_eq!(index_size(96, 12), Some(12));
        assert_eq!(index_size(96, 0), None);
        assert_eq!(index_size(0, 0), None);
        assert_eq!(index_size(u32::MAX, 0), None);
        assert_eq!(index_size(0, 64), Some(0));
    }

    #[test]
    fn only_an_unresolved_root_view_asks_for_zeros() {
        const ZEROS: u64 = 0x7000_0000;
        const VIEW: u64 = 0x2_0000_0100;
        assert_eq!(root_source(None, || Some(ZEROS)), Some(ZEROS));
        assert_eq!(root_source(None, || None), None);
        assert_eq!(root_source(Some(VIEW), || panic!("a resolved view needs no zeros")), Some(VIEW));
    }

    #[test]
    fn every_guard_has_its_count() {
        let before = COUNTS[Acted::IndexDropped as usize].load(Ordering::Relaxed);
        acted(Acted::IndexDropped);
        acted(Acted::IndexDropped);
        assert!(COUNTS[Acted::IndexDropped as usize].load(Ordering::Relaxed) >= before + 2);
        assert_eq!(Acted::IndexDropped as usize, KINDS - 1);
    }
}
