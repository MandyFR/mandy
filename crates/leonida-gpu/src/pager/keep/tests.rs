//! The kept pages' tests, on arenas of their own.

use std::sync::atomic::Ordering::{Acquire, Release};

use super::*;

/// The allocator's state and counts are the process's: one test at a time.
pub(in super::super) static TEST_SERIAL: Mutex<()> = Mutex::new(());
/// The next decommit is refused.
pub(in super::super) static FAIL_DECOMMIT: AtomicBool = AtomicBool::new(false);
/// The most bytes of the arena the system commits: past it a commit is refused.
pub(in super::super) static COMMIT_MOST: AtomicU64 = AtomicU64::new(u64::MAX);

static TEST_TITLE_LOCK: AtomicBool = AtomicBool::new(false);
static TEST_USED: AtomicU64 = AtomicU64::new(0);
static TEST_BUDGET: AtomicU64 = AtomicU64::new(0);
static TEST_STARVED: AtomicU8 = AtomicU8::new(0);
static TEST_PEAK: AtomicU64 = AtomicU64::new(0);

extern "system" fn test_lock(addr: usize) {
    // SAFETY: `TEST_TITLE_LOCK`, by the title below.
    let flag = unsafe { &*(addr as *const AtomicBool) };
    while flag.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() {
        std::hint::spin_loop();
    }
}

extern "system" fn test_unlock(addr: usize) {
    // SAFETY: as above.
    let flag = unsafe { &*(addr as *const AtomicBool) };
    flag.store(false, Release);
}

/// A storage read writes the byte at `at` from now on, and none does any more.
fn write_at(at: usize) {
    *writes() = vec![(at, 1)];
}

fn write_ends() {
    writes().clear();
}

fn writes() -> std::sync::MutexGuard<'static, Vec<(usize, usize)>> {
    super::super::tests::TEST_WRITES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The process's arena, reserved here, with a title of its own.
struct TestArena {
    base: usize,
}

impl TestArena {
    fn open(pages: usize, budget: u64) -> Self {
        Self::open_with(true, pages, budget)
    }

    /// `tails`: whether a block used again for a shorter chunk keeps its tail.
    fn open_with(tails: bool, pages: usize, budget: u64) -> Self {
        use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};
        TEST_TAILS.store(tails, Relaxed);
        TEST_HEADROOM.set_both(8 << 30);
        TEST_TITLE_LOCK.store(false, Release);
        TEST_USED.store(0, Relaxed);
        TEST_BUDGET.store(budget, Relaxed);
        TEST_STARVED.store(0, Relaxed);
        TEST_PEAK.store(0, Relaxed);
        install(
            Title {
                lock: (&raw const TEST_TITLE_LOCK) as usize,
                lock_fn: test_lock as *const () as usize,
                unlock_fn: test_unlock as *const () as usize,
                used: TEST_USED.as_ptr() as usize,
                budget: TEST_BUDGET.as_ptr() as usize,
                starved: TEST_STARVED.as_ptr() as usize,
                peak: TEST_PEAK.as_ptr() as usize,
                categories: 0,
                categories_used: 0,
            },
            super::super::tests::test_written,
            None,
        );
        let len = pages * PAGE;
        // SAFETY: reserves an arena of the test's own.
        let ptr = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_NOACCESS) };
        assert!(!ptr.is_null(), "VirtualAlloc reserve failed");
        let base = ptr as usize;
        // ([`open`] without the title's budgets.)
        *state() = Some(State::new(base, pages as u32));
        Self { base }
    }
}

impl Drop for TestArena {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
        FAIL_DECOMMIT.store(false, Relaxed);
        COMMIT_MOST.store(u64::MAX, Relaxed);
        write_ends();
        let closed = state().take();
        if let Some(mut st) = closed {
            st.settle();
            st.enforce_cap(0);
            decommit_items(st.base, &mut st.pending_decommits);
        }
        TEST_HEADROOM.clear();
        TEST_TAILS.store(true, Relaxed);
        TEST_KEEP.store(true, Relaxed);
        // SAFETY: the reservation made in `open_with`; nothing is handed out
        // in it that the test still uses.
        let ok = unsafe { VirtualFree(self.base as *mut _, 0, MEM_RELEASE) };
        assert_ne!(ok, 0, "VirtualFree release failed");
    }
}

/// A pool apart from the process's, on an arena of `pages`.
fn with_map_pool(mut budget: u64, pages: u32, test: impl FnOnce(&Locked, &mut State)) {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    struct Arena(*mut std::ffi::c_void);
    impl Drop for Arena {
        fn drop(&mut self) {
            // SAFETY: the reservation made below, no longer in use.
            assert_ne!(unsafe { VirtualFree(self.0, 0, MEM_RELEASE) }, 0);
        }
    }
    // SAFETY: reserves a private arena; State commits only its pages.
    let arena =
        Arena(unsafe { VirtualAlloc(std::ptr::null(), pages as usize * PAGE, MEM_RESERVE, PAGE_READWRITE) });
    assert!(!arena.0.is_null());
    let (mut used, mut peak, mut starved) = (0u64, 0u64, 0u8);
    extern "system" fn unlock(_: usize) {}
    let title: &'static Title = Box::leak(Box::new(Title {
        lock: 0,
        lock_fn: 0,
        unlock_fn: unlock as *const () as usize,
        used: (&raw mut used) as usize,
        budget: (&raw mut budget) as usize,
        starved: (&raw mut starved) as usize,
        peak: (&raw mut peak) as usize,
        categories: 0,
        categories_used: 0,
    }));
    // This isolated pool has no concurrent users and needs no title lock.
    let t = Locked(title);
    let mut st = State::new(arena.0 as usize, pages);
    test(&t, &mut st);
    assert!(t.used() <= t.budget());
    assert_eq!(t.used(), st.counted);
}

/// A map's hand-out in such a pool, with no second try.
///
/// # Safety
/// As [`alloc_map`].
unsafe fn handed(t: &Locked, st: &mut State, map: *mut u8) -> bool {
    // SAFETY: as [`alloc_map`].
    unsafe { map_fits(t, map) && matches!(hand_out(t, st, map, false), Handed::Done) }
}

fn resource_map(virtuals: u8, sizes: &[u64]) -> Vec<u64> {
    let mut map = vec![0; 2 + 3 * sizes.len()];
    map[0] = u64::from(virtuals) | ((sizes.len() as u64 - u64::from(virtuals)) << 8);
    for (i, &size) in sizes.iter().enumerate() {
        map[4 + 3 * i] = size;
    }
    map
}

fn single_virtual_map(size: u64) -> [u8; 40] {
    let mut map = [0u8; 40];
    map[0] = 1;
    map[32..40].copy_from_slice(&size.to_le_bytes());
    map
}

fn map_dest(map: &[u8; 40]) -> usize {
    u64::from_le_bytes(map[24..32].try_into().expect("destination slice is 8 bytes")) as usize
}

/// Sets the cap's test hooks and clears them on drop, even on panic.
struct WarmCapHooks;

impl WarmCapHooks {
    fn set(commit: u64, physical: u64, installed: u64, arena_keep: u64) -> Self {
        TEST_HEADROOM.set(commit, physical);
        TEST_INSTALLED.store(installed, Relaxed);
        TEST_ARENA_KEEP.store(arena_keep, Relaxed);
        Self
    }
}

impl Drop for WarmCapHooks {
    fn drop(&mut self) {
        TEST_HEADROOM.clear();
        TEST_STEPS.store(false, Relaxed);
        Caps::flat(WARM_CAP_NORMAL).store();
        TEST_INSTALLED.store(u64::MAX, Relaxed);
        TEST_ARENA_KEEP.store(TEST_ARENA_KEEP_FROM_ENV, Relaxed);
    }
}

