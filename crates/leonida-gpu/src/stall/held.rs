//! Who last took a lock the frame waits for, said once a wait for it has lasted.
//!
//! A run on a busy processor had one frame of 0.9 s with eight render phases asleep at one time, and nothing in the
//! log said behind whom. Three locks are followed here ([`Lock`]), each taken by the title's threads and by helpers of
//! the layer's. The thread that takes one leaves its id, a store at most; one that finds it held notes its wait
//! ([`super::doing`]). Nothing else is done where nobody waits.
//!
//! The thread that watches for stalls looks ten times a second ([`Waits::look`]). A wait seen in two looks has lasted a
//! tenth of a second; it is followed until it is over and said in one line: for how long and how many waited, at how
//! many of the looks the lock was free, and each thread that had taken it last at one of them, with its name, its
//! priority and how long it ran.
//!
//! The thread that took a lock last may have let go of it since: nothing is noted then. So each look tries the lock
//! too, without waiting. Held at every look, the thread named has it: put off its core, it ran for little of that time;
//! with much to do, for most of it. Free at some, it was the threads that wait that did not get to run, or the lock went
//! from one to the next. With `LEONIDA_STALL_S=0` there is no such thread and no line.
//!
//! **A thread put off its core with one of them in hand** keeps every other waiting for as long as the processors have
//! something better to do: the title takes the storage reads' lock on a thread at the lowest priority there is, and on a PC
//! that was compiling beside the game four threads stood 0.6 s behind it, reads for the road ahead with them. So one that
//! waits lends that thread a priority until it has the lock itself ([`lend`], `LEONIDA_LOCK_LEND=0`: it does not).

use std::fmt::Write;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock, RwLockWriteGuard, TryLockError};

use super::{Doing, SLOT, SLOTS, Slot, TAKEN, name_of, thread_id};

/// Lines a run has at most.
const LINES: u32 = 200;

/// The locks followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Lock {
    /// The mip handles' (`crate::mips`).
    MipHandles = 0,
    /// The registry of the textures at title addresses (`crate::texevents`).
    Textures,
    /// The storage reads' scheduler (`leonida_hle` dstorage).
    Reads,
}

const ALL: [Lock; 3] = [Lock::MipHandles, Lock::Textures, Lock::Reads];

/// A line of memory each: the locks have nothing to do with one another.
#[repr(align(64))]
struct Holder(AtomicU32);

/// The thread that last took each of [`ALL`]: it has it still, or let go of it since.
static HOLDER: [Holder; 3] = [const { Holder(AtomicU32::new(0)) }; 3];

/// Whether the storage reads' lock is free now ([`Lock::free`]): that crate's to say.
static READS_FREE: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();

/// Keeps `free`, which tries the storage reads' lock without waiting for it.
pub fn storage_reads_free(free: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = READS_FREE.set(Box::new(free));
}

/// Whether no thread has `lock` now: it is tried, without waiting, and let go of at once.
pub fn is_free<T>(lock: &Mutex<T>) -> bool {
    !matches!(lock.try_lock(), Err(TryLockError::WouldBlock))
}

/// [`is_free`], for one that can be shared: free of those that share it too, as one that waits for it whole needs it.
pub(crate) fn is_free_whole<T>(lock: &RwLock<T>) -> bool {
    !matches!(lock.try_write(), Err(TryLockError::WouldBlock))
}

impl Lock {
    fn doing(self) -> Doing {
        match self {
            Lock::MipHandles => Doing::HandlesLock,
            Lock::Textures => Doing::TexturesLock,
            Lock::Reads => Doing::ReadsLock,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Lock::MipHandles => "the mip handles' lock",
            Lock::Textures => "the texture registry's lock",
            Lock::Reads => "the storage reads' lock",
        }
    }

    /// Whether no thread has the lock now.
    fn free(self) -> bool {
        match self {
            Lock::MipHandles => crate::mips::handles_free(),
            Lock::Textures => crate::texevents::registry_free(),
            Lock::Reads => READS_FREE.get().is_some_and(|free| free()),
        }
    }

