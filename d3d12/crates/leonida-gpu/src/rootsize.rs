//! Exact sizes of root shader resource views, as the title's engine knows them (`LEONIDA_ROOT_SIZES=1`, off by
//! default).
//!
//! A console root view is an address with no size, so the layer brings up to date all that is left of the view's
//! buffer for every draw that reads it (`crate::draw`: `root_view`, `root_srv_table`). The engine knows better: its
//! two setters of a root shader resource view (graphics and compute) store the view's size next to its address
//! before the title binds it. The loader hooks those setters (`leonida_loader::rootsize`) and tells [`learned`] the
//! address as the setter stored it and the size.
//!
//! A learned size is kept for the thread and the kind (graphics or compute) of the setter, and the next root view
//! bind of that kind on that thread takes it only if it binds that very address, in the same frame or the next
//! ([`bound`]); taking it uses it up. A map from address to size would hand sizes to binds the setters never saw
//! (another view, of another size, once at the same address). The size then travels with the bound root to every
//! draw or dispatch that reads it, and only that many bytes are brought up to date there. Without a size (no setter
//! ran, another address, a bind on another thread, a constant buffer, an unordered access view, another build) the
//! view is brought up to date as before, all that is left of its buffer.
//!
//! What it assumes: a shader reads no further than the engine's size. Bytes past it stay as they were at an earlier
//! refresh; nothing here can see that. That is why the switch is off until an A/B run shows the same picture.
//!
//! Counted per frame with the frame line ([`line`]): binds that took a size, binds without one, and the bytes the
//! sizes kept out of the refreshes.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// `LEONIDA_ROOT_SIZES=1`: the engine's root view sizes bound the refreshes of root shader resource views (read by
/// the loader, which places the hooks and then calls [`hooked`]).
pub const ROOT_SIZES_ENV: &str = "LEONIDA_ROOT_SIZES";

/// The loader placed both setter hooks: binds look for a carried size from now on.
static HOOKED: AtomicBool = AtomicBool::new(false);
/// Per frame line: binds with a size, binds without one (non-null), bytes left out of refreshes by a size.
static SIZED: AtomicU64 = AtomicU64::new(0);
static UNSIZED: AtomicU64 = AtomicU64::new(0);
static SAVED: AtomicU64 = AtomicU64::new(0);
/// Sizes a setter stored over before any bind took the previous one.
static OVERWRITTEN: AtomicU64 = AtomicU64::new(0);

/// What a setter stored and no bind has taken yet: address (0: none), size, frame.
type Carried = (u64, u64, u64);

thread_local! {
    /// Per kind (graphics, compute) on this thread. Plain data: no destructor is registered.
    static CARRIED: [Cell<Carried>; 2] = const { [Cell::new((0, 0, 0)), Cell::new((0, 0, 0))] };
}

/// Both setters are hooked: sizes are carried to binds from now on.
pub fn hooked() {
    HOOKED.store(true, Relaxed);
}

pub(crate) fn is_hooked() -> bool {
    HOOKED.load(Relaxed)
}

/// A setter of the compute kind (`compute`) or the graphics one stored `address` with the view's `size` in bytes,
/// for a bind to come on this thread. Called on the title's recording threads.
pub fn learned(compute: bool, address: u64, size: u64) {
    if address == 0 {
        return;
    }
    let frame = crate::frame::current();
    let before = CARRIED.with(|c| c[usize::from(compute)].replace((address, size, frame)));
    if before.0 != 0 {
        OVERWRITTEN.fetch_add(1, Relaxed);
    }
}

/// What a bind of `address` in frame `frame` takes from `carried`: the size, if the carried entry is for that
/// address, no more than one frame old and not empty; and the entry left behind (emptied when taken).
fn take(carried: Carried, address: u64, frame: u64) -> (Option<u64>, Carried) {
    let (at, size, when) = carried;
    if address == 0 || at != address || frame.saturating_sub(when) > 1 {
        return (None, carried);
    }
    ((size > 0).then_some(size), (0, 0, 0))
}

/// The title binds a root view at `address` on this thread (graphics or `compute`): the size a setter of that kind
/// stored for this very address on this thread, if one did in this frame or the last and no bind took it yet. 0 for
/// none, and always 0 without the hooks. Called on the thread of the title's call.
pub(crate) fn bound(compute: bool, address: u64) -> u64 {
    if !is_hooked() || address == 0 {
        return 0;
    }
    let frame = crate::frame::current();
    let size = CARRIED.with(|c| {
        let entry = &c[usize::from(compute)];
        let (size, left) = take(entry.get(), address, frame);
        entry.set(left);
        size
    });
    match size {
        Some(size) => {
            SIZED.fetch_add(1, Relaxed);
            size
        }
        None => {
            UNSIZED.fetch_add(1, Relaxed);
            0
        }
    }
}

/// The bytes of a root shader resource view to bring up to date: `left` (all that is left of the buffer from the
/// view's address) cut at the engine's `size` (0: none). Counts what the size left out.
pub(crate) fn refresh_len(size: u64, left: u64) -> u64 {
    let len = cut(size, left);
    if len < left {
        SAVED.fetch_add(left - len, Relaxed);
    }
    len
}

/// `left` cut at `size`; 0 means no size.
fn cut(size: u64, left: u64) -> u64 {
    if size == 0 { left } else { left.min(size) }
}

/// With the frame line: binds with and without a size and the bytes the sizes kept out of refreshes, per frame.
pub(crate) fn line(frames: f64) {
    if !is_hooked() {
        return;
    }
    let f = frames.max(1.0);
    let [sized, unsized_, saved, over] = [&SIZED, &UNSIZED, &SAVED, &OVERWRITTEN].map(|c| c.swap(0, Relaxed));
    tracing::info!(
        "root view sizes ({ROOT_SIZES_ENV}), per frame: {:.1} binds with the engine's size, {:.1} without; {:.3} MB of view range cut (range, not bytes copied: refreshes copy written pages only); {:.1} sizes stored over before a bind took them",
        sized as f64 / f,
        unsized_ as f64 / f,
        saved as f64 / 1e6 / f,
        over as f64 / f
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bind_takes_the_size_of_its_own_address_and_uses_it_up() {
        let (size, left) = take((0x1000, 256, 7), 0x1000, 7);
        assert_eq!(size, Some(256));
        assert_eq!(left, (0, 0, 0));
        // A second bind of the same address finds nothing.
        assert_eq!(take(left, 0x1000, 7).0, None);
    }

    #[test]
    fn another_address_takes_nothing_and_leaves_the_entry() {
        let carried = (0x1000, 256, 7);
        assert_eq!(take(carried, 0x2000, 7), (None, carried));
        assert_eq!(take(carried, 0, 7), (None, carried));
    }

    #[test]
    fn a_size_from_the_frame_before_counts_and_an_older_one_does_not() {
        assert_eq!(take((0x1000, 64, 7), 0x1000, 8).0, Some(64));
        assert_eq!(take((0x1000, 64, 7), 0x1000, 9).0, None);
    }

    #[test]
    fn a_zero_size_is_no_size_but_is_used_up() {
        assert_eq!(take((0x1000, 0, 3), 0x1000, 3), (None, (0, 0, 0)));
    }

    #[test]
    fn the_refresh_is_cut_at_the_size_and_never_grown() {
        assert_eq!(cut(0, 4096), 4096);
        assert_eq!(cut(256, 4096), 256);
        assert_eq!(cut(8192, 4096), 4096);
    }
}
