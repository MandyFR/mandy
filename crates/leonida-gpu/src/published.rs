//! A value made once, on its first use, and read ever after without a lock:
//! a title texture's host copy and colour twin (`crate::resource` `Hosted`).
//!
//! Nearly every ask of a texture's host copy comes long after its making,
//! from many recording threads at once and for the same few textures (the
//! frame's targets). Each took the texture's lock and counted an `Arc` or
//! two up and down, which moves the same cache lines from core to core.
//! What is published here is lent instead, until its owner is freed.
//!
//! What a making orders stays ordered: a thread told there is no value was
//! told so while no thread was making one, so what it does next (note a slot
//! that waits, leave a write of the title's to the making) is not lost
//! between the two.

use std::sync::{Mutex, MutexGuard, OnceLock};

/// A value made at most once and lent from then on.
pub(crate) struct Published<T> {
    /// Set once, by the thread that holds `making`.
    value: OnceLock<T>,
    /// Held while the value is made and until its maker is through with what
    /// follows the publication.
    making: Mutex<()>,
}

impl<T> Published<T> {
    pub(crate) const fn new() -> Self {
        Published {
            value: OnceLock::new(),
            making: Mutex::new(()),
        }
    }

    /// One that has its value from the start.
    pub(crate) fn of(value: T) -> Self {
        Published {
            value: OnceLock::from(value),
            making: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.making.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The value if it is there. `None` only where no thread was making it:
    /// one that is, is waited for.
    #[inline]
    pub(crate) fn get(&self) -> Option<&T> {
        match self.value.get() {
            Some(value) => Some(value),
            None => {
                let _making = self.lock();
                self.value.get()
            }
        }
    }

    /// The value if it is there now: a making is not waited for. For a count,
    /// not for a thread that goes on by the answer.
    pub(crate) fn ready(&self) -> Option<&T> {
        self.value.get()
    }

    /// The value, made by `make` if it is not there (`None`: it could not be
    /// made, and the next ask tries again). `published` runs once the value
    /// can be read, still ahead of every thread that waits in [`Self::get`].
    #[inline]
    pub(crate) fn get_or_make(
        &self,
        make: impl FnOnce() -> Option<T>,
        published: impl FnOnce(),
    ) -> Option<&T> {
        match self.value.get() {
            Some(value) => Some(value),
            None => self.make(make, published),
        }
    }

    #[cold]
    fn make(&self, make: impl FnOnce() -> Option<T>, published: impl FnOnce()) -> Option<&T> {
        let _making = self.lock();
        if self.value.get().is_none() {
            let _ = self.value.set(make()?);
            published();
        }
        self.value.get()
    }

    /// As an ask was before the value was lent (`LEONIDA_TEX_PUBLISHED=0`):
    /// under the lock, and counted up and down. The same answer.
    #[cold]
    pub(crate) fn locked(&self) -> Option<&T>
    where
        T: Clone,
    {
        let _making = self.lock();
        let value = self.value.get();
        drop(std::hint::black_box(value.cloned()));
        value
    }

    /// The value, taken out by its owner's end: nothing is lent any more.
    pub(crate) fn take(&mut self) -> Option<T> {
        self.value.take()
    }
}

#[cfg(test)]
mod tests {
    use super::Published;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Barrier, Mutex};

    #[test]
    fn made_once_by_many_threads_and_lent_by_the_same_address() {
        for _ in 0..200 {
            let cell = Published::new();
            let made = AtomicUsize::new(0);
            let told = AtomicUsize::new(0);
            let start = Barrier::new(8);
            let at = std::thread::scope(|s| {
                let asks: Vec<_> = (0..8)
                    .map(|_| {
                        s.spawn(|| {
                            start.wait();
                            let got = cell.get_or_make(
                                || Some(Arc::new(made.fetch_add(1, SeqCst))),
                                || {
                                    assert!(cell.value.get().is_some(), "said once it can be read");
                                    told.fetch_add(1, SeqCst);
                                },
                            );
                            std::ptr::from_ref(got.expect("made")) as usize
                        })
                    })
                    .collect();
                asks.into_iter()
                    .map(|t| t.join().expect("no panic"))
                    .collect::<Vec<_>>()
            });
            assert_eq!((made.load(SeqCst), told.load(SeqCst)), (1, 1));
            assert!(
                at.iter().all(|&a| a == at[0]),
                "one value, not copies of it"
            );
            assert_eq!(
                Arc::strong_count(cell.get().expect("made")),
                1,
                "lending counts nothing"
            );
        }
    }

    #[test]
    fn a_making_that_fails_leaves_nothing_and_says_nothing() {
        let cell = Published::<u32>::new();
        assert_eq!(
            cell.get_or_make(|| None, || panic!("nothing was published")),
            None
        );
        assert_eq!(cell.get(), None);
        assert_eq!(cell.get_or_make(|| Some(7), || {}), Some(&7));
        assert_eq!(
            cell.get_or_make(|| panic!("made already"), || panic!("said already")),
            Some(&7)
        );
    }

    /// The order the texture events need (`crate::texevents`
    /// `lock_written`, `feed`): the title states a write, then looks for the
    /// host copy. Told there is none, it leaves the write to the making,
    /// which reads the statement; so a statement the making did not see must
    /// find the copy.
    #[test]
    fn a_statement_reaches_the_making_or_finds_the_value() {
        for round in 0..2000 {
            let cell = Published::new();
            let stated = AtomicBool::new(false);
            let start = Barrier::new(2);
            std::thread::scope(|s| {
                let seen = s.spawn(|| {
                    start.wait();
                    let seen = cell.get_or_make(
                        || {
                            let seen = stated.load(SeqCst);
                            if round % 2 == 0 {
                                std::thread::yield_now();
                            }
                            Some(seen)
                        },
                        || {},
                    );
                    *seen.expect("made")
                });
                start.wait();
                stated.store(true, SeqCst);
                let found = cell.get().is_some();
                assert!(
                    seen.join().expect("no panic") || found,
                    "round {round}: the statement was lost"
                );
            });
        }
    }

    /// The order the waiting slots need (`crate::descriptor` `wait_for`,
    /// `make_waiting`): a slot notes that it waits, then looks again; the
    /// maker publishes, then says so. Whoever comes second makes the slot.
    #[test]
    fn a_slot_that_waits_is_said_to_the_maker_or_sees_the_value() {
        for round in 0..2000 {
            let cell = Published::new();
            let waiting = Mutex::new(false);
            let start = Barrier::new(2);
            std::thread::scope(|s| {
                let told = s.spawn(|| {
                    let mut told = false;
                    start.wait();
                    cell.get_or_make(|| Some(()), || told = *waiting.lock().expect("whole"));
                    told
                });
                start.wait();
                *waiting.lock().expect("whole") = true;
                let sees = cell.get().is_some();
                assert!(
                    told.join().expect("no panic") || sees,
                    "round {round}: the slot waits for ever"
                );
            });
        }
    }

    #[test]
    fn the_old_way_gives_the_same_value_and_takes_nothing() {
        let mut cell = Published::<Arc<u32>>::new();
        assert!(cell.locked().is_none());
        cell.get_or_make(|| Some(Arc::new(3)), || {});
        assert!(std::ptr::eq(
            cell.locked().expect("made"),
            cell.get().expect("made")
        ));
        assert_eq!(Arc::strong_count(cell.get().expect("made")), 1);
        assert_eq!(cell.take().as_deref(), Some(&3));
        assert!(cell.get().is_none());
        assert_eq!(Published::of(5).get(), Some(&5));
    }
}