    /// The calling thread has just taken the lock.
    #[inline]
    pub fn taken(self) {
        let (holder, thread) = (&HOLDER[self as usize].0, thread_id());
        if holder.load(Relaxed) != thread {
            holder.store(thread, Relaxed);
        }
    }

    /// Takes the lock, which is `lock`.
    #[inline]
    pub fn lock<T>(self, lock: &Mutex<T>) -> MutexGuard<'_, T> {
        let guard = match lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                let _noted = super::doing(self.doing(), 0);
                match soon(|| match lock.try_lock() {
                    Ok(guard) => Some(guard),
                    Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
                    Err(TryLockError::WouldBlock) => None,
                }) {
                    Some(guard) => guard,
                    None => {
                        let _lent = lend(self);
                        lock.lock().unwrap_or_else(|e| e.into_inner())
                    }
                }
            }
        };
        self.taken();
        guard
    }

    /// [`Lock::lock`], for one that can be shared.
    #[inline]
    pub(crate) fn write<T>(self, lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
        let guard = match lock.try_write() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                let _noted = super::doing(self.doing(), 0);
                match soon(|| match lock.try_write() {
                    Ok(guard) => Some(guard),
                    Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
                    Err(TryLockError::WouldBlock) => None,
                }) {
                    Some(guard) => guard,
                    None => {
                        let _lent = lend(self);
                        lock.write().unwrap_or_else(|e| e.into_inner())
                    }
                }
            }
        };
        self.taken();
        guard
    }
}

/// A lock held for some microseconds, as these are, is had without asking the system anything.
fn soon<T>(mut take: impl FnMut() -> Option<T>) -> Option<T> {
    for _ in 0..32 {
        (0..8).for_each(|_| std::hint::spin_loop());
        if let Some(guard) = take() {
            return Some(guard);
        }
    }
    None
}

/// What a thread that waits lent the one that had the lock: taken back when this goes.
struct Lent {
    thread: windows_sys::Win32::Foundation::HANDLE,
    had: i32,
    lent: i32,
}

/// The priority to lend a thread at `has` by one that waits at `waits`: the waiter's own, at least the usual one and not
/// above the title's most pressing work. None where it has as much.
fn worth_lending(has: i32, waits: i32) -> Option<i32> {
    use windows_sys::Win32::System::Threading::{THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_NORMAL};
    let lent = waits.clamp(THREAD_PRIORITY_NORMAL, THREAD_PRIORITY_HIGHEST);
    (has < lent).then_some(lent)
}

/// Raises the thread that took `lock` last to what the calling one has, for as long as it is waited for. That thread may
/// have let go of the lock since: it then runs a moment above its own, and nothing else changes.
#[cold]
fn lend(lock: Lock) -> Option<Lent> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, GetCurrentThread, GetProcessIdOfThread, GetThreadPriority, OpenThread, SetThreadPriority,
        THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
    };
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_LOCK_LEND")) {
        return None;
    }
    let holder = HOLDER[lock as usize].0.load(Relaxed);
    if holder == 0 || holder == thread_id() {
        return None;
    }
    // SAFETY: a handle opened here, closed here or by `Lent`; a number another process has by now is left alone.
    unsafe {
        let thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_LIMITED_INFORMATION, 0, holder);
        if thread.is_null() {
            return None;
        }
        let had = GetThreadPriority(thread);
        let lent = worth_lending(had, GetThreadPriority(GetCurrentThread()))
            .filter(|_| GetProcessIdOfThread(thread) == GetCurrentProcessId())
            .filter(|&lent| SetThreadPriority(thread, lent) != 0);
        let Some(lent) = lent else {
            CloseHandle(thread);
            return None;
        };
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::info!(
                "lock wait: {} was waited for behind a thread at priority {had}, which is lent {lent} meanwhile (LEONIDA_LOCK_LEND, said once)",
                lock.name()
            );
        });
        Some(Lent { thread, had, lent })
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{GetThreadPriority, SetThreadPriority};
        // SAFETY: the handle `lend` opened, closed once. (Another priority by now is that thread's own choice.)
        unsafe {
            if GetThreadPriority(self.thread) == self.lent {
                SetThreadPriority(self.thread, self.had);
            }
            CloseHandle(self.thread);
        }
    }
}

