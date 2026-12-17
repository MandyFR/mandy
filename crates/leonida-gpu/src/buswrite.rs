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
//! waits where its lists are sent: the writer gets the submission's
//! preparation for free.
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
//! which it holds only for a few instructions, leaves that lock taken, as
//! any lock at the process's exit: the loader's deadline for the exit then
//! ends the process.)

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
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
}

/// How far a host submission's lists need the writer to have got: every
/// job up to `value` landed and fenced ([`Writer::mark`]).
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
}

/// The writer: a queue of jobs and how far its thread got.
pub(crate) struct Writer {
    queue: Mutex<Queue>,
    /// The writer's thread sleeps on it for jobs.
    work: Condvar,
    /// The sequence number of the last job landed and fenced.
    done: AtomicU64,
    /// The sequence number of the last job pushed, stored under the
    /// queue's lock ([`Writer::wait_for_pushed`] reads it with no lock).
    last: AtomicU64,
    /// Waiters for `done` sleep on it.
    landed: Condvar,
    landed_lock: Mutex<()>,
    /// The writer's thread stopped, or could not be started: pushes are
    /// refused and waits write what is left ([`Writer::drain`]).
    stopped: AtomicBool,
    /// Held by a wait that writes what is left: one at a time, in order.
    draining: Mutex<()>,
    /// The writer's thread, once started (never joined: it runs for as long
    /// as the process does).
    thread: OnceLock<std::thread::JoinHandle<()>>,
    /// Host submissions wait where their lists are sent
    /// ([`Writer::wait_at_send`]).
    at_send: AtomicBool,
    /// The most bytes waiting: a push past it is refused.
    most: usize,
    /// [`Counts`], in its order.
    counts: [AtomicU64; 9],
}

impl Writer {
    pub(crate) const fn new(most: usize) -> Writer {
        Writer {
            queue: Mutex::new(Queue { jobs: VecDeque::new(), waiting: 0, pushed: 0, started: false }),
            work: Condvar::new(),
            done: AtomicU64::new(0),
            last: AtomicU64::new(0),
            landed: Condvar::new(),
            landed_lock: Mutex::new(()),
            stopped: AtomicBool::new(false),
            draining: Mutex::new(()),
            thread: OnceLock::new(),
            at_send: AtomicBool::new(false),
            most,
            counts: [const { AtomicU64::new(0) }; 9],
        }
    }

    fn add(&self, at: usize, n: u64) {
        self.counts[at].fetch_add(n, Ordering::Relaxed);
    }

    /// The counts since they were last taken, set back to zero.
    pub(crate) fn taken(&self) -> Counts {
        let [jobs, bytes, refused, failed, busy, asked, behind, waited, longest] = self.counts.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
        Counts { jobs, bytes, refused, failed, busy, asked, behind, waited, longest }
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
        drop(q);
        self.work.notify_one();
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

    /// Whether a host submission waits where its lists are sent.
    pub(crate) fn waits_at_send(&self) -> bool {
        self.at_send.load(Ordering::Relaxed)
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
        let mut held = self.landed_lock.lock().unwrap_or_else(|e| e.into_inner());
        while self.done() < seq {
            if self.stopped.load(Ordering::Acquire) {
                drop(held);
                self.drain();
                held = self.landed_lock.lock().unwrap_or_else(|e| e.into_inner());
                continue;
            }
            // (No wakeup is lost: `done` is stored before the writer takes
            // this lock to notify. The timeout is a safety net, and sees a
            // writer that stopped, or whose thread is gone.)
            let (again, timed) = self
                .landed
                .wait_timeout(held, Duration::from_millis(1))
                .unwrap_or_else(|e| e.into_inner());
            held = again;
            // A thread ended from outside (at the process's exit the loader
            // ends every other thread, `TerminateThread`) sets no `stopped`:
            // seen gone, the writer is stopped all the same. Asked only once
            // a wait timed out: no system call while the writer keeps up.
            if timed.timed_out() && self.done() < seq && self.gone() {
                self.stopped.store(true, Ordering::Release);
            }
        }
        drop(held);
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
        self.done.fetch_max(seq, Ordering::AcqRel);
        let _held = self.landed_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.landed.notify_all();
    }

    /// The writer's thread was started and is gone: ended from outside
    /// (one that stops on its own sets `stopped`). A thread object is
    /// signalled once its thread ended, however it ended.
    fn gone(&self) -> bool {
        let Some(thread) = self.thread.get() else { return false };
        #[cfg(windows)]
        let gone = {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
            use windows_sys::Win32::System::Threading::WaitForSingleObject;
            // SAFETY: the thread's own handle, open for as long as the
            // writer keeps it (for good); a wait of no time.
            unsafe { WaitForSingleObject(thread.as_raw_handle(), 0) == WAIT_OBJECT_0 }
        };
        #[cfg(not(windows))]
        let gone = thread.is_finished();
        gone
    }

    /// The jobs left by a writer that stopped, written by the calling
    /// thread in the order pushed (one such thread at a time). Once none is
    /// left, every job pushed counts as landed: a job the writer's thread
    /// held when it was ended from outside ([`Writer::gone`]) never lands,
    /// and a wait for it must not last for ever (no job is pushed once the
    /// writer stopped).
    fn drain(&self) {
        let _one = self.draining.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let Some((seq, job)) = q.jobs.pop_front() else {
                let pushed = q.pushed;
                drop(q);
                self.landed(pushed, 0);
                return;
            };
            drop(q);
            self.run(&job);
            self.landed(seq, job.len);
        }
    }

    /// The writer's thread: each job in the order pushed, then the store
    /// fence, then how far it got, for as long as the process runs. Should
    /// it stop on a panic all the same, the job it held counts as landed
    /// (its write ran: a panic is caught there), the writer is marked
    /// stopped and the waiters are woken to write what is left.
    fn serve(&'static self) {
        struct Stop(&'static Writer, std::cell::Cell<(u64, usize)>);
        impl Drop for Stop {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.stopped.store(true, Ordering::Release);
                    let (seq, len) = self.1.get();
                    self.0.landed(seq, len);
                }
            }
        }
        let stop = Stop(self, std::cell::Cell::new((0, 0)));
        loop {
            let (seq, job) = {
                let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if let Some(next) = q.jobs.pop_front() {
                        break next;
                    }
                    q = self.work.wait(q).unwrap_or_else(|e| e.into_inner());
                }
            };
            stop.1.set((seq, job.len));
            // The title's bytes are read here, now.
            self.run(&job);
            self.landed(seq, job.len);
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

    /// Of two waits, the counts keep the longer as the longest, not their
    /// sum.
    #[test]
    fn the_longest_of_two_waits_is_the_longer_one() {
        let w = a_writer(1 << 20);
        let mut waits = Vec::new();
        // The longer first: the longest is not merely the last.
        for hold in [Duration::from_millis(60), Duration::from_millis(20)] {
            let (mem, _) = Mem::new(1, false);
            let seq = w.push(job(&mem, 0, &[1])).ok().expect("queued");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(w.wait_for(seq)).unwrap());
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
        let mark = rx.recv_timeout(Duration::from_millis(500)).expect("back at once while the writer is held");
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
        for name in ["serve", "drain"] {
            let loop_ = body(name);
            let ran = loop_.find("self.run(&job);").expect("the job run");
            let told = loop_.find("self.landed(seq, job.len);").expect("how far");
            assert!(ran < told, "{loop_}");
        }
        let landed = body("landed");
        assert!(landed.contains("self.done.fetch_max(seq, Ordering::AcqRel);"), "{landed}");
    }
}