/// Windows has no pages left: what is kept goes back, tails of live blocks too, and the hand-out is tried again. It is
/// refused, once, only where that is not enough or nothing was kept.
#[test]
fn a_hand_out_the_system_has_no_pages_for_gives_back_what_is_kept_and_asks_again() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let page = PAGE as u64;
    let arena = TestArena::open(32, 32 * page);
    let committed0 = COMMITTED.load(Relaxed);
    let refused = || FRAME[REFUSED_ROOM].load(Relaxed);
    let refused0 = refused();
    let map = |pages: u64| single_virtual_map(pages * page);
    // SAFETY: single-chunk maps in the test arena.
    unsafe {
        // Four pages kept, and no more to be had: two of another order come once those went.
        let (mut four, mut two) = (map(4), map(2));
        assert!(alloc_map(four.as_mut_ptr()));
        free_map(four.as_mut_ptr());
        COMMIT_MOST.store(committed0 + 4 * page, Relaxed);
        assert!(alloc_map(two.as_mut_ptr()));
        assert_eq!((COMMITTED.load(Relaxed), kept_bytes()), (committed0 + 2 * page, Some(0)));
        free_map(two.as_mut_ptr());

        // A kept block that must grow, and another kept beside it.
        let (mut three, mut one) = (map(3), map(1));
        assert!(alloc_map(three.as_mut_ptr()), "in the place of the two kept");
        assert!(alloc_map(one.as_mut_ptr()));
        free_map(three.as_mut_ptr());
        free_map(one.as_mut_ptr());
        assert_eq!(kept_bytes(), Some(4 * page));
        assert!(alloc_map(four.as_mut_ptr()));
        assert_eq!((COMMITTED.load(Relaxed), kept_bytes()), (committed0 + 4 * page, Some(0)));
        free_map(four.as_mut_ptr());

        // The tail of a live block goes too; the block keeps its own pages.
        assert!(alloc_map(three.as_mut_ptr()));
        std::ptr::write_bytes(map_dest(&three) as *mut u8, 0x5a, 3 * PAGE);
        assert_eq!((state().as_ref().unwrap().tail_bytes, COMMITTED.load(Relaxed)), (page, committed0 + 4 * page));
        assert!(alloc_map(one.as_mut_ptr()));
        assert_eq!((state().as_ref().unwrap().tail_bytes, COMMITTED.load(Relaxed)), (0, committed0 + 4 * page));
        assert_eq!((map_dest(&three) as *const u8).add(3 * PAGE - 1).read(), 0x5a);
        assert_eq!(refused(), refused0, "none of these was refused");

        // Nothing kept: refused at once, and nothing of the map stays.
        assert!(!alloc_map(two.as_mut_ptr()));
        assert_eq!((refused(), TEST_USED.load(Relaxed)), (refused0 + 1, 4 * page));
        free_map(one.as_mut_ptr());
        // One page kept, not enough: it goes, and the map is refused once.
        assert!(!alloc_map(two.as_mut_ptr()));
        assert_eq!((refused(), kept_bytes()), (refused0 + 2, Some(0)));
        assert_eq!((COMMITTED.load(Relaxed), TEST_USED.load(Relaxed)), (committed0 + 3 * page, 3 * page));
        free_map(three.as_mut_ptr());
    }
    drop(arena);
    assert_eq!(COMMITTED.load(Relaxed), committed0);
}

/// Switched off, a block given back is on nobody's list: its pages go at once,
/// the lowest free block is handed out, and nothing is counted as kept.
#[test]
fn switched_off_every_page_given_back_goes_to_the_system_at_once() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE};
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let arena = TestArena::open(8, 8 * PAGE as u64);
    TEST_KEEP.store(false, Relaxed);
    let committed0 = COMMITTED.load(Relaxed);
    let before = [COMMITS, DECOMMITS, WARM_HITS, WARM_MISSES].map(|i| FRAME[i].load(Relaxed));
    let (mut two, mut three) = (single_virtual_map(2 * PAGE as u64), single_virtual_map(3 * PAGE as u64));
    // SAFETY: single-chunk maps in the test arena.
    unsafe {
        for _ in 0..4 {
            assert!(alloc_map(two.as_mut_ptr()));
            assert!(alloc_map(three.as_mut_ptr()));
            assert_eq!((map_dest(&two), map_dest(&three)), (arena.base, arena.base + 4 * PAGE));
            assert_eq!(query_page_state(arena.base), MEM_COMMIT);
            free_map(two.as_mut_ptr());
            assert_eq!(query_page_state(arena.base), MEM_RESERVE);
            free_map(three.as_mut_ptr());
            assert_eq!(COMMITTED.load(Relaxed), committed0);
        }
        // Its pages back under a read: they rest, and go at the next hand-out.
        assert!(alloc_map(two.as_mut_ptr()));
        write_at(arena.base + PAGE);
        free_map(two.as_mut_ptr());
        assert_eq!(query_page_state(arena.base), MEM_COMMIT);
        write_ends();
        assert!(alloc_map(three.as_mut_ptr()));
        assert_eq!(map_dest(&three), arena.base);
        assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);
        free_map(three.as_mut_ptr());
    }
    let after = [COMMITS, DECOMMITS, WARM_HITS, WARM_MISSES].map(|i| FRAME[i].load(Relaxed));
    assert_eq!([after[0] - before[0], after[1] - before[1]], [10, 10]);
    assert_eq!(after[2..], before[2..]);
    assert_eq!((kept_bytes(), state().as_ref().unwrap().pending_decommits.len()), (Some(0), 0));
}

#[test]
fn warm_cap_scales_with_system_commit_headroom() {
    let large = Some(32 << 30);
    assert_eq!(warm_cap_for_headroom(None, large), WARM_CAP_NORMAL);
    assert_eq!(warm_cap_for_headroom(Some((16 << 30, 16 << 30)), large), WARM_CAP_NORMAL);
    assert_eq!(warm_cap_for_headroom(Some((HEADROOM_LOW, HEADROOM_LOW)), large), WARM_CAP_NORMAL);
    assert_eq!(warm_cap_for_headroom(Some((HEADROOM_LOW - 1, HEADROOM_LOW - 1)), large), WARM_CAP_LOW);
    assert_eq!(warm_cap_for_headroom(Some((HEADROOM_CRITICAL, HEADROOM_CRITICAL)), large), WARM_CAP_LOW);
    assert_eq!(warm_cap_for_headroom(Some((HEADROOM_CRITICAL - 1, HEADROOM_CRITICAL - 1)), large), WARM_CAP_CRITICAL);
    assert_eq!(warm_cap_for_headroom(Some((0, 0)), large), WARM_CAP_CRITICAL);
}

#[test]
fn warm_cap_shrinks_with_physical_headroom_on_tight_ram_hosts() {
    const GB: u64 = 1 << 30;
    for installed in [Some(16 * GB), Some(12 * GB)] {
        // Commit is plentiful, but resident free RAM is tight.
        assert_eq!(warm_cap_for_headroom(Some((40 * GB, 5 * GB)), installed), WARM_CAP_LOW);
        assert_eq!(warm_cap_for_headroom(Some((40 * GB, 3 * GB - 1)), installed), WARM_CAP_CRITICAL);
        // Both loose: normal cap, not a static 192 MiB clamp.
        assert_eq!(warm_cap_for_headroom(Some((40 * GB, 10 * GB)), installed), WARM_CAP_NORMAL);
        assert_eq!(warm_cap_for(installed, Some((40 * GB, 10 * GB))), WARM_CAP_NORMAL);
        // Tight commit still counts even when physical RAM is free.
        assert_eq!(warm_cap_for_headroom(Some((5 * GB, 12 * GB)), installed), WARM_CAP_LOW);
    }
}

#[test]
fn warm_cap_on_large_hosts_ignores_physical_headroom() {
    const GB: u64 = 1 << 30;
    let large = Some(32 * GB);
    assert_eq!(warm_cap_for_headroom(Some((40 * GB, 5 * GB)), large), WARM_CAP_NORMAL);
    assert_eq!(warm_cap_for_headroom(Some((40 * GB, 2 * GB)), large), WARM_CAP_NORMAL);
    assert_eq!(warm_cap_for_headroom(Some((5 * GB, 30 * GB)), large), WARM_CAP_LOW);
    assert_eq!(warm_cap_for_headroom(Some((2 * GB, 30 * GB)), large), WARM_CAP_CRITICAL);
}

/// Everything kept, at most 16 blocks a call, with the cap left as it is.
fn sweep_all() {
    sweep_to(|_| 0);
}

