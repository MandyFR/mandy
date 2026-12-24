//! A storage worker's priority, and the least it has while it holds a lock the
//! title or the frame waits for.
//!
//! A read just submitted runs below every thread of the title
//! ([`super::active_priority`]). That is meant for its file read and its
//! decoding. Around them the worker takes locks that others wait for:
//! - the scheduler's, as it wakes, takes a read and ends it. The title's threads
//!   take it to queue reads and to submit them, and its streaming allocator to
//!   ask whether a read still writes a block, with the allocator's own lock held;
//! - as a read lands in a streamed texture (`leonida_gpu::mips::landed`), the mip
//!   handles', the queue of their copies and the texture registry's; as one into
//!   title memory is told (`leonida_gpu::kernel_write_begins`, `kernel_wrote`), the
//!   write watch's and the registry's. Each view of a texture the title copies, and
//!   each submission, takes those.
//!
//! A worker below normal that a busy processor puts off its core there held them
//! until nothing else wanted the core, and the frame waited behind a thread of the
//! lowest rank. (Seen once, on a processor that 16 other programs kept busy: eight
//! render phases asleep at one time for 0.9 s; that it was a worker is read in the
//! code, not seen.)
//!
//! So it has the title's priority at least ([`holding`]) except between taking a
//! read and having it: it waits for work so, goes down once it has a read and has
//! let go of the scheduler, and comes up again before the first lock after. The
//! telling of a read into title memory, in between, is lifted by itself
//! ([`with_the_title`]), as the trim of kept textures by age is (`leonida_gpu`
//! `agetrim`). It is then put aside for its turn at most, not until the others are
//! done.

use std::cell::Cell;
use std::sync::OnceLock;

use super::{BELOW_NORMAL, NORMAL};

thread_local! {
    /// The priority this thread gave itself last ([`set_worker_priority`]): a
    /// worker's. Normal for any other thread, which is never lowered here. Plain
    /// data, with no destructor.
    static OWN: Cell<i32> = const { Cell::new(NORMAL) };
}

/// Sets the calling worker's priority; whether the system did.
pub(super) fn set_worker_priority(priority: i32) -> bool {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
    // SAFETY: the pseudo-handle is the calling thread's.
    let set = unsafe { SetThreadPriority(GetCurrentThread(), priority) != 0 };
    if set {
        OWN.set(priority);
    }
    set
}

/// The least a worker has while it holds a lock others wait for, and while it
/// waits for work, as it wakes with the scheduler's: normal. Under Wine, where each
/// change of a priority is a call to its server, below normal, as its reads have it:
/// nothing is raised there.
pub(super) fn holding() -> i32 {
    static WINE: OnceLock<bool> = OnceLock::new();
    let wine = *WINE.get_or_init(|| crate::host::function("ntdll.dll", "wine_get_version").is_some());
    if wine { BELOW_NORMAL } else { NORMAL }
}

/// The calling worker has [`holding`] at least while this lives; dropped, it has
/// again what it had. Nothing for one that has it or more, which stays there, nor
/// for a thread that is no worker.
struct Raised(Option<i32>);

impl Raised {
    fn new(least: i32) -> Raised {
        let own = OWN.get();
        Raised((own < least && set_worker_priority(least)).then_some(own))
    }
}

impl Drop for Raised {
    fn drop(&mut self) {
        if let Some(own) = self.0 {
            set_worker_priority(own);
        }
    }
}

