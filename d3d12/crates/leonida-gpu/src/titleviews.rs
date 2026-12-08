//! The title's views of its physical pages, as the runtime maps them
//! (the runtime xmem: each allocation of physical pages a section, each
//! mapping a view of consecutive pages of it): which title memory views
//! show now ([`shown`], what makes it readable in place), and which other
//! addresses show the same bytes ([`aliases_of_block`], for the write
//! guards).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

struct Views {
    /// By address: bytes, the section's handle, the offset in it.
    views: BTreeMap<usize, (usize, usize, u64)>,
    /// By section bytes, one 64 KiB block at a time (section, offset): the
    /// addresses of the views' blocks that show them. The title maps the
    /// same physical pages at more than one address (Bink's video planes:
    /// once for the GPU, once 0x600000000 lower for its decoder), and the
    /// write guards must guard every address a block shows at
    /// ([`aliases_of_block`]).
    by_bytes: BTreeMap<(usize, u64), BTreeSet<usize>>,
}

static VIEWS: Mutex<Views> = Mutex::new(Views { views: BTreeMap::new(), by_bytes: BTreeMap::new() });

/// The unit of [`Views::by_bytes`]: the write guards' block.
const ALIAS_BLOCK: usize = 64 << 10;

impl Views {
    /// Adds (or, with `add` false, removes) the blocks of the view at `at`
    /// to [`Views::by_bytes`]. Views not aligned to blocks are left out.
    fn index(&mut self, at: usize, (len, section, offset): (usize, usize, u64), add: bool) {
        if !at.is_multiple_of(ALIAS_BLOCK) || !offset.is_multiple_of(ALIAS_BLOCK as u64) {
            return;
        }
        for i in 0..len / ALIAS_BLOCK {
            let key = (section, offset + (i * ALIAS_BLOCK) as u64);
            let address = at + i * ALIAS_BLOCK;
            if add {
                self.by_bytes.entry(key).or_default().insert(address);
            } else if let Some(set) = self.by_bytes.get_mut(&key) {
                set.remove(&address);
                if set.is_empty() {
                    self.by_bytes.remove(&key);
                }
            }
        }
    }
}

/// The other addresses (block starts) whose views show the same section
/// bytes as the block at `block` (a block start), if a view holds it.
pub(crate) fn aliases_of_block(block: usize) -> Vec<usize> {
    let v = views();
    let Some((&base, &(_, section, offset))) = v.views.range(..=block).next_back().filter(|(b, w)| **b + w.0 > block)
    else {
        return Vec::new();
    };
    let key = (section, offset + (block - base) as u64);
    v.by_bytes
        .get(&key)
        .map(|set| set.iter().copied().filter(|&a| a != block).collect())
        .unwrap_or_default()
}

fn views() -> std::sync::MutexGuard<'static, Views> {
    VIEWS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The runtime mapped `[at, at + len)` as a view of `section` from `offset` on: the view is kept, as `shown` and the
/// aliases read it. Called from `crate::inplace::title_memory_view` with `LEONIDA_EVENT_MEMORY` on (ours tells the runtime's views to
/// `inplace`; the model's runtime tells this table), which makes its own call into the write watch.
pub(crate) fn mapped(at: usize, len: usize, section: usize, offset: u64) {
    let mut v = views();
    if let Some(old) = v.views.insert(at, (len, section, offset)) {
        v.index(at, old, false);
    }
    v.index(at, (len, section, offset), true);
}

/// What `[at, at + len)` showed is gone ([`crate::title_memory_remapped`]):
/// the views that touch it are forgotten (the runtime tells again those it
/// maps anew).
pub(crate) fn views_gone(at: usize, len: usize) {
    let mut v = views();
    if v.views.is_empty() {
        return;
    }
    let end = at.saturating_add(len);
    let first = v.views.range(..=at).next_back().filter(|(base, view)| *base + view.0 > at).map(|(base, _)| *base);
    let gone: Vec<usize> = first.into_iter().chain(v.views.range(at.saturating_add(1)..end).map(|(base, _)| *base)).collect();
    for base in gone {
        if let Some(view) = v.views.remove(&base) {
            v.index(base, view, false);
        }
    }
}

/// Whether views the runtime mapped show every byte of `[at, at + len)`
/// now (`crate::safecopy::read`: what makes a step's source readable
/// in place). Holds only while the caller excludes changes of the mapping
/// over the range (`crate::watch::title_memory_reading_now`).
pub(crate) fn shown(at: usize, len: usize) -> bool {
    let v = views();
    let end = at + len.max(1);
    let Some((&base, &(bytes, ..))) = v.views.range(..=at).next_back().filter(|(base, view)| *base + view.0 > at) else {
        return false;
    };
    let mut reached = base + bytes;
    while reached < end {
        let Some(&(bytes, ..)) = v.views.get(&reached) else {
            return false;
        };
        reached += bytes;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: usize = 64 << 10;

    /// `shown` reads the one global table: each test uses addresses of its own and takes them out at the end.
    fn view(at: usize, len: usize, section: usize) {
        mapped(at, len, section, 0);
    }

    #[test]
    fn shown_over_contiguous_views() {
        let at = 0x7100_0000_0000;
        view(at, 2 * K, 9001);
        view(at + 2 * K, K, 9002);
        assert!(shown(at, 3 * K), "two views end to end show all of the range");
        assert!(shown(at + K, K + 5), "a range that crosses from one view into the next");
        assert!(shown(at + 3 * K - 1, 1), "the last byte");
        views_gone(at, 3 * K);
    }

    #[test]
    fn shown_false_with_a_gap_or_outside() {
        let at = 0x7200_0000_0000;
        view(at, K, 9003);
        view(at + 2 * K, K, 9004);
        assert!(!shown(at, 3 * K), "a hole between the views");
        assert!(!shown(at, K + 1), "one byte past the first view, in the hole");
        assert!(!shown(at - 1, 2), "the start is before any view");
        assert!(!shown(at + K, 1), "the start is in the hole");
        assert!(!shown(at + 3 * K, 1), "the start is past the last view");
        views_gone(at, 3 * K);
    }

    /// A length of 0 asks for the byte at `at`, as one of 1 does.
    #[test]
    fn shown_with_len_zero_asks_for_the_first_byte() {
        let at = 0x7300_0000_0000;
        view(at, K, 9005);
        assert!(shown(at, 0));
        assert!(shown(at + K - 1, 0));
        assert!(!shown(at + K, 0));
        views_gone(at, K);
    }

    #[test]
    fn views_gone_forgets_what_it_touches() {
        let at = 0x7400_0000_0000;
        view(at, K, 9006);
        view(at + K, K, 9007);
        view(at + 2 * K, K, 9008);
        assert!(shown(at, 3 * K));
        // A range inside the middle view takes only that view out.
        views_gone(at + K + 10, 20);
        assert!(shown(at, K) && shown(at + 2 * K, K));
        assert!(!shown(at + K, 1) && !shown(at, 3 * K));
        // One from inside the first to inside the last takes the rest out.
        views_gone(at + 5, 2 * K + 5);
        assert!(!shown(at, 1) && !shown(at + 2 * K, 1));
    }

    #[test]
    fn a_view_mapped_again_replaces_the_old() {
        let at = 0x7500_0000_0000;
        view(at, K, 9009);
        view(at, 2 * K, 9009);
        assert!(shown(at, 2 * K));
        views_gone(at, 2 * K);
        assert!(!shown(at, 1));
    }
}