#[test]
fn a_falling_cap_gives_back_in_steps_and_rises_only_past_the_margin() {
    const GB: u64 = 1 << 30;
    let small = Some(16 * GB);
    let next = |last: Caps, held, physical| last.next(Some(held), false, small, Some((40 * GB, physical)));
    // 512 MiB kept as RAM falls under 3 GiB: never all of it in one call,
    // and nothing freed meanwhile takes the place of what went.
    let mut caps = Caps::flat(WARM_CAP_NORMAL);
    let mut steps = 0;
    while caps.keep != 0 {
        let to = next(caps, caps.keep, 2 * GB);
        assert!(to.keep < caps.keep && caps.keep - to.keep <= CAP_FALL, "{caps:?} {to:?}");
        assert_eq!((to.keep % PAGE as u64, to.admit), (0, 0));
        (caps, steps) = (to, steps + 1);
    }
    assert_eq!(steps, 8, "two seconds");
    // The steps start at what is kept, not at a cap nothing filled.
    let full = Caps::flat(WARM_CAP_NORMAL);
    assert_eq!(next(full, 100 << 20, 2 * GB), Caps { keep: 36 << 20, admit: 0 });
    // None is taken before the last is done, or while the pager is too
    // busy to say. What is freed is refused all the same.
    let step = Caps { keep: 448 << 20, admit: 0 };
    assert_eq!(next(step, (448 << 20) + PAGE as u64, 2 * GB), step);
    assert_eq!(next(step, 448 << 20, 2 * GB), Caps { keep: 384 << 20, admit: 0 });
    assert_eq!(full.next(None, false, small, Some((40 * GB, 2 * GB))), Caps { admit: 0, ..full });
    // Hovering at a threshold neither refills nor drains the pool.
    let (none, low) = (Caps::flat(0), Caps::flat(WARM_CAP_LOW));
    assert_eq!(next(none, 0, HEADROOM_CRITICAL + CAP_RISE - 1), none);
    assert_eq!(next(none, 0, HEADROOM_CRITICAL + CAP_RISE), low);
    assert_eq!(next(low, WARM_CAP_LOW, HEADROOM_CRITICAL), low);
    assert_eq!(next(low, WARM_CAP_LOW, HEADROOM_LOW), low);
    assert_eq!(next(low, WARM_CAP_LOW, HEADROOM_LOW + CAP_RISE), full);
    assert_eq!(none.next(Some(0), false, small, None), full);
    // A fall that stops half way stops, and still admits nothing.
    let falling = Caps { keep: 100 << 20, admit: 0 };
    assert_eq!(next(falling, 100 << 20, HEADROOM_CRITICAL), falling);
}

#[test]
fn what_a_sweep_leaves_does_not_grow_again_from_blocks_freed_right_after() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE};
    const GB: u64 = 1 << 30;
    const MB: u64 = 1 << 20;
    const BLOCK: u64 = 8 * MB;
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open(24 * BLOCK as usize / PAGE, 24 * BLOCK);
    let _hooks = WarmCapHooks::set(40 * GB, 16 * GB, 16 * GB, TEST_ARENA_KEEP_UNSET);
    Caps::flat(WARM_CAP_NORMAL).store();
    TEST_STEPS.store(true, Relaxed);
    let mut kept = resource_map(20, &[BLOCK; 20]);
    let mut live = resource_map(4, &[BLOCK; 4]);
    // SAFETY: valid maps in the test arena, freed once each.
    unsafe {
        assert!(alloc_map(kept.as_mut_ptr().cast()));
        assert!(alloc_map(live.as_mut_ptr().cast()));
        free_map(kept.as_mut_ptr().cast());
    }
    assert_eq!(kept_bytes(), Some(160 * MB));

    TEST_HEADROOM.set(40 * GB, 2 * GB);
    assert_eq!(sweep_kept(cached_caps()), Some(96 * MB), "one step");
    assert_eq!(kept_bytes(), Some(96 * MB));
    // SAFETY: as above.
    unsafe { free_map(live.as_mut_ptr().cast()) };
    assert_eq!(kept_bytes(), Some(32 * MB), "the next step, and none of what was freed");
    for block in 0..4 {
        assert_eq!(query_page_state(live[3 + 3 * block] as usize), MEM_RESERVE);
    }
    assert_eq!(sweep_kept(cached_caps()), Some(0));
    assert_eq!(kept_bytes(), Some(0));

    // Past the margin again, a freed block is kept as before.
    TEST_HEADROOM.set(40 * GB, HEADROOM_CRITICAL + CAP_RISE);
    // SAFETY: as above.
    unsafe {
        assert!(alloc_map(live.as_mut_ptr().cast()));
        free_map(live.as_mut_ptr().cast());
    }
    assert_eq!(kept_bytes(), Some(32 * MB));
    assert_eq!(query_page_state(live[3] as usize), MEM_COMMIT);
}

#[test]
fn scattered_blocks_leave_the_next_free_no_more_than_one_step() {
    const GB: u64 = 1 << 30;
    const MB: u64 = 1 << 20;
    // A map holds up to 255 chunks.
    const MAPS: usize = 4;
    const EACH: usize = 128;
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open(1024 * MB as usize / PAGE, 1024 * MB);
    let _hooks = WarmCapHooks::set(40 * GB, 16 * GB, 16 * GB, TEST_ARENA_KEEP_UNSET);
    Caps::flat(WARM_CAP_NORMAL).store();
    TEST_STEPS.store(true, Relaxed);
    let mut maps = [(); MAPS].map(|()| resource_map(EACH as u8, &[MB; EACH]));
    let mut live = resource_map(1, &[MB]);
    for map in maps.iter_mut().chain([&mut live]) {
        // SAFETY: valid maps in the test arena.
        assert!(unsafe { alloc_map(map.as_mut_ptr().cast()) });
    }
    // The same blocks in another order: none freed in a row are neighbours.
    let places: Vec<u64> = maps.iter().flat_map(|map| (0..EACH).map(|i| map[3 + 3 * i])).collect();
    for (m, map) in maps.iter_mut().enumerate() {
        for i in 0..EACH {
            map[3 + 3 * i] = places[i * MAPS + m];
        }
        // SAFETY: each live block of 1 MiB is in one map, freed once.
        unsafe { free_map(map.as_mut_ptr().cast()) };
    }
    assert_eq!(kept_bytes(), Some(512 * MB));

    // Short of RAM with nothing streaming: a sweep takes 16 blocks, so
    // four of them make a step, and the cap waits for each step.
    TEST_HEADROOM.set(40 * GB, 2 * GB);
    for refresh in 1..=8 {
        let caps = cached_caps();
        let left = sweep_kept(caps).expect("nothing else streams");
        assert_eq!(left, (512 - 16 * refresh) * MB);
        assert!(left - caps.keep < CAP_FALL && caps.admit == 0, "{refresh}: {caps:?}");
    }
    // The first block freed after that pays for one step, not for all.
    // SAFETY: the live map above.
    unsafe { free_map(live.as_mut_ptr().cast()) };
    assert_eq!(kept_bytes(), Some(320 * MB));
    // Nor while the pager was busy at every refresh.
    {
        let _busy = state();
        for _ in 0..8 {
            assert_eq!(cached_caps(), Caps { keep: 320 * MB, admit: 0 });
        }
    }
    let mut sweeps = 0;
    while sweep_kept(cached_caps()) != Some(0) {
        sweeps += 1;
        assert!(sweeps < 64, "the steps end");
    }
}

#[test]
fn large_hosts_follow_their_headroom_at_once_unless_the_layer_gives_back() {
    const GB: u64 = 1 << 30;
    for installed in [Some(16 * GB + 1), Some(32 * GB), Some(64 * GB)] {
        for (commit, physical) in [(2, 1), (5, 20), (10, 10), (40, 10), (90, 80)] {
            let headroom = Some((commit * GB, physical * GB));
            let before = warm_cap_for(installed, headroom);
            for last in [0, WARM_CAP_LOW, WARM_CAP_KEEP] {
                assert_eq!(Caps::flat(last).next(Some(last), false, installed, headroom), Caps::flat(before));
            }
        }
        let giving = |last: u64| Caps::flat(last).next(Some(last), true, installed, Some((40 * GB, GB)));
        assert_eq!(giving(WARM_CAP_KEEP), Caps { keep: WARM_CAP_KEEP - CAP_FALL, admit: 0 });
        assert_eq!(giving(CAP_FALL), Caps::flat(0));
    }
}

#[test]
fn arena_keep_is_an_upper_bound_where_explicit() {
    assert_eq!(cap_warm_pool(WARM_CAP_NORMAL, None), WARM_CAP_NORMAL);
    assert_eq!(cap_warm_pool(WARM_CAP_NORMAL, Some(512 << 20)), WARM_CAP_NORMAL);
    assert_eq!(cap_warm_pool(WARM_CAP_KEEP, Some(512 << 20)), 512 << 20);
    assert_eq!(cap_warm_pool(WARM_CAP_NORMAL, Some(192 << 20)), 192 << 20);
    assert_eq!(cap_warm_pool(WARM_CAP_LOW, Some(512 << 20)), WARM_CAP_LOW);
}

