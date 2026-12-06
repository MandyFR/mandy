//! The sizes of root views, as the engine has them (`LEONIDA_EVENT_MEMORY`).
//!
//! The title binds a root view by address alone, so a view is taken as all that is left of its buffer
//! (`crate::draw`: `root_view`, `root_srv_table`), and all of that is brought up to date for every draw. The engine
//! knows the size: its setters store it beside the address before the bind. The loader detours those setters
//! (`leonida_loader::rootsize_events`) and passes on what each stored ([`learned`]): the address as it will be
//! bound, the size, and whether it is the compute setter or the graphics one.
//!
//! **Carried, not looked up.** What a setter stored is kept for the thread that ran it and for its kind (compute
//! or graphics), and the next root shader resource view bind of that kind on that thread takes it if it binds that
//! very address, in the same frame or the next ([`bound`]); it is then used up. The size travels with the bound
//! root (`crate::draw::Root::View`) to every draw or dispatch that uses it. An address-to-size map gave sizes to
//! binds the setters never saw (the structure builder's compute binds matched an address some other view of some
//! other size once had), so none is kept. What is left to chance: code of the title other than the engine's view
//! setup binding, on the same thread, the same address between the setter and the engine's own bind; it would take
//! the engine's size.
//!
//! **What it is used for.** A root shader resource view with a size is brought up to date for exactly that many
//! bytes; the view itself still runs to the copy's end. Without a size (no setter ran for it, another address, a
//! bind on another thread, an unordered access view, a constant buffer, a build without the hooks) the view is
//! brought up to date as before, all that is left of its buffer.
//!
//! What a size cannot cover: memory a shader reaches through a descriptor table, through an unsized root view (the
//! compute views but slot 0, every unordered access view), through a root constant buffer, through the directory of
//! title memory by address, or through offsets the shader reads from a buffer and adds to an address. All of that is
//! brought up to date as before.
//!
//! What it assumes: a shader reads no further than the engine's size. A console root view has no bound, and the
//! size is the engine's own bookkeeping. If a shader reads past it, the bytes there stay what they were at an
//! earlier refresh, and nothing here can see that.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static HOOKED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// What the setters of each kind (graphics, compute) last stored on this thread and no bind has taken yet:
    /// (address, size, frame); address 0 for none.
    static SET: [Cell<(u64, u64, u64)>; 2] = const { [Cell::new((0, 0, 0)), Cell::new((0, 0, 0))] };
}

/// Both setters are detoured: the sizes they tell are used.
pub fn hooked() {
    HOOKED.store(true, Relaxed);
}

/// A setter stored a root shader resource view, `address` and `size` bytes, on this thread: the compute setter if
/// `compute`.
pub fn learned(compute: bool, address: u64, size: u64) {
    if address == 0 || !crate::event_memory::on() {
        return;
    }
    let frame = crate::frame::current();
    SET.with(|set| set[usize::from(compute)].set((address, size, frame)));
}

/// A root view of this kind is bound now on this thread at `address`: the size the setter stored for it, if one
/// did in this frame or the one before, and it is used up. Never for an unordered access view or a null address.
pub(crate) fn bound(compute: bool, uav: bool, address: u64) -> Option<u64> {
    if !HOOKED.load(Relaxed) || uav || address == 0 {
        return None;
    }
    SET.with(|set| {
        let entry = &set[usize::from(compute)];
        let (at, size, frame) = entry.get();
        (at == address && crate::frame::current().saturating_sub(frame) <= 1).then(|| {
            entry.set((0, 0, 0));
            size
        })
    })
    .filter(|&size| size > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhooked_binds_nothing() {
        assert_eq!(bound(false, false, 0x1000), None);
    }

    #[test]
    fn without_the_hooks_or_the_switch_no_size_is_carried() {
        unhooked_binds_nothing();
        // The switch is off in tests: nothing is learned either, so a hooked bind finds nothing.
        learned(false, 0x1000, 64);
        hooked();
        assert_eq!(bound(false, false, 0x1000), None);
    }

    #[test]
    fn a_size_is_taken_once_by_the_same_address_and_kind() {
        hooked();
        SET.with(|set| set[0].set((0x2000, 96, crate::frame::current())));
        assert_eq!(bound(true, false, 0x2000), None, "the other kind");
        assert_eq!(bound(false, true, 0x2000), None, "never an unordered view");
        assert_eq!(bound(false, false, 0x3000), None, "another address");
        assert_eq!(bound(false, false, 0x2000), Some(96));
        assert_eq!(bound(false, false, 0x2000), None, "used up");
        SET.with(|set| set[1].set((0x4000, 0, crate::frame::current())));
        assert_eq!(bound(true, false, 0x4000), None, "a size of 0 is none");
    }
}
