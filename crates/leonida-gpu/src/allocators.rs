//! The host's command allocators, shared by the lists a thread records one
//! after another in a frame.
//!
//! D3D12's rules: an allocator backs any number of lists, but only one of
//! them may be recording at a time; it may be reset only once the card
//! runs no list recorded from it; a list may be reset onto any allocator of
//! its type once it is closed, its earlier submission still running or
//! not. Its memory grows with what is recorded and is reused, not given
//! back, at its reset.
//!
//! So an allocator is taken by a thread for the frame (`crate::queue`'s
//! presents) it is taken in, and every list that thread opens in that frame
//! records from it while no other list is recording from it (a second list
//! the thread has open at the same time takes a second allocator). Each
//! list opened on it holds a [`Lease`] until its recording is done with:
//! the list is opened again (its submission has finished by then), given
//! back once its flight has landed, or dropped. When the frame has moved on
//! and every lease is back, the allocator is reset and returned to the
//! thread that created it (or dropped if that thread has ended). Keeping
//! reset allocators affine to their thread prevents a thread that records
//! dozens of lists a frame from rotating its allocators into lighter
//! threads' pools and inflating every pool's command-buffer high-water
//! mark. The lists the card may still run hold their
//! leases, and only those: that is what keeps an allocator from being reset
//! under them, whichever thread recorded, submitted or landed them.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Weak};

use windows::Win32::Graphics::Direct3D12::*;

/// The kinds of allocator: for direct lists (both host queues run them,
/// `crate::queues::COMPUTE_TYPE`) and for the copy queue's.
pub(crate) const DIRECT: usize = 0;
pub(crate) const COPY: usize = 1;
const KINDS: [D3D12_COMMAND_LIST_TYPE; 2] = [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COPY];

/// One thread's reset-and-free allocators, by kind (LIFO for hot reuse),
/// counted in `free_count` while they are in it.
struct Home<T> {
    by_kind: Mutex<[Vec<T>; 2]>,
    free_count: &'static AtomicUsize,
}

impl<T> Home<T> {
    const fn new(free_count: &'static AtomicUsize) -> Self {
        Self { by_kind: Mutex::new([Vec::new(), Vec::new()]), free_count }
    }

    fn push(&self, kind: usize, item: T) {
        self.by_kind.lock().unwrap_or_else(|e| e.into_inner())[kind].push(item);
        self.free_count.fetch_add(1, Relaxed);
    }

    fn pop(&self, kind: usize) -> Option<T> {
        let item = self.by_kind.lock().unwrap_or_else(|e| e.into_inner())[kind].pop();
        if item.is_some() {
            self.free_count.fetch_sub(1, Relaxed);
        }
        item
    }

    fn drain_all(&self) -> Vec<T> {
        let mut by_kind = self.by_kind.lock().unwrap_or_else(|e| e.into_inner());
        let mut drained = Vec::with_capacity(by_kind[DIRECT].len() + by_kind[COPY].len());
        for q in &mut *by_kind {
            self.free_count.fetch_sub(q.len(), Relaxed);
            drained.append(q);
        }
        drained
    }
}

/// A pool dropped with allocators in it no longer holds them: they leave
/// the count. (A `free` on another thread can push into a thread's pool
/// after that thread drained it on exit, holding the last reference.)
impl<T> Drop for Home<T> {
    fn drop(&mut self) {
        let by_kind = self.by_kind.get_mut().unwrap_or_else(|e| e.into_inner());
        self.free_count.fetch_sub(by_kind.iter().map(Vec::len).sum(), Relaxed);
    }
}

/// The pool a reset allocator goes back to.
enum Pool<T: 'static> {
    /// The pool of the thread that made it.
    Thread(Arc<Home<T>>),
    /// The pool every thread shares (`LEONIDA_OPT_ALLOCATOR_AFFINITY=0`).
    Shared(&'static Home<T>),
}

impl<T: 'static> std::ops::Deref for Pool<T> {
    type Target = Home<T>;
    fn deref(&self) -> &Home<T> {
        match self {
            Pool::Thread(home) => home,
            Pool::Shared(home) => home,
        }
    }
}