#[test]
fn arena_warm_cap_applies_physical_headroom_and_arena_keep_clamp() {
    const GIB: u64 = 1 << 30;
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // Commit headroom alone (8 GiB) is healthy; on a <= 16 GiB host the
    // tighter physical headroom (4 GiB) selects the low cap, and an
    // explicit LEONIDA_ARENA_KEEP still clamps the result.
    let cases = [
        (16 * GIB, TEST_ARENA_KEEP_UNSET, WARM_CAP_LOW, 128 << 20),
        (32 * GIB, TEST_ARENA_KEEP_UNSET, WARM_CAP_NORMAL, 512 << 20),
        (16 * GIB, 0, 0, 0),
    ];
    for (installed, arena_keep, expected, mib) in cases {
        let arena = TestArena::open(1, PAGE as u64);
        let _hooks = WarmCapHooks::set(8 * GIB, 4 * GIB, installed, arena_keep);
        assert_eq!(cached_caps(), Caps::flat(expected));
        assert_eq!(cached_caps(), Caps::flat(mib));
        let mut map = single_virtual_map(PAGE as u64);
        // SAFETY: valid map in the test arena.
        assert!(unsafe { alloc_map(map.as_mut_ptr()) });
        assert_eq!(state().as_ref().expect("open").warm_cap, expected);
        // SAFETY: the live map above.
        unsafe { free_map(map.as_mut_ptr()) };
        drop(arena);
    }
}

#[test]
fn warm_pool_reuses_lifo_within_order_and_evicts_oldest_globally() {
    let mut pool = WarmPool::default();
    assert_eq!(pool.bytes, 0);
    pool.push(1, 0, 1);
    pool.push(2, 1, 2);
    pool.push(5, 0, 1);
    assert_eq!(pool.bytes, 4 * PAGE as u64);

    // Of equals in order 0 the newest, page 5, goes before page 1.
    assert_eq!(pool.pop_fitting(0, 1).map(|b| (b.page, b.committed)), Some((5, 1)));
    assert_eq!(pool.bytes, 3 * PAGE as u64);

    // New push at order 2 gets seq 3; global oldest is order 0 (page 1), then order 1 (page 2).
    pool.push(8, 2, 4);
    assert_eq!(pool.bytes, 7 * PAGE as u64);
    let mut pending = Vec::new();
    assert!(pool.evict_oldest(&mut pending));
    assert!(pool.evict_oldest(&mut pending));
    assert_eq!(
        pending.iter().map(|p| (p.page, p.order, p.committed)).collect::<Vec<_>>(),
        vec![(1, Some(0), 1), (2, Some(1), 2)]
    );
    assert_eq!(pool.bytes, 4 * PAGE as u64);

    pool.evict_over(0, &mut pending);
    assert_eq!(pool.bytes, 0);
    assert_eq!(pending.len(), 3);
}

#[test]
fn warm_pool_reuses_real_arena_blocks_and_small_pages_without_commit_churn() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open(8, 16 * PAGE as u64);

    let commits0 = FRAME[COMMITS].load(Relaxed);
    let decommits0 = FRAME[DECOMMITS].load(Relaxed);
    let hits0 = FRAME[WARM_HITS].load(Relaxed);
    let misses0 = FRAME[WARM_MISSES].load(Relaxed);
    let committed0 = COMMITTED.load(Relaxed);

    let mut map = resource_map(2, &[2 * PAGE as u64, SLOT as u64]);
    // SAFETY: valid test map header and chunk array.
    assert!(unsafe { alloc_map(map.as_mut_ptr().cast()) });
    let first_block = map[3];
    let first_small = map[6];
    assert_eq!(FRAME[WARM_MISSES].load(Relaxed), misses0 + 2);
    assert_eq!(FRAME[COMMITS].load(Relaxed), commits0 + 2);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);

    // SAFETY: map holds the live allocations from above.
    unsafe { free_map(map.as_mut_ptr().cast()) };
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits0);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);

    // Re-allocating must hit LIFO warm entries with zero commit/decommit syscalls.
    let mut map2 = resource_map(2, &[2 * PAGE as u64, SLOT as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(map2.as_mut_ptr().cast()) });
    assert_eq!(map2[3], first_block);
    assert_eq!(map2[6], first_small);
    assert_eq!(FRAME[WARM_HITS].load(Relaxed), hits0 + 2);
    assert_eq!(FRAME[COMMITS].load(Relaxed), commits0 + 2);
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits0);

    // SAFETY: map2 is live.
    unsafe { free_map(map2.as_mut_ptr().cast()) };
}

#[test]
fn warm_pool_handles_partial_tail_commit_and_shrinking_reuse() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open_with(false, 8, 16 * PAGE as u64);

    let commits0 = FRAME[COMMITS].load(Relaxed);
    let decommits0 = FRAME[DECOMMITS].load(Relaxed);
    let hits0 = FRAME[WARM_HITS].load(Relaxed);
    let committed0 = COMMITTED.load(Relaxed);

    let mut grow_map = resource_map(1, &[3 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(grow_map.as_mut_ptr().cast()) });
    let base_addr = grow_map[3];
    // SAFETY: live map.
    unsafe { free_map(grow_map.as_mut_ptr().cast()) };
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);

    // Growing from 3 pages to 4 pages in order 2 hits warm and commits only the 4th page.
    let mut full_map = resource_map(1, &[4 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(full_map.as_mut_ptr().cast()) });
    assert_eq!(full_map[3], base_addr);
    assert_eq!(FRAME[WARM_HITS].load(Relaxed), hits0 + 1);
    assert_eq!(FRAME[COMMITS].load(Relaxed), commits0 + 2);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 4 * PAGE as u64);
    // SAFETY: live map.
    unsafe { free_map(full_map.as_mut_ptr().cast()) };

    // Shrinking from 4 pages back to 3 pages in order 2 hits warm and trims the 4th page.
    let mut shrink_map = resource_map(1, &[3 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(shrink_map.as_mut_ptr().cast()) });
    assert_eq!(shrink_map[3], base_addr);
    assert_eq!(FRAME[WARM_HITS].load(Relaxed), hits0 + 2);
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits0 + 1);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);

    // SAFETY: live map.
    unsafe { free_map(shrink_map.as_mut_ptr().cast()) };
    assert_eq!(state().as_ref().expect("open").counted, 0);
}

#[test]
fn kept_blocks_go_on_critical_headroom_and_for_room_and_at_the_end() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let arena = TestArena::open(4, 16 * PAGE as u64);
    let committed0 = COMMITTED.load(Relaxed);

    // Fragment all 4 pages with four 1-page warm entries.
    let mut four_ones = resource_map(4, &[PAGE as u64, PAGE as u64, PAGE as u64, PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(four_ones.as_mut_ptr().cast()) });
    // SAFETY: live map.
    unsafe { free_map(four_ones.as_mut_ptr().cast()) };
    assert_eq!(state().as_ref().expect("open").warm.bytes, 4 * PAGE as u64);

    // Allocating one 4-page block (order 2) stages warm reclaim and retries without refusal.
    let decommits_before_drain = FRAME[DECOMMITS].load(Relaxed);
    let refused_room0 = FRAME[REFUSED_ROOM].load(Relaxed);
    let mut whole = resource_map(1, &[4 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(whole.as_mut_ptr().cast()) });
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits_before_drain + 1, "four adjacent pages in one call");
    assert_eq!(FRAME[REFUSED_ROOM].load(Relaxed), refused_room0);
    assert_eq!(state().as_ref().expect("open").warm.bytes, 0);

    // Under critical headroom (< 3 GiB), free_map stages deferred decommit outside locks.
    TEST_HEADROOM.set_both(HEADROOM_CRITICAL - 1);
    let decommits_before_crit = FRAME[DECOMMITS].load(Relaxed);
    // SAFETY: live map.
    unsafe { free_map(whole.as_mut_ptr().cast()) };
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits_before_crit + 1);
    assert_eq!(COMMITTED.load(Relaxed), committed0);

    // Re-warm under healthy headroom, then verify Drop decommits cleanly before MEM_RELEASE.
    TEST_HEADROOM.set_both(8 << 30);
    let mut rewarm = resource_map(1, &[2 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(rewarm.as_mut_ptr().cast()) });
    // SAFETY: live map.
    unsafe { free_map(rewarm.as_mut_ptr().cast()) };
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 2 * PAGE as u64);

    drop(arena);
    assert_eq!(COMMITTED.load(Relaxed), committed0);
}