/// Runs `f`, which takes locks the frame waits for, at the title's priority at
/// least. The worker goes back to its own once `f` is over, however it ends:
/// with the locks of `f`, and all it was given, let go. Two calls of the system,
/// under a microsecond, for a worker below normal; none for another.
pub(super) fn with_the_title<R>(f: impl FnOnce() -> R) -> R {
    let _raised = Raised::new(holding());
    #[cfg(test)]
    tests::HELD_AT.set(Some(tests::priority()));
    f()
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

    use super::super::ABOVE_NORMAL;
    use super::*;

    /// What a worker of the scheduler's does as its priority is looked at ([`note`]).
    #[derive(Clone, Copy)]
    pub(in super::super) enum At {
        /// It has just taken the scheduler's lock.
        Locked,
        /// It begins to read and decode.
        Read,
        /// Its read lands in a streamed texture.
        Landed,
    }

    /// The lowest priority a worker had at each of [`At`], since [`forget`].
    static LOWEST: [AtomicI32; 3] = [const { AtomicI32::new(i32::MAX) }; 3];

    /// The calling thread is at `at`: its priority, if it is a worker of the scheduler's.
    pub(in super::super) fn note(at: At) {
        if std::thread::current().name().is_some_and(|name| name.starts_with("dstorage ")) {
            LOWEST[at as usize].fetch_min(priority(), Relaxed);
        }
    }

    pub(in super::super) fn forget() {
        LOWEST.iter().for_each(|lowest| lowest.store(i32::MAX, Relaxed));
    }

    pub(in super::super) fn lowest(at: At) -> i32 {
        LOWEST[at as usize].load(Relaxed)
    }

    thread_local! {
        /// The system's word on this thread's priority in the last [`with_the_title`].
        pub(in super::super) static HELD_AT: Cell<Option<i32>> = const { Cell::new(None) };
    }

    /// The calling thread's priority, as the system has it.
    pub(in super::super) fn priority() -> i32 {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
        // SAFETY: the pseudo-handle is the calling thread's.
        unsafe { GetThreadPriority(GetCurrentThread()) }
    }

    /// Runs `f` on a worker of `own` priority: a thread of its own.
    pub(in super::super) fn as_worker(own: i32, f: impl FnOnce() + Send) {
        std::thread::scope(|s| {
            s.spawn(|| {
                assert!(set_worker_priority(own));
                f();
            })
            .join()
            .unwrap();
        });
    }

    #[test]
    fn a_worker_below_the_title_is_level_with_it_while_it_holds_its_locks() {
        as_worker(BELOW_NORMAL, || {
            assert_eq!(with_the_title(priority), holding());
            assert_eq!(priority(), BELOW_NORMAL);
            // One inside another: down again at the end of the outer one.
            assert_eq!(with_the_title(|| [with_the_title(priority), priority()]), [holding(); 2]);
            assert_eq!(priority(), BELOW_NORMAL);
        });
    }

    #[test]
    fn one_level_with_the_title_or_above_it_keeps_its_priority() {
        for own in [NORMAL, ABOVE_NORMAL] {
            as_worker(own, || {
                assert_eq!(with_the_title(priority), own);
                assert_eq!(priority(), own);
            });
        }
    }

    #[test]
    fn a_thread_that_is_no_worker_is_left_as_it_is() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
        std::thread::spawn(|| {
            // Lowered by the title, say: not by [`set_worker_priority`].
            // SAFETY: the pseudo-handle is the calling thread's.
            assert_ne!(unsafe { SetThreadPriority(GetCurrentThread(), BELOW_NORMAL) }, 0);
            assert_eq!(with_the_title(priority), BELOW_NORMAL);
            assert_eq!(priority(), BELOW_NORMAL);
        })
        .join()
        .unwrap();
    }

    /// What `f` holds is let go before the worker goes down, on every way out.
    #[test]
    fn a_worker_goes_down_once_all_is_let_go_a_panic_included() {
        struct Lock<'a>(&'a Cell<Option<i32>>);
        impl Drop for Lock<'_> {
            fn drop(&mut self) {
                self.0.set(Some(priority()));
            }
        }
        as_worker(BELOW_NORMAL, || {
            let let_go_at = Cell::new(None);
            let given = Lock(&let_go_at);
            // An early return, with what it was given.
            assert_eq!(with_the_title(move || { let _held = given; Err::<(), _>(7) }), Err(7));
            assert_eq!((let_go_at.take(), priority()), (Some(holding()), BELOW_NORMAL));
            let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_the_title(|| {
                    let _held = Lock(&let_go_at);
                    panic!("a landing that fails (expected in this test)");
                })
            }));
            assert!(panicked.is_err());
            assert_eq!((let_go_at.take(), priority()), (Some(holding()), BELOW_NORMAL));
        });
    }

    /// What it is for, on one processor that a thread of normal priority keeps busy: a worker below normal that holds
    /// a lock with a little left to do does not let go of it, and one level with that thread does in its turn.
    #[test]
    fn a_lock_held_on_a_busy_processor_is_let_go_in_its_turn() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        if holding() != NORMAL {
            return;
        }
        // Whether the lock was let go while the processor was busy, for `most` at the longest. (The one that holds it
        // sleeps nowhere: woken, Windows lifts it for a moment and it is level with the other, whatever its priority.)
        let let_go_in = |most: Duration, raised: bool| {
            let (lock, held, busy, over) =
                (Mutex::new(()), AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false));
            std::thread::scope(|s| {
                s.spawn(|| {
                    on_one_processor();
                    assert!(set_worker_priority(BELOW_NORMAL));
                    let work = || {
                        let _held = lock.lock().unwrap();
                        held.store(true, Relaxed);
                        while !busy.load(Relaxed) {
                            std::hint::spin_loop();
                        }
                        let began = Instant::now();
                        while began.elapsed() < Duration::from_millis(1) {
                            std::hint::spin_loop();
                        }
                    };
                    if raised { with_the_title(work) } else { work() }
                });
                while !held.load(Relaxed) {
                    std::thread::yield_now();
                }
                s.spawn(|| {
                    on_one_processor();
                    busy.store(true, Relaxed);
                    while !over.load(Relaxed) {
                        std::hint::spin_loop();
                    }
                });
                while !busy.load(Relaxed) {
                    std::thread::yield_now();
                }
                let began = Instant::now();
                let let_go = loop {
                    if lock.try_lock().is_ok() {
                        break true;
                    }
                    if began.elapsed() >= most {
                        break false;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                };
                over.store(true, Relaxed);
                let_go
            })
        };
        // (Where every processor is full, as under a build, the system now and then finds it a moment all the same.)
        let kept = (0..12).any(|_| !let_go_in(Duration::from_millis(150), false));
        assert!(kept, "below normal: held while the other runs");
        assert!(let_go_in(Duration::from_secs(20), true), "level with it: let go in its turn");
    }

    /// The calling thread runs on the last of the process's processors alone.
    fn on_one_processor() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetCurrentThread, GetProcessAffinityMask, SetThreadAffinityMask,
        };
        let (mut own, mut all) = (0usize, 0usize);
        // SAFETY: pseudo-handles of this process and thread; two results of ours.
        unsafe {
            assert_ne!(GetProcessAffinityMask(GetCurrentProcess(), &mut own, &mut all), 0);
            assert_ne!(own, 0);
            assert_ne!(SetThreadAffinityMask(GetCurrentThread(), 1 << own.ilog2()), 0);
        }
    }
}