/// Where an allocator made with `home` goes when it is reset: that
/// thread's pool while the thread lives, none (it is dropped) once it has
/// ended, `shared` with the switch off.
fn free_pool<T: 'static>(affine: bool, home: &Weak<Home<T>>, shared: &'static Home<T>) -> Option<Pool<T>> {
    if affine { home.upgrade().map(Pool::Thread) } else { Some(Pool::Shared(shared)) }
}

/// Where a thread with the pool `home` (none for a thread that is ending)
/// takes a reset allocator from: its own pool, `shared` with the switch off.
fn take_pool<'a, T>(affine: bool, home: Option<&'a Arc<Home<T>>>, shared: &'a Home<T>) -> Option<&'a Home<T>> {
    if affine { home.map(|h| &**h) } else { Some(shared) }
}

/// Reset allocators currently held across all threads' [`Home`] pools.
static FREE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// The one pool every thread shares with `LEONIDA_OPT_ALLOCATOR_AFFINITY=0`,
/// as before allocators were kept by thread.
static SHARED: Home<Arc<Pooled>> = Home::new(&FREE_COUNT);

/// One allocator and what it is used for.
struct Pooled {
    allocator: ID3D12CommandAllocator,
    kind: usize,
    home: Weak<Home<Arc<Pooled>>>,
    state: Mutex<State>,
}

// SAFETY: D3D12 allocators may be used from any thread; every use of this
// one (a list opened on it, its reset) is claimed under `state` first, so
// two threads never use it at once.
unsafe impl Send for Pooled {}
// SAFETY: as above.
unsafe impl Sync for Pooled {}

#[derive(Default)]
struct State {
    /// Leases out: lists recorded from it since its reset whose recording
    /// is not done with.
    leases: u32,
    /// One of those lists is recording.
    recording: bool,
    /// In a thread's allocators for the frame ([`Taken`]): lists may still
    /// be opened on it.
    taken: bool,
    /// The last frame a list was opened on it, for the counts.
    frame: u64,
}

impl Drop for Pooled {
    fn drop(&mut self) {
        COUNTS[ALIVE].fetch_sub(1, Relaxed);
    }
}

/// What a list holds of the allocator it was opened on, until its recording
/// is done with: dropped, it gives the allocator back.
pub(crate) struct Lease {
    pooled: Arc<Pooled>,
    /// The list is recording (opened and not closed yet).
    recording: AtomicBool,
}

