//! One thread that writes title memory into card memory the CPU maps
//! (`crate::cardwrite`), so that the threads that hand it over do not pay
//! the bus.
//!
//! Written in place, title memory goes up on the thread that announces it
//! or closes its write lock, at the bus's speed (some 10 GB/s, whatever the
//! number of threads); fed by copies, the same thread only staged the bytes
//! and the copy queue carried them. Measured on three cards, the in-place
//! arm frees the submitting thread but slows the title's other threads.
//! Here the handing thread pushes a job (where the bytes are, where they
//! go) and goes on; this module's thread reads the title's bytes when it
//! gets to the job, writes them in the order pushed, runs the store fence,
//! and says how far it got. A host submission waits, before its lists go,
//! until the writer got as far as every job pushed before it
//! ([`Writer::wait_for`]): the card then reads bytes at least as recent as
//! the event's, as it would have read them on the console, where it reads
//! title memory itself when the lists run. Where asked
//! (`LEONIDA_BUSWRITE_WAIT_AT_SEND`, [`Writer::wait_at_send`]) it takes the
//! number of the last job pushed ([`Writer::mark`]) where it waited, and
//! waits where its lists are sent: the writer can overlap the
//! submission's preparation. With `LEONIDA_BUSWRITE_GPU_WAIT`
//! ([`Writer::gpu_fence`]) the host queue waits there instead, on a fence
//! whose values are the jobs' numbers: the writer signals it from the CPU
//! once it landed a number a queue waits for. A watch takes over a writer
//! that stopped or whose thread is gone at its next look, and one that lands
//! nothing: after half a second without a landing while a queue waits, plus
//! up to half a second for the job in hand, then the drain. A writer that is
//! slow but landing is waited for at its pace. A takeover stops the writer
//! for the rest of the run. At the process's exit, where the loader ends
//! every thread but its own, a wait asked from then on is made on the CPU
//! (also where the watch was ended in a takeover, holding the drain's
//! lock), and it signals past every job pushed, which also frees a wait put
//! on a queue before; without one, that wait is left to the loader's
//! deadline.
//!
//! A job keeps its destination alive until it has landed (an `Arc`): a
//! copy let go by the title meanwhile is written and then dropped. Past
//! [`Writer`]'s limit of bytes waiting, a push is refused and the caller
//! writes the bytes itself, as without the writer, once the writer got
//! past every job pushed before (an older job of the same copy then never
//! lands over newer bytes). A job whose write panics is counted and the
//! writer goes on; should its thread stop all the same (a panic past the
//! write, no thread at all, or a thread ended from outside, as the loader
//! ends every other thread at the process's exit), pushes are refused and a
//! wait writes what is left itself: a submission never waits on a writer
//! that stopped. (A thread ended while it held one of the writer's locks,
//! which it holds only briefly (a few instructions, or one fence signal, a
//! kernel call), leaves that lock taken, as any lock at the process's exit:
//! the loader's deadline for the exit then ends the process.)

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Where a job's bytes go: offset `at` of a mapping of card memory.
pub(crate) trait Dest: Send + Sync {
    /// `len` bytes of title memory at `src` to offset `at`, read now; false,
    /// and nothing written, if they do not lie in the mapping.
    fn put(&self, at: usize, src: usize, len: usize) -> bool;
}

/// `len` bytes of title memory at `src`, to write at `at` of `dest`.
pub(crate) struct Job {
    pub(crate) dest: Arc<dyn Dest>,
    pub(crate) at: usize,
    pub(crate) src: usize,
    pub(crate) len: usize,
}

struct Queue {
    jobs: VecDeque<(u64, Job)>,
    /// Bytes waiting in `jobs`.
    waiting: usize,
    /// The sequence number of the last job pushed (0: none yet).
    pushed: u64,
    /// The writer's thread runs.
    started: bool,
    /// The writer's thread sleeps for work: the next push wakes it.
    idle: bool,
}

/// How far a host submission's lists need the writer to have got: every
/// job up to `value` landed and fenced ([`Writer::mark`]).
/// The fence host queues wait on for the writer (`LEONIDA_BUSWRITE_GPU_WAIT`,
/// `Host::behind_writer`), signalled from the CPU.
pub(crate) trait Signaller: Send + Sync {
    /// The fence set to `value`; what failed otherwise.
    fn signal(&self, value: u64) -> Result<(), String>;
    /// A signal failed (`why`): said, and what follows is the owner's.
    fn gone(&self, why: &str);
}

/// The host's fence for the writer (`Host::behind_writer`): host queues
/// wait on it, the writer signals it from the CPU.
pub(crate) struct WriterFence(pub(crate) windows::Win32::Graphics::Direct3D12::ID3D12Fence);

// SAFETY: a D3D12 fence (free-threaded).
unsafe impl Send for WriterFence {}
// SAFETY: as above.
unsafe impl Sync for WriterFence {}

impl Signaller for WriterFence {
    fn signal(&self, value: u64) -> Result<(), String> {
        // SAFETY: the host's fence, set from the CPU.
        unsafe { self.0.Signal(value) }.map_err(|e| e.to_string())
    }

    /// A host queue may wait for a value no one will signal: the run ends,
    /// as where the copy queue's fence cannot be signalled
    /// (`Host::signal_copies`).
    fn gone(&self, why: &str) {
        crate::host::fail(format_args!("the bus writer's fence could not be signalled ({why})"));
    }
}

/// Whether `thread` ended, however it ended: a thread object is signalled
/// once its thread ended (a look of no time).
fn ended(thread: &std::thread::JoinHandle<()>) -> bool {
    #[cfg(windows)]
    let ended = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: a thread's own handle, open for as long as its writer
        // keeps it (for good); a wait of no time.
        unsafe { WaitForSingleObject(thread.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    };
    #[cfg(not(windows))]
    let ended = thread.is_finished();
    ended
}

/// How long a mark a host queue waits for may stay unsignalled before the
/// watch takes the writer over ([`Writer::gpu_fence`]).
pub(crate) const WATCH: Duration = Duration::from_millis(500);

/// How often the watch looks, for a watch of `most`: a quarter of it,
/// between 1 and 25 ms.
fn tick(most: Duration) -> Duration {
    (most / 4).clamp(Duration::from_millis(1), Duration::from_millis(25))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) value: u64,
}

/// What a writer did since its counts were last taken ([`Writer::taken`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Jobs pushed, and their bytes.
    pub(crate) jobs: u64,
    pub(crate) bytes: u64,
    /// Pushes refused (past the limit, or no thread): the caller wrote.
    pub(crate) refused: u64,
    /// Jobs landed whose bytes did not lie in their mapping, or whose
    /// write panicked: nothing, or not all, of them went up.
    pub(crate) failed: u64,
    /// The writer's time on jobs (reads, writes and fences), nanoseconds.
    pub(crate) busy: u64,
    /// Waits asked ([`Writer::wait_for`]), those that found the writer
    /// behind, and the time those waited, nanoseconds.
    pub(crate) asked: u64,
    pub(crate) behind: u64,
    pub(crate) waited: u64,
    /// The longest of those waits, nanoseconds.
    pub(crate) longest: u64,
    /// GPU waits put on the graphics and on the compute queue
    /// ([`Writer::placed`]), and marks wanted that the writer had landed
    /// already ([`Writer::wanted`]).
    pub(crate) placed_graphics: u64,
    pub(crate) placed_compute: u64,
    pub(crate) met: u64,
    /// Signals of the fence, and their time, nanoseconds.
    pub(crate) signals: u64,
    pub(crate) signal_ns: u64,
    /// From the marks wanted to the signals that reached them (the oldest
    /// each), nanoseconds, and the longest.
    pub(crate) lag_ns: u64,
    pub(crate) lag_longest: u64,
    /// The watch's takeovers ([`Writer::gpu_fence`]), and the signals that
    /// failed.
    pub(crate) taken_over: u64,
    pub(crate) failed_signals: u64,
}

/// [`Counts`]' places in [`Writer`]'s counts, past the first nine.
const PLACED_GRAPHICS: usize = 9;
const PLACED_COMPUTE: usize = 10;
const MET: usize = 11;
const SIGNALS: usize = 12;
const SIGNAL_NS: usize = 13;
const LAG_NS: usize = 14;
const LAG_LONGEST: usize = 15;
const TAKEN_OVER: usize = 16;
const FAILED_SIGNALS: usize = 17;

/// The marks host queues were told to wait for ([`Writer::wanted`]):
/// rising, each with when it was wanted; and the last value signalled.
struct Wants {
    marks: VecDeque<(u64, Instant)>,
    signalled: u64,
}

/// What the writer's thread and the waiters for it sleep on: kernel
/// objects, an event for the writer's thread (set by a push that finds it
/// asleep) and a semaphore for the waiters (released by a landing once for
/// each waiter that said it sleeps; a count a waiter did not take, as it saw
/// the job landed first or its time ran out, wakes a later wait once, for
/// nothing). A wait on a kernel object keeps no
/// wait block on the sleeper's stack; a condition variable's does, and a
/// thread ended in that wait (the loader ends every other thread at the
/// process's exit) leaves it on its freed stack for the next wakeup to
/// touch. Made at the first sleep; a handle that could not be made (0)
/// sleeps 1 ms instead.
struct Sleep {
    work: usize,
    landed: usize,
}

impl Sleep {
    fn new() -> Sleep {
        #[cfg(windows)]
        // SAFETY: an auto-reset event, not set, and a semaphore at 0, both
        // unnamed; kept for good.
        let made = unsafe {
            use windows_sys::Win32::System::Threading::{CreateEventW, CreateSemaphoreW};
            Sleep {
                work: CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) as usize,
                landed: CreateSemaphoreW(std::ptr::null(), 0, i32::MAX, std::ptr::null()) as usize,
            }
        };
        #[cfg(not(windows))]
        let made = Sleep { work: 0, landed: 0 };
        if made.work == 0 || made.landed == 0 {
            tracing::warn!(
                event = made.work != 0,
                semaphore = made.landed != 0,
                "the bus writer's sleeps could not be made: its thread and its waiters look every millisecond instead"
            );
        }
        made
    }

    /// Sleeps on `handle` for up to `ms` (`u32::MAX`: no end): whether it
    /// was woken (not at the end of its time).
    fn on(handle: usize, ms: u32) -> bool {
        #[cfg(windows)]
        if handle != 0 {
            use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
            use windows_sys::Win32::System::Threading::WaitForSingleObject;
            // SAFETY: a handle of the writer's own, open for good.
            return unsafe { WaitForSingleObject(handle as _, ms) } == WAIT_OBJECT_0;
        }
        let _ = (handle, ms);
        std::thread::sleep(Duration::from_millis(1));
        false
    }

    /// The writer's thread woken.
    fn wake_writer(&self) {
        #[cfg(windows)]
        if self.work != 0 {
            // SAFETY: the writer's own event, open for good.
            unsafe { windows_sys::Win32::System::Threading::SetEvent(self.work as _) };
        }
    }

    /// `n` waiters woken.
    fn wake_waiters(&self, n: u64) {
        #[cfg(windows)]
        if self.landed != 0 {
            let n = n.min(i32::MAX as u64) as i32;
            // SAFETY: the writer's own semaphore, open for good (past its
            // most, the release fails and changes nothing: the waiters
            // look again within 1 ms).
            unsafe { windows_sys::Win32::System::Threading::ReleaseSemaphore(self.landed as _, n, std::ptr::null_mut()) };
        }
        let _ = n;
    }
}

/// The writer: a queue of jobs and how far its thread got.
pub(crate) struct Writer {
    queue: Mutex<Queue>,
    /// What the writer's thread and its waiters sleep on.
    sleep: OnceLock<Sleep>,
    /// Waiters that said they sleep on `sleep.landed`.
    sleepers: AtomicU64,
    /// How often a waiter was woken by the semaphore (not at the end of its
    /// time): by a landing, or by a count left by an earlier one ([`Sleep`]).
    roused: AtomicU64,
    /// The sequence number of the last job landed and fenced.
    done: AtomicU64,
    /// The sequence number of the last job pushed, stored under the
    /// queue's lock ([`Writer::wait_for_pushed`] reads it with no lock).
    last: AtomicU64,
    /// The writer's thread stopped, or could not be started: pushes are
    /// refused and waits write what is left ([`Writer::drain`]).
    stopped: AtomicBool,
    /// Held by a wait that writes what is left: one at a time, in order.
    draining: Mutex<()>,
    /// The watch takes the writer over, and holds `draining` for it
    /// ([`Writer::take_over`]).
    taking: AtomicBool,
    /// A wait writes what is left, with `draining` or without it past a
    /// watch whose thread was ended while it held it: one at a time.
    writing: AtomicBool,
    /// The writer's thread, once started (never joined: it runs for as long
    /// as the process does).
    thread: OnceLock<std::thread::JoinHandle<()>>,
    /// How often the writer's thread woke from its sleep for work.
    woke: AtomicU64,
    /// Host submissions wait where their lists are sent
    /// ([`Writer::wait_at_send`]).
    at_send: AtomicBool,
    /// The fence host queues wait on for the writer ([`Writer::gpu_fence`]).
    gpu: OnceLock<Box<dyn Signaller>>,
    /// The watch's thread, once started (never joined).
    watcher: OnceLock<std::thread::JoinHandle<()>>,
    /// What the queues wait for, and what was signalled. A leaf lock: only
    /// the fence's signal, and a look of no time whether the writer's thread
    /// is gone, are made under it.
    wants: Mutex<Wants>,
    /// A signal failed: GPU waits are off for good.
    gpu_off: AtomicBool,
    /// The most bytes waiting: a push past it is refused.
    most: usize,
    /// [`Counts`], in its order.
    counts: [AtomicU64; 18],
}