/// What the system says of a thread now.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Thread {
    name: String,
    priority: i32,
    /// The milliseconds it has run since it began (by the system's tick, some 16 ms).
    ran: u64,
}

fn thread(id: u32) -> Option<Thread> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetThreadPriority, GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [made, over, kernel, user] = &mut times;
    // SAFETY: a handle opened and closed here, and four times of ours.
    let (priority, known) = unsafe {
        let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id);
        if handle.is_null() {
            return None;
        }
        let (priority, known) = (GetThreadPriority(handle), GetThreadTimes(handle, made, over, kernel, user) != 0);
        CloseHandle(handle);
        (priority, known)
    };
    let ms = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) / 10_000;
    known.then(|| Thread { name: name_of(id), priority, ran: ms(&times[2]) + ms(&times[3]) })
}

/// A thread that had taken the lock last, at a look while others waited.
struct Had {
    id: u32,
    thread: Option<Thread>,
    /// From the first look that found it there to the last: the milliseconds, and those it ran of them.
    looked: u64,
    ran: u64,
    first: u64,
}

/// The waits for a lock under way.
#[derive(Default)]
struct Under {
    /// The waits of the last look: the thread and since when.
    seen: Vec<(u32, u64)>,
    /// Those that lasted, and the longest (ms).
    waited: Vec<u32>,
    longest: u64,
    /// The looks that found one that lasts, and those of them that found the lock free.
    looks: u32,
    free: u32,
    had: Vec<Had>,
}

/// The waits for each of [`ALL`], from one look to the next.
#[derive(Default)]
pub(super) struct Waits {
    under: [Under; 3],
    said: u32,
}

impl Waits {
    /// Looks at what the threads wait for: says the waits that are over.
    pub(super) fn look(&mut self) {
        let slots = &SLOT[..(TAKEN.load(Relaxed) as usize).min(SLOTS)];
        let last = |lock: Lock| (HOLDER[lock as usize].0.load(Relaxed), lock.free());
        self.look_at(slots, super::now_ms(), last, thread, |line| tracing::warn!("{line}"));
    }

    /// (`last`: the thread that took a lock last, and whether it is free now; asked only while a wait for it lasts.)
    fn look_at(
        &mut self,
        slots: &[Slot],
        now: u64,
        last: impl Fn(Lock) -> (u32, bool),
        thread: impl Fn(u32) -> Option<Thread>,
        mut say: impl FnMut(String),
    ) {
        for lock in ALL {
            let under = &mut self.under[lock as usize];
            let noted = lock.doing() as u32;
            let waits: Vec<(u32, u64)> = slots
                .iter()
                .filter(|slot| slot.what.load(Relaxed) == noted)
                .map(|slot| (slot.thread.load(Relaxed), slot.since.load(Relaxed)))
                .collect();
            // (A note's time is that of the look before it: one of the last look with the same time is the same wait.)
            let mut lasts = false;
            for wait in waits.iter().filter(|wait| under.seen.contains(wait)) {
                lasts = true;
                under.longest = under.longest.max(now.saturating_sub(wait.1));
                if !under.waited.contains(&wait.0) {
                    under.waited.push(wait.0);
                }
            }
            under.seen = waits;
            if lasts {
                let (id, free) = last(lock);
                under.looks += 1;
                under.free += u32::from(free);
                under.had_by(id, now, &thread);
            } else if !under.waited.is_empty() {
                if self.said < LINES {
                    self.said += 1;
                    say(under.line(lock));
                }
                *under = Under { seen: std::mem::take(&mut under.seen), ..Under::default() };
            }
        }
    }
}