fn query_page_state(addr: usize) -> u32 {
    use windows_sys::Win32::System::Memory::{
        MEMORY_BASIC_INFORMATION, VirtualQuery,
    };
    let mut mbi = std::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::uninit();
    // SAFETY: `mbi` is writable for `size_of::<MEMORY_BASIC_INFORMATION>()`.
    let queried = unsafe {
        VirtualQuery(
            addr as *const _,
            mbi.as_mut_ptr(),
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    assert_ne!(queried, 0, "VirtualQuery failed");
    // SAFETY: initialized by `VirtualQuery`.
    unsafe { mbi.assume_init() }.State
}

#[test]
fn shrinking_reuse_rollback_absorbs_pending_tail_and_success_trims_outside_locks() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE};

    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open_with(false, 8, 16 * PAGE as u64);
    let committed0 = COMMITTED.load(Relaxed);

    let mut four = resource_map(1, &[4 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(four.as_mut_ptr().cast()) });
    let base_addr = four[3] as usize;
    // SAFETY: live map.
    unsafe { free_map(four.as_mut_ptr().cast()) };

    // Map fails on second chunk after chunk 0 shrinks 4->3; rollback must absorb the tail.
    let decommits0 = FRAME[DECOMMITS].load(Relaxed);
    let mut fail_after_shrink = resource_map(2, &[3 * PAGE as u64, 10 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(!unsafe { alloc_map(fail_after_shrink.as_mut_ptr().cast()) });
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits0);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 4 * PAGE as u64);
    assert_eq!(state().as_ref().expect("open").warm.bytes, 4 * PAGE as u64);

    // Successful shrinking reuse trims the 4th page outside locks before returning.
    let mut three = resource_map(1, &[3 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(three.as_mut_ptr().cast()) });
    assert_eq!(three[3] as usize, base_addr);
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits0 + 1);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);
    for p in 0..3 {
        assert_eq!(query_page_state(base_addr + p * PAGE), MEM_COMMIT);
    }
    assert_eq!(query_page_state(base_addr + 3 * PAGE), MEM_RESERVE);

    // SAFETY: live map.
    unsafe { free_map(three.as_mut_ptr().cast()) };
}

#[test]
fn kept_pool_grows_only_with_spare_commit_and_physical_memory() {
    const GB: u64 = 1 << 30;
    let warm_cap_for = |headroom| warm_cap_for(Some(32 * GB), headroom);
    // Without 8 GB to spare the caps stay the same, page file or not.
    for (commit, physical, cap) in [
        (40, 8, WARM_CAP_NORMAL), (40, 2, WARM_CAP_NORMAL), (8, 30, WARM_CAP_NORMAL), (5, 5, WARM_CAP_LOW),
        (5, 30, WARM_CAP_LOW), (2, 30, WARM_CAP_CRITICAL),
    ] {
        assert_eq!(warm_cap_for(Some((commit * GB, physical * GB))), cap, "{commit} {physical}");
    }
    assert_eq!(warm_cap_for(None), WARM_CAP_NORMAL);
    // A quarter of what both have to spare, whole pages, up to the most.
    assert_eq!(warm_cap_for(Some((40 * GB, 10 * GB))), GB);
    assert_eq!(warm_cap_for(Some((10 * GB, 40 * GB))), GB);
    assert_eq!(warm_cap_for(Some((10 * GB + 5, 40 * GB))) % PAGE as u64, 0);
    assert_eq!(warm_cap_for(Some((90 * GB, 80 * GB))), WARM_CAP_KEEP);
}

#[test]
fn hosts_up_to_16_gib_never_keep_more_however_much_is_free() {
    const GB: u64 = 1 << 30;
    let expanded = warm_cap_for(Some(16 * GB + 1), Some((40 * GB, 10 * GB)));
    assert_eq!(expanded, GB);
    for installed in [None, Some(0), Some(8 * GB), Some(16 * GB - 1), Some(16 * GB)] {
        for (commit, physical) in [(40, 16), (40, 10), (16, 12), (6, 6), (5, 5), (3, 10), (2, 16), (0, 0)] {
            let headroom = Some((commit * GB, physical * GB));
            let before = warm_cap_for_headroom(headroom, installed);
            assert!([WARM_CAP_NORMAL, WARM_CAP_LOW, WARM_CAP_CRITICAL].contains(&before));
            assert_eq!(warm_cap_for(installed, headroom), before, "{installed:?} {commit} {physical}");
        }
        assert_eq!(warm_cap_for(installed, None), WARM_CAP_NORMAL);
    }
    // Just over it the pool still needs the headroom.
    assert_eq!(warm_cap_for(Some(16 * GB + 1), Some((40 * GB, 8 * GB))), WARM_CAP_NORMAL);
    assert!(installed_memory().is_some_and(|bytes| bytes > 0));
}

#[test]
fn best_fit_prefers_the_shortest_cover_then_the_longest_prefix() {
    let mut pool = WarmPool::default();
    for (page, committed) in [(0, 8), (8, 6), (16, 5), (24, 6)] {
        pool.push(page, 3, committed);
    }
    let mut take = |needed| pool.pop_fitting(3, needed).map(|b| (b.page, b.committed));
    assert_eq!(take(6), Some((24, 6)), "the newest exact fit");
    assert_eq!(take(6), Some((8, 6)));
    assert_eq!(take(7), Some((0, 8)));
    assert_eq!(take(7), Some((16, 5)), "the least to commit");
    assert_eq!(take(5), None);
    assert_eq!(pool.bytes, 0);
    // An older exact fit past the scan is not looked for.
    pool.push(0, 3, 5);
    for i in 1..=FIT_SCAN as u32 {
        pool.push(8 * i, 3, 8);
    }
    assert_eq!(pool.pop_fitting(3, 5).map(|b| b.page), Some(8 * FIT_SCAN as u32));
}

#[test]
fn recycled_blocks_of_changing_length_make_no_system_calls_only_while_kept() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    const ROUNDS: u64 = 32;
    for (keep, calls) in [(true, 0), (false, ROUNDS)] {
        let arena = TestArena::open_with(keep, 4, 4 * PAGE as u64);
        let committed0 = COMMITTED.load(Relaxed);
        let mut four = single_virtual_map(4 * PAGE as u64);
        let mut three = single_virtual_map(3 * PAGE as u64);
        // SAFETY: single-chunk maps in the test arena, written while live.
        unsafe {
            assert!(alloc_map(four.as_mut_ptr()));
            free_map(four.as_mut_ptr());
            let before = [COMMITS, DECOMMITS].map(|i| FRAME[i].load(Relaxed));
            for _ in 0..ROUNDS {
                assert!(alloc_map(three.as_mut_ptr()));
                assert_eq!(map_dest(&three), arena.base);
                // The title pays for its chunk, kept tail or not.
                assert_eq!(TEST_USED.load(Relaxed), 3 * PAGE as u64);
                let pages = if keep { 4 } else { 3 };
                assert_eq!(COMMITTED.load(Relaxed), committed0 + pages * PAGE as u64);
                free_map(three.as_mut_ptr());
                assert!(alloc_map(four.as_mut_ptr()));
                assert_eq!(map_dest(&four), arena.base);
                std::ptr::write_bytes(arena.base as *mut u8, 0x5a, 4 * PAGE);
                free_map(four.as_mut_ptr());
            }
            let after = [COMMITS, DECOMMITS].map(|i| FRAME[i].load(Relaxed));
            assert_eq!([after[0] - before[0], after[1] - before[1]], [calls; 2], "keep {keep}");
        }
        assert_eq!(state().as_ref().unwrap().tail_bytes, 0);
        assert_eq!(TEST_USED.load(Relaxed), 0);
        drop(arena);
        assert_eq!(COMMITTED.load(Relaxed), committed0);
    }
}

