//! Prebuilt bottom levels compacted behind the card's back
//! (`LEONIDA_RT_COMPACT_PREBUILT`, on by default on NVIDIA cards).
//!
//! A prebuilt structure (a rehydrate's, [`Lease`]) stands as long as the
//! streamed resource it came in, at the size the host asks before it has
//! built it; the title never compacts one, since its own bytes are compact.
//! With the switch on, a rehydrate builds it with `ALLOW_COMPACTION`, the
//! card writes its compacted size beside the build, and a list that builds a
//! top level copies a few of those whose size has been written into ranges of
//! that size ([`compact_prebuilt`]). Nothing waits: the copies run in the
//! list's own submission, and the map goes on naming the first structure
//! until that submission has finished ([`Landed`]).
//!
//! **Why no structure is read after its memory went, or before it is made.**
//!
//! - A copy starts only once the card has written the size, so once the build
//!   has run; its source is the map's own record, held with its range by the
//!   copy ([`Compaction`]) and by the list until its reset.
//! - A build in place at the same name would write the source while it is
//!   copied, or grow it past the size read. Both take the record's claim
//!   ([`Structure::claim`]) first: one of them has it, and a build that finds
//!   it taken goes to a new range ([`may_build_in_place`]).
//! - The map names the new range only once the submission of the copy has
//!   finished: [`Landed`] is made at the submission of the list, never for a
//!   list dropped unsent, and handed to `crate::host::retire`.
//! - If another build or the end of the resource took the name meanwhile, the
//!   copy is dropped and the map stays as it is.
//! - The old record leaves through `crate::host::retire`, and its range is
//!   free only once no top level built over it stands or is in a list not
//!   reset ([`Holds`], [`Live`]), as any replaced structure's.
//!
//! One report of the source names a lost device on the Radeon RX 9000 series
//! with these copies: measured on NVIDIA cards only.
//! Source: `docs/credits.md`.

use std::sync::atomic::AtomicBool;

use super::*;

/// [`Structure::claim`]: nothing copies it nor builds over it.
pub(super) const FREE: u8 = 0;
/// A compaction copies it.
const COPIED: u8 = 1;
/// A build was recorded in its place.
const BUILT_OVER: u8 = 2;

static COMPACTED: AtomicU64 = AtomicU64::new(0);
static COMPACTED_FROM: AtomicU64 = AtomicU64::new(0);
static COMPACTED_TO: AtomicU64 = AtomicU64::new(0);
static ABANDONED: AtomicU64 = AtomicU64::new(0);

/// Since the start: structures compacted, the bytes of their ranges before
/// and after, and compactions given up.
pub(super) fn counts() -> [u64; 4] {
    [&COMPACTED, &COMPACTED_FROM, &COMPACTED_TO, &ABANDONED].map(|c| c.load(Ordering::Relaxed))
}

/// The flags a rehydrate builds with: `flags` without an update, and with
/// `ALLOW_COMPACTION` for a bottom level nothing updates where `enabled`.
pub(super) fn rehydrate_flags(flags: u32, top: bool, enabled: bool) -> u32 {
    const ALLOW_UPDATE: u32 = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE.0 as u32;
    let flags = flags & !PERFORM_UPDATE;
    if enabled && !top && flags & ALLOW_UPDATE == 0 { flags | ALLOW_COMPACTION } else { flags }
}

fn worthwhile(size: u64, len: u64) -> bool {
    size != 0 && size.checked_next_multiple_of(256).is_some_and(|n| n <= len - len.div_ceil(10))
}

/// The range `s` lies in and its compacted size, where a copy of that size is
/// worth making now.
fn candidate(s: &Structure) -> Option<(&Arc<Lease>, u64)> {
    let lease = s.lease.as_ref()?;
    if s.top || s.updatable || !s.compactable || s.claim.load(Ordering::Acquire) != FREE {
        return None;
    }
    let size = s.compacted_size()?;
    worthwhile(size, lease.len).then_some((lease, size))
}

/// Whether a build may write over the structure mapped at `at`: not while it
/// is copied. The claim is the record's for good: the build replaces it.
pub(super) fn may_build_in_place(at: u64) -> bool {
    map_read().as_ref().and_then(|m| m.get(&at)).is_none_or(|s| claim_build(&s.claim))
}

