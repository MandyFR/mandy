//! Query heaps, and the title's occlusion queries counted by the host card
//! (`LEONIDA_OCCLUSION=1`; off by default).
//!
//! Without the switch no query runs on the host and `ResolveQueryData`
//! writes plausible values (`crate::list`): an occlusion count of a million
//! samples, so nothing is culled by a query.
//!
//! With it, an occlusion heap keeps a tally per query ([`Tallies`]), which
//! the title's resolve copies into its buffer once the resolving list has
//! run. The title nests its occlusion queries; a host list may have only one
//! occlusion query running (vkd3d-proton maps them onto Vulkan, which says
//! so). So the host side runs segments ([`on_host`]): each title Begin or End
//! stops the host query running on the list and, if title queries are still
//! live, starts another; every segment's count is added to the tally of each
//! title query live during it. A title query the host cannot count keeps
//! the plausible million.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::object::{self, E_INVALIDARG, HRESULT, Iid, Object, QUERY_HEAP, Table, This, guid};
use crate::resource::PAGEABLE_IIDS;

const HEAP_IIDS: [Iid; 4] = [
    guid(
        0x0d9658ae,
        0xed45,
        0x469e,
        [0xa6, 0x1d, 0x97, 0x0e, 0xc5, 0x83, 0xca, 0xb4],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Desc {
    kind: u32,
    count: u32,
    nodes: u32,
}

#[repr(C)]
struct Heap {
    object: Object,
    desc: Desc,
    /// With `LEONIDA_OCCLUSION=1`, an occlusion heap's tallies.
    tallies: Option<std::sync::Arc<Tallies>>,
}

pub(crate) const OCCLUSION: u32 = 0;
pub(crate) const BINARY_OCCLUSION: u32 = 1;
pub(crate) const TIMESTAMP: u32 = 2;
pub(crate) const PIPELINE_STATISTICS: u32 = 3;

/// What an occlusion query answers when the host did not count it.
pub(crate) const PLAUSIBLE: u64 = 1 << 20;

/// `LEONIDA_OCCLUSION=1`, read once.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_OCCLUSION").is_some_and(|v| v == "1"))
}

/// The samples counted for each query of an occlusion heap, a qword each.
/// The heap holds them, and so does every host list whose writes name them,
/// until its reset.
pub(crate) struct Tallies(Box<[std::sync::atomic::AtomicU64]>);

impl Tallies {
    /// The address of query `index`'s tally.
    pub(crate) fn at(&self, index: u32) -> usize {
        std::ptr::from_ref(&self.0[index as usize]) as usize
    }
}

/// The tallies of title heap `this` and its size, if it is one of our
/// occlusion heaps that the host counts.
pub(crate) fn tallies_of<'a>(this: This) -> Option<(&'a std::sync::Arc<Tallies>, u32)> {
    if this.is_null() {
        return None;
    }
    // SAFETY: the title hands an object of ours: its first field is its
    // table, which says what it is.
    if unsafe { *this.cast::<*const *const ()>() } != FUNCTIONS.0.as_ptr() {
        return None;
    }
    // SAFETY: one of our heaps.
    let heap = unsafe { &*this.cast::<Heap>() };
    heap.tallies.as_ref().map(|t| (t, heap.desc.count))
}

/// The title's `ResolveQueryData` of `n` occlusion counts from `first`, for
/// a heap the host counts: the tallies (for the resolving list to hold) and
/// the address of each tally in range. `None`: write the plausible values.
pub(crate) fn tallies_resolved(this: This, kind: u32, first: u32, n: u32) -> Option<(std::sync::Arc<Tallies>, Vec<usize>)> {
    if kind != OCCLUSION || !on() {
        return None;
    }
    let (tallies, count) = tallies_of(this)?;
    let end = first.saturating_add(n).min(count);
    let at: Vec<usize> = (first..end).map(|i| tallies.at(i)).collect();
    stats::add(stats::RESOLVED, at.len() as u64);
    stats::say_now_and_then();
    Some((tallies.clone(), at))
}

/// The tally at `at`, read when the resolving list has run
/// (`crate::queue::Written::Tally`).
pub(crate) fn tally(at: usize) -> u64 {
    // SAFETY: a tally of a heap the resolving list holds.
    let n = unsafe { &*(at as *const std::sync::atomic::AtomicU64) }.load(std::sync::atomic::Ordering::Relaxed);
    stats::add(if n == PLAUSIBLE { stats::LANDED_PLAUSIBLE } else { stats::LANDED_COUNTED }, 1);
    n
}