#[test]
fn pressure_gives_back_kept_tails_and_blocks_but_never_the_live_prefix() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE};
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for sweep in [false, true] {
        let arena = TestArena::open(16, 16 * PAGE as u64);
        let committed0 = COMMITTED.load(Relaxed);
        let mut four = single_virtual_map(4 * PAGE as u64);
        let mut three = single_virtual_map(3 * PAGE as u64);
        let mut idle = single_virtual_map(2 * PAGE as u64);
        let mut slot = single_virtual_map(1);
        // SAFETY: single-chunk maps in the test arena.
        unsafe {
            assert!(alloc_map(four.as_mut_ptr()));
            free_map(four.as_mut_ptr());
            assert!(alloc_map(three.as_mut_ptr()));
            assert!(alloc_map(idle.as_mut_ptr()));
            free_map(idle.as_mut_ptr());
        }
        let tail = map_dest(&three) + 3 * PAGE;
        assert_eq!(query_page_state(tail), MEM_COMMIT);
        assert_eq!(COMMITTED.load(Relaxed), committed0 + 6 * PAGE as u64);
        TEST_HEADROOM.set_both(HEADROOM_CRITICAL - 1);
        let live = if sweep {
            // The once-a-second sweep under low memory.
            sweep_all();
            3
        } else {
            // The next hand-out, before anything is freed.
            assert!(unsafe { alloc_map(slot.as_mut_ptr()) });
            4
        };
        {
            let g = state();
            let st = g.as_ref().unwrap();
            assert_eq!((st.warm.bytes, st.tail_bytes, st.pending_decommits.len()), (0, 0, 0));
        }
        assert_eq!(query_page_state(tail), MEM_RESERVE);
        assert_eq!(query_page_state(map_dest(&idle)), MEM_RESERVE);
        for page in 0..3 {
            assert_eq!(query_page_state(map_dest(&three) + page * PAGE), MEM_COMMIT);
        }
        assert_eq!(COMMITTED.load(Relaxed), committed0 + live * PAGE as u64);
        // SAFETY: live maps of the test arena.
        unsafe {
            free_map(three.as_mut_ptr());
            if !sweep {
                free_map(slot.as_mut_ptr());
            }
            assert!(alloc_map(four.as_mut_ptr()));
            free_map(four.as_mut_ptr());
        }
        assert_eq!(COMMITTED.load(Relaxed), committed0);
        drop(arena);
    }
}

#[test]
fn a_tail_freed_during_its_pressure_trim_waits_for_it() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let arena = TestArena::open(4, 4 * PAGE as u64);
    let committed0 = COMMITTED.load(Relaxed);
    let mut four = single_virtual_map(4 * PAGE as u64);
    let mut three = single_virtual_map(3 * PAGE as u64);
    for fail in [false, true] {
        // SAFETY: single-chunk maps in the test arena.
        unsafe {
            assert!(alloc_map(four.as_mut_ptr()));
            free_map(four.as_mut_ptr());
            assert!(alloc_map(three.as_mut_ptr()));
            let batch = {
                let mut g = state();
                let st = g.as_mut().unwrap();
                assert_eq!(st.tail_bytes, PAGE as u64);
                st.trim_tails(0, usize::MAX);
                st.take_pending()
            };
            free_map(three.as_mut_ptr());
            assert!(!alloc_map(four.as_mut_ptr()), "the tail is still being given back");
            FAIL_DECOMMIT.store(fail, Relaxed);
            finish_decommits(batch);
            assert_eq!(COMMITTED.load(Relaxed), committed0 + if fail { 4 } else { 3 } * PAGE as u64);
            assert!(alloc_map(four.as_mut_ptr()));
            assert_eq!(map_dest(&four), arena.base);
            free_map(four.as_mut_ptr());
        }
    }
    drop(arena);
    assert_eq!(COMMITTED.load(Relaxed), committed0);
}

#[test]
fn kept_tails_stay_within_their_share_of_the_cap() {
    with_map_pool(64 * PAGE as u64, 64, |t, st| {
        st.warm_cap = 32 * PAGE as u64;
        let mut full: Vec<_> = (0..8).map(|_| resource_map(1, &[4 * PAGE as u64])).collect();
        // SAFETY: live single-chunk maps in an isolated pool.
        unsafe {
            for map in &mut full {
                assert!(handed(t, st, map.as_mut_ptr().cast()));
            }
            for map in &full {
                st.unblock(map[3] as usize, 4 * PAGE as u64, Kind::Cpu, "a test").unwrap();
                t.release_used(4 * PAGE as u64);
            }
            for _ in 0..8 {
                assert!(handed(t, st, resource_map(1, &[3 * PAGE as u64]).as_mut_ptr().cast()));
            }
        }
        // The share holds all eight tails, and none of them once it halves.
        assert_eq!(st.tail_bytes, 8 * PAGE as u64);
        assert!(st.pending_decommits.is_empty());
        st.enforce_cap(16 * PAGE as u64);
        assert_eq!(st.tail_bytes, 4 * PAGE as u64);
        assert_eq!(st.pending_decommits.len(), 4);
        assert!(st.pending_decommits.iter().all(|p| p.order.is_none() && p.committed == 1));
    });
}

#[test]
fn a_full_arena_gives_back_only_the_blocks_in_the_way() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    {
        let _arena = TestArena::open(8, 8 * PAGE as u64);
        let mut ones: Vec<_> = (0..8).map(|_| single_virtual_map(PAGE as u64)).collect();
        let mut two = single_virtual_map(2 * PAGE as u64);
        // SAFETY: single-chunk maps in the test arena.
        unsafe {
            for map in &mut ones {
                assert!(alloc_map(map.as_mut_ptr()));
            }
            // Page 0 stays live, so its neighbour cannot make room.
            for map in &mut ones[1..] {
                free_map(map.as_mut_ptr());
            }
            let refused = FRAME[REFUSED_ROOM].load(Relaxed);
            let decommits = FRAME[DECOMMITS].load(Relaxed);
            assert!(alloc_map(two.as_mut_ptr()));
            assert_eq!(FRAME[REFUSED_ROOM].load(Relaxed), refused);
            assert_eq!(FRAME[DECOMMITS].load(Relaxed) - decommits, 1);
            assert_eq!(state().as_ref().unwrap().warm.bytes, 5 * PAGE as u64);
            free_map(two.as_mut_ptr());
            free_map(ones[0].as_mut_ptr());
        }
    }
}

#[test]
fn room_is_made_around_live_blocks_and_beside_free_pages() {
    with_map_pool(64 * PAGE as u64, 16, |_, st| {
        // Window 0..4 holds a live page, 4..8 is warm with more committed,
        // 8..12 is warm and free, and 12..16 is free.
        let live = st.buddy.take(0).unwrap();
        assert_eq!(live, 0);
        st.buddy = Buddy { free: vec![BTreeSet::new(); MAX_ORDER + 1] };
        st.buddy.give(10, 1);
        st.buddy.give(12, 2);
        st.warm.push(2, 1, 2);
        st.warm.push(4, 2, 3);
        st.warm.push(8, 1, 1);
        assert!(st.reclaim_window(2));
        let pending: Vec<_> = st.pending_decommits.drain(..).map(|p| (p.page, p.order, p.committed)).collect();
        assert_eq!(pending, [(8, Some(1), 1)]);
        assert_eq!(st.warm.bytes, 5 * PAGE as u64);
        // Only a larger warm block covers this one.
        assert!(st.reclaim_window(1));
        assert_eq!(st.pending_decommits.len(), 1);
        // No window of eight pages is free of owners.
        st.warm = WarmPool::default();
        st.pending_decommits.clear();
        st.warm.push(2, 1, 2);
        assert!(!st.reclaim_window(3));
        assert!(st.pending_decommits.is_empty());
        st.warm = WarmPool::default();
    });
}

#[test]
fn adjacent_decommits_share_a_call_and_a_refused_run_is_retried_by_block() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for (fail, calls) in [(false, 2), (true, 4)] {
        let arena = TestArena::open(16, 16 * PAGE as u64);
        let committed0 = COMMITTED.load(Relaxed);
        let item = |page, order, committed| PendingDecommit { page, order, committed };
        // Two whole blocks with uncommitted ends, a tail beside them, and
        // one block apart.
        let mut items = [item(12, Some(1), 2), item(4, Some(2), 3), item(0, Some(2), 3), item(8, None, 1)];
        {
            let g = state();
            let st = g.as_ref().unwrap();
            for i in &items {
                assert!(st.commit(i.page, i.committed));
            }
        }
        let decommits = FRAME[DECOMMITS].load(Relaxed);
        FAIL_DECOMMIT.store(fail, Relaxed);
        decommit_items(arena.base, &mut items);
        assert!(items.iter().all(|i| i.committed == 0));
        assert_eq!(FRAME[DECOMMITS].load(Relaxed) - decommits, calls);
        assert_eq!(COMMITTED.load(Relaxed), committed0);
        for page in 0..16 {
            assert_eq!(query_page_state(arena.base + page * PAGE), windows_sys::Win32::System::Memory::MEM_RESERVE);
        }
    }
}

