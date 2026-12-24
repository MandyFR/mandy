//! A storage worker's priority, and the least it has while it holds a lock the
//! frame waits for.
//!
//! A read just submitted runs below every thread of the title
//! ([`super::active_priority`]). That is meant for its file read and its
//! decoding. Its landing takes the mip handles' lock, the queue of their copies
//! and the texture registry's (`leonida_gpu::mips::landed`), and a read into
//! title memory tells the write watch and the same registry of its bytes
//! (`leonida_gpu::kernel_write_begins`, `kernel_wrote`): each view of a texture
//! the title copies, and each submission, takes those locks. A worker that a
//! busy processor puts off its core there held them until nothing else wanted
//! the core, and the frame waited behind a thread of the lowest rank. (Seen
//! once, on a processor that 16 other programs kept busy: eight render phases
//! asleep at one time for 0.9 s; that it was a worker is read in the code, not
//! seen.)
//!
//! So there it runs at the title's priority at least ([`with_the_title`]), as the
//! trim of kept textures by age does (`leonida_gpu` `agetrim`), and goes back
//! when it has let go of them all. It is then put aside for its turn at most,
//! not until the others are done.

use std::cell::Cell;

use super::NORMAL;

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

/// The calling worker is at normal at least while this lives; dropped, it has
/// again what it had. Nothing for one at normal or above, which stays there, nor
/// for a thread that is no worker.
struct Raised(Option<i32>);

impl Raised {
    fn new() -> Raised {
        let own = OWN.get();
        Raised((own < NORMAL && set_worker_priority(NORMAL)).then_some(own))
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
    let _raised = Raised::new();
    #[cfg(test)]
    tests::HELD_AT.set(Some(tests::priority()));
    f()
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{ABOVE_NORMAL, BELOW_NORMAL};
    use super::*;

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
            assert_eq!(with_the_title(priority), NORMAL);
            assert_eq!(priority(), BELOW_NORMAL);
            // One inside another: down again at the end of the outer one.
            assert_eq!(with_the_title(|| [with_the_title(priority), priority()]), [NORMAL; 2]);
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
            assert_eq!((let_go_at.take(), priority()), (Some(NORMAL), BELOW_NORMAL));
            let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_the_title(|| {
                    let _held = Lock(&let_go_at);
                    panic!("a landing that fails (expected in this test)");
                })
            }));
            assert!(panicked.is_err());
            assert_eq!((let_go_at.take(), priority()), (Some(NORMAL), BELOW_NORMAL));
        });
    }
}
