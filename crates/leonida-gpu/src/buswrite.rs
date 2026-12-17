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
//! title memory itself when the lists run.
//!
//! A job keeps its destination alive until it has landed (an `Arc`): a
//! copy let go by the title meanwhile is written and then dropped. Past
//! [`Writer`]'s limit of bytes waiting, a push is refused and the caller
//! writes the bytes itself, as without the writer. A job whose write
//! panics is counted and the writer goes on: a submission never waits on
//! a writer that stopped.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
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
    /// The most bytes waiting: a push past it is refused.
    most: usize,
    /// [`Counts`], in its order.
    counts: [AtomicU64; 8],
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
            most,
            counts: [const { AtomicU64::new(0) }; 8],
        }
    }

    fn add(&self, at: usize, n: u64) {
        self.counts[at].fetch_add(n, Ordering::Relaxed);
    }

    /// The counts since they were last taken, set back to zero.
    pub(crate) fn taken(&self) -> Counts {
        let [jobs, bytes, refused, failed, busy, asked, behind, waited] = self.counts.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
        Counts { jobs, bytes, refused, failed, busy, asked, behind, waited }
    }

    /// `job` queued for the writer's thread (started at the first push):
    /// its sequence number; refused, and handed back, when the bytes
    /// waiting would pass the limit, or when the thread cannot be started.
    pub(crate) fn push(&'static self, job: Job) -> Result<u64, Job> {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.waiting.saturating_add(job.len) > self.most {
            drop(q);
            self.add(2, 1);
            return Err(job);
        }
        if !q.started {
            let spawned = std::thread::Builder::new().name("leonida-buswrite".into()).spawn(move || self.serve());
            if spawned.is_err() {
                drop(q);
                self.add(2, 1);
                return Err(job);
            }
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
            // (A timeout as well: a store of `done` between the check and
            // the wait is seen at the next turn.)
            held = self
                .landed
                .wait_timeout(held, Duration::from_millis(1))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        let waited = began.elapsed();
        self.add(6, 1);
        self.add(7, waited.as_nanos() as u64);
        Some(waited)
    }

    /// The writer's thread: each job in the order pushed, then the store
    /// fence, then how far it got, for as long as the process runs.
    fn serve(&'static self) {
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
            let began = Instant::now();
            // The title's bytes are read here, now. A write that panics
            // loses its bytes and is counted; the writer goes on, so that
            // no submission waits on a thread that stopped.
            let landed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.dest.put(job.at, job.src, job.len)));
            crate::cardwrite::fence();
            if !matches!(landed, Ok(true)) {
                self.add(3, 1);
            }
            self.add(4, began.elapsed().as_nanos() as u64);
            let len = job.len;
            // The destination is let go here, once its bytes landed.
            drop(job);
            self.queue.lock().unwrap_or_else(|e| e.into_inner()).waiting -= len;
            self.done.store(seq, Ordering::Release);
            let _held = self.landed_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.landed.notify_all();
        }
    }
}

/// The bus writer of host copies written in place
/// (`LEONIDA_HOSTCOPY_INPLACE_ASYNC`, `crate::shadow`): 64 MiB waiting at
/// most.
pub(crate) static HOST_COPIES: Writer = Writer::new(64 << 20);

/// Before a host submission's lists go (`Host::submit`, after the fed
/// heap's writes in flight are met): every job pushed to [`HOST_COPIES`]
/// before now is on the bus. One load while nothing was ever pushed.
pub(crate) fn before_lists() {
    HOST_COPIES.wait_for_pushed();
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
        while w.done() < seq {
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
        assert!(waited.is_some_and(|d| d >= Duration::from_millis(40)), "{waited:?}");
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
        assert!(c.waited >= 20_000_000, "{c:?}");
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

    /// The host submission's wait is the host copies' writer's.
    #[test]
    fn before_lists_waits_for_what_was_pushed_to_the_host_copies_writer() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let from = code.find("\npub(crate) fn before_lists() {").expect("the function");
        let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        assert!(!body.contains("#[cfg(test)]"), "the function alone, not past its end:\n{body}");
        assert!(body.contains("HOST_COPIES.wait_for_pushed()"), "{body}");
    }

    /// The writer runs the store fence after its jobs' bytes and before it
    /// says how far it got: a submission that saw `done` sees the bytes on
    /// the bus.
    #[test]
    fn the_writer_fences_before_it_says_how_far_it_got() {
        let code = include_str!("buswrite.rs").replace("\r\n", "\n");
        let from = code.find("\n    fn serve(").expect("the writer's loop");
        let body = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        let put = body.find(".put(").expect("the jobs written");
        let fence = body.find("crate::cardwrite::fence();").expect("the fence");
        let done = body.find("self.done.store(").expect("how far");
        assert!(put < fence && fence < done, "{body}");
    }
}