#[test]
fn churn_under_changing_headroom_never_overlaps_or_miscounts() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for tails_kept in [true, false] {
        let arena = TestArena::open_with(tails_kept, 64, 48 * PAGE as u64);
        let committed0 = COMMITTED.load(Relaxed);
        let mut live: Vec<([u8; 40], usize, u8)> = Vec::new();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for round in 0..4000u64 {
            match random(64) {
                0 => TEST_HEADROOM.set_both(HEADROOM_CRITICAL - 1),
                1 => sweep_all(),
                2 => FAIL_DECOMMIT.store(true, Relaxed),
                _ => TEST_HEADROOM.set_both(8 << 30),
            }
            if random(2) == 0 {
                let pages = 1 + random(9) as usize;
                let mut map = single_virtual_map((pages * PAGE) as u64);
                // SAFETY: a valid map; what it gets is this test's to write.
                unsafe {
                    if alloc_map(map.as_mut_ptr()) {
                        for page in 0..pages {
                            ((map_dest(&map) + page * PAGE) as *mut u8).write(round as u8);
                        }
                        live.push((map, pages, round as u8));
                    }
                }
            } else if !live.is_empty() {
                let (mut map, pages, tag) = live.swap_remove(random(live.len() as u64) as usize);
                // SAFETY: the map is live, so each page is committed and its own.
                unsafe {
                    for page in 0..pages {
                        assert_eq!(((map_dest(&map) + page * PAGE) as *const u8).read(), tag);
                    }
                    free_map(map.as_mut_ptr());
                }
            }
            let g = state();
            let st = g.as_ref().unwrap();
            let owned: u32 = st.blocks.values().map(|b| b.committed + b.tail).sum();
            let pending: u32 = st.pending_decommits.iter().map(|p| p.committed).sum();
            let tails: u32 = st.blocks.values().map(|b| b.tail).sum();
            assert_eq!(st.tail_bytes, u64::from(tails) * PAGE as u64);
            assert!(tails_kept || tails == 0);
            assert_eq!(
                COMMITTED.load(Relaxed) - committed0,
                u64::from(owned + pending) * PAGE as u64 + st.warm.bytes
            );
            assert_eq!(st.counted, TEST_USED.load(Relaxed));
        }
        for (mut map, ..) in live {
            // SAFETY: the remaining live maps.
            unsafe { free_map(map.as_mut_ptr()) };
        }
        FAIL_DECOMMIT.store(false, Relaxed);
        drop(arena);
        assert_eq!(COMMITTED.load(Relaxed), committed0);
    }
}

#[test]
fn storage_destination_stays_committed_and_unavailable_until_write_finishes() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE};
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let arena = TestArena::open(1, PAGE as u64);
    TEST_HEADROOM.set_both(0);
    let mut map = single_virtual_map(SLOT as u64);
    assert!(unsafe { alloc_map(map.as_mut_ptr()) });
    write_at(arena.base + SLOT - 1);
    unsafe { free_map(map.as_mut_ptr()) };
    sweep_all();
    assert!(!unsafe { alloc_map(map.as_mut_ptr()) });
    assert_eq!(query_page_state(arena.base), MEM_COMMIT);
    assert_eq!(TEST_USED.load(Relaxed), 0);
    write_ends();
    assert!(unsafe { alloc_map(map.as_mut_ptr()) });
    assert_eq!(map_dest(&map), arena.base);
    unsafe { free_map(map.as_mut_ptr()) };
    assert_eq!(query_page_state(arena.base), MEM_RESERVE);
}

#[test]
fn failed_decommits_keep_whole_blocks_and_shrinking_tails_until_retry() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE};
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let arena = TestArena::open_with(false, 4, 4 * PAGE as u64);
    let committed0 = COMMITTED.load(Relaxed);
    let mut four = single_virtual_map(4 * PAGE as u64);
    assert!(unsafe { alloc_map(four.as_mut_ptr()) });
    unsafe { free_map(four.as_mut_ptr()) };
    let mut three = single_virtual_map(3 * PAGE as u64);
    FAIL_DECOMMIT.store(true, Relaxed);
    assert!(unsafe { alloc_map(three.as_mut_ptr()) });
    let tail = arena.base + 3 * PAGE;
    assert_eq!(query_page_state(tail), MEM_COMMIT);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 4 * PAGE as u64);
    sweep_all();
    assert_eq!(query_page_state(tail), MEM_RESERVE);
    assert_eq!(query_page_state(arena.base), MEM_COMMIT);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);

    TEST_HEADROOM.set_both(0);
    FAIL_DECOMMIT.store(true, Relaxed);
    unsafe { free_map(three.as_mut_ptr()) };
    assert_eq!(query_page_state(arena.base), MEM_COMMIT);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 3 * PAGE as u64);
    assert!(state().as_ref().unwrap().buddy.free.iter().all(BTreeSet::is_empty));
    assert!(unsafe { alloc_map(four.as_mut_ptr()) });
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 4 * PAGE as u64);
    unsafe { free_map(four.as_mut_ptr()) };
    assert_eq!(COMMITTED.load(Relaxed), committed0);
}

#[test]
fn a_free_during_a_tail_retry_cannot_race_growing_reuse() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let arena = TestArena::open_with(false, 4, 4 * PAGE as u64);
    let committed0 = COMMITTED.load(Relaxed);
    let mut four = single_virtual_map(4 * PAGE as u64);
    let mut three = single_virtual_map(3 * PAGE as u64);
    for fail_retry in [false, true] {
        assert!(unsafe { alloc_map(four.as_mut_ptr()) });
        unsafe { free_map(four.as_mut_ptr()) };
        FAIL_DECOMMIT.store(true, Relaxed);
        assert!(unsafe { alloc_map(three.as_mut_ptr()) });
        // Pause the retry after releasing STATE, before VirtualFree.
        let retry = state().as_mut().unwrap().take_pending().unwrap();
        unsafe { free_map(three.as_mut_ptr()) };
        assert!(!unsafe { alloc_map(four.as_mut_ptr()) });
        FAIL_DECOMMIT.store(fail_retry, Relaxed);
        finish_decommits(Some(retry));
        let pages = if fail_retry { 4 } else { 3 };
        assert_eq!(COMMITTED.load(Relaxed), committed0 + pages * PAGE as u64);
        assert!(unsafe { alloc_map(four.as_mut_ptr()) });
        assert_eq!(map_dest(&four), arena.base);
        assert_eq!(COMMITTED.load(Relaxed), committed0 + 4 * PAGE as u64);
        unsafe { free_map(four.as_mut_ptr()) };
        sweep_all();
        assert_eq!(COMMITTED.load(Relaxed), committed0);
    }
}

#[test]
fn tail_retry_return_evicts_from_an_already_full_warm_pool() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open_with(false, 8, 8 * PAGE as u64);
    let committed0 = COMMITTED.load(Relaxed);
    let cap = 4 * PAGE as u64;
    for fail_retry in [false, true] {
        let mut other = single_virtual_map(cap);
        let mut four = single_virtual_map(cap);
        let mut three = single_virtual_map(3 * PAGE as u64);
        assert!(unsafe { alloc_map(other.as_mut_ptr()) });
        assert!(unsafe { alloc_map(four.as_mut_ptr()) });
        unsafe { free_map(four.as_mut_ptr()) };
        FAIL_DECOMMIT.store(true, Relaxed);
        assert!(unsafe { alloc_map(three.as_mut_ptr()) });
        let retry = state().as_mut().unwrap().take_pending().unwrap();
        unsafe {
            free_map(three.as_mut_ptr());
            free_map(other.as_mut_ptr());
        }
        // Model a cap of one block without committing a production-size pool.
        state().as_mut().unwrap().warm_cap = cap;
        FAIL_DECOMMIT.store(fail_retry, Relaxed);
        finish_decommits(Some(retry));
        {
            let g = state();
            let st = g.as_ref().unwrap();
            assert_eq!(st.warm.bytes, if fail_retry { cap } else { 3 * PAGE as u64 });
            assert_eq!(st.pending_decommits.len(), 1);
            let evicted = &st.pending_decommits[0];
            assert_eq!(st.address(evicted.page), map_dest(&other));
            assert_eq!((evicted.order, evicted.committed), (Some(2), 4));
        }
        sweep_all();
        assert_eq!(COMMITTED.load(Relaxed), committed0);
    }
}