/// What the `OCCLUSION` line says.
pub(crate) mod stats {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    pub(crate) const BEGUN: usize = 0;
    pub(crate) const SEGMENTS: usize = 1;
    pub(crate) const RESOLVED: usize = 2;
    pub(crate) const LANDED_COUNTED: usize = 3;
    pub(crate) const LANDED_PLAUSIBLE: usize = 4;
    /// Why a query kept the plausible value.
    pub(crate) const NO_SLOT: usize = 5;
    pub(crate) const NOT_BEGUN_HERE: usize = 6;
    pub(crate) const LIVE_AT_CLOSE: usize = 7;
    pub(crate) const NO_DRAW_RECORDED: usize = 8;
    pub(crate) const TOO_MANY: usize = 9;
    pub(crate) const OUTSIDE_HEAP: usize = 10;
    /// Queries carried into the next part of a cut list.
    pub(crate) const CARRIED: usize = 11;
    const NAMES: [&str; 12] = [
        "begun",
        "host segments",
        "resolved",
        "landed counted",
        "landed plausible",
        "no host slot",
        "not begun on the list",
        "live at the close",
        "no draw recorded",
        "too many live",
        "outside their heap",
        "carried past a cut",
    ];
    static COUNTS: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];

    pub(crate) fn add(which: usize, n: u64) {
        COUNTS[which].fetch_add(n, Relaxed);
    }

    /// The counts since the last line, taken; `None` if there were none.
    pub fn line() -> Option<String> {
        let taken: Vec<u64> = COUNTS.iter().map(|c| c.swap(0, Relaxed)).collect();
        if taken.iter().all(|&n| n == 0) {
            return None;
        }
        let parts: Vec<String> = NAMES.iter().zip(&taken).map(|(name, n)| format!("{name} {n}")).collect();
        Some(format!("OCCLUSION: {}", parts.join(", ")))
    }

    /// Says the line at most every 10 s.
    pub(crate) fn say_now_and_then() {
        static NEXT: AtomicU64 = AtomicU64::new(10);
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
        let next = NEXT.load(Relaxed);
        if now >= next
            && NEXT.compare_exchange(next, now + 10, Relaxed, Relaxed).is_ok()
            && let Some(text) = line()
        {
            tracing::info!("{text}");
        }
    }
}

#[cfg(windows)]
pub(crate) mod on_host;

/// Device method.
pub(crate) extern "system" fn create(
    _: This,
    desc: *const Desc,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(&desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    tracing::debug!(?desc, "query heap");
    // D3D12's occlusion heap type is 0.
    let tallies = (on() && desc.kind == 0).then(|| {
        std::sync::Arc::new(Tallies((0..desc.count).map(|_| std::sync::atomic::AtomicU64::new(PLAUSIBLE)).collect()))
    });
    let heap = Box::new(Heap {
        object: Object::new(&FUNCTIONS),
        desc,
        tallies,
    });
    object::hand_out(QUERY_HEAP, heap, iid, &HEAP_IIDS, out)
}

extern "system" fn query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    object::answer(
        QUERY_HEAP,
        iid,
        object::is(iid, &HEAP_IIDS).then_some(this),
        out,
    )
}
extern "system" fn release(this: This) -> u32 {
    object::release_boxed::<Heap>(this)
}

/// IUnknown 3, object 4, device child 1.
static FUNCTIONS: Table<24> = {
    let mut f = object::d3d12_object(object::missing_table::<QUERY_HEAP, 24>());
    f[0] = query as *const ();
    f[2] = release as *const ();
    f[7] = object::parent_device as *const (); // 0x38
    Table(f)
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{E_NOINTERFACE, E_POINTER, S_FALSE, S_OK, slot};

    #[test]
    fn null_descriptions_are_rejected() {
        let mut heap = std::ptr::null();
        assert_eq!(
            create(std::ptr::null(), std::ptr::null(), &HEAP_IIDS[0], &mut heap),
            E_INVALIDARG
        );
        assert!(heap.is_null());
        // The description is checked first: a probe with no room for the
        // heap fails on it rather than answering S_FALSE.
        assert_eq!(
            create(
                std::ptr::null(),
                std::ptr::null(),
                &HEAP_IIDS[0],
                std::ptr::null_mut()
            ),
            E_INVALIDARG
        );
    }

    #[test]
    fn creation_without_an_out_pointer_only_probes() {
        let desc = Desc {
            kind: 1, // timestamps
            count: 64,
            nodes: 0,
        };
        // A known interface with no out pointer asks whether creation would
        // succeed; the heap is dropped instead of handed out.
        assert_eq!(
            create(std::ptr::null(), &desc, &HEAP_IIDS[0], std::ptr::null_mut()),
            S_FALSE
        );
        // A null interface id is tolerated: no interface, no heap.
        let mut heap = std::ptr::null();
        assert_eq!(
            create(std::ptr::null(), &desc, std::ptr::null(), &mut heap),
            E_NOINTERFACE
        );
        assert!(heap.is_null());
    }

    #[test]
    fn heaps_answer_their_interfaces_and_count_references() {
        let desc = Desc {
            kind: 0, // occlusion
            count: 8,
            nodes: 0,
        };
        let null = std::ptr::null();
        let mut heap = null;
        assert_eq!(create(null, &desc, &HEAP_IIDS[0], &mut heap), S_OK);
        assert!(!heap.is_null());
        let query = slot::<extern "system" fn(This, *const Iid, *mut This) -> HRESULT>(heap, 0x0);
        // Every interface the heap answers to hands out the same object.
        for iid in &HEAP_IIDS {
            let mut out = null;
            assert_eq!(query(heap, iid, &mut out), S_OK);
            assert_eq!(out as usize, heap as usize);
        }
        // An unknown interface writes null behind and reports it missing.
        let unknown = [0u8; 16];
        let mut out = heap;
        assert_eq!(query(heap, &unknown, &mut out), E_NOINTERFACE);
        assert!(out.is_null());
        // A null interface id is tolerated rather than matched.
        let mut out = heap;
        assert_eq!(query(heap, std::ptr::null(), &mut out), E_NOINTERFACE);
        assert!(out.is_null());
        // No room for the answer is a pointer error.
        assert_eq!(query(heap, &unknown, std::ptr::null_mut()), E_POINTER);
        // References: one from creation, four from the queries, one added;
        // each release hands back what is left, the last frees the heap.
        assert_eq!(slot::<extern "system" fn(This) -> u32>(heap, 0x8)(heap), 6);
        let release = slot::<extern "system" fn(This) -> u32>(heap, 0x10);
        for left in [5, 4, 3, 2, 1, 0] {
            assert_eq!(release(heap), left);
        }
    }
}
