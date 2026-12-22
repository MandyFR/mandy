//! The waits of the thread that shows the pictures of leonida's own frame
//! generation (`crate::dlssfg` `pacer`): each picture at its time, and awake
//! at once when the title's next frame changes what waits.
//!
//! A condition variable's time-out counts whole milliseconds, rounded up, and
//! ends on the system's timer (1 ms at best): a picture due in 8.3 ms was
//! shown one to two milliseconds late, and the one after it early by as much.
//! Here the thread sleeps on a high-resolution timer until [`SPIN`] before
//! the time, then spins the rest, with the lock let go for both. A wake is an
//! event beside the timer: set while the thread is between letting the lock go
//! and sleeping, it is still seen. Where the system gives no such timer, or
//! with `LEONIDA_FG_PACER_TIMER=0`, the condition variable's time-out as
//! before.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// The end of a wait that is spun: what the high-resolution timer can be late
/// by, as the frame limit's own waits take it (`crate::frame`).
const SPIN: Duration = Duration::from_micros(500);
/// How long past its time a wait on the timer lasts before the timer is taken
/// as broken.
const STALLED_MS: u32 = 50;

/// How a sleep of [`Timer::sleep`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Woke {
    Due,
    /// [`Timer::wake`], before the time.
    Told,
    /// The timer refused or did not fire.
    Failed,
}

/// The timer and the event beside it, both reset by the wait they end.
struct Timer {
    timer: OwnedHandle,
    told: OwnedHandle,
}

impl Timer {
    fn new() -> Option<Timer> {
        use windows_sys::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, TIMER_ALL_ACCESS,
        };
        // SAFETY: unnamed objects of this process; each handle checked and
        // owned once.
        unsafe {
            let timer = CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            if timer.is_null() {
                return None;
            }
            let timer = OwnedHandle::from_raw_handle(timer);
            let told = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            if told.is_null() {
                return None;
            }
            Some(Timer { timer, told: OwnedHandle::from_raw_handle(told) })
        }
    }

    fn wake(&self) {
        // SAFETY: an event this owns.
        unsafe { windows_sys::Win32::System::Threading::SetEvent(self.told.as_raw_handle()) };
    }

    /// Sleeps for `time`, or until [`Self::wake`] (one from before the call
    /// ends it at once). One thread sleeps at a time.
    fn sleep(&self, time: Duration) -> Woke {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::{SetWaitableTimer, WaitForMultipleObjects};
        let handles = [self.timer.as_raw_handle(), self.told.as_raw_handle()];
        // (Relative times are negative, in units of 100 ns.)
        let ticks = -i64::try_from(time.as_nanos().div_ceil(100)).unwrap_or(i64::MAX);
        let most = u32::try_from(time.as_millis()).unwrap_or(u32::MAX / 2).saturating_add(STALLED_MS);
        // SAFETY: two handles this owns, for the whole wait; a time read by
        // the call.
        let ended = unsafe {
            if SetWaitableTimer(handles[0], &ticks, 0, None, std::ptr::null(), 0) == 0 {
                return Woke::Failed;
            }
            WaitForMultipleObjects(2, handles.as_ptr(), 0, most)
        };
        match ended.wrapping_sub(WAIT_OBJECT_0) {
            0 => Woke::Due,
            1 => Woke::Told,
            _ => Woke::Failed,
        }
    }
}

static TIMER: OnceLock<Option<Timer>> = OnceLock::new();
/// The timer failed once: the condition variable from then on.
static FAILED: AtomicBool = AtomicBool::new(false);

fn timer() -> Option<&'static Timer> {
    let timer = TIMER.get_or_init(|| {
        if !leonida_core::switch::on_by_default("LEONIDA_FG_PACER_TIMER") {
            tracing::info!("frame generation: its pictures wait on the system's timer (LEONIDA_FG_PACER_TIMER=0)");
            return None;
        }
        let timer = Timer::new();
        if timer.is_none() {
            tracing::info!("frame generation: no high-resolution timer here; its pictures wait on the system's");
        }
        timer
    });
    timer.as_ref().filter(|_| !FAILED.load(Relaxed))
}