impl Under {
    fn had_by(&mut self, id: u32, now: u64, thread: impl Fn(u32) -> Option<Thread>) {
        let found = thread(id);
        match self.had.iter_mut().find(|had| had.id == id) {
            Some(had) => {
                if let (Some(then), Some(now)) = (&had.thread, &found) {
                    had.ran = now.ran.saturating_sub(then.ran);
                }
                had.looked = now.saturating_sub(had.first);
            }
            None => self.had.push(Had { id, thread: found, looked: 0, ran: 0, first: now }),
        }
    }

    fn line(&self, lock: Lock) -> String {
        let mut out = format!(
            "lock wait: {} kept {} threads waiting, some {} ms the longest; free at {} of {} looks; last taken by",
            lock.name(),
            self.waited.len(),
            self.longest,
            self.free,
            self.looks
        );
        for (i, had) in self.had.iter().enumerate() {
            let _ = write!(out, "{} thread {}", if i == 0 { "" } else { "," }, had.id);
            match &had.thread {
                Some(thread) => _ = write!(out, " \"{}\" at priority {}", thread.name, thread.priority),
                None => out.push_str(" (gone)"),
            }
            if had.looked != 0 {
                let _ = write!(out, ", which ran {} of the {} ms it was looked at", had.ran, had.looked);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(slot: &Slot, thread: u32, what: Doing, since: u64) {
        slot.thread.store(thread, Relaxed);
        slot.what.store(what as u32, Relaxed);
        slot.since.store(since, Relaxed);
    }

    #[test]
    fn a_wait_seen_twice_is_said_once_with_who_took_the_lock_last() {
        let slots = [Slot::free(), Slot::free(), Slot::free()];
        let mut waits = Waits::default();
        let said = std::cell::RefCell::new(Vec::new());
        // A worker below normal that ran 5 ms of each tenth of a second.
        let mut look = |now: u64| {
            let thread = |id: u32| (id == 40).then(|| Thread { name: "dstorage 2".into(), priority: -1, ran: now / 20 });
            // (Let go of by the last look.)
            waits.look_at(&slots, now, |_| (40, now >= 1500), thread, |line| said.borrow_mut().push(line));
        };
        note(&slots[0], 1, Doing::TexturesLock, 1000);
        note(&slots[2], 3, Doing::CardWait, 0);
        look(1000);
        look(1100);
        note(&slots[1], 2, Doing::TexturesLock, 1100);
        look(1200);
        look(1500);
        assert!(said.borrow().is_empty(), "not while it lasts");
        note(&slots[0], 1, Doing::Nothing, 0);
        note(&slots[1], 2, Doing::Nothing, 0);
        look(1600);
        look(1700);
        assert_eq!(*said.borrow(), [
            "lock wait: the texture registry's lock kept 2 threads waiting, some 500 ms the longest; free at 1 of 3 \
             looks; last taken by thread 40 \"dstorage 2\" at priority -1, which ran 20 of the 400 ms it was looked at"
        ]);
    }

    #[test]
    fn a_short_wait_is_not_said_though_each_look_finds_one() {
        let slot = [Slot::free()];
        let mut waits = Waits::default();
        for now in (1000..3000).step_by(100) {
            // Another wait each time, noted since the last look.
            note(&slot[0], 1, Doing::ReadsLock, now);
            waits.look_at(&slot, now, |_| panic!("the lock is asked of"), |_| None, |line| panic!("{line}"));
        }
    }

    #[test]
    fn a_run_has_so_many_lines_at_most() {
        let slot = [Slot::free()];
        let (mut waits, mut said) = (Waits::default(), 0);
        for wait in 0..u64::from(LINES) + 5 {
            let at = 1000 * wait;
            note(&slot[0], 1, Doing::HandlesLock, at);
            for now in [at, at + 100] {
                waits.look_at(&slot, now, |_| (40, false), |_| None, |_| said += 1);
            }
            note(&slot[0], 1, Doing::Nothing, 0);
            waits.look_at(&slot, at + 200, |_| (40, false), |_| None, |_| said += 1);
        }
        assert_eq!(said, LINES);
    }

    /// The real thing: a thread keeps a lock, another waits for it; its note and the holder are there to be seen, and
    /// the system knows the holder.
    #[test]
    fn a_thread_that_waits_is_noted_and_the_one_that_holds_known() {
        let lock = Mutex::new(7);
        assert!(is_free(&lock));
        let held = Lock::Reads.lock(&lock);
        assert!(!is_free(&lock));
        let me = thread_id();
        assert_eq!(HOLDER[Lock::Reads as usize].0.load(Relaxed), me);
        let known = thread(me).expect("this thread");
        assert_eq!(known.priority, 0);
        assert_eq!(known.name, std::thread::current().name().unwrap());
        std::thread::scope(|s| {
            let waiting = s.spawn(|| (thread_id(), *Lock::Reads.lock(&lock)));
            let noted = || SLOT.iter().any(|slot| slot.what.load(Relaxed) == Doing::ReadsLock as u32);
            while !noted() {
                std::thread::yield_now();
            }
            drop(held);
            let (other, value) = waiting.join().unwrap();
            assert_eq!((HOLDER[Lock::Reads as usize].0.load(Relaxed), value), (other, 7));
        });
        assert!(is_free(&lock), "tried, and let go of");
    }

    #[test]
    fn a_lock_that_is_shared_is_not_free_for_one_that_wants_it_whole() {
        let lock = RwLock::new(7);
        assert!(is_free_whole(&lock) && is_free_whole(&lock), "tried, and let go of");
        let shared = lock.read().unwrap();
        assert!(!is_free_whole(&lock));
        drop(shared);
        let whole = Lock::MipHandles.write(&lock);
        assert!(!is_free_whole(&lock));
        drop(whole);
        assert!(is_free_whole(&lock));
    }

    #[test]
    fn what_is_lent_is_the_waiters_own_and_never_less_than_there_was() {
        assert_eq!(worth_lending(-15, 0), Some(0));
        assert_eq!(worth_lending(-1, 1), Some(1));
        assert_eq!(worth_lending(-15, -1), Some(0), "at least the usual one");
        assert_eq!(worth_lending(0, 15), Some(2), "not up to a time critical one");
        assert_eq!([worth_lending(0, 0), worth_lending(1, 0), worth_lending(15, 2)], [None; 3]);
    }

    /// A thread at the lowest priority that has a lock has the waiter's for as long as it is waited for, and its own again.
    #[test]
    fn a_thread_with_the_lock_is_lent_the_waiters_priority() {
        use std::sync::mpsc::channel;
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_IDLE,
        };
        // (No other test takes this one by its name.)
        let lock = std::sync::Arc::new(RwLock::new(0));
        // SAFETY: the calling thread's own priority.
        let mine = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let (has, had) = channel();
        let other = std::thread::spawn({
            let lock = lock.clone();
            move || {
                // SAFETY: as above.
                unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_IDLE) };
                let guard = Lock::Textures.write(&lock);
                has.send(()).unwrap();
                let begun = std::time::Instant::now();
                while mine() == THREAD_PRIORITY_IDLE && begun.elapsed().as_secs() < 20 {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let lent = mine();
                drop(guard);
                let begun = std::time::Instant::now();
                while mine() != THREAD_PRIORITY_IDLE && begun.elapsed().as_secs() < 20 {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                (lent, mine())
            }
        });
        had.recv().unwrap();
        drop(Lock::Textures.write(&lock));
        assert_eq!(other.join().unwrap(), (mine().max(0), THREAD_PRIORITY_IDLE));
    }
}