impl Writer {
    pub(crate) const fn new(most: usize) -> Writer {
        Writer {
            queue: Mutex::new(Queue { jobs: VecDeque::new(), waiting: 0, pushed: 0, started: false, idle: false }),
            sleep: OnceLock::new(),
            sleepers: AtomicU64::new(0),
            roused: AtomicU64::new(0),
            done: AtomicU64::new(0),
            last: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            draining: Mutex::new(()),
            taking: AtomicBool::new(false),
            writing: AtomicBool::new(false),
            thread: OnceLock::new(),
            woke: AtomicU64::new(0),
            at_send: AtomicBool::new(false),
            gpu: OnceLock::new(),
            watcher: OnceLock::new(),
            wants: Mutex::new(Wants { marks: VecDeque::new(), signalled: 0 }),
            gpu_off: AtomicBool::new(false),
            most,
            counts: [const { AtomicU64::new(0) }; 18],
        }
    }

    fn add(&self, at: usize, n: u64) {
        self.counts[at].fetch_add(n, Ordering::Relaxed);
    }

    /// The counts since they were last taken, set back to zero.
    pub(crate) fn taken(&self) -> Counts {
        let [
            jobs,
            bytes,
            refused,
            failed,
            busy,
            asked,
            behind,
            waited,
            longest,
            placed_graphics,
            placed_compute,
            met,
            signals,
            signal_ns,
            lag_ns,
            lag_longest,
            taken_over,
            failed_signals,
        ] = self.counts.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
        Counts {
            jobs,
            bytes,
            refused,
            failed,
            busy,
            asked,
            behind,
            waited,
            longest,
            placed_graphics,
            placed_compute,
            met,
            signals,
            signal_ns,
            lag_ns,
            lag_longest,
            taken_over,
            failed_signals,
        }
    }

    /// `job` queued for the writer's thread (started at the first push):
    /// its sequence number; refused, and handed back, when the bytes
    /// waiting would pass the limit, or when the writer stopped or its
    /// thread cannot be started (then for good).
    pub(crate) fn push(&'static self, job: Job) -> Result<u64, Job> {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if self.stopped.load(Ordering::Acquire) || q.waiting.saturating_add(job.len) > self.most {
            drop(q);
            self.add(2, 1);
            return Err(job);
        }
        if !q.started {
            let Ok(thread) = std::thread::Builder::new().name("leonida-buswrite".into()).spawn(move || self.serve()) else {
                self.stopped.store(true, Ordering::Release);
                drop(q);
                self.add(2, 1);
                return Err(job);
            };
            let _ = self.thread.set(thread);
            q.started = true;
        }
        q.pushed += 1;
        let seq = q.pushed;
        q.waiting += job.len;
        self.last.store(seq, Ordering::Release);
        self.add(0, 1);
        self.add(1, job.len as u64);
        q.jobs.push_back((seq, job));
        let asleep = std::mem::take(&mut q.idle);
        drop(q);
        if asleep {
            self.sleeper().wake_writer();
        }
        Ok(seq)
    }

    /// The sequence number of the last job pushed.
    #[cfg(test)]
    pub(crate) fn pushed(&self) -> u64 {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).pushed
    }

    /// Waits until every job pushed before the call has landed and been
    /// fenced ([`Writer::wait_for`]); nothing, and nothing counted, while
    /// none was ever pushed.
    pub(crate) fn wait_for_pushed(&self) -> Option<Duration> {
        match self.last.load(Ordering::Acquire) {
            0 => None,
            seq => self.wait_for(seq),
        }
    }

    /// From now on a host submission takes its mark ([`Writer::mark`]) and
    /// waits where its lists are sent, not before it prepares them; its own
    /// uploads are pushed like any other (`crate::shadow::at_submission`).
    pub(crate) fn wait_at_send(&self) {
        self.at_send.store(true, Ordering::Relaxed);
    }

    /// Whether a host submission waits where its lists are sent: told so,
    /// or given a fence for GPU waits ([`Writer::gpu_fence`]; where those
    /// turn off, it waits at the sends on the CPU).
    pub(crate) fn waits_at_send(&self) -> bool {
        self.at_send.load(Ordering::Relaxed) || self.gpu.get().is_some()
    }

    /// From now on host queues wait for the writer on `fence`, which it
    /// signals from the CPU once it landed a mark a queue waits for
    /// ([`Writer::wanted`]), and host submissions take their mark where
    /// they waited ([`Writer::waits_at_send`]). With it starts a watch
    /// (`leonida-buswrite-watch`) that takes the writer over
    /// ([`Writer::take_over`]) when a queue waits for a writer that stopped,
    /// whose thread is gone, or that landed nothing for `watch`. False, and
    /// nothing changed, if the watch cannot be started or a fence was given
    /// before.
    pub(crate) fn gpu_fence(&'static self, fence: Box<dyn Signaller>, watch: Duration) -> bool {
        if self.gpu.get().is_some() {
            return false;
        }
        let Ok(watcher) = std::thread::Builder::new().name("leonida-buswrite-watch".into()).spawn(move || self.watch(watch)) else {
            return false;
        };
        let _ = self.watcher.set(watcher);
        self.gpu.set(fence).is_ok()
    }

    /// Whether host queues wait for the writer on its fence: given one, no
    /// signal failed, and the writer did not stop.
    pub(crate) fn gpu_waits(&self) -> bool {
        self.gpu.get().is_some() && !self.gpu_off.load(Ordering::Acquire) && !self.stopped.load(Ordering::Acquire)
    }

    /// A host queue is to go behind `mark`: false where a wait for the
    /// fence at `mark.value` goes on the queue (the writer, or the watch,
    /// signals it once landed); true where none is needed: landed or
    /// signalled already (counted met), or, without GPU waits, waited for
    /// here on the CPU (a writer that stopped: what is left written here).
    /// A writer whose thread was ended from outside is stopped here and
    /// waited for on the CPU too: at the process's exit the loader ends every
    /// other thread, the watch with it, and no one would signal.
    ///
    /// No mark is lost: the writer stores how far it got before it takes
    /// [`Wants`] to signal, and this reads it under that lock, so either the
    /// writer finds the mark there or this finds the mark landed.
    pub(crate) fn wanted(&self, mark: Mark) -> bool {
        if self.gpu_waits() {
            let mut w = self.wants.lock().unwrap_or_else(|e| e.into_inner());
            if self.done() >= mark.value || w.signalled >= mark.value {
                drop(w);
                self.add(MET, 1);
                return true;
            }
            if !self.gpu_off.load(Ordering::Acquire) {
                // (A wait of no time, asked only where a wait would go on a
                // queue.)
                if !self.gone() {
                    if w.marks.back().is_none_or(|&(v, _)| v < mark.value) {
                        w.marks.push_back((mark.value, Instant::now()));
                    }
                    return false;
                }
                self.stopped.store(true, Ordering::Release);
            }
        }
        self.wait_for(mark.value);
        true
    }

    /// A GPU wait for the writer was put on host queue `queue`.
    pub(crate) fn placed(&self, queue: usize) {
        self.add(if queue == crate::queues::GRAPHICS { PLACED_GRAPHICS } else { PLACED_COMPUTE }, 1);
    }

    /// The writer (or a wait, or the watch, writing what it left) landed
    /// every job up to `seq`: the marks queues wait for up to it are let
    /// go, and the fence is signalled to `seq`, after a store fence of its
    /// own, if any was waited for and it is not there yet. Under [`Wants`],
    /// so that the fence never goes down whichever thread signals. A signal
    /// that fails turns GPU waits off and is said ([`Signaller::gone`]).
    fn reached(&self, seq: u64) {
        let Some(fence) = self.gpu.get() else { return };
        let mut w = self.wants.lock().unwrap_or_else(|e| e.into_inner());
        let mut asked = None;
        while let Some(&(v, at)) = w.marks.front()
            && v <= seq
        {
            asked.get_or_insert(at);
            w.marks.pop_front();
        }
        let Some(asked) = asked else { return };
        if seq <= w.signalled || self.gpu_off.load(Ordering::Acquire) {
            return;
        }
        // The bytes on the bus before the card can see the value.
        crate::cardwrite::fence();
        let began = Instant::now();
        if let Err(e) = fence.signal(seq) {
            self.gpu_off.store(true, Ordering::Release);
            drop(w);
            self.add(FAILED_SIGNALS, 1);
            fence.gone(&e);
            return;
        }
        w.signalled = seq;
        drop(w);
        let now = Instant::now();
        let lag = now.duration_since(asked).as_nanos() as u64;
        self.add(SIGNALS, 1);
        self.add(SIGNAL_NS, now.duration_since(began).as_nanos() as u64);
        self.add(LAG_NS, lag);
        self.counts[LAG_LONGEST].fetch_max(lag, Ordering::Relaxed);
    }

    /// The watch ([`Writer::gpu_fence`]): every so often ([`tick`]), while
    /// a queue waits for a mark, it takes the writer over when it stopped,
    /// when its thread is gone, or when it is stuck: the oldest mark waited
    /// for `most`, and the writer landed nothing for as long (one that is
    /// slow but landing is left alone). A stuck writer's takeover is said,
    /// with the writer's state.
    fn watch(&'static self, most: Duration) {
        let tick = tick(most);
        let mut moved = (self.done(), Instant::now());
        loop {
            std::thread::sleep(tick);
            let done = self.done();
            if done != moved.0 {
                moved = (done, Instant::now());
            }
            let oldest = self.wants.lock().unwrap_or_else(|e| e.into_inner()).marks.front().map(|&(_, at)| at);
            let Some(at) = oldest else { continue };
            if self.stopped.load(Ordering::Acquire) || self.gone() {
                self.take_over(None);
                continue;
            }
            if at.elapsed() < most || moved.1.elapsed() < most {
                continue;
            }
            tracing::warn!(
                "the bus writer landed nothing for {:.1} ms while a host queue waited for it: the watch lets the job it holds land \
                 for up to {:.1} ms, then writes what is left and signals past it; the writer stops for the rest of the run (later \
                 uploads are written on the title's threads, as with LEONIDA_HOSTCOPY_INPLACE_ASYNC=0), and a job it still holds may \
                 land later over newer bytes of that copy until its next close; meanwhile the waits on the CPU wait for the takeover, \
                 among them a close refused while it holds the copies' lock, so the title's other closes wait too ({})",
                moved.1.elapsed().as_secs_f64() * 1e3,
                most.as_secs_f64() * 1e3,
                self.state()
            );
            self.take_over(Some(most));
        }
    }

    /// The watch takes the writer over: stopped (pushes refused from now
    /// on for the rest of the run, its thread takes no further job); a live
    /// writer's job in hand let land first, for up to `in_hand` (its bytes
    /// are older than what is left); then what is left written here and
    /// every job pushed counted as landed ([`Writer::drain`], which signals
    /// past it). All of it as the one drain under way: a wait on the CPU
    /// that sees the writer stopped waits for the takeover (up to `bound`
    /// plus the drain; a close refused then waits holding the copies' lock,
    /// so the title's other closes wait too), and writes nothing past the
    /// job in hand meanwhile. Counted: a stuck writer's
    /// always, the others' where a queue waited. A destination whose drop
    /// panics does not end the watch.
    fn take_over(&self, in_hand: Option<Duration>) {
        self.taking.store(true, Ordering::Release);
        let one = self.draining.lock().unwrap_or_else(|e| e.into_inner());
        let counted = in_hand.is_some() || !self.wants.lock().unwrap_or_else(|e| e.into_inner()).marks.is_empty();
        // (Before anybody can see that it stopped, or is signalled past it.)
        if counted {
            self.add(TAKEN_OVER, 1);
        }
        self.stopped.store(true, Ordering::Release);
        if let Some(bound) = in_hand {
            self.let_land(bound);
        }
        while std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.drain_left())).is_err() {}
        drop(one);
        self.taking.store(false, Ordering::Release);
    }

    /// Once the writer is stopped (it takes no further job): waits up to
    /// `bound` for the job its thread holds, if any, to land, that is for
    /// every job before the first one left in the queue. Looked at every
    /// millisecond, in no wait on a lock or a condition variable: a thread
    /// ended in such a wait (the loader ends every other thread at the
    /// process's exit) leaves its wait block, on its freed stack, for the
    /// next wakeup to touch.
    fn let_land(&self, bound: Duration) {
        let before = {
            let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.jobs.front().map_or(q.pushed, |&(seq, _)| seq - 1)
        };
        let until = Instant::now() + bound;
        while self.done() < before && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Where the writer is, for a warning: how far it got, what was pushed
    /// and signalled, the marks queues wait for, the jobs waiting.
    pub(crate) fn state(&self) -> String {
        let (marks, oldest, signalled) = {
            let w = self.wants.lock().unwrap_or_else(|e| e.into_inner());
            (w.marks.len(), w.marks.front().map(|&(_, at)| at.elapsed()), w.signalled)
        };
        let (jobs, waiting) = {
            let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            (q.jobs.len(), q.waiting)
        };
        format!(
            "bus writer: done {}, last {}, signalled {signalled}, {marks} marks waited for{}, {jobs} jobs ({waiting} bytes) waiting{}",
            self.done(),
            self.last.load(Ordering::Acquire),
            oldest.map(|d| format!(" (the oldest {:.1} ms)", d.as_secs_f64() * 1e3)).unwrap_or_default(),
            if self.stopped.load(Ordering::Acquire) { ", stopped" } else { "" },
        )
    }

    /// What a host submission's lists need landed: every job pushed so
    /// far, `None` when nothing is left to wait for (none pushed, or all
    /// landed).
    pub(crate) fn mark(&self) -> Option<Mark> {
        let value = self.last.load(Ordering::Acquire);
        if value == 0 || self.done() >= value {
            return None;
        }
        Some(Mark { value })
    }

    /// Before a host submission's lists go: its mark, where it waits at
    /// the sends (nothing waited here); else every job pushed before now on
    /// the bus, and no mark.
    pub(crate) fn before_lists(&self) -> Option<Mark> {
        if self.waits_at_send() {
            return self.mark();
        }
        self.wait_for_pushed();
        None
    }

    /// The sequence number of the last job landed and fenced.
    pub(crate) fn done(&self) -> u64 {
        self.done.load(Ordering::Acquire)
    }

    /// Waits until every job up to `seq` has landed and been fenced: the
    /// time waited, `None` when nothing was left (no clock is read).
    pub(crate) fn wait_for(&self, seq: u64) -> Option<Duration> {
        self.add(5, 1);
        if self.done() >= seq {
            return None;
        }
        let began = Instant::now();
        while self.done() < seq {
            if self.stopped.load(Ordering::Acquire) {
                self.drain();
                continue;
            }
            // (No wakeup is lost: this says it sleeps before it looks at
            // `done` again, and the writer stores `done` before it looks at
            // who sleeps, so either this sees the job landed or the writer
            // wakes it. The time is a safety net, and sees a writer that
            // stopped, or whose thread is gone.)
            self.sleepers.fetch_add(1, Ordering::SeqCst);
            let woken = self.done.load(Ordering::SeqCst) < seq && Sleep::on(self.sleeper().landed, 1);
            self.sleepers.fetch_sub(1, Ordering::SeqCst);
            if woken {
                self.roused.fetch_add(1, Ordering::Relaxed);
            }
            // A thread ended from outside (at the process's exit the loader
            // ends every other thread, `TerminateThread`) sets no `stopped`:
            // seen gone, the writer is stopped all the same. Asked only once
            // a wait timed out: no system call while the writer keeps up.
            if !woken && self.done() < seq && self.gone() {
                self.stopped.store(true, Ordering::Release);
            }
        }
        let waited = began.elapsed();
        self.add(6, 1);
        self.add(7, waited.as_nanos() as u64);
        self.counts[8].fetch_max(waited.as_nanos() as u64, Ordering::Relaxed);
        Some(waited)
    }

    /// One job: the title's bytes read and written now, then the store
    /// fence; the time it took is counted. A write that panics loses its
    /// bytes and is counted.
    fn run(&self, job: &Job) {
        let began = Instant::now();
        let landed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.dest.put(job.at, job.src, job.len)));
        crate::cardwrite::fence();
        if !matches!(landed, Ok(true)) {
            self.add(3, 1);
        }
        self.add(4, began.elapsed().as_nanos() as u64);
    }

    /// How far the writer got: `seq`, its bytes out of the waiting count,
    /// and the waiters woken.
    fn landed(&self, seq: u64, len: usize) {
        {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.waiting = q.waiting.saturating_sub(len);
        }
        self.done.fetch_max(seq, Ordering::SeqCst);
        let sleepers = self.sleepers.load(Ordering::SeqCst);
        if sleepers > 0 {
            self.sleeper().wake_waiters(sleepers);
        }
    }

    /// What the writer's thread and its waiters sleep on ([`Sleep`]).
    fn sleeper(&self) -> &Sleep {
        self.sleep.get_or_init(Sleep::new)
    }

    /// The writer's thread was started and is gone: ended from outside
    /// (one that stops on its own sets `stopped`). A thread object is
    /// signalled once its thread ended, however it ended.
    fn gone(&self) -> bool {
        self.thread.get().is_some_and(ended)
    }

    /// The jobs left by a writer that stopped, written by the calling
    /// thread in the order pushed (one such thread at a time). Once none is
    /// left, every job pushed counts as landed: a job the writer's thread
    /// held when it was ended from outside ([`Writer::gone`]) never lands,
    /// and a wait for it must not last for ever (no job is pushed once the
    /// writer stopped). A queue waiting on the writer's fence is signalled
    /// past each job written, and past them all at the end.
    ///
    /// While the watch takes the writer over it holds the lock, and the
    /// loader may end it there at the process's exit: then this waits for
    /// the lock with looks and sleeps (no wait block left behind, as in
    /// [`Writer::let_land`]), and once the watch's thread is gone it writes
    /// what is left without the lock, rather than wait for the lock until
    /// the loader's deadline. One wait at a time writes, with the lock or
    /// past the ended watch without it (`writing`; a watch ended after it let
    /// the lock go but before it said its takeover was over leaves both
    /// possible), the others waiting for it as for the lock.
    fn drain(&self) {
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let mut first = true;
        loop {
            let one = if first && !self.taking.load(Ordering::Acquire) {
                Some(self.draining.lock().unwrap_or_else(|e| e.into_inner()))
            } else {
                match self.draining.try_lock() {
                    Ok(one) => Some(one),
                    Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
                    Err(std::sync::TryLockError::WouldBlock) => None,
                }
            };
            first = false;
            let past = one.is_none() && self.watcher.get().is_some_and(ended);
            if (one.is_some() || past) && self.writing.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                let _done = Done(&self.writing);
                self.drain_left();
                drop(one);
                return;
            }
            drop(one);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// [`Writer::drain`]'s writes, with its lock held (or no other thread
    /// left: the watch ended in a takeover at the process's exit).
    fn drain_left(&self) {
        loop {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let Some((seq, job)) = q.jobs.pop_front() else {
                let pushed = q.pushed;
                drop(q);
                self.landed(pushed, 0);
                self.reached(pushed);
                return;
            };
            drop(q);
            self.run(&job);
            self.landed(seq, job.len);
            self.reached(seq);
        }
    }

    /// The writer's thread: each job in the order pushed, then the store
    /// fence, then how far it got, for as long as the process runs. Should
    /// it stop on a panic all the same, the job it held counts as landed
    /// (its write ran: a panic is caught there), the writer is marked
    /// stopped and the waiters are woken to write what is left (and a queue
    /// waiting on the fence is signalled past that job: the watch writes
    /// the rest). Once the watch took it over, it takes no further job.
    fn serve(&'static self) {
        struct Stop(&'static Writer, std::cell::Cell<(u64, usize)>);
        impl Drop for Stop {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.stopped.store(true, Ordering::Release);
                    let (seq, len) = self.1.get();
                    self.0.landed(seq, len);
                    self.0.reached(seq);
                }
            }
        }
        let stop = Stop(self, std::cell::Cell::new((0, 0)));
        loop {
            let (seq, job) = {
                let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    // Taken over by the watch: what is left is its own.
                    if self.stopped.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(next) = q.jobs.pop_front() {
                        break next;
                    }
                    // Asleep until a push: it sets the event once it saw
                    // `idle` (under this lock), so none is missed.
                    q.idle = true;
                    drop(q);
                    Sleep::on(self.sleeper().work, u32::MAX);
                    self.woke.fetch_add(1, Ordering::Relaxed);
                    q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.idle = false;
                }
            };
            stop.1.set((seq, job.len));
            // The title's bytes are read here, now.
            self.run(&job);
            self.landed(seq, job.len);
            // The queues that wait for it told, before its teardown.
            self.reached(seq);
            stop.1.set((0, 0));
            // The destination is let go once its bytes landed and the waits
            // were told: a wait does not pay for its teardown.
            drop(job);
        }
    }
}