/// Something changed for the thread that waits, which holds or waits for the
/// lock `told` goes with.
pub(crate) fn wake(told: &Condvar) {
    if let Some(Some(timer)) = TIMER.get() {
        timer.wake();
    }
    told.notify_one();
}

/// How a wait ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// On its time, the last [`SPIN`] spun: a picture is shown then.
    Sharp,
    /// On the timer alone: only a look at how far the card is.
    Loose,
}

/// Waits for `time` with `guard`, a lock of `lock`, let go, or until
/// [`wake`]; then holds it again. What waits may have changed meanwhile.
pub(crate) fn wait<'a, T>(
    lock: &'a Mutex<T>,
    guard: MutexGuard<'a, T>,
    told: &Condvar,
    time: Duration,
    end: End,
) -> MutexGuard<'a, T> {
    wait_on(timer(), lock, guard, told, time, end)
}

fn wait_on<'a, T>(
    timer: Option<&Timer>,
    lock: &'a Mutex<T>,
    guard: MutexGuard<'a, T>,
    told: &Condvar,
    time: Duration,
    end: End,
) -> MutexGuard<'a, T> {
    let Some(timer) = timer else {
        return told.wait_timeout(guard, time).unwrap_or_else(|e| e.into_inner()).0;
    };
    let until = Instant::now() + time;
    let slept = match end {
        End::Sharp => time.saturating_sub(SPIN),
        End::Loose => time,
    };
    drop(guard);
    let woke = if slept.is_zero() { Woke::Due } else { timer.sleep(slept) };
    match woke {
        Woke::Due => {
            while end == End::Sharp && Instant::now() < until {
                std::hint::spin_loop();
            }
        }
        Woke::Told => {}
        Woke::Failed => {
            if !FAILED.swap(true, Relaxed) {
                tracing::warn!("frame generation: the high-resolution timer failed; its pictures wait on the system's from here on");
            }
        }
    }
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_wait_ends_on_its_time_and_never_before() {
        let (lock, told) = (Mutex::new(0u32), Condvar::new());
        for timer in [Timer::new(), None] {
            for (time, end) in [(3 * MS, End::Sharp), (MS / 4, End::Sharp), (2 * MS, End::Loose)] {
                let before = Instant::now();
                let guard = wait_on(timer.as_ref(), &lock, lock.lock().unwrap(), &told, time, end);
                let took = before.elapsed();
                assert_eq!(*guard, 0);
                // (A loose wait, or the system's timer, may end a hair before.)
                if end == End::Sharp && timer.is_some() {
                    assert!(took >= time, "{took:?} of {time:?} ({end:?})");
                }
            }
        }
    }

    #[test]
    fn the_lock_is_let_go_while_it_waits_and_a_wake_ends_it() {
        let Some(timer) = Timer::new() else { return };
        let (lock, told) = (Mutex::new(0u32), Condvar::new());
        std::thread::scope(|scope| {
            let (held, waits) = std::sync::mpsc::channel();
            let (lock, told, timer) = (&lock, &told, &timer);
            let waiter = scope.spawn(move || {
                let guard = lock.lock().unwrap();
                held.send(()).unwrap();
                let before = Instant::now();
                let guard = wait_on(Some(timer), lock, guard, told, Duration::from_secs(20), End::Sharp);
                assert!(before.elapsed() < Duration::from_secs(10), "not woken");
                *guard
            });
            waits.recv().unwrap();
            // Taken only once the other lets it go: then a frame comes.
            *lock.lock().unwrap() = 7;
            timer.wake();
            assert_eq!(waiter.join().unwrap(), 7);
        });
    }

    #[test]
    fn a_wake_before_the_wait_is_not_lost_and_ends_one_wait_only() {
        let Some(timer) = Timer::new() else { return };
        timer.wake();
        timer.wake();
        assert_eq!(timer.sleep(Duration::from_secs(20)), Woke::Told);
        assert_eq!(timer.sleep(MS), Woke::Due);
    }
}