#[test]
fn critical_headroom_with_completed_resting_block_preserves_matching_warm_block() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open(8, 16 * PAGE as u64);
    let committed0 = COMMITTED.load(Relaxed);

    // Warm one matching 2-page block and commit a separate 1-page block to rest in `resting`.
    let mut setup = resource_map(2, &[2 * PAGE as u64, PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(setup.as_mut_ptr().cast()) });
    let warm_addr = setup[3] as usize;
    // Hold an interior destination of the second block across free.
    write_at(setup[6] as usize + SLOT);
    unsafe { free_map(setup.as_mut_ptr().cast()) };
    {
        let g = state();
        let st = g.as_ref().unwrap();
        assert_eq!(st.resting.len(), 1);
        assert_eq!(st.warm.bytes, 2 * PAGE as u64);
    }
    write_ends();
    TEST_HEADROOM.set_both(HEADROOM_CRITICAL - 1);
    let hits0 = FRAME[WARM_HITS].load(Relaxed);
    let commits0 = FRAME[COMMITS].load(Relaxed);
    let decommits0 = FRAME[DECOMMITS].load(Relaxed);
    let mut req = resource_map(1, &[2 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(req.as_mut_ptr().cast()) });
    assert_eq!(req[3] as usize, warm_addr);
    assert_eq!(FRAME[WARM_HITS].load(Relaxed), hits0 + 1);
    assert_eq!(FRAME[COMMITS].load(Relaxed), commits0);
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits0 + 1);
    assert_eq!(state().as_ref().expect("open").warm.bytes, 0);
    assert_eq!(COMMITTED.load(Relaxed), committed0 + 2 * PAGE as u64);

    // SAFETY: live map.
    unsafe { free_map(req.as_mut_ptr().cast()) };
}

#[test]
fn warm_reuse_by_earlier_chunk_reclaims_for_buddy_coalescing_without_refusal() {
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let arena = TestArena::open(4, 16 * PAGE as u64);

    // Allocate four 1-page blocks cleanly at pages 0, 1, 2, 3.
    let mut p0 = resource_map(1, &[PAGE as u64]);
    let mut p1 = resource_map(1, &[PAGE as u64]);
    let mut p2 = resource_map(1, &[PAGE as u64]);
    let mut p3 = resource_map(1, &[PAGE as u64]);
    // SAFETY: valid test maps.
    assert!(unsafe { alloc_map(p0.as_mut_ptr().cast()) });
    assert!(unsafe { alloc_map(p1.as_mut_ptr().cast()) });
    assert!(unsafe { alloc_map(p2.as_mut_ptr().cast()) });
    assert!(unsafe { alloc_map(p3.as_mut_ptr().cast()) });

    // Free pages 0 and 3 under critical headroom so buddy owns them; keep page 1 live.
    TEST_HEADROOM.set_both(HEADROOM_CRITICAL - 1);
    // SAFETY: live maps.
    unsafe {
        free_map(p0.as_mut_ptr().cast());
        free_map(p3.as_mut_ptr().cast());
    }
    // Free page 2 under healthy headroom so only page 2 sits warm.
    TEST_HEADROOM.set_both(8 << 30);
    // SAFETY: live map.
    unsafe { free_map(p2.as_mut_ptr().cast()) };
    assert_eq!(state().as_ref().expect("open").warm.bytes, PAGE as u64);

    // Request [1, 2]: chunk 0 consumes warm page 2, blocking [2, 3] coalescing unless rolled
    // back, drained, and retried with zero refusal counter bumps.
    let decommits0 = FRAME[DECOMMITS].load(Relaxed);
    let refused_room0 = FRAME[REFUSED_ROOM].load(Relaxed);
    let refused_maps0 = FRAME[REFUSED_MAPS].load(Relaxed);

    let mut req = resource_map(2, &[PAGE as u64, 2 * PAGE as u64]);
    // SAFETY: valid test map.
    assert!(unsafe { alloc_map(req.as_mut_ptr().cast()) });
    assert_eq!(req[3] as usize, arena.base);
    let pair_addr = req[6] as usize;
    assert_eq!(pair_addr, arena.base + 2 * PAGE);
    assert_eq!(FRAME[DECOMMITS].load(Relaxed), decommits0 + 1);
    assert_eq!(FRAME[REFUSED_ROOM].load(Relaxed), refused_room0);
    assert_eq!(FRAME[REFUSED_MAPS].load(Relaxed), refused_maps0);

    // SAFETY: live maps.
    unsafe {
        free_map(req.as_mut_ptr().cast());
        free_map(p1.as_mut_ptr().cast());
    }
}

#[test]
fn reclaim_is_bounded_and_only_decommits_returned_pages() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE};
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _arena = TestArena::open(32, 32 * PAGE as u64);
    let mut pinned = single_virtual_map(PAGE as u64);
    let mut returned = resource_map(20, &[PAGE as u64; 20]);
    assert!(unsafe { alloc_map(pinned.as_mut_ptr()) });
    assert!(unsafe { alloc_map(returned.as_mut_ptr().cast()) });
    unsafe { free_map(returned.as_mut_ptr().cast()) };
    sweep_all();
    assert_eq!(state().as_ref().unwrap().warm.bytes, 4 * PAGE as u64);
    sweep_all();
    assert_eq!(state().as_ref().unwrap().warm.bytes, 0);
    for i in 0..20 {
        assert_eq!(query_page_state(returned[3 + 3 * i] as usize), MEM_RESERVE);
    }
    assert_eq!(query_page_state(map_dest(&pinned)), MEM_COMMIT);
    unsafe { free_map(pinned.as_mut_ptr()) };
}

/// The place fills a lowered budget and leaves nothing: a load that is refused for seconds gets in all the same, and
/// the budget goes back as the memory does.
#[test]
fn a_load_refused_for_seconds_is_let_in_and_the_budget_comes_back_down() {
    use super::super::waited::tests::{have_waited_long, start_over, waiting};
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let page = PAGE as u64;
    let arena = TestArena::open(64, 8 * page);
    start_over(8 * page, 14 * page);
    let budget = || TEST_BUDGET.load(Relaxed) / page;
    let map = |pages: u64| single_virtual_map(pages * page);
    let (mut world, mut gun, mut wall) = (map(8), map(2), map(4));
    // SAFETY: single-chunk maps in the test arena.
    unsafe {
        assert!(alloc_map(world.as_mut_ptr()));
        // Refused, and again: it has not waited long.
        assert!(!alloc_map(gun.as_mut_ptr()) && !alloc_map(gun.as_mut_ptr()));
        assert_eq!((budget(), waiting(), TEST_STARVED.load(Relaxed)), (8, 1, 1));
        have_waited_long();
        assert!(alloc_map(gun.as_mut_ptr()), "the story goes on");
        assert_eq!((TEST_USED.load(Relaxed) / page, budget(), waiting()), (10, 12, 0));
        // One that would take the pool past the title's own budget stays out, however long it waits.
        assert!(!alloc_map(wall.as_mut_ptr()));
        have_waited_long();
        assert!(!alloc_map(wall.as_mut_ptr()));
        assert_eq!((TEST_USED.load(Relaxed) / page, budget(), waiting()), (10, 12, 1));
        // The place goes, and with it the raise.
        free_map(world.as_mut_ptr());
        change::frame_begins();
        assert_eq!(budget(), 8);
        assert!(alloc_map(wall.as_mut_ptr()), "there is room now");
        assert_eq!(waiting(), 0);
        free_map(wall.as_mut_ptr());
        free_map(gun.as_mut_ptr());
    }
    start_over(0, 0);
    drop(arena);
}

/// Small chunks of the processor's and of the card's never share a page, which the title's estimate does not count: at
/// the budget's edge such a load fits the estimate and is refused its second page. It waits as any other.
#[test]
fn a_load_refused_its_last_small_page_for_seconds_gets_it() {
    use super::super::waited::tests::{have_waited_long, start_over, waiting};
    let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let page = PAGE as u64;
    let arena = TestArena::open(64, 4 * page);
    start_over(4 * page, 16 * page);
    let mut world = single_virtual_map(3 * page);
    let mut small = resource_map(1, &[4096, 4096]);
    // SAFETY: maps in the test arena.
    unsafe {
        assert!(alloc_map(world.as_mut_ptr()));
        assert!(!alloc_map(small.as_mut_ptr().cast()));
        assert_eq!((TEST_USED.load(Relaxed), waiting()), (3 * page, 1));
        have_waited_long();
        // The ask that finds it has waited long raises the budget; the next, a moment later, is served.
        assert!(!alloc_map(small.as_mut_ptr().cast()));
        assert!(alloc_map(small.as_mut_ptr().cast()));
        assert_eq!((TEST_USED.load(Relaxed), waiting()), (5 * page, 0));
        free_map(small.as_mut_ptr().cast());
        free_map(world.as_mut_ptr());
    }
    start_over(0, 0);
    change::frame_begins();
    drop(arena);
}