/// The bus writer of host copies written in place
/// (`LEONIDA_HOSTCOPY_INPLACE_ASYNC`, `crate::shadow`): 64 MiB waiting at
/// most.
pub(crate) static HOST_COPIES: Writer = Writer::new(64 << 20);

/// The writer of the large closes staged beside the title's thread
/// (`LEONIDA_CLOSES_BESIDE`, `crate::shadow`): its jobs write upload memory,
/// which the submission that takes their copies waits for as it takes them
/// (`crate::shadow::owned_sends`).
pub(crate) static STAGED: Writer = Writer::new(64 << 20);

/// Before a host submission's lists go (`Host::submit`, after the fed
/// heap's writes in flight are met): every job pushed to [`HOST_COPIES`]
/// before now is on the bus ([`Writer::before_lists`]), or, where it waits
/// at the sends, the mark it waits for there (`Host::behind_writer`). Two
/// loads while nothing was ever pushed.
///
/// No work of the layer's own that goes to the card before this wait, nor
/// the relay's fetch, reads or writes a host copy written in place. The
/// submission's earlier sends (the pieces', the texture events' and the
/// mips' uploads, the uploads queued for host copies, the fed heap's copies,
/// the copy slabs' clears) copy upload memory into textures and into copies
/// that are not written in place: a copy written in place queues no send
/// (`crate::shadow`'s `upload_in_place` and `spans_up`), and its maker never
/// places it in a copy slab. The relay's fetch and the card's compares read
/// only copies in the card's own memory (`Shadow::carded`), which only a
/// mirrored title buffer is (`crate::shadow`'s
/// `host_copies_in_place_are_never_copies_in_the_cards_memory`). Where the
/// wait is made at the sends, what goes to the card between the mark and
/// that wait reads none either: the tile mappings (`crate::sparse`,
/// `crate::poolheap`), the sends of copies in the card's own memory
/// (`Host::card_before`), the signal of the sends; card_before's copies
/// between host copies go behind the mark first.
pub(crate) fn before_lists() -> Option<Mark> {
    HOST_COPIES.before_lists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Condvar;
    use std::sync::atomic::AtomicBool;

    /// A destination over the test's own memory, that a test can hold
    /// shut, and that notes when it is dropped.
    struct Mem {
        bytes: Mutex<Vec<u8>>,
        open: (Mutex<bool>, Condvar),
        dropped: Arc<AtomicBool>,
    }

    impl Mem {
        fn new(len: usize, open: bool) -> (Arc<Mem>, Arc<AtomicBool>) {
            let dropped = Arc::new(AtomicBool::new(false));
            let mem = Arc::new(Mem {
                bytes: Mutex::new(vec![0; len]),
                open: (Mutex::new(open), Condvar::new()),
                dropped: dropped.clone(),
            });
            (mem, dropped)
        }

        fn open(&self) {
            *self.open.0.lock().unwrap() = true;
            self.open.1.notify_all();
        }

        fn now(&self) -> Vec<u8> {
            self.bytes.lock().unwrap().clone()
        }
    }

    impl Drop for Mem {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl Dest for Mem {
        fn put(&self, at: usize, src: usize, len: usize) -> bool {
            let mut open = self.open.0.lock().unwrap();
            while !*open {
                open = self.open.1.wait(open).unwrap();
            }
            drop(open);
            let mut mine = self.bytes.lock().unwrap();
            let Some(to) = mine.get_mut(at..at + len) else { return false };
            // SAFETY: the tests' sources live for the whole run (`source`).
            to.copy_from_slice(unsafe { std::slice::from_raw_parts(src as *const u8, len) });
            true
        }
    }

    /// A destination whose every write panics.
    struct Panics;

    impl Dest for Panics {
        fn put(&self, _: usize, _: usize, _: usize) -> bool {
            panic!("a write that panics (test)");
        }
    }

    /// A writer of a test's own, for the test's whole run.
    fn a_writer(most: usize) -> &'static Writer {
        Box::leak(Box::new(Writer::new(most)))
    }

    /// Bytes standing in for title memory, alive for the test's whole run.
    fn source(bytes: &[u8]) -> &'static mut [u8] {
        Box::leak(bytes.to_vec().into_boxed_slice())
    }

    fn job(dest: &Arc<Mem>, at: usize, bytes: &[u8]) -> Job {
        let src = source(bytes);
        Job { dest: dest.clone(), at, src: src.as_ptr() as usize, len: src.len() }
    }

    #[test]
    fn a_job_lands_and_the_writer_says_it_got_there() {
        let w = a_writer(1 << 20);
        let (mem, _) = Mem::new(8, true);
        let seq = w.push(job(&mem, 2, &[1, 2, 3])).ok().expect("queued");
        assert_eq!((seq, w.pushed()), (1, 1));
        w.wait_for(seq);
        assert_eq!(w.done(), 1);
        assert_eq!(mem.now(), [0, 0, 1, 2, 3, 0, 0, 0]);
    }

    #[test]
    fn jobs_land_in_the_order_pushed_and_a_later_one_of_the_same_bytes_wins() {
        let w = a_writer(1 << 20);
        let (mem, _) = Mem::new(4, true);
        w.push(job(&mem, 0, &[1, 1, 1, 1])).ok().expect("queued");
        w.push(job(&mem, 1, &[2, 2])).ok().expect("queued");
        let last = w.push(job(&mem, 2, &[3, 3])).ok().expect("queued");
        assert_eq!(last, 3);
        w.wait_for(last);
        assert_eq!(mem.now(), [1, 2, 3, 3]);
    }

    /// The title's bytes are read when the writer gets to the job, not
    /// when it is pushed: what the title wrote meanwhile goes up.
    #[test]
    fn a_job_reads_its_source_when_it_runs() {
        let w = a_writer(1 << 20);
        let (mem, _) = Mem::new(4, false);
        let src = source(&[1, 1, 1, 1]);
        let seq = w.push(Job { dest: mem.clone(), at: 0, src: src.as_ptr() as usize, len: 4 }).ok().expect("queued");
        // SAFETY: the writer reads the source only once `mem` is opened.
        unsafe { std::ptr::write_bytes(src.as_mut_ptr(), 9, 4) };
        mem.open();
        w.wait_for(seq);
        assert_eq!(mem.now(), [9, 9, 9, 9]);
    }

    #[test]
    fn nothing_left_to_wait_for_reads_no_clock() {
        let w = a_writer(1 << 20);
        assert_eq!(w.wait_for(0), None);
        let (mem, _) = Mem::new(4, true);
        let seq = w.push(job(&mem, 0, &[9])).ok().expect("queued");
        let deadline = Instant::now() + Duration::from_secs(5);
        while w.done() < seq {
            assert!(Instant::now() < deadline, "the job never landed");
            std::thread::yield_now();
        }
        assert_eq!(w.wait_for(seq), None, "already landed");
    }

    #[test]
    fn a_wait_lasts_until_the_writer_got_there_and_says_how_long() {
        let w = a_writer(1 << 20);
        let (mem, _) = Mem::new(4, false);
        let seq = w.push(job(&mem, 0, &[5, 6])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
        asked(w, 1);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err(), "still waiting while the writer is held");
        assert_eq!(w.done(), 0);
        mem.open();
        let waited = rx.recv_timeout(Duration::from_secs(5)).expect("returned once the job landed");
        assert!(waited.is_some_and(|d| d > Duration::ZERO), "it waited, and says so: {waited:?}");
        assert_eq!(mem.now(), [5, 6, 0, 0]);
    }

    #[test]
    fn past_the_limit_a_push_is_handed_back() {
        let w = a_writer(10);
        let (mem, _) = Mem::new(32, false);
        w.push(job(&mem, 0, &[1; 6])).ok().expect("6 of 10");
        let back = w.push(job(&mem, 8, &[2; 6])).err().expect("12 would pass 10");
        assert_eq!((back.at, back.len, w.pushed()), (8, 6, 1));
        mem.open();
        w.wait_for(1);
        w.push(job(&mem, 8, &[2; 6])).ok().expect("room again once landed");
    }

    #[test]
    fn a_job_keeps_its_destination_until_it_landed() {
        let w = a_writer(1 << 20);
        let (mem, dropped) = Mem::new(4, false);
        let seq = w.push(job(&mem, 0, &[7])).ok().expect("queued");
        let held = Arc::downgrade(&mem);
        drop(mem);
        assert!(!dropped.load(Ordering::SeqCst), "the job holds it");
        held.upgrade().expect("alive").open();
        w.wait_for(seq);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !dropped.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(dropped.load(Ordering::SeqCst), "let go once landed");
    }

    /// A write that panics loses its own bytes, is counted, and stops
    /// nothing: the wait for it returns and later jobs still land.
    #[test]
    fn a_job_whose_write_panics_is_counted_and_the_writer_goes_on() {
        let w = a_writer(1 << 20);
        let src = source(&[1]);
        let bad = w.push(Job { dest: Arc::new(Panics), at: 0, src: src.as_ptr() as usize, len: 1 }).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(bad)).unwrap());
        rx.recv_timeout(Duration::from_secs(5)).expect("the wait returned");
        let (mem, _) = Mem::new(2, true);
        let good = w.push(job(&mem, 0, &[4, 4])).ok().expect("queued");
        w.wait_for(good);
        assert_eq!(mem.now(), [4, 4]);
        assert_eq!(w.taken().failed, 1);
    }

    /// A destination whose drop panics (the last reference is the job's).
    struct DropPanics;

    impl Dest for DropPanics {
        fn put(&self, _: usize, _: usize, _: usize) -> bool {
            true
        }
    }

    impl Drop for DropPanics {
        fn drop(&mut self) {
            panic!("a destination whose drop panics (test)");
        }
    }

    /// A writer whose thread stops (here: a panic past the write, in the
    /// drop of a job's destination) leaves nobody waiting: a wait writes
    /// what is left itself, and later pushes are refused, so their callers
    /// write as without the writer.
    #[test]
    fn a_writer_that_stops_hands_its_jobs_to_the_waiters_and_refuses_pushes() {
        let w = a_writer(1 << 20);
        let (first, _) = Mem::new(2, false);
        w.push(job(&first, 0, &[1, 1])).ok().expect("queued, held");
        let src = source(&[0]);
        w.push(Job { dest: Arc::new(DropPanics), at: 0, src: src.as_ptr() as usize, len: 1 }).ok().expect("queued");
        let (after, _) = Mem::new(2, true);
        let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued behind it");
        first.open();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
        rx.recv_timeout(Duration::from_secs(5)).expect("the wait returned");
        assert_eq!((first.now(), after.now()), (vec![1, 1], vec![3, 3]), "every job landed");
        assert!(w.done() >= last);
        let refused = w.push(job(&after, 0, &[4, 4])).err().expect("refused once stopped");
        assert_eq!(refused.len, 2);
        assert!(w.taken().refused >= 1);
    }

    /// A destination whose write says it got there, then sleeps for good:
    /// a writer's thread in it holds none of the writer's locks.
    #[cfg(windows)]
    struct Sleeps(AtomicBool);

    #[cfg(windows)]
    impl Dest for Sleeps {
        fn put(&self, _: usize, _: usize, _: usize) -> bool {
            self.0.store(true, Ordering::SeqCst);
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
    }

    /// `w`'s thread, ended from outside while it writes `held`'s job, as
    /// the loader ends every other thread at the process's exit
    /// (`TerminateThread`): nothing sets `stopped`, and the job never lands.
    #[cfg(windows)]
    fn end_the_writers_thread(w: &'static Writer, held: &Sleeps) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{INFINITE, TerminateThread, WaitForSingleObject};
        let deadline = Instant::now() + Duration::from_secs(5);
        while !held.0.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the writer never got to the job");
            std::thread::yield_now();
        }
        // Asleep in the kernel by then.
        std::thread::sleep(Duration::from_millis(50));
        let thread = w.thread.get().expect("the writer's thread").as_raw_handle();
        // SAFETY: the writer's own thread, asleep in the test's destination
        // with no lock held; its handle stays open (the writer keeps it).
        unsafe {
            assert_ne!(TerminateThread(thread, 0), 0, "ended");
            WaitForSingleObject(thread, INFINITE);
        }
    }

    /// The watch's thread, ended from outside while it waits for a stuck
    /// writer's job in hand in a takeover (so holding the drain's lock), as
    /// the loader ends every other thread at the process's exit.
    #[cfg(windows)]
    fn end_the_watch_in_a_takeover(w: &'static Writer) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{INFINITE, TerminateThread, WaitForSingleObject};
        taken_over(w);
        let thread = w.watcher.get().expect("the watch's thread").as_raw_handle();
        // SAFETY: the watch's own thread, in its timed wait for the job in
        // hand; its handle stays open (the writer keeps it).
        unsafe {
            assert_ne!(TerminateThread(thread, 0), 0, "ended");
            WaitForSingleObject(thread, INFINITE);
        }
    }

    /// A thread of the test's, ended from outside where it sleeps (as the
    /// loader ends every other thread at the process's exit).
    #[cfg(windows)]
    fn end_thread(thread: &std::thread::JoinHandle<()>) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{INFINITE, TerminateThread, WaitForSingleObject};
        // SAFETY: a thread of the test's, asleep in a wait; its handle stays
        // open (its join handle keeps it).
        unsafe {
            assert_ne!(TerminateThread(thread.as_raw_handle(), 0), 0, "ended");
            WaitForSingleObject(thread.as_raw_handle(), INFINITE);
        }
    }

    /// A destination that says how many of its writes ran at once at most.
    struct Tracked {
        inside: std::sync::atomic::AtomicUsize,
        most: std::sync::atomic::AtomicUsize,
        mem: Arc<Mem>,
    }

    impl Dest for Tracked {
        fn put(&self, at: usize, src: usize, len: usize) -> bool {
            let now = self.inside.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(20));
            let wrote = self.mem.put(at, src, len);
            self.inside.fetch_sub(1, Ordering::SeqCst);
            wrote
        }
    }

    /// Two waits on the CPU after the watch was ended in a takeover: one at
    /// a time writes what is left without the drain's lock, in order.
    #[test]
    fn a_second_wait_past_an_ended_watch_waits_for_the_first() {
        #[cfg(windows)]
        {
            let (w, _fence) = a_writer_with_fence(1 << 20, Duration::from_secs(2));
            let (shared, _) = Mem::new(2, true);
            let gated = Gated::over(&shared);
            let older = source(&[1, 1]);
            w.push(Job { dest: gated.clone(), at: 0, src: older.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
            let (after, _) = Mem::new(2, true);
            let tracked = Arc::new(Tracked {
                inside: std::sync::atomic::AtomicUsize::new(0),
                most: std::sync::atomic::AtomicUsize::new(0),
                mem: after.clone(),
            });
            let mut last = 0;
            for k in 2..8u8 {
                let bytes = source(&[k, k]);
                last = w.push(Job { dest: tracked.clone(), at: 0, src: bytes.as_ptr() as usize, len: 2 }).ok().expect("queued");
            }
            assert!(!w.wanted(Mark { value: last }));
            end_the_watch_in_a_takeover(w);
            let (tx, rx) = std::sync::mpsc::channel();
            for _ in 0..2 {
                let tx = tx.clone();
                std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
            }
            for _ in 0..2 {
                rx.recv_timeout(Duration::from_secs(10)).expect("back");
            }
            assert_eq!(tracked.most.load(Ordering::SeqCst), 1, "one thread at a time writes without the drain's lock");
            assert_eq!(after.now(), [7, 7], "in the order pushed");
            gated.open();
        }
    }

    /// The writer's thread ended while idle, asleep waiting for work: a push
    /// then does not touch what that sleep left behind, and a wait writes
    /// the job itself.
    #[test]
    fn a_push_after_the_idle_writers_thread_was_ended_is_written_by_a_wait() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let (first, _) = Mem::new(2, true);
            let seq = w.push(job(&first, 0, &[1, 1])).ok().expect("queued");
            w.wait_for(seq);
            // Idle by then: asleep, waiting for work.
            std::thread::sleep(Duration::from_millis(100));
            end_thread(w.thread.get().expect("the writer's thread"));
            let (after, _) = Mem::new(2, true);
            let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued: nothing told the queue the thread is gone");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).expect("back: the wait wrote it");
            assert_eq!(after.now(), [3, 3]);
        }
    }

    /// A waiter ended in its wait for a job to land: the writer's landing
    /// does not touch what that wait left behind, and the other waiters, and
    /// later ones, are back as before.
    #[test]
    fn a_waiter_ended_in_its_wait_leaves_the_writer_and_the_other_waiters_working() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let (shared, _) = Mem::new(2, true);
            let gated = Gated::over(&shared);
            let older = source(&[1, 1]);
            let seq = w.push(Job { dest: gated.clone(), at: 0, src: older.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
            let waiter = std::thread::spawn(move || {
                w.wait_for(seq);
            });
            asked(w, 1);
            // In its wait by then.
            std::thread::sleep(Duration::from_millis(50));
            end_thread(&waiter);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
            asked(w, 2);
            gated.open();
            rx.recv_timeout(Duration::from_secs(5)).expect("back once landed");
            let (after, _) = Mem::new(2, true);
            let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).expect("a later wait is back too");
            assert_eq!(after.now(), [3, 3]);
        }
    }

    /// A waiter asleep while the writer lands its job is woken by the
    /// landing, not at the end of its time (the time is only a safety net).
    #[test]
    fn a_landing_wakes_the_waiters_asleep() {
        let w = a_writer(1 << 20);
        for round in 0..3u8 {
            let (shared, _) = Mem::new(2, true);
            let gated = Gated::over(&shared);
            let bytes = source(&[round, round]);
            let seq = w.push(Job { dest: gated.clone(), at: 0, src: bytes.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
            asked(w, u64::from(round) + 1);
            // Asleep in its wait by then.
            std::thread::sleep(Duration::from_millis(30));
            gated.open();
            rx.recv_timeout(Duration::from_secs(5)).expect("back");
        }
        // (A landing between two of a waiter's sleeps finds none asleep:
        // three rounds, one woken at least.)
        assert!(w.roused.load(Ordering::SeqCst) >= 1, "woken by a landing");
    }

    /// A waiter on a held job sleeps, after a landing woke another one: with
    /// nothing landed it is not woken (only its time ends each sleep). A
    /// count of sleepers gone wrong would leave the semaphore full and every
    /// later wait looping instead of sleeping.
    #[test]
    fn a_waiter_on_a_held_job_sleeps_after_a_landing() {
        let w = a_writer(1 << 20);
        let (m, _) = Mem::new(2, true);
        let first = Gated::over(&m);
        let a = source(&[1, 1]);
        let seq = w.push(Job { dest: first.clone(), at: 0, src: a.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
        asked(w, 1);
        std::thread::sleep(Duration::from_millis(30));
        first.open();
        rx.recv_timeout(Duration::from_secs(5)).expect("back once landed");
        let second = Gated::over(&m);
        let b = source(&[2, 2]);
        let seq = w.push(Job { dest: second.clone(), at: 0, src: b.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
        asked(w, 2);
        let before = w.roused.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(100));
        let woken = w.roused.load(Ordering::SeqCst) - before;
        second.open();
        rx.recv_timeout(Duration::from_secs(5)).expect("back once landed");
        assert!(woken <= 2, "{woken} wake-ups in 100 ms with nothing landed");
    }

    /// g4: a watch ended between letting the drain's lock go and saying its
    /// takeover is over leaves the lock free and `taking` said: a wait that
    /// takes the lock and one that writes past the ended watch write one at
    /// a time, in order. (The writer's thread holds the gated job first: a
    /// writer stopped before it took it leaves it to the waits, which would
    /// then wait on the gate the test opens only after them.)
    #[test]
    fn a_wait_with_the_lock_and_one_past_an_ended_watch_write_one_at_a_time() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let (shared, _) = Mem::new(2, true);
            let gated = Gated::over(&shared);
            let held = source(&[1, 1]);
            w.push(Job { dest: gated.clone(), at: 0, src: held.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
            let deadline = Instant::now() + Duration::from_secs(5);
            while !w.queue.lock().unwrap().jobs.is_empty() {
                assert!(Instant::now() < deadline, "the writer's thread never took the gated job: {}", w.state());
                std::thread::sleep(Duration::from_millis(1));
            }
            let (after, _) = Mem::new(2, true);
            let tracked = Arc::new(Tracked {
                inside: std::sync::atomic::AtomicUsize::new(0),
                most: std::sync::atomic::AtomicUsize::new(0),
                mem: after.clone(),
            });
            let mut last = 0;
            for k in 2..8u8 {
                let bytes = source(&[k, k]);
                last = w.push(Job { dest: tracked.clone(), at: 0, src: bytes.as_ptr() as usize, len: 2 }).ok().expect("queued");
            }
            let ended = std::thread::spawn(|| {});
            while !ended.is_finished() {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(w.watcher.set(ended).is_ok(), "a watch of the test's own, ended");
            w.taking.store(true, Ordering::SeqCst);
            w.stopped.store(true, Ordering::SeqCst);
            let (tx, rx) = std::sync::mpsc::channel();
            for _ in 0..2 {
                let tx = tx.clone();
                std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
            }
            for _ in 0..2 {
                rx.recv_timeout(Duration::from_secs(10)).expect("back");
            }
            assert_eq!(tracked.most.load(Ordering::SeqCst), 1, "one at a time, with the lock or past the ended watch");
            assert_eq!(after.now(), [7, 7], "in the order pushed");
            gated.open();
        }
    }

    /// g3: a sleep that could not be made (its handles), so looks every
    /// millisecond instead, is said once.
    #[test]
    fn a_sleep_that_could_not_be_made_is_said() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let from = code.find("\n    fn new() -> Sleep {").expect("Sleep::new");
        let body = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        assert!(body.contains("tracing::warn!("), "{body}");
        assert!(body.contains("every millisecond"), "{body}");
    }

    /// The idle writer sleeps until a push wakes it: no wake-up while idle
    /// (it does not look for work on a clock), one for a push that finds it
    /// asleep.
    #[test]
    fn the_idle_writer_sleeps_until_a_push() {
        let w = a_writer(1 << 20);
        let (m, _) = Mem::new(2, true);
        let seq = w.push(job(&m, 0, &[1, 1])).ok().expect("queued");
        w.wait_for(seq);
        std::thread::sleep(Duration::from_millis(50));
        let before = w.woke.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(w.woke.load(Ordering::SeqCst), before, "no wake-up in 300 ms idle");
        let seq = w.push(job(&m, 0, &[2, 2])).ok().expect("queued");
        w.wait_for(seq);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(w.woke.load(Ordering::SeqCst) - before, 1, "one for the push");
        assert_eq!(m.now(), [2, 2]);
    }

    /// At the process's exit the loader may end the watch in a takeover,
    /// holding the drain's lock: a wait asked then on the CPU (the loader's
    /// thread, alone by then) still writes what is left and is back, instead
    /// of waiting for that lock until the loader's deadline.
    #[test]
    fn a_wait_after_the_watch_was_ended_in_a_takeover_writes_what_is_left() {
        #[cfg(windows)]
        {
            let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_secs(2));
            let (shared, _) = Mem::new(2, true);
            let gated = Gated::over(&shared);
            let older = source(&[1, 1]);
            w.push(Job { dest: gated.clone(), at: 0, src: older.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
            let (after, _) = Mem::new(2, true);
            let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued");
            assert!(!w.wanted(Mark { value: last }));
            end_the_watch_in_a_takeover(w);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).expect("back: written here, not left to the loader's deadline");
            assert_eq!(after.now(), [3, 3], "what was left, written here");
            assert!(fence.reaches(last, Duration::from_secs(5)), "{}", w.state());
            // (The writer's thread, still held, is let go: a test's end.)
            gated.open();
        }
    }

    /// A writer whose thread was ended from outside (at the process's exit)
    /// leaves nobody waiting either: a wait sees that the thread is gone,
    /// writes what is left itself, and later pushes are refused.
    #[test]
    fn a_writer_whose_thread_was_ended_hands_its_jobs_to_the_waiters() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let held = Arc::new(Sleeps(AtomicBool::new(false)));
            w.push(Job { dest: held.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
            end_the_writers_thread(w, &held);
            let (after, _) = Mem::new(2, true);
            let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued: nothing told the writer's queue");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).expect("the wait returned");
            assert_eq!(after.now(), [3, 3], "the job left, written by the wait");
            assert!(w.done() >= last);
            w.push(job(&after, 0, &[4, 4])).err().expect("refused once the thread is seen gone");
        }
    }

    /// A wait for the very job the ended thread held returns too: that job
    /// never lands (its thread is gone), and nothing is left to write.
    #[test]
    fn a_wait_for_the_job_an_ended_writer_held_returns() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let held = Arc::new(Sleeps(AtomicBool::new(false)));
            let seq = w.push(Job { dest: held.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
            end_the_writers_thread(w, &held);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).expect("the wait returned");
            assert!(w.done() >= seq);
        }
    }

    /// A destination whose drop waits until the test lets it go.
    struct SlowDrop(Arc<(Mutex<bool>, Condvar)>);

    impl Dest for SlowDrop {
        fn put(&self, _: usize, _: usize, _: usize) -> bool {
            true
        }
    }

    impl Drop for SlowDrop {
        fn drop(&mut self) {
            let (go, cv) = &*self.0;
            let mut go = go.lock().unwrap();
            while !*go {
                go = cv.wait(go).unwrap();
            }
        }
    }

    /// A wait returns once the job's bytes are on the bus, not once its
    /// destination is let go: the writer publishes how far it got first.
    #[test]
    fn a_wait_returns_before_the_writer_lets_the_destination_go() {
        let w = a_writer(1 << 20);
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let src = source(&[0]);
        let seq = w.push(Job { dest: Arc::new(SlowDrop(gate.clone())), at: 0, src: src.as_ptr() as usize, len: 1 }).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
        let returned = rx.recv_timeout(Duration::from_secs(5));
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        returned.expect("the wait returned while the drop was still held");
    }

    /// The counts say what was pushed, refused, failed and waited, and
    /// start again from zero once taken.
    #[test]
    fn the_counts_say_what_the_writer_did_and_start_again_once_taken() {
        let w = a_writer(8);
        let (mem, _) = Mem::new(16, false);
        let first = w.push(job(&mem, 0, &[1; 5])).ok().expect("queued");
        w.push(job(&mem, 5, &[1; 5])).err().expect("refused: 10 would pass 8");
        let outside = w.push(job(&mem, 14, &[1; 3])).ok().expect("queued, lands outside");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(outside)).unwrap());
        asked(w, 1);
        assert!(rx.recv_timeout(Duration::from_millis(30)).is_err(), "still waiting while the writer is held");
        mem.open();
        rx.recv_timeout(Duration::from_secs(5)).expect("returned").expect("waited");
        assert_eq!(w.wait_for(first), None);
        let c = w.taken();
        assert_eq!((c.jobs, c.bytes, c.refused, c.failed, c.asked, c.behind), (2, 8, 1, 1, 2, 1), "{c:?}");
        assert!(c.waited > 0, "{c:?}");
        assert!(c.busy > 0, "{c:?}");
        assert_eq!(w.taken(), Counts::default());
    }

    /// A wait for what was pushed covers every job pushed before it, and
    /// asks nothing of a writer that never had one.
    #[test]
    fn a_wait_for_what_was_pushed_covers_every_job_pushed_before_it() {
        let w = a_writer(1 << 20);
        assert_eq!(w.wait_for_pushed(), None);
        assert_eq!(w.taken().asked, 0, "nothing asked of a writer never used");
        let (mem, _) = Mem::new(4, false);
        w.push(job(&mem, 0, &[1, 1])).ok().expect("queued");
        w.push(job(&mem, 2, &[2, 2])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for_pushed()).unwrap());
        asked(w, 1);
        assert!(rx.recv_timeout(Duration::from_millis(30)).is_err(), "still waiting while the writer is held");
        mem.open();
        assert!(rx.recv_timeout(Duration::from_secs(5)).expect("returned").is_some(), "it waited");
        assert_eq!((w.done(), mem.now()), (2, vec![1, 1, 2, 2]));
    }

    /// A wait for what was pushed covers the last job pushed too, not only
    /// the ones before it: the earlier job lands at once, the last is held.
    #[test]
    fn a_wait_for_what_was_pushed_covers_the_last_job_pushed() {
        let w = a_writer(1 << 20);
        let (open, _) = Mem::new(2, true);
        let (held, _) = Mem::new(2, false);
        w.push(job(&open, 0, &[1, 1])).ok().expect("queued");
        w.push(job(&held, 0, &[2, 2])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for_pushed()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err(), "the last job is not in yet");
        held.open();
        rx.recv_timeout(Duration::from_secs(5)).expect("returned once it landed");
        assert_eq!(held.now(), [2, 2]);
    }

    /// The last pushed number is stored under the queue's lock, so that two
    /// pushing threads store it in the order they took their numbers.
    #[test]
    fn the_last_pushed_number_is_stored_under_the_queues_lock() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let from = code.find("\n    pub(crate) fn push(").expect("push");
        let body = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        let numbered = body.find("q.pushed += 1;").expect("the number taken");
        let stored = body.find("self.last.store(seq, Ordering::Release);").expect("the number stored");
        let let_go = body.rfind("drop(q);").expect("the lock let go");
        assert!(numbered < stored && stored < let_go, "{body}");
    }

    /// A fence of the test's own for the writer's GPU waits: the values
    /// signalled, each with the store fences its thread had run by then
    /// (`crate::cardwrite::FENCES`), whether a value ever failed to rise,
    /// and how often `gone` was called; told to fail, every signal fails.
    #[derive(Default)]
    struct TestFence {
        signals: Mutex<Vec<(u64, u64)>>,
        fell: AtomicBool,
        fail: AtomicBool,
        gone: AtomicU64,
    }

    impl Signaller for Arc<TestFence> {
        fn signal(&self, value: u64) -> Result<(), String> {
            if self.fail.load(Ordering::SeqCst) {
                return Err("a signal that fails (test)".into());
            }
            let mut signals = self.signals.lock().unwrap();
            if signals.last().is_some_and(|&(v, _)| v >= value) {
                self.fell.store(true, Ordering::SeqCst);
            }
            signals.push((value, crate::cardwrite::FENCES.get()));
            Ok(())
        }

        fn gone(&self, _why: &str) {
            self.gone.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl TestFence {
        /// The fence's value: the last signalled.
        fn value(&self) -> u64 {
            self.signals.lock().unwrap().last().map_or(0, |&(v, _)| v)
        }

        /// Whether the fence reaches `value` within `within`. (A short spin,
        /// then short sleeps: the tests run at a low priority beside each
        /// other, and the writers and watches they wait for need the cores.)
        fn reaches(&self, value: u64, within: Duration) -> bool {
            let deadline = Instant::now() + within;
            let mut spins = 0u32;
            while self.value() < value {
                if Instant::now() > deadline {
                    return false;
                }
                spins += 1;
                if spins < 1000 {
                    std::thread::yield_now();
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            true
        }

        fn count(&self) -> usize {
            self.signals.lock().unwrap().len()
        }
    }

    /// A watch too long to step in during a test: what the test checks is
    /// the writer's own signal, never a takeover's.
    const NO_WATCH: Duration = Duration::from_secs(3600);

    /// Back once `n` waits were asked of `w` in all: a waiter spawned has got
    /// to its wait, and the job it waits for may be opened.
    fn asked(w: &Writer, n: u64) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while w.counts[5].load(Ordering::Relaxed) < n {
            assert!(Instant::now() < deadline, "the waiter never asked");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A writer of a test's own with a test fence for GPU waits and a watch
    /// of `watch`, for the test's whole run.
    fn a_writer_with_fence(most: usize, watch: Duration) -> (&'static Writer, Arc<TestFence>) {
        let w = a_writer(most);
        let fence = Arc::new(TestFence::default());
        assert!(w.gpu_fence(Box::new(fence.clone()), watch), "the watch started");
        (w, fence)
    }

    /// The mark of what was pushed, wanted by a queue: false (a wait goes
    /// on the queue) while the writer has not got there.
    fn want_last(w: &Writer) -> bool {
        w.wanted(w.mark().expect("something left"))
    }

    /// A mark a queue waits for is signalled once the writer landed it, not
    /// before.
    #[test]
    fn a_wanted_mark_is_signalled_once_landed_and_not_before() {
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        assert!(w.gpu_waits() && w.waits_at_send());
        let (mem, _) = Mem::new(2, false);
        w.push(job(&mem, 0, &[1, 1])).ok().expect("queued");
        assert!(!want_last(w), "behind: a wait goes on the queue");
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(fence.count(), 0, "nothing signalled while the job is held");
        mem.open();
        assert!(fence.reaches(1, Duration::from_secs(5)), "signalled once landed");
        assert_eq!(mem.now(), [1, 1]);
    }

    /// The writer signals on its own thread after the store fence of the
    /// job's bytes and once more after it, right before the signal.
    #[test]
    fn the_fence_is_signalled_after_the_store_fence_on_the_thread_that_wrote() {
        /// A destination that notes the store fences its thread had run.
        struct Fences(Mutex<Option<u64>>, (Mutex<bool>, Condvar));
        impl Dest for Fences {
            fn put(&self, _: usize, _: usize, _: usize) -> bool {
                let mut go = self.1.0.lock().unwrap();
                while !*go {
                    go = self.1.1.wait(go).unwrap();
                }
                *self.0.lock().unwrap() = Some(crate::cardwrite::FENCES.get());
                true
            }
        }
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let dest = Arc::new(Fences(Mutex::new(None), (Mutex::new(false), Condvar::new())));
        w.push(Job { dest: dest.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
        assert!(!want_last(w));
        *dest.1.0.lock().unwrap() = true;
        dest.1.1.notify_all();
        assert!(fence.reaches(1, Duration::from_secs(5)));
        let at_put = dest.0.lock().unwrap().expect("written");
        let (_, at_signal) = fence.signals.lock().unwrap()[0];
        assert_eq!(at_signal, at_put + 2, "the job's fence, then the signal's own, on the writing thread");
    }

    /// A mark the writer landed already puts no wait and asks no signal.
    #[test]
    fn a_mark_the_writer_landed_already_needs_no_wait_and_no_signal() {
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let (mem, _) = Mem::new(1, true);
        let seq = w.push(job(&mem, 0, &[1])).ok().expect("queued");
        w.wait_for(seq);
        assert!(w.wanted(Mark { value: seq }), "landed: no wait");
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(fence.count(), 0, "no signal asked");
        assert_eq!(w.taken().met, 1);
    }

    /// Whichever of the writer and the queue comes first, a mark the queue
    /// is told to wait for is signalled (with no watch to step in). Both
    /// orders happen: every hundredth job is slow (the queue comes first),
    /// every other round asks for the mark only once it landed (the writer
    /// came first), and the rest race.
    #[test]
    fn no_wanted_mark_is_lost_whoever_comes_first() {
        let (w, fence) = a_writer_with_fence(1 << 30, NO_WATCH);
        let (mem, _) = Mem::new(1, true);
        let slow: Arc<dyn Dest> = Arc::new(Slow(Duration::from_millis(1)));
        let (mut waits, mut met) = (0, 0);
        for i in 0..20_000u32 {
            let seq = if i % 100 == 0 {
                w.push(Job { dest: slow.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued")
            } else {
                w.push(job(&mem, 0, &[i as u8])).ok().expect("queued")
            };
            if i % 2 == 1 {
                w.wait_for(seq);
            }
            if w.wanted(Mark { value: seq }) {
                met += 1;
            } else {
                waits += 1;
                assert!(fence.reaches(seq, Duration::from_secs(5)), "round {i}: mark {seq} never signalled: {}", w.state());
            }
        }
        println!("of 20000 marks wanted: {waits} put a wait, {met} found the writer there");
        assert!(waits > 0 && met > 0, "both orders: {waits} waits, {met} met");
        assert!(!fence.fell.load(Ordering::SeqCst));
        assert_eq!(w.taken().taken_over, 0);
    }

    /// Many jobs behind one mark: one signal, for the mark.
    #[test]
    fn one_signal_per_wanted_mark_not_per_job() {
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let (mem, _) = Mem::new(64, false);
        for i in 0..64 {
            w.push(job(&mem, i, &[i as u8])).ok().expect("queued");
        }
        assert!(!w.wanted(Mark { value: 64 }));
        mem.open();
        assert!(fence.reaches(64, Duration::from_secs(5)));
        w.wait_for(64);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(*fence.signals.lock().unwrap().iter().map(|(v, _)| *v).collect::<Vec<_>>(), [64]);
        assert_eq!(w.taken().signals, 1);
    }

    /// Two queues told to wait for the same mark: one signal.
    #[test]
    fn two_queues_waiting_for_one_mark_make_one_signal() {
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let (mem, _) = Mem::new(1, false);
        let seq = w.push(job(&mem, 0, &[1])).ok().expect("queued");
        assert!(!w.wanted(Mark { value: seq }), "the graphics queue");
        assert!(!w.wanted(Mark { value: seq }), "the compute queue");
        mem.open();
        assert!(fence.reaches(seq, Duration::from_secs(5)));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(fence.count(), 1);
    }

    /// An earlier mark is signalled once landed, while a later job holds the
    /// writer: it does not wait for the later mark.
    #[test]
    fn an_earlier_mark_is_signalled_when_landed_not_held_for_a_later_one() {
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let (first, _) = Mem::new(1, false);
        let (open, _) = Mem::new(1, true);
        let (later, _) = Mem::new(1, false);
        w.push(job(&first, 0, &[1])).ok().expect("queued");
        w.push(job(&open, 0, &[2])).ok().expect("queued");
        w.push(job(&open, 0, &[3])).ok().expect("queued");
        assert!(!w.wanted(Mark { value: 3 }));
        w.push(job(&later, 0, &[4])).ok().expect("queued");
        w.push(job(&open, 0, &[5])).ok().expect("queued");
        w.push(job(&open, 0, &[6])).ok().expect("queued");
        assert!(!w.wanted(Mark { value: 6 }));
        first.open();
        assert!(fence.reaches(3, Duration::from_secs(5)), "3 signalled while job 4 is held");
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(fence.value(), 3, "not past what landed");
        later.open();
        assert!(fence.reaches(6, Duration::from_secs(5)));
    }

    /// A destination whose every write takes `0` of time.
    struct Slow(Duration);

    impl Dest for Slow {
        fn put(&self, _: usize, _: usize, _: usize) -> bool {
            std::thread::sleep(self.0);
            true
        }
    }

    /// A destination whose writes take 3 ms, and every tenth 20 ms: a stall
    /// longer than the test's watch, which steps in while the writer holds
    /// the job.
    struct Stalls(AtomicU64);

    impl Dest for Stalls {
        fn put(&self, _: usize, _: usize, _: usize) -> bool {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(if n % 10 == 9 { 20 } else { 3 }));
            true
        }
    }

    /// The writer, the waits that write what it left and the watch all
    /// signal: the fence never goes down, and reaches the last mark a queue
    /// was told to wait for.
    #[test]
    fn the_signals_never_go_down() {
        let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_millis(5));
        let dest: Arc<dyn Dest> = Arc::new(Stalls(AtomicU64::new(0)));
        let mut waited_for = 0;
        for _ in 0..30 {
            let Ok(seq) = w.push(Job { dest: dest.clone(), at: 0, src: 0, len: 1 }) else { break };
            if !w.wanted(Mark { value: seq }) {
                waited_for = seq;
            }
            if seq % 7 == 0 {
                std::thread::spawn(move || w.wait_for(seq));
            }
        }
        assert!(waited_for > 0);
        assert!(fence.reaches(waited_for, Duration::from_secs(10)), "the last mark waited for, signalled: {}", w.state());
        assert!(!fence.fell.load(Ordering::SeqCst), "{:?}", fence.signals.lock().unwrap());
    }

    /// A writer whose thread stops (a destination whose drop panics) with
    /// a queue waiting and no thread waiting on the CPU: the watch writes
    /// what is left and signals past it (at once: not after its time for a
    /// stuck writer, here an hour).
    #[test]
    fn a_writer_that_stops_leaves_no_mark_unsignalled() {
        let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_secs(3600));
        let (first, _) = Mem::new(2, false);
        w.push(job(&first, 0, &[1, 1])).ok().expect("queued, held");
        let src = source(&[0]);
        w.push(Job { dest: Arc::new(DropPanics), at: 0, src: src.as_ptr() as usize, len: 1 }).ok().expect("queued");
        let (after, _) = Mem::new(2, true);
        let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued behind it");
        assert!(!w.wanted(Mark { value: last }));
        first.open();
        assert!(fence.reaches(last, Duration::from_secs(5)), "signalled past the last job: {}", w.state());
        assert_eq!((first.now(), after.now()), (vec![1, 1], vec![3, 3]), "every job landed");
        assert!(!w.gpu_waits(), "the writer stopped: no more GPU waits");
    }

    /// A writer stuck on a job (here: a destination never opened) with a
    /// queue waiting: past the watch's time the watch takes over, writes
    /// what is left, signals past it and turns the writer off.
    #[test]
    fn a_stuck_writer_is_taken_over_signalled_past_and_turned_off() {
        let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_millis(50));
        let (stuck, _) = Mem::new(1, false);
        w.push(job(&stuck, 0, &[1])).ok().expect("queued, held for good");
        // The writer's thread holds the stuck job first (as in g4): a watch
        // that took over before it would write that job itself and wait for
        // good on the gate this test never opens.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !w.queue.lock().unwrap().jobs.is_empty() {
            assert!(Instant::now() < deadline, "the writer's thread never took the stuck job: {}", w.state());
            std::thread::sleep(Duration::from_millis(1));
        }
        let (open, _) = Mem::new(2, true);
        let last = w.push(job(&open, 0, &[2, 2])).ok().expect("queued behind it");
        let began = Instant::now();
        assert!(!w.wanted(Mark { value: last }));
        assert!(fence.reaches(last, Duration::from_secs(10)), "signalled past the stuck job: {}", w.state());
        assert!(began.elapsed() >= Duration::from_millis(40), "not before the watch's time: {:?}", began.elapsed());
        assert_eq!(open.now(), [2, 2], "what was left written");
        assert!(!w.gpu_waits());
        w.push(job(&open, 0, &[3, 3])).err().expect("pushes refused");
        assert_eq!(w.wait_for(last), None, "a wait on the CPU returns");
        let c = w.taken();
        assert_eq!(c.taken_over, 1, "{c:?}");
    }

    /// A stuck writer that gets going again after the watch took over
    /// takes no further job: those are the watch's.
    #[test]
    fn a_resumed_writer_takes_no_job_after_a_take_over() {
        /// A destination that notes the threads that wrote it.
        struct Who(Mutex<Vec<String>>, Duration);
        impl Dest for Who {
            fn put(&self, _: usize, _: usize, _: usize) -> bool {
                self.0.lock().unwrap().push(std::thread::current().name().unwrap_or("").to_string());
                std::thread::sleep(self.1);
                true
            }
        }
        let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_millis(50));
        let (stuck, _) = Mem::new(1, false);
        w.push(job(&stuck, 0, &[1])).ok().expect("queued, held");
        // The writer's thread holds the stuck job first (as in g4): a watch
        // that took over before it would write that job itself and wait on
        // the gate the test opens only once the watch wrote the others.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !w.queue.lock().unwrap().jobs.is_empty() {
            assert!(Instant::now() < deadline, "the writer's thread never took the stuck job: {}", w.state());
            std::thread::sleep(Duration::from_millis(1));
        }
        let who = Arc::new(Who(Mutex::new(Vec::new()), Duration::from_millis(20)));
        let mut last = 0;
        for _ in 0..10 {
            last = w.push(Job { dest: who.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
        }
        assert!(!w.wanted(Mark { value: last }));
        // The watch takes over, then the stuck job goes on while it writes.
        // (Deadlines in seconds: the tests run at a low priority on a busy machine.)
        let deadline = Instant::now() + Duration::from_secs(10);
        while who.0.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the watch never took over: {}", w.state());
            std::thread::sleep(Duration::from_millis(1));
        }
        stuck.open();
        assert!(fence.reaches(last, Duration::from_secs(5)));
        let names = who.0.lock().unwrap().clone();
        assert_eq!(names.len(), 10);
        assert!(names.iter().all(|n| n == "leonida-buswrite-watch"), "{names:?}");
    }

    /// A signal that fails turns GPU waits off for good, is said through
    /// `gone` once, and later marks are waited for on the CPU.
    #[test]
    fn a_failed_signal_turns_gpu_waits_off_and_says_so() {
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        fence.fail.store(true, Ordering::SeqCst);
        let (mem, _) = Mem::new(1, false);
        w.push(job(&mem, 0, &[1])).ok().expect("queued");
        assert!(!want_last(w));
        mem.open();
        // (`gone` is told after GPU waits are off, outside the writer's lock.)
        let deadline = Instant::now() + Duration::from_secs(5);
        while fence.gone.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "never said");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!w.gpu_waits(), "GPU waits off");
        let (held, _) = Mem::new(1, false);
        let seq = w.push(job(&held, 0, &[2])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wanted(Mark { value: seq })).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err(), "waited for on the CPU");
        held.open();
        assert!(rx.recv_timeout(Duration::from_secs(5)).expect("returned"), "no wait on the queue");
        assert_eq!((fence.count(), fence.gone.load(Ordering::SeqCst), w.taken().failed_signals), (0, 1, 1));
    }

    /// A writer with no fence has no GPU waits: a mark wanted is waited for
    /// on the CPU, and nothing is signalled.
    #[test]
    fn without_a_fence_there_are_no_gpu_waits() {
        let w = a_writer(1 << 20);
        assert!(!w.gpu_waits() && !w.waits_at_send());
        let (mem, _) = Mem::new(1, false);
        let seq = w.push(job(&mem, 0, &[1])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wanted(Mark { value: seq })).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err(), "waited for on the CPU");
        mem.open();
        assert!(rx.recv_timeout(Duration::from_secs(5)).expect("returned"));
        w.reached(seq);
        assert_eq!(w.taken().signals, 0);
    }

    /// A mark wanted of a writer that stopped is written by the calling
    /// thread (what is left), and no wait goes on the queue.
    #[test]
    fn a_wanted_mark_on_a_stopped_writer_is_written_here() {
        let (w, _fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let (first, _) = Mem::new(1, false);
        w.push(job(&first, 0, &[1])).ok().expect("queued, held");
        let src = source(&[0]);
        w.push(Job { dest: Arc::new(DropPanics), at: 0, src: src.as_ptr() as usize, len: 1 }).ok().expect("queued");
        first.open();
        let deadline = Instant::now() + Duration::from_secs(5);
        while w.gpu_waits() {
            assert!(Instant::now() < deadline, "the writer never stopped");
            std::thread::sleep(Duration::from_millis(1));
        }
        // Pushed before it stopped would be written by the watch only once a queue waits.
        let (after, _) = Mem::new(1, true);
        w.stopped.store(false, Ordering::SeqCst);
        let last = w.push(job(&after, 0, &[3])).ok().expect("queued while marked going");
        w.stopped.store(true, Ordering::SeqCst);
        assert!(w.wanted(Mark { value: last }), "no wait on the queue");
        assert_eq!((after.now(), w.done() >= last), (vec![3], true), "written here");
    }

    /// The counts say the waits put per queue, those that found the writer
    /// there, the signals and their time, the lag from the waits to their
    /// signals and its longest, and start again from zero once taken.
    #[test]
    fn the_counts_say_waits_met_signals_and_the_lag_and_start_again_once_taken() {
        let (w, fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let (mem, _) = Mem::new(1, false);
        let seq = w.push(job(&mem, 0, &[1])).ok().expect("queued");
        assert!(!w.wanted(Mark { value: seq }));
        w.placed(0);
        w.placed(1);
        w.placed(1);
        std::thread::sleep(Duration::from_millis(20));
        mem.open();
        assert!(fence.reaches(seq, Duration::from_secs(5)));
        assert!(w.wanted(Mark { value: seq }), "met");
        // A second, shorter one: the longest is the first, not their sum.
        let (other, _) = Mem::new(1, false);
        let next = w.push(job(&other, 0, &[2])).ok().expect("queued");
        assert!(!w.wanted(Mark { value: next }));
        other.open();
        assert!(fence.reaches(next, Duration::from_secs(5)));
        let c = w.taken();
        assert_eq!((c.placed_graphics, c.placed_compute, c.met, c.signals, c.taken_over, c.failed_signals), (1, 2, 1, 2, 0, 0), "{c:?}");
        assert!(c.lag_longest >= 15_000_000 && c.lag_longest < c.lag_ns, "{c:?}");
        assert!(c.signal_ns > 0, "{c:?}");
        assert_eq!(w.taken(), Counts::default());
    }

    /// A writer whose thread was ended from outside with a queue waiting
    /// and no thread waiting on the CPU: the watch sees the thread gone
    /// (well before its time for a stuck writer), writes what is left and
    /// signals past it.
    #[test]
    fn a_writer_whose_thread_was_ended_leaves_no_mark_unsignalled() {
        #[cfg(windows)]
        {
            let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_secs(3600));
            let held = Arc::new(Sleeps(AtomicBool::new(false)));
            w.push(Job { dest: held.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
            let (after, _) = Mem::new(2, true);
            let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued");
            assert!(!w.wanted(Mark { value: last }), "alive and behind: a wait goes on the queue");
            end_the_writers_thread(w, &held);
            assert!(fence.reaches(last, Duration::from_secs(5)), "signalled past what was left: {}", w.state());
            assert_eq!(after.now(), [3, 3], "the job left, written");
            assert!(!w.gpu_waits());
        }
    }

    /// A wait on the CPU that writes what a writer left (its thread ended
    /// from outside) signals the fence past it: a queue told to wait does
    /// not depend on the watch for it. (No watch here.)
    #[test]
    fn a_wait_that_writes_what_an_ended_writer_left_signals_past_it() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let fence = Arc::new(TestFence::default());
            assert!(w.gpu.set(Box::new(fence.clone())).is_ok(), "a fence and no watch");
            let held = Arc::new(Sleeps(AtomicBool::new(false)));
            w.push(Job { dest: held.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
            let (after, _) = Mem::new(2, true);
            let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued");
            assert!(!w.wanted(Mark { value: last }), "alive and behind: a wait goes on the queue");
            end_the_writers_thread(w, &held);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).expect("the wait returned");
            assert!(fence.reaches(last, Duration::from_secs(1)), "the wait signalled past what it wrote");
        }
    }

    /// A queue waiting for the very job the ended thread held: the wait on
    /// the CPU that finds nothing left to write counts it landed and signals
    /// it. (No watch here.)
    #[test]
    fn a_wait_for_the_job_an_ended_writer_held_signals_it() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let fence = Arc::new(TestFence::default());
            assert!(w.gpu.set(Box::new(fence.clone())).is_ok(), "a fence and no watch");
            let held = Arc::new(Sleeps(AtomicBool::new(false)));
            let seq = w.push(Job { dest: held.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
            assert!(!w.wanted(Mark { value: seq }), "alive and behind: a wait goes on the queue");
            end_the_writers_thread(w, &held);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).expect("the wait returned");
            assert!(fence.reaches(seq, Duration::from_secs(1)), "signalled: {}", w.state());
        }
    }

    /// The writer's state, for the warnings: how far it got, what was
    /// pushed and signalled, the marks queues wait for, the jobs waiting.
    #[test]
    fn the_writers_state_says_how_far_it_got_and_what_queues_wait_for() {
        let (w, _fence) = a_writer_with_fence(1 << 20, NO_WATCH);
        let (mem, _) = Mem::new(4, false);
        w.push(job(&mem, 0, &[1, 1])).ok().expect("queued");
        w.push(job(&mem, 2, &[2, 2])).ok().expect("queued");
        assert!(!w.wanted(Mark { value: 2 }));
        let state = w.state();
        assert!(state.starts_with("bus writer: done 0, last 2, signalled 0, 1 marks waited for (the oldest "), "{state}");
        assert!(state.contains(" ms), ") && state.ends_with(" bytes) waiting"), "{state}");
        mem.open();
        w.wait_for(2);
    }

    /// What keeps a mark from being lost and the fence from going down:
    /// `wanted` reads how far the writer got under the marks' lock, and
    /// `reached` signals before it lets that lock go.
    #[test]
    fn the_mark_and_the_signal_are_read_and_made_under_the_marks_lock() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let body = |name: &str| {
            let from = code.find(&format!("\n    pub(crate) fn {name}(")).or_else(|| code.find(&format!("\n    fn {name}("))).expect("the function");
            code[from..from + code[from..].find("\n    }\n").expect("its end")].to_string()
        };
        let wanted = body("wanted");
        let locked = wanted.find("let mut w = self.wants.lock()").expect("the lock");
        let read = wanted.find("if self.done() >= mark.value").expect("how far, read");
        assert!(locked < read, "{wanted}");
        let reached = body("reached");
        assert_eq!(reached.matches("self.wants.lock()").count(), 1, "one hold of the lock spans the signal:\n{reached}");
        let signal = reached.find(".signal(seq)").expect("the signal");
        let kept = reached.find("w.signalled = seq;").expect("the value kept");
        let let_go = reached.rfind("drop(w);").expect("the lock let go");
        assert!(signal < kept && kept < let_go, "{reached}");
    }

    /// The watch's time and tick: 500 ms; a quarter of it, between 1 and
    /// 25 ms.
    #[test]
    fn the_watch_waits_500_ms_and_looks_every_25() {
        assert_eq!(WATCH, Duration::from_millis(500));
        assert_eq!(tick(WATCH), Duration::from_millis(25));
        assert_eq!(tick(Duration::from_millis(40)), Duration::from_millis(10));
        assert_eq!(tick(Duration::from_millis(2)), Duration::from_millis(1));
    }

    /// I1: a writer whose thread was ended from outside (the loader ends
    /// every other thread, the watch too, at the process's exit) gets no wait
    /// put on a queue: it is seen gone, and what is left is written here.
    /// (No watch.)
    #[test]
    fn a_mark_wanted_of_an_ended_writer_puts_no_wait_and_is_written_here() {
        #[cfg(windows)]
        {
            let w = a_writer(1 << 20);
            let fence = Arc::new(TestFence::default());
            assert!(w.gpu.set(Box::new(fence.clone())).is_ok(), "a fence and no watch");
            let held = Arc::new(Sleeps(AtomicBool::new(false)));
            w.push(Job { dest: held.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
            end_the_writers_thread(w, &held);
            let (after, _) = Mem::new(2, true);
            let last = w.push(job(&after, 0, &[3, 3])).ok().expect("queued: nothing told the writer's queue");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wanted(Mark { value: last })).unwrap());
            assert!(rx.recv_timeout(Duration::from_secs(5)).expect("back"), "no wait put on a queue");
            assert_eq!(after.now(), [3, 3], "what was left, written here");
            assert!(!w.gpu_waits(), "the writer is stopped");
        }
    }

    /// I2: a writer that is slow but keeps landing jobs is not taken over,
    /// however long the oldest mark waits: only one that landed nothing for
    /// the watch's time is.
    #[test]
    fn a_slow_writer_that_keeps_landing_is_not_taken_over() {
        let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_millis(400));
        let slow: Arc<dyn Dest> = Arc::new(Slow(Duration::from_millis(30)));
        let mut last = 0;
        for _ in 0..20 {
            last = w.push(Job { dest: slow.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
        }
        assert!(!w.wanted(Mark { value: last }), "behind: a wait goes on the queue");
        assert!(fence.reaches(last, Duration::from_secs(10)), "{}", w.state());
        let c = w.taken();
        assert_eq!(c.taken_over, 0, "{c:?}");
        assert!(w.gpu_waits(), "still on");
    }

    /// I2: a stuck writer's job in hand lands first if it gets going within
    /// the watch's time: the watch waits for it before it writes the newer
    /// jobs of the same bytes, which then land last.
    #[test]
    fn the_watch_lets_the_job_in_hand_land_before_it_writes_past_it() {
        let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_secs(2));
        let (shared, _) = Mem::new(2, true);
        let gated = Gated::over(&shared);
        let older = source(&[1, 1]);
        w.push(Job { dest: gated.clone(), at: 0, src: older.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
        let last = w.push(job(&shared, 0, &[2, 2])).ok().expect("queued: newer bytes of the same place");
        assert!(!w.wanted(Mark { value: last }));
        taken_over(w);
        // Taken over: the job in hand gets going now, within the watch's time.
        gated.open();
        assert!(fence.reaches(last, Duration::from_secs(10)), "{}", w.state());
        gated.written();
        assert_eq!(shared.now(), [2, 2], "the newer bytes last");
        assert_eq!(w.taken().taken_over, 1);
    }

    /// A job held until the test opens it, then written through another
    /// destination (`.0`) as its own: the same bytes as that one's jobs.
    /// `.2`: written.
    struct Gated(Arc<Mem>, (Mutex<bool>, Condvar), AtomicBool);

    impl Dest for Gated {
        fn put(&self, at: usize, src: usize, len: usize) -> bool {
            let mut open = self.1.0.lock().unwrap();
            while !*open {
                open = self.1.1.wait(open).unwrap();
            }
            drop(open);
            let wrote = self.0.put(at, src, len);
            self.2.store(true, Ordering::SeqCst);
            wrote
        }
    }

    impl Gated {
        fn over(shared: &Arc<Mem>) -> Arc<Gated> {
            Arc::new(Gated(shared.clone(), (Mutex::new(false), Condvar::new()), AtomicBool::new(false)))
        }

        fn open(&self) {
            *self.1.0.lock().unwrap() = true;
            self.1.1.notify_all();
        }

        /// Back once its bytes are written (whoever wrote them, whenever).
        fn written(&self) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !self.2.load(Ordering::SeqCst) {
                assert!(Instant::now() < deadline, "the held job was never written");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Back once the watch began to take `w` over (it is stopped).
    fn taken_over(w: &Writer) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !w.stopped.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "never taken over: {}", w.state());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// D1: while the watch waits for a stuck writer's job in hand, a wait on
    /// the CPU (a refused close, a submission) does not write past it: it
    /// waits for the takeover, so the job in hand still lands first and the
    /// newer bytes of the same place last.
    #[test]
    fn a_wait_on_the_cpu_does_not_write_past_the_job_in_hand_during_a_takeover() {
        let (w, fence) = a_writer_with_fence(1 << 20, WATCH);
        let (shared, _) = Mem::new(2, true);
        let gated = Gated::over(&shared);
        let older = source(&[1, 1]);
        w.push(Job { dest: gated.clone(), at: 0, src: older.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
        let last = w.push(job(&shared, 0, &[2, 2])).ok().expect("queued: newer bytes of the same place");
        assert!(!w.wanted(Mark { value: last }));
        taken_over(w);
        // A title close refused now, or a submission, waits on the CPU.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(last)).unwrap());
        asked(w, 1);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err(), "it waits for the takeover: {}", w.state());
        assert_eq!(shared.now(), [0, 0], "nothing written past the job in hand");
        gated.open();
        rx.recv_timeout(Duration::from_secs(10)).expect("back once the takeover wrote what was left");
        assert!(fence.reaches(last, Duration::from_secs(10)), "{}", w.state());
        gated.written();
        assert_eq!(shared.now(), [2, 2], "the newer bytes last");
    }

    /// D2: a stuck writer's takeover is counted however the marks were met
    /// (here the job in hand was the mark itself: it lands within the
    /// watch's wait and its own signal lets the mark go).
    #[test]
    fn a_takeover_is_counted_even_when_the_job_in_hand_was_the_mark() {
        let (w, fence) = a_writer_with_fence(1 << 20, Duration::from_millis(200));
        let (shared, _) = Mem::new(2, true);
        let gated = Gated::over(&shared);
        let older = source(&[1, 1]);
        let seq = w.push(Job { dest: gated.clone(), at: 0, src: older.as_ptr() as usize, len: 2 }).ok().expect("queued, held");
        assert!(!w.wanted(Mark { value: seq }));
        taken_over(w);
        gated.open();
        assert!(fence.reaches(seq, Duration::from_secs(10)), "{}", w.state());
        // (The count is made by the watch's thread: let it get there.)
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut over = 0;
        while over == 0 && Instant::now() < deadline {
            over += w.taken().taken_over;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(over, 1, "the writer is off for the rest of the run: counted");
        assert!(!w.gpu_waits(), "off");
        assert_eq!(shared.now(), [1, 1]);
    }

    /// The writer's own order around a signal: in its thread and in the
    /// waits that write what is left, how far it got is said, then what it
    /// reached is signalled, then the destination is let go; the signal comes
    /// after a store fence of its own; the thread takes no job once stopped.
    #[test]
    fn the_writer_signals_after_it_says_how_far_it_got_and_before_it_lets_go() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let body = |name: &str| {
            let from = code.find(&format!("\n    fn {name}(")).expect("the function");
            code[from..from + code[from..].find("\n    }\n").expect("its end")].to_string()
        };
        for name in ["serve", "drain_left"] {
            let loop_ = body(name);
            let told = loop_.find("self.landed(seq, job.len);").expect("how far");
            let reached = loop_.find("self.reached(seq);").expect("what it reached signalled");
            assert!(told < reached, "{loop_}");
            if let Some(let_go) = loop_.find("drop(job);") {
                assert!(reached < let_go, "{loop_}");
            }
        }
        let drain = body("drain_left");
        let all = drain.find("self.landed(pushed, 0);").expect("every job pushed counts as landed");
        let past = drain.find("self.reached(pushed);").expect("and is signalled");
        assert!(all < past, "{drain}");
        let serve = body("serve");
        let stopped = serve.find("if self.stopped.load(Ordering::Acquire) {").expect("stopped looked at");
        let next = serve.find("q.jobs.pop_front()").expect("the next job");
        assert!(stopped < next, "{serve}");
        let reached = body("reached");
        let fence = reached.find("crate::cardwrite::fence();").expect("a store fence");
        let signal = reached.find(".signal(seq)").expect("the signal");
        assert!(fence < signal, "{reached}");
    }

    /// Of two waits, the counts keep the longer as the longest, not their
    /// sum.
    #[test]
    fn the_longest_of_two_waits_is_the_longer_one() {
        let w = a_writer(1 << 20);
        let mut waits = Vec::new();
        // The longer first: the longest is not merely the last.
        for (n, hold) in [Duration::from_millis(60), Duration::from_millis(20)].into_iter().enumerate() {
            let (mem, _) = Mem::new(1, false);
            let seq = w.push(job(&mem, 0, &[1])).ok().expect("queued");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
            asked(w, n as u64 + 1);
            std::thread::sleep(hold);
            mem.open();
            waits.push(rx.recv_timeout(Duration::from_secs(5)).expect("returned").expect("waited").as_nanos() as u64);
        }
        let c = w.taken();
        assert_eq!(c.longest, waits[0].max(waits[1]), "{c:?} {waits:?}");
        assert_eq!(c.waited, waits[0] + waits[1], "{c:?}");
        assert!(c.longest < c.waited, "{c:?}");
    }

    /// The counts keep the longest wait.
    #[test]
    fn the_counts_keep_the_longest_wait() {
        let w = a_writer(1 << 20);
        let (mem, _) = Mem::new(1, false);
        let seq = w.push(job(&mem, 0, &[1])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
        asked(w, 1);
        assert!(rx.recv_timeout(Duration::from_millis(30)).is_err());
        mem.open();
        let waited = rx.recv_timeout(Duration::from_secs(5)).expect("returned").expect("waited");
        let c = w.taken();
        assert_eq!(c.longest, waited.as_nanos() as u64, "{c:?}");
        assert!(c.longest <= c.waited);
    }

    /// The writer's thread runs its jobs at the priority it started with
    /// (normal): raised above normal, it made its waits and the frames'
    /// tails longer on an RTX 3090 at 2560x1440 output, DLSS Performance.
    #[test]
    fn the_writers_thread_runs_its_jobs_at_normal_priority() {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_NORMAL};
            /// A destination that notes the priority of the thread that writes.
            struct Priority(Mutex<Option<i32>>);
            impl Dest for Priority {
                fn put(&self, _: usize, _: usize, _: usize) -> bool {
                    // SAFETY: the pseudo-handle of the calling thread.
                    *self.0.lock().unwrap() = Some(unsafe { GetThreadPriority(GetCurrentThread()) });
                    true
                }
            }
            let w = a_writer(1 << 20);
            let seen = Arc::new(Priority(Mutex::new(None)));
            let seq = w.push(Job { dest: seen.clone(), at: 0, src: 0, len: 1 }).ok().expect("pushed");
            w.wait_for(seq);
            assert_eq!(*seen.0.lock().unwrap(), Some(THREAD_PRIORITY_NORMAL));
        }
    }

    /// The host submission's wait is the host copies' writer's.
    #[test]
    fn before_lists_is_the_host_copies_writers() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let from = code.find("\npub(crate) fn before_lists() -> Option<Mark> {").expect("the function");
        let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        assert!(!body.contains("#[cfg(test)]"), "the function alone, not past its end:\n{body}");
        assert_eq!(body.lines().map(str::trim).filter(|l| !l.is_empty()).skip(1).collect::<Vec<_>>(), ["HOST_COPIES.before_lists()"], "{body}");
    }

    /// A writer never told otherwise has a submission wait before its
    /// lists are prepared, for every job pushed before (as before the
    /// switch): no mark is handed out.
    #[test]
    fn without_waits_at_the_sends_a_submission_waits_before_its_lists_and_takes_no_mark() {
        let w = a_writer(1 << 20);
        assert!(!w.waits_at_send());
        assert_eq!(w.before_lists(), None, "nothing pushed: nothing to wait for");
        let (mem, _) = Mem::new(2, false);
        w.push(job(&mem, 0, &[1, 1])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.before_lists()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err(), "it waits while the writer is held");
        mem.open();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).expect("returned once landed"), None);
        assert_eq!(w.done(), 1);
    }

    /// Told to wait at the sends, a submission waits for nothing before its
    /// lists are prepared: it takes the mark of every job pushed before, to
    /// wait for where its lists are sent.
    #[test]
    fn waiting_at_the_sends_a_submission_takes_the_mark_and_waits_for_nothing() {
        let w = a_writer(1 << 20);
        w.wait_at_send();
        assert!(w.waits_at_send());
        assert_eq!(w.before_lists(), None, "nothing pushed: no mark");
        let (mem, _) = Mem::new(4, false);
        w.push(job(&mem, 0, &[1, 1])).ok().expect("queued");
        w.push(job(&mem, 2, &[2, 2])).ok().expect("queued");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(w.before_lists()).unwrap());
        let mark = rx.recv_timeout(Duration::from_secs(5)).expect("back while the writer is held");
        assert_eq!(mark, Some(Mark { value: 2 }), "every job pushed before");
        assert_eq!((w.done(), w.taken().asked), (0, 0), "nothing waited for, nor asked");
        mem.open();
        w.wait_for(2);
    }

    /// The mark is the last job pushed while the writer has not got there,
    /// and none once it has (or while nothing was ever pushed).
    #[test]
    fn the_mark_is_none_when_nothing_is_left() {
        let w = a_writer(1 << 20);
        assert_eq!(w.mark(), None, "nothing pushed");
        let (open, _) = Mem::new(1, true);
        let seq = w.push(job(&open, 0, &[1])).ok().expect("queued");
        w.wait_for(seq);
        assert_eq!(w.mark(), None, "all landed");
        let (held, _) = Mem::new(1, false);
        w.push(job(&held, 0, &[2])).ok().expect("queued");
        let last = w.push(job(&open, 0, &[3])).ok().expect("queued");
        assert_eq!(w.mark(), Some(Mark { value: last }), "held: the last pushed");
        held.open();
        w.wait_for(last);
        assert_eq!(w.mark(), None, "landed again");
    }

    /// The writer, and a wait that writes what a stopped writer left, run
    /// the store fence after a job's bytes and before they say how far they
    /// got: a submission that saw `done` sees the bytes on the bus.
    #[test]
    fn the_writer_fences_before_it_says_how_far_it_got() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let body = |name: &str| {
            let from = code.find(&format!("\n    fn {name}(")).expect("the function");
            code[from..from + code[from..].find("\n    }\n").expect("its end")].to_string()
        };
        let run = body("run");
        let (put, fence) = (run.find(".put(").expect("the job written"), run.find("crate::cardwrite::fence();").expect("the fence"));
        assert!(put < fence, "{run}");
        for name in ["serve", "drain_left"] {
            let loop_ = body(name);
            let ran = loop_.find("self.run(&job);").expect("the job run");
            let told = loop_.find("self.landed(seq, job.len);").expect("how far");
            assert!(ran < told, "{loop_}");
        }
        let landed = body("landed");
        // (SeqCst: also ordered before the look at who sleeps, `wait_for`.)
        assert!(landed.contains("self.done.fetch_max(seq, Ordering::SeqCst);"), "{landed}");
    }
}