fn claim_build(claim: &AtomicU8) -> bool {
    claim.compare_exchange(FREE, BUILT_OVER, Ordering::AcqRel, Ordering::Acquire) != Err(COPIED)
}

fn claim_copy(claim: &AtomicU8) -> bool {
    claim.compare_exchange(FREE, COPIED, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

struct Compaction {
    name: u64,
    from: Arc<Structure>,
    new: Arc<Lease>,
    landed: AtomicBool,
}

impl Drop for Compaction {
    fn drop(&mut self) {
        // Last owner, including every retirement of a list sent again.
        if !*self.landed.get_mut() {
            self.from.claim.store(FREE, Ordering::Release);
            ABANDONED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Dropped when a submission of the copies has finished: the map names the
/// new ranges.
struct Landed(Vec<Arc<Compaction>>);

impl Drop for Landed {
    fn drop(&mut self) {
        let mut replaced = Vec::with_capacity(self.0.len());
        let (mut from, mut to) = (0, 0);
        {
            let mut guard = map();
            let Some(m) = guard.as_mut() else { return };
            for c in &self.0 {
                // Another generation there, or none: the copy is of nothing any more.
                let Some(now) = m.get_mut(&c.name).filter(|now| Arc::ptr_eq(now, &c.from)) else { continue };
                let g = &c.from;
                let data = Structure {
                    resource: c.new.resource.clone(),
                    gpu: c.new.gpu,
                    size: c.new.len,
                    lease: Some(c.new.clone()),
                    span: None,
                    top: false,
                    updatable: false,
                    build_flags: g.build_flags,
                    geom_sig: g.geom_sig,
                    holds: None,
                    range: g.range.clone(),
                    ranges: None,
                    compactable: false,
                    compacted: None,
                    updated: None,
                    claim: AtomicU8::new(FREE),
                    prior: Mutex::new(None),
                };
                replaced.push(std::mem::replace(now, Arc::new(data)));
                from += g.size;
                to += c.new.len;
                c.landed.store(true, Ordering::Relaxed);
            }
            if !replaced.is_empty() {
                BOTTOMS.fetch_add(1, Ordering::Release);
            }
        }
        if !replaced.is_empty() {
            COMPACTED.fetch_add(replaced.len() as u64, Ordering::Relaxed);
            COMPACTED_FROM.fetch_add(from, Ordering::Relaxed);
            COMPACTED_TO.fetch_add(to, Ordering::Relaxed);
            // Lists recorded before may trace the old ranges still.
            crate::host::retire(replaced);
        }
    }
}

/// How many structures one list compacts.
fn compact_most(figures: Option<crate::cardmem::Figures>) -> usize {
    if figures.is_some_and(|f| f.budget != 0 && f.used > f.target()) { 256 } else { 64 }
}

/// Bound the walk as well as the copy count. Continue after the last name
/// inspected so a large stable map or a failing allocation cannot starve
/// later entries.
fn candidates(m: &Structures, next: &AtomicU64, most: usize) -> Vec<(u64, Arc<Structure>, u64)> {
    let mut found = Vec::new();
    if most == 0 {
        return found;
    }
    let start = next.load(Ordering::Relaxed);
    let mut last = start;
    for (&name, s) in m.range(start..).chain(m.range(..start)).take(most.max(1024)) {
        last = name.wrapping_add(1);
        if let Some((_, size)) = candidate(s) {
            found.push((name, s.clone(), size));
            if found.len() == most {
                break;
            }
        }
    }
    next.store(last, Ordering::Relaxed);
    found
}

/// The copies of `taken` whose source still stands as it was inspected,
/// claimed under the map's lock.
fn claim_compactions(m: &Structures, taken: Vec<(u64, Arc<Structure>, u64, Arc<Lease>)>) -> Vec<Arc<Compaction>> {
    let mut copies = Vec::with_capacity(taken.len());
    for (name, from, size, new) in taken {
        let stands = m.get(&name).is_some_and(|now| Arc::ptr_eq(now, &from));
        let fits = candidate(&from).is_some_and(|(old, now)| {
            now == size && size <= new.len && disjoint(old.gpu, old.len, new.gpu, new.len)
        });
        if stands && fits && claim_copy(&from.claim) {
            copies.push(Arc::new(Compaction { name, from, new, landed: AtomicBool::new(false) }));
        } else {
            ABANDONED.fetch_add(1, Ordering::Relaxed);
        }
    }
    copies
}

/// Records on `l`, a list about to build a top level, the copies of a few
/// prebuilt bottom levels into ranges of their compacted size.
pub(super) fn compact_prebuilt(l: &HostList, l4: &ID3D12GraphicsCommandList4) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let most = compact_most(crate::cardmem::figures());
    let found = map_read().as_ref().map_or_else(Vec::new, |m| candidates(m, &NEXT, most));
    let mut taken = Vec::with_capacity(found.len());
    for (name, from, size) in found {
        // May allocate a new slab. Never hold the map's lock here.
        let Some(new) = Lease::take(size) else {
            ABANDONED.fetch_add(1, Ordering::Relaxed);
            break;
        };
        taken.push((name, from, size, Arc::new(new)));
    }
    if taken.is_empty() {
        return;
    }
    let copies = map_read().as_ref().map_or_else(Vec::new, |m| claim_compactions(m, taken));
    if copies.is_empty() {
        return;
    }
    // Each buffer once.
    let of = |resources: Vec<&ID3D12Resource>| {
        let mut seen = std::collections::HashSet::new();
        resources.into_iter().filter(|r| seen.insert(r.as_raw() as usize)).map(uav_barrier_for).collect::<Vec<_>>()
    };
    let before = of(copies.iter().flat_map(|c| [&c.from.resource, &c.new.resource]).collect());
    let after = of(copies.iter().map(|c| &c.new.resource).collect());
    l.noted_barrier();
    crate::cardzones::own(l, "layer: prebuilt structures compacted");
    // SAFETY: an open list, disjoint ranges held through every execution.
    // The claim keeps each source as it was sized.
    unsafe {
        // (through `l.list`: what the list owes is recorded first)
        l.list.ResourceBarrier(&before);
        for c in &copies {
            l4.CopyRaytracingAccelerationStructure(
                c.new.gpu,
                c.from.gpu,
                D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT,
            );
        }
        l.list.ResourceBarrier(&after);
    }
    for c in &copies {
        l.keep(&c.from.resource);
        l.keep(&c.new.resource);
    }
    l.hold(Box::new(copies.clone()));
    l.defer_host(move || crate::host::retire(Landed(copies.clone())));
}

/// The qwords of a buffer of sizes shared by many rehydrate calls.
const SIZES: u32 = 8192;

/// `n` qwords for the compacted sizes of a rehydrate call, in a buffer several
/// calls share: the buffer and the first of them, each given out once, zero
/// until the card writes it. The card writes them in the buffer's common state
/// (a buffer is promoted by its first write in a list, and decays when the
/// list ends), so calls on several lists need no transitions between them.
pub(super) fn sizes(n: u64) -> Option<(Arc<PostBuild>, u32)> {
    static NOW: Mutex<Option<(Arc<PostBuild>, u32)>> = Mutex::new(None);
    let n = u32::try_from(n).ok()?;
    if n > SIZES {
        return post_build(u64::from(n)).map(|p| (p, 0));
    }
    let mut now = NOW.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((post, used)) = now.as_mut()
        && *used + n <= SIZES
    {
        let first = *used;
        *used += n;
        return Some((post.clone(), first));
    }
    let post = post_build(u64::from(SIZES))?;
    *now = Some((post.clone(), n));
    Some((post, 0))
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Dxgi::*;

    use super::*;

    const NAME: u64 = 0x7A5E_CA00_0000;

    fn warp_device() -> Option<ID3D12Device> {
        // SAFETY: a standalone WARP device.
        unsafe {
            let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let adapter: IDXGIAdapter = factory.EnumWarpAdapter().ok()?;
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).ok()?;
            device
        }
    }

    fn warp_buffer(device: &ID3D12Device, size: u64, heap: D3D12_HEAP_TYPE) -> ID3D12Resource {
        let state = if heap == D3D12_HEAP_TYPE_READBACK { D3D12_RESOURCE_STATE_COPY_DEST } else { D3D12_RESOURCE_STATE_COMMON };
        let mut r: Option<ID3D12Resource> = None;
        // SAFETY: a committed buffer on a live device.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: size,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    state,
                    None,
                    &mut r,
                )
                .unwrap();
        }
        r.unwrap()
    }

    /// A range in a buffer of its own, of a slab that does not exist (given
    /// back to nothing).
    fn lease(device: &ID3D12Device, len: u64) -> Arc<Lease> {
        let resource = warp_buffer(device, len, D3D12_HEAP_TYPE_DEFAULT);
        // SAFETY: a live buffer.
        let gpu = unsafe { resource.GetGPUVirtualAddress() };
        {
            let mut s = slabs();
            s.leases += 1;
            s.leased += len;
        }
        Arc::new(Lease { slab: u64::MAX, at: 0, len, resource, gpu })
    }

    /// A prebuilt structure in `old` whose compacted size the card wrote.
    fn source(device: &ID3D12Device, old: Arc<Lease>, compacted: u64) -> Structure {
        let resource = warp_buffer(device, 256, D3D12_HEAP_TYPE_READBACK);
        let mut data = std::ptr::null_mut();
        // SAFETY: a live buffer the CPU maps, a qword of it.
        unsafe {
            resource.Map(0, None, Some(&mut data)).unwrap();
            data.cast::<u64>().write(compacted);
        }
        Structure {
            resource: old.resource.clone(),
            gpu: old.gpu,
            size: old.len,
            lease: Some(old),
            span: None,
            top: false,
            updatable: false,
            build_flags: ALLOW_COMPACTION,
            geom_sig: 7,
            holds: None,
            range: None,
            ranges: None,
            compactable: true,
            compacted: Some((Arc::new(PostBuild { resource, data: data.cast() }), 0)),
            updated: None,
            claim: AtomicU8::new(FREE),
            prior: Mutex::new(None),
        }
    }

    /// The tests that map a structure, one at a time.
    static MAPPED: Mutex<()> = Mutex::new(());

    /// A structure of 1,024 bytes mapped at [`NAME`], its compaction to 512
    /// claimed, given to `test`; the map without it after.
    fn with_copy(test: impl FnOnce(&ID3D12Device, Vec<Arc<Compaction>>)) {
        let _one = MAPPED.lock().unwrap_or_else(|e| e.into_inner());
        let Some(device) = warp_device() else { return eprintln!("no WARP device: not tested") };
        let s = Arc::new(source(&device, lease(&device, 1024), 512));
        map().get_or_insert_with(BTreeMap::new).insert(NAME, s.clone());
        let copies = {
            let guard = map_read();
            let m = guard.as_ref().unwrap();
            let next = AtomicU64::new(0);
            assert!(candidates(m, &next, 0).is_empty());
            let found = candidates(m, &next, 64);
            assert!(found.iter().any(|f| f.0 == NAME && Arc::ptr_eq(&f.1, &s) && f.2 == 512));
            // A size other than the one the card wrote, or a range too short for it: no copy.
            let new = lease(&device, 512);
            assert!(claim_compactions(m, vec![(NAME, s.clone(), 256, new.clone())]).is_empty());
            assert!(claim_compactions(m, vec![(NAME, s.clone(), 512, lease(&device, 256))]).is_empty());
            let copies = claim_compactions(m, vec![(NAME, s.clone(), 512, new)]);
            assert_eq!(copies.len(), 1);
            assert!(candidate(&s).is_none(), "claimed once");
            assert!(!may_build_in_place_of(m, NAME));
            copies
        };
        drop(s);
        test(&device, copies);
        let gone = map().as_mut().and_then(|m| m.remove(&NAME));
        drop(gone);
    }

    fn may_build_in_place_of(m: &Structures, at: u64) -> bool {
        m.get(&at).is_none_or(|s| claim_build(&s.claim))
    }

    fn current() -> Arc<Structure> {
        map_read().as_ref().unwrap()[&NAME].clone()
    }

    #[test]
    fn a_finished_copy_is_mapped_once_and_the_old_range_waits_for_its_readers() {
        let _state_lock = crate::host::test_state_lock();
        with_copy(|_, copies| {
            let reader = copies[0].from.clone();
            let new = copies[0].new.clone();
            let bottoms = BOTTOMS.load(Ordering::Acquire);
            assert_ne!(current().gpu, new.gpu);
            drop(Landed(copies.clone()));
            let now = current();
            assert_eq!((now.gpu, now.size, now.geom_sig), (new.gpu, 512, 7));
            assert!(Arc::ptr_eq(now.lease.as_ref().unwrap(), &new));
            assert!(!now.compactable, "a compacted structure is not compacted again");
            assert!(BOTTOMS.load(Ordering::Acquire) > bottoms, "top levels take the new address");
            // The list sent again: nothing more.
            drop(Landed(copies));
            assert!(Arc::ptr_eq(&current(), &now));
            assert_eq!(reader.lease.as_ref().unwrap().len, 1024);
        });
    }

    #[test]
    fn a_list_never_sent_leaves_the_structure_as_it_was() {
        with_copy(|_, copies| {
            let from = copies[0].from.clone();
            drop(copies);
            assert!(Arc::ptr_eq(&current(), &from));
            assert!(candidate(&from).is_some(), "it may be compacted by another list");
        });
    }

    #[test]
    fn a_build_or_an_end_before_landing_wins() {
        with_copy(|device, copies| {
            let newer = Arc::new(source(device, lease(device, 2048), 0));
            map().as_mut().unwrap().insert(NAME, newer.clone());
            drop(Landed(copies.clone()));
            assert!(Arc::ptr_eq(&current(), &newer));
            map().as_mut().unwrap().remove(&NAME);
            drop(Landed(copies));
            assert!(map_read().as_ref().is_some_and(|m| !m.contains_key(&NAME)), "not brought back");
        });
    }

    #[test]
    fn racing_claims_choose_exactly_one_of_compaction_and_building_in_place() {
        let barrier = Barrier::new(2);
        let claims: Vec<AtomicU8> = (0..10_000).map(|_| AtomicU8::new(FREE)).collect();
        std::thread::scope(|scope| {
            let copied = scope.spawn(|| {
                claims.iter().map(|c| { barrier.wait(); claim_copy(c) }).collect::<Vec<_>>()
            });
            let built: Vec<bool> = claims.iter().map(|c| { barrier.wait(); claim_build(c) }).collect();
            for (copied, built) in copied.join().unwrap().into_iter().zip(built) {
                assert_ne!(copied, built);
            }
        });
        // A second build over one already built over is the title's order.
        let claim = AtomicU8::new(FREE);
        assert!(claim_build(&claim) && claim_build(&claim) && !claim_copy(&claim));
    }

    #[test]
    fn only_prebuilt_bottoms_nothing_updates_gain_the_flag() {
        for flags in [0, 4, PERFORM_UPDATE, 4 | PERFORM_UPDATE] {
            assert_eq!(rehydrate_flags(flags, false, true), (flags & !PERFORM_UPDATE) | ALLOW_COMPACTION);
            assert_eq!(rehydrate_flags(flags, true, true), flags & !PERFORM_UPDATE);
            assert_eq!(rehydrate_flags(flags, false, false), flags & !PERFORM_UPDATE);
        }
        assert_eq!(rehydrate_flags(1 | PERFORM_UPDATE, false, true), 1, "one that may be updated");
    }

    #[test]
    fn tops_updatable_and_unwritten_structures_are_not_compacted() {
        let Some(device) = warp_device() else { return eprintln!("no WARP device: not tested") };
        let of = |edit: fn(&mut Structure), size| {
            let mut s = source(&device, lease(&device, 1024), size);
            edit(&mut s);
            candidate(&s).is_some()
        };
        assert!(of(|_| {}, 512));
        assert!(!of(|s| s.top = true, 512));
        assert!(!of(|s| s.updatable = true, 512));
        assert!(!of(|s| s.compactable = false, 512));
        assert!(!of(|s| s.lease = None, 512), "one the title allocates");
        assert!(!of(|_| {}, 0), "the card has not built it yet");
        assert!(!of(|_| {}, 2048), "larger than the structure");
    }

    #[test]
    fn a_size_above_ninety_percent_is_not_worth_a_copy() {
        assert!(!worthwhile(900, 1000));
        assert!(worthwhile(768, 1024));
        assert!(!worthwhile(769, 1024));
        assert!(worthwhile(2304, 2560));
        assert!(!worthwhile(2305, 2560));
        assert!(!worthwhile(u64::MAX, u64::MAX));
    }

    #[test]
    fn only_over_target_use_increases_the_batch() {
        use crate::cardmem::Figures;
        let budget = 7u64 << 30;
        let f = Figures { budget, unplanned: budget, system: budget, margin: 0, used: 0 };
        assert_eq!(compact_most(None), 64);
        assert_eq!(compact_most(Some(Figures { used: f.target(), ..f })), 64);
        assert_eq!(compact_most(Some(Figures { used: f.target() + 1, ..f })), 256);
    }
}