impl Lease {
    /// The list was closed: the allocator may take another list.
    pub(crate) fn closed(&self) {
        if self.recording.swap(false, Relaxed) {
            lock(&self.pooled).recording = false;
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = lock(&self.pooled);
        if *self.recording.get_mut() {
            state.recording = false;
        }
        state.leases -= 1;
        if state.leases == 0 && !state.taken {
            drop(state);
            free(self.pooled.clone());
        }
    }
}

fn lock(pooled: &Pooled) -> std::sync::MutexGuard<'_, State> {
    pooled.state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Resets an allocator no lease and no thread holds and returns it to its
/// owning thread's [`Home`] pool, or drops it if that thread has ended.
/// (Nothing else can reach it: no thread takes it, no list is on it.)
fn free(pooled: Arc<Pooled>) {
    let Some(pool) = free_pool(crate::perf_flags::opt_allocator_affinity(), &pooled.home, &SHARED) else {
        return;
    };
    // SAFETY: every list recorded from it since its reset gave its lease
    // back: none is recording, and none the card may still run.
    if let Err(e) = unsafe { pooled.allocator.Reset() } {
        crate::host::fail(format_args!("a command allocator did not reset ({e})"));
    }
    COUNTS[RESET].fetch_add(1, Relaxed);
    pool.push(pooled.kind, pooled);
}

/// A thread's allocators for the frame, by kind, and its affine free pool.
struct Taken {
    frame: u64,
    by_kind: [Vec<Arc<Pooled>>; 2],
    home: Option<Arc<Home<Arc<Pooled>>>>,
}

fn drain_preserving_capacity<T>(items: &mut Vec<T>, mut consume: impl FnMut(T)) {
    for item in items.drain(..) {
        consume(item);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    use super::{COPY, DIRECT, Home, Pool, drain_preserving_capacity, free_pool, take_pool};

    #[test]
    fn draining_allocators_keeps_the_per_kind_vector_allocation() {
        let mut allocators = Vec::with_capacity(8);
        allocators.extend([1, 2, 3]);
        let allocation = allocators.as_ptr();
        let capacity = allocators.capacity();
        let mut released = Vec::new();

        drain_preserving_capacity(&mut allocators, |allocator| released.push(allocator));

        assert_eq!(released, [1, 2, 3]);
        assert!(allocators.is_empty());
        assert_eq!(allocators.as_ptr(), allocation);
        assert_eq!(allocators.capacity(), capacity);
    }

    #[test]
    fn home_keeps_allocators_affine_per_thread_and_tracks_free_count() {
        static FREE: AtomicUsize = AtomicUsize::new(0);
        let heavy = Arc::new(Home::new(&FREE));
        let light = Arc::new(Home::new(&FREE));

        heavy.push(DIRECT, "heavy-1");
        heavy.push(DIRECT, "heavy-2");
        light.push(DIRECT, "light-1");
        light.push(COPY, "light-copy");
        assert_eq!(FREE.load(Relaxed), 4);

        assert_eq!(light.pop(DIRECT), Some("light-1"));
        assert_eq!(light.pop(DIRECT), None);
        assert_eq!(heavy.pop(DIRECT), Some("heavy-2"));
        assert_eq!(heavy.pop(DIRECT), Some("heavy-1"));
        assert_eq!(light.pop(COPY), Some("light-copy"));
        assert_eq!(FREE.load(Relaxed), 0);
    }

    #[test]
    fn a_shared_pool_hands_any_thread_what_another_returned() {
        // LEONIDA_OPT_ALLOCATOR_AFFINITY=0: one pool for every thread, as
        // before; a const pool like `SHARED`.
        static FREE: AtomicUsize = AtomicUsize::new(0);
        static POOL: Home<&str> = Home::new(&FREE);
        std::thread::spawn(|| POOL.push(DIRECT, "from-heavy")).join().unwrap();
        assert_eq!(FREE.load(Relaxed), 1);
        assert_eq!(POOL.pop(DIRECT), Some("from-heavy"));
        assert_eq!(FREE.load(Relaxed), 0);
    }

    #[test]
    fn dropping_home_drains_buffered_items_and_invalidates_weak_return() {
        static FREE: AtomicUsize = AtomicUsize::new(0);
        let home = Arc::new(Home::new(&FREE));
        let weak = Arc::downgrade(&home);

        home.push(DIRECT, 10u32);
        home.push(COPY, 20u32);
        assert_eq!(FREE.load(Relaxed), 2);

        let drained = home.drain_all();
        assert_eq!(drained, [10, 20]);
        assert_eq!(FREE.load(Relaxed), 0);

        drop(home);
        assert!(weak.upgrade().is_none());
    }

    /// A pool dropped with allocators still in it (a `free` from another
    /// thread pushed one after the owner drained its pool on exit) takes
    /// them out of the count: it does not drift up.
    #[test]
    fn a_pool_dropped_with_allocators_in_it_leaves_the_count_right() {
        static FREE: AtomicUsize = AtomicUsize::new(0);
        let owner = Arc::new(Home::new(&FREE));
        let weak = Arc::downgrade(&owner);
        // Another thread's `free` holds the pool while the owner ends.
        let late = weak.upgrade().expect("the owner is alive");
        drop(owner.drain_all());
        drop(owner);
        late.push(DIRECT, 1u32);
        late.push(COPY, 2u32);
        assert_eq!(FREE.load(Relaxed), 2);
        drop(late);
        assert!(weak.upgrade().is_none());
        assert_eq!(FREE.load(Relaxed), 0, "allocators dropped with their pool are not free");
    }

    /// Where a reset allocator goes: its thread's pool while that thread
    /// lives; nowhere (dropped) once it ended; the shared pool with the
    /// switch at 0, whatever its thread. And where one is taken from: the
    /// thread's own pool, or the shared one with the switch at 0.
    #[test]
    fn free_and_take_go_to_the_right_pool() {
        static FREE: AtomicUsize = AtomicUsize::new(0);
        static SHARED: Home<u32> = Home::new(&FREE);
        let home = Arc::new(Home::new(&FREE));
        let weak = Arc::downgrade(&home);

        // Home alive: to it, and taken back from it.
        match free_pool(true, &weak, &SHARED) {
            Some(Pool::Thread(pool)) => {
                assert!(Arc::ptr_eq(&pool, &home));
                pool.push(DIRECT, 7);
            }
            _ => panic!("an allocator of a live thread goes to its pool"),
        }
        let from = take_pool(true, Some(&home), &SHARED).expect("its own pool");
        assert!(std::ptr::eq(from, &*home));
        assert_eq!(from.pop(DIRECT), Some(7));
        // A thread that is ending (no pool) takes none: it makes one.
        assert!(take_pool(true, None, &SHARED).is_none());

        // Switch at 0: the shared pool, both ways, even for a live thread.
        match free_pool(false, &weak, &SHARED) {
            Some(Pool::Shared(pool)) => pool.push(COPY, 8),
            _ => panic!("with the switch at 0 every allocator goes to the shared pool"),
        }
        assert!(std::ptr::eq(take_pool(false, Some(&home), &SHARED).unwrap(), &SHARED));
        assert!(std::ptr::eq(take_pool(false, None, &SHARED).unwrap(), &SHARED));
        assert_eq!(SHARED.pop(COPY), Some(8));

        // Home dead: dropped.
        drop(home);
        assert!(free_pool(true, &weak, &SHARED).is_none());
        assert_eq!(FREE.load(Relaxed), 0);
    }
}

impl Taken {
    /// The frame moved on (or the thread ends): its allocators take no
    /// more lists, and those with no lease out are reset.
    fn let_go(&mut self) {
        for kind in &mut self.by_kind {
            drain_preserving_capacity(kind, |pooled| {
                let mut state = lock(&pooled);
                state.taken = false;
                if state.leases == 0 {
                    drop(state);
                    free(pooled);
                }
            });
        }
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.let_go();
        if let Some(home) = self.home.take() {
            drop(home.drain_all());
        }
    }
}

thread_local! {
    static TAKEN: RefCell<Taken> = const {
        RefCell::new(Taken { frame: 0, by_kind: [Vec::new(), Vec::new()], home: None })
    };
}

/// Opens a list on an allocator of `kind` of this thread's (`with` resets a
/// list onto it, or makes one on it): the lease it holds, and what `with`
/// gave.
fn open_with<T>(
    kind: usize,
    with: impl FnOnce(&ID3D12CommandAllocator) -> windows::core::Result<T>,
) -> windows::core::Result<(Lease, T)> {
    let frame = crate::queue::presented();
    let pooled = TAKEN
        .try_with(|taken| -> windows::core::Result<Arc<Pooled>> {
            let mut taken = taken.borrow_mut();
            if taken.frame != frame {
                taken.let_go();
                taken.frame = frame;
            }
            let found = taken.by_kind[kind].iter().find(|p| claim(p, frame)).cloned();
            match found {
                Some(p) => Ok(p),
                None => {
                    let home = taken.home.get_or_insert_with(|| Arc::new(Home::new(&FREE_COUNT))).clone();
                    let p = take(kind, true, Some(&home))?;
                    claim(&p, frame);
                    taken.by_kind[kind].push(p.clone());
                    Ok(p)
                }
            }
        })
        .unwrap_or_else(|_| {
            // The thread is ending: one allocator for this list alone.
            let p = take(kind, false, None)?;
            claim(&p, frame);
            Ok(p)
        })?;
    let lease = Lease { pooled, recording: AtomicBool::new(true) };
    COUNTS[LISTS].fetch_add(1, Relaxed);
    let made = with(&lease.pooled.allocator)?;
    Ok((lease, made))
}

/// Claims `pooled` for a list to record on, if none is recording on it.
fn claim(pooled: &Pooled, frame: u64) -> bool {
    let mut state = lock(pooled);
    if state.recording {
        return false;
    }
    state.recording = true;
    state.leases += 1;
    if state.frame != frame {
        state.frame = frame;
        COUNTS[USED].fetch_add(1, Relaxed);
    }
    true
}

/// A reset allocator of `kind`, kept in this thread's [`Home`] pool (the
/// shared one with the switch off) or made, taken by a thread (`taken`) or
/// by one list alone.
fn take(kind: usize, taken: bool, home: Option<&Arc<Home<Arc<Pooled>>>>) -> windows::core::Result<Arc<Pooled>> {
    let kept = take_pool(crate::perf_flags::opt_allocator_affinity(), home, &SHARED).and_then(|pool| pool.pop(kind));
    let pooled = match kept {
        Some(p) => p,
        None => {
            let Some(host) = crate::host::host() else {
                return Err(windows::core::Error::empty());
            };
            crate::made::at(if kind == COPY { "copy command allocator" } else { "command allocator" }, 0);
            // SAFETY: plain object creation.
            let allocator: ID3D12CommandAllocator = unsafe { host.device.CreateCommandAllocator(KINDS[kind]) }?;
            COUNTS[ALIVE].fetch_add(1, Relaxed);
            Arc::new(Pooled {
                allocator,
                kind,
                home: home.map(Arc::downgrade).unwrap_or_default(),
                state: Mutex::default(),
            })
        }
    };
    lock(&pooled).taken = taken;
    Ok(pooled)
}

/// Opens the closed list `list`, of `kind`, for recording on one of this
/// thread's allocators: the lease it holds until its recording is done
/// with. The list's earlier submission need not have finished.
pub(crate) fn open(kind: usize, list: &ID3D12GraphicsCommandList) -> windows::core::Result<Lease> {
    // SAFETY: a closed list of ours, onto an allocator of its type no other
    // list is recording on.
    open_with(kind, |allocator| unsafe { list.Reset(allocator, None) }).map(|(lease, ())| lease)
}

/// A new list of `kind`, open for recording on one of this thread's
/// allocators, and its lease.
pub(crate) fn create(kind: usize, device: &ID3D12Device) -> windows::core::Result<(Lease, ID3D12GraphicsCommandList)> {
    // SAFETY: plain object creation, on an allocator of its type no other
    // list is recording on.
    open_with(kind, |allocator| unsafe { device.CreateCommandList(0, KINDS[kind], allocator, None) })
}

/// A new list of `kind`, closed, on no allocator ([`open`] opens it).
pub(crate) fn closed_list(kind: usize, device: &ID3D12Device) -> windows::core::Result<ID3D12GraphicsCommandList> {
    use windows::core::Interface;
    // SAFETY: plain object creation.
    unsafe { device.cast::<ID3D12Device4>()?.CreateCommandList1(0, KINDS[kind], D3D12_COMMAND_LIST_FLAG_NONE) }
}

const USED: usize = 0;
const RESET: usize = 1;
const LISTS: usize = 2;
const SKIPPED: usize = 3;
const ALIVE: usize = 4;
/// Since the last report: allocators a list was opened on in a frame
/// (counted once a frame each), allocator resets, lists opened on them,
/// host lists a submission did not send as they held nothing
/// ([`skipped`]); and allocators alive.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// A submission did not send a host list: it was given back with nothing
/// recorded since (a title list submitted again with no reset).
pub(crate) fn skipped() {
    COUNTS[SKIPPED].fetch_add(1, Relaxed);
}

/// Since the last report (diagnostics): untouched host lists skipped without
/// submission (`crate::host::HostList::untouched`: no draw, dispatch, copy,
/// clear, texture state, barrier, or bottom-of-pipe write).
#[cfg(feature = "diagnostics")]
static UNTOUCHED: AtomicU64 = AtomicU64::new(0);

/// An untouched host list with no work was skipped without submission (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn skipped_untouched() {
    UNTOUCHED.fetch_add(1, Relaxed);
}

/// The report's line, per frame (every build, beside the host objects
/// made).
pub(crate) fn log(frames: f64) {
    let [used, reset, lists, skipped] = [USED, RESET, LISTS, SKIPPED].map(|i| COUNTS[i].swap(0, Relaxed));
    let free = FREE_COUNT.load(Relaxed);
    #[cfg(feature = "diagnostics")]
    let untouched = format!(
        "; host lists skipped as untouched (no work or barriers) {:.1}",
        UNTOUCHED.swap(0, Relaxed) as f64 / frames
    );
    #[cfg(not(feature = "diagnostics"))]
    let untouched = "";
    tracing::debug!(
        "command allocators a frame: {:.1} recorded into, {:.1} lists opened on them ({:.1} an allocator), {:.1} reset; \
         {} alive, {free} of them reset and free; host lists not sent as they held nothing {:.1}{untouched}",
        used as f64 / frames,
        lists as f64 / frames,
        lists as f64 / used.max(1) as f64,
        reset as f64 / frames,
        COUNTS[ALIVE].load(Relaxed),
        skipped as f64 / frames,
    );
}