#[cfg(test)]
mod device_tests {
    use super::{Dest, Job, WATCH, Writer, WriterFence};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::core::Interface;

    /// A destination that writes title memory into a mapping of card memory
    /// (as a copy's does), once the test lets it.
    struct Gate {
        card: Option<crate::cardwrite::CardBytes>,
        open: (Mutex<bool>, Condvar),
    }

    impl Gate {
        fn new(card: Option<crate::cardwrite::CardBytes>) -> Arc<Gate> {
            Arc::new(Gate { card, open: (Mutex::new(false), Condvar::new()) })
        }

        fn open(&self) {
            *self.open.0.lock().unwrap() = true;
            self.open.1.notify_all();
        }
    }

    impl Dest for Gate {
        fn put(&self, at: usize, src: usize, len: usize) -> bool {
            let mut open = self.open.0.lock().unwrap();
            while !*open {
                open = self.open.1.wait(open).unwrap();
            }
            drop(open);
            self.card.as_ref().is_none_or(|card| card.write_title(at, src, len) != crate::cardwrite::Wrote::Outside)
        }
    }

    /// A writer of the test's own whose GPU waits use `fence` (a host
    /// fence, signalled by the writer from the CPU).
    fn a_writer_on(fence: &ID3D12Fence) -> &'static Writer {
        let w: &'static Writer = Box::leak(Box::new(Writer::new(1 << 20)));
        assert!(w.gpu_fence(Box::new(WriterFence(fence.clone())), WATCH), "the watch started");
        w
    }

    fn direct_queue(device: &ID3D12Device) -> ID3D12CommandQueue {
        // SAFETY: plain creation.
        unsafe {
            device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
        }
        .expect("a queue")
    }

    fn reaches(fence: &ID3D12Fence, value: u64, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        // SAFETY: a plain query.
        while unsafe { fence.GetCompletedValue() } < value {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    /// What a queue is sent behind a wait for the writer's fence runs only
    /// once the writer landed the mark and signalled it from the CPU.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn a_queue_behind_the_writers_fence_runs_only_once_the_cpu_signalled() {
        let _one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain D3D12 calls on objects made here.
        unsafe {
            for (backend, vendor, device) in crate::cardwrite::tests::devices() {
                let queue = direct_queue(&device);
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("the writer's fence");
                let after: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence behind the wait");
                let w = a_writer_on(&fence);
                let held = Gate::new(None);
                w.push(Job { dest: held.clone(), at: 0, src: 0, len: 1 }).ok().expect("queued");
                let mark = w.mark().expect("held: a mark");
                assert!(!w.wanted(mark), "{backend}: behind, a wait goes on the queue");
                queue.Wait(&fence, mark.value).expect("the wait put");
                queue.Signal(&after, 1).expect("a signal behind it");
                std::thread::sleep(Duration::from_millis(100));
                assert_eq!(after.GetCompletedValue(), 0, "{backend} ({vendor:#06x}): the queue went past the wait before the writer got there");
                held.open();
                assert!(reaches(&after, 1, Duration::from_secs(5)), "{backend}: the queue never went past the wait");
                assert!(fence.GetCompletedValue() >= mark.value);
                println!("{backend} (vendor {vendor:#06x}): the queue waited for the writer's signal");
            }
        }
    }

    /// Bytes the writer puts in card memory the CPU maps are read by a copy
    /// the card runs behind the wait for its fence: the copy is sent before
    /// the writer wrote them.
    #[test]
    #[ignore = "GPU: needs a D3D12 device with GPU_UPLOAD heaps; run only when no game is running"]
    fn bytes_the_writer_put_in_card_memory_the_cpu_maps_are_read_by_a_copy_behind_the_wait() {
        let _one = crate::cardwrite::tests::one_device_test();
        const LEN: usize = 300_000;
        const AT: usize = 4096;
        // SAFETY: plain D3D12 calls on objects made here; the list is waited for before its objects go.
        unsafe {
            for (backend, vendor, device) in crate::cardwrite::tests::devices() {
                if !crate::cardwrite::tests::gpu_upload(&device) {
                    println!("{backend} (vendor {vendor:#06x}): skipped, no GPU_UPLOAD heaps");
                    continue;
                }
                let (buffer, _heap, card) = crate::cardwrite::mapped_uav_heap(&device, 1 << 20, 0).expect("the mapped heap");
                let mut readback: Option<ID3D12Resource> = None;
                device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                            Width: LEN as u64,
                            Height: 1,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut readback,
                    )
                    .expect("a readback buffer");
                let readback = readback.expect("the readback buffer");
                let queue = direct_queue(&device);
                let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).expect("a list");
                list.CopyBufferRegion(&readback, 0, &buffer, AT as u64, LEN as u64);
                list.Close().expect("the list closed");
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("the writer's fence");
                let done: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("the copy's fence");
                let w = a_writer_on(&fence);
                let title: &'static [u8] = Box::leak((0..LEN).map(|i| (i * 13 + 7) as u8).collect::<Vec<u8>>().into_boxed_slice());
                let gate = Gate::new(Some(card));
                w.push(Job { dest: gate.clone(), at: AT, src: title.as_ptr() as usize, len: LEN }).ok().expect("queued");
                let mark = w.mark().expect("held: a mark");
                assert!(!w.wanted(mark));
                queue.Wait(&fence, mark.value).expect("the wait put");
                queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
                queue.Signal(&done, 1).expect("a signal behind the copy");
                std::thread::sleep(Duration::from_millis(50));
                assert_eq!(done.GetCompletedValue(), 0, "{backend}: the copy ran before the writer got there");
                gate.open();
                assert!(reaches(&done, 1, Duration::from_secs(10)), "{backend}: the copy never ran");
                let mut data = std::ptr::null_mut();
                readback.Map(0, None, Some(&mut data)).expect("the readback buffer mapped");
                let read = std::slice::from_raw_parts(data.cast::<u8>(), LEN);
                assert!(read == title, "{backend}: the copy behind the wait did not read the writer's bytes");
                readback.Unmap(0, None);
                println!("{backend} (vendor {vendor:#06x}): the copy behind the wait read the writer's bytes");
            }
        }
    }
}
