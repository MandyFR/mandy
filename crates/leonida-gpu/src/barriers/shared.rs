//! What begins in memory the alias pool's members share waits for what had it (`LEONIDA_ALIAS_WAITS`).
//!
//! On a card with a small budget (`crate::cardmem::share_pool`) the host copies of the title's pool lie in the same memory
//! where the title's own resources do. Direct3D orders two of them by a barrier and by nothing else. The title states
//! SYNC_NONE where a resource had no use before, or has none after: that is so of the resource, not of its memory. Such an
//! entry of a buffer is left out here (`super::Read::take`), and its wait with it; a texture's is passed on, and waits for
//! nothing unless it is one given zeros (`super::zeros`). A pass can then write memory that the card still reads for
//! another.
//!
//! Asked for, a pooled texture taken into use with no wait waits for everything ahead of it, a pooled buffer that begins
//! does too, and one that was written hands its bytes on when it ends. Off by default: what the waits cost a frame has not
//! been measured. Nothing changes where the pool is not shared.
// Adapted from a GPL-3.0-or-later port (docs/credits.md).

use super::*;

const SWITCH: &str = "LEONIDA_ALIAS_WAITS";

/// The accesses that write a buffer.
const WRITES: u32 = ACCESS_UNORDERED_ACCESS | ACCESS_COPY_DEST | ACCESS_RTAS_WRITE;

pub(super) fn waits() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| leonida_core::switch::on(SWITCH));
    *ON
}

/// Whether a texture's entry between these host layouts, with this SyncBefore, takes it into use and waits for nothing.
pub(super) fn begins(layout: [u32; 2], sync_before: u32) -> bool {
    layout[0] == LAYOUT_UNDEFINED && layout[1] != LAYOUT_UNDEFINED && sync_before == SYNC_NONE
}

/// Whether the title's buffer `resource` lies in the alias pool while the pool's members share memory.
pub(super) fn holds(resource: usize) -> bool {
    let object = resource as crate::object::This;
    crate::cardmem::share_pool()
        && resource.is_multiple_of(align_of::<usize>())
        && crate::resource::is_resource(object)
        && crate::resource::buffer_bytes(object).is_some_and(|(at, _)| crate::regions::pool_range_of(at as usize).is_some())
}

/// The global barrier that stands for a buffer's entry with SYNC_NONE on one side, where the buffer shares its memory. One
/// that begins waits for everything ahead of it: the memory may have been any member's. One that ends hands on what was
/// written to it; a read leaves nothing to hand on, and what begins there waits for it. `None` for an entry with no such
/// side, and for one that needs no wait.
pub(super) fn wait(g: Global) -> Option<Global> {
    // Half of a split barrier: a global one has no halves.
    let whole = |i: usize| if g.sync[i] == SYNC_SPLIT { (SYNC_ALL, ACCESS_COMMON) } else { (g.sync[i], g.access[i]) };
    match g.sync {
        [SYNC_NONE, SYNC_NONE] => None,
        [SYNC_NONE, _] => Some(Global { sync: [SYNC_ALL, whole(1).0], access: [ACCESS_COMMON; 2] }),
        [_, SYNC_NONE] => {
            let (sync, access) = whole(0);
            (access == ACCESS_COMMON || access & WRITES != 0)
                .then_some(Global { sync: [sync, SYNC_ALL], access: [access, ACCESS_COMMON] })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer that begins waits for all there was, and one that was written hands it on as it ends. Reads end without a
    /// wait, and an entry with a stage on both sides is not touched.
    #[test]
    fn a_buffer_that_begins_or_ends_in_shared_memory_leaves_a_wait() {
        const UAV: u32 = ACCESS_UNORDERED_ACCESS;
        const READ: u32 = ACCESS_SHADER_RESOURCE;
        const CS: u32 = SYNC_COMPUTE_SHADING;
        const NO: u32 = ACCESS_NO_ACCESS;
        let any = [ACCESS_COMMON; 2];
        for (sync, access, expected) in [
            ([SYNC_NONE, CS], [NO, UAV], Some(([SYNC_ALL, CS], any))),
            ([SYNC_NONE, CS], [NO, READ], Some(([SYNC_ALL, CS], any))),
            ([SYNC_NONE, SYNC_SPLIT], [NO, UAV], Some(([SYNC_ALL, SYNC_ALL], any))),
            ([CS, SYNC_NONE], [UAV, NO], Some(([CS, SYNC_ALL], [UAV, ACCESS_COMMON]))),
            ([SYNC_COPY, SYNC_NONE], [ACCESS_COPY_DEST, NO], Some(([SYNC_COPY, SYNC_ALL], [ACCESS_COPY_DEST, ACCESS_COMMON]))),
            ([SYNC_ALL, SYNC_NONE], [ACCESS_COMMON, NO], Some(([SYNC_ALL, SYNC_ALL], any))),
            ([SYNC_SPLIT, SYNC_NONE], [READ, NO], Some(([SYNC_ALL, SYNC_ALL], any))),
            ([CS, SYNC_NONE], [READ, NO], None),
            ([SYNC_NONE, SYNC_NONE], [NO, NO], None),
            ([CS, SYNC_COPY], [UAV, ACCESS_COPY_SOURCE], None),
        ] {
            let expected = expected.map(|(sync, access)| Global { sync, access });
            assert_eq!(wait(Global { sync, access }), expected, "{sync:x?} {access:x?}");
            // What is given is a pair a global barrier takes.
            assert!(expected.is_none_or(|g| g.known() && g.global_takes()), "{sync:x?} {access:x?}");
        }
    }

    #[test]
    fn a_texture_begins_only_where_it_is_taken_into_use_with_no_wait() {
        assert!(begins([LAYOUT_UNDEFINED, LAYOUT_COMMON], SYNC_NONE));
        assert!(!begins([LAYOUT_UNDEFINED, LAYOUT_COMMON], SYNC_COMPUTE_SHADING), "the title waits itself");
        assert!(!begins([LAYOUT_COMMON, LAYOUT_UNDEFINED], SYNC_NONE), "it ends");
        assert!(!begins([LAYOUT_UNDEFINED; 2], SYNC_NONE));
    }
}
