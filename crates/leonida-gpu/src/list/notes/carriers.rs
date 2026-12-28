//! The threads that carry the noted calls out ([`super`]): `LEONIDA_LISTS_NOTED_THREADS`, one for each phase that is noted
//! unless it says otherwise, 6 at most.
//!
//! They take lists from one queue in the order they were asked for. The title's thread asks while it still notes a list,
//! every few draws, so a list is asked for several times. Two lists of one row ([`super::Row`]) are never carried out at
//! once, and the row's lists stand in the queue as the title recorded them: a list is asked for at its close, before the
//! next one is begun.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use super::{Notes, Row, ends};

/// Looks at the queue before a carrier sleeps: some 20 microseconds, less than what Windows takes to wake it. The next
/// draws are often noted by then.
const LOOKS: u32 = 1000;
const MOST: usize = 6;

struct Asked {
    notes: Arc<Notes>,
    /// The number it was asked for by ([`super::ASKED`]).
    number: u32,
    row: Row,
}

struct Queue {
    lists: VecDeque<Asked>,
    /// The rows a carrier is at.
    busy: Vec<Row>,
    asleep: usize,
}

impl Queue {
    /// The first list whose row nobody is at: its row is taken.
    fn next(&mut self) -> Option<Asked> {
        let at = self.lists.iter().position(|asked| !self.busy.contains(&asked.row))?;
        let next = self.lists.remove(at)?;
        self.busy.push(next.row);
        Some(next)
    }

    /// The lists a carrier could take now.
    fn free(&self) -> usize {
        self.lists.iter().filter(|asked| !self.busy.contains(&asked.row)).count()
    }
}

/// The queue and those who serve it.
pub(super) struct Carriers {
    queue: Mutex<Queue>,
    asked_for: Condvar,
    /// [`Queue::free`], to be looked at without the lock.
    free: AtomicUsize,
    /// Each list is a row of its own.
    side_by_side: AtomicBool,
}

pub(super) static OURS: Carriers = Carriers::new();

/// Starts those of this run, for `phases` noted phases, once: how many there are.
pub(super) fn start(phases: usize) -> usize {
    static STARTED: OnceLock<usize> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let wanted = wanted(std::env::var("LEONIDA_LISTS_NOTED_THREADS").ok().as_deref(), phases);
        OURS.started(wanted, wanted > phases)
    })
}

/// Whether this run's lists are carried out side by side, whatever row they are in.
pub(super) fn side_by_side() -> bool {
    OURS.side_by_side()
}

fn wanted(value: Option<&str>, phases: usize) -> usize {
    value.and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(phases).clamp(1, MOST)
}

/// `LEONIDA_LISTS_NOTED_RAISED=1`: the carrier above normal priority. Off by default.
const RAISED: &str = "LEONIDA_LISTS_NOTED_RAISED";

/// Whether a carrier is raised: when asked, and only one carrier alone.
/// (Several would take as many processors from the title.)
fn is_raised(value: Option<&OsStr>, carriers: usize) -> bool {
    carriers == 1 && leonida_core::switch::value_on(RAISED, value)
}

/// The calling thread, a carrier, above normal. True if it is.
///
/// Most of the title's threads are at normal (its sound's may be above):
/// where they keep every processor busy, one of them may have the carrier's
/// while the frame waits for it. Not under Wine, where a priority is its
/// server's to change.
fn first_in_turn(asked: bool) -> bool {
    use windows_sys::Win32::System::Threading as t;
    if !asked || crate::host::on_wine() {
        return false;
    }
    // SAFETY: the calling thread's own priority.
    unsafe { t::SetThreadPriority(t::GetCurrentThread(), t::THREAD_PRIORITY_ABOVE_NORMAL) != 0 }
}

impl Carriers {
    pub(super) const fn new() -> Self {
        Carriers {
            queue: Mutex::new(Queue { lists: VecDeque::new(), busy: Vec::new(), asleep: 0 }),
            asked_for: Condvar::new(),
            free: AtomicUsize::new(0),
            side_by_side: AtomicBool::new(false),
        }
    }

    /// Starts `wanted` threads that serve the queue: how many it was.
    pub(super) fn started(&'static self, wanted: usize, side_by_side: bool) -> usize {
        self.side_by_side.store(side_by_side, Ordering::Relaxed);
        (0..wanted)
            .take_while(|n| {
                // (A title thread that records has a megabyte and more of its own.)
                let thread = std::thread::Builder::new().name(format!("leonida-lists-{n}")).stack_size(8 << 20);
                match thread.spawn(crate::ending::waited_for(move || self.carry(wanted))) {
                    Ok(_) => true,
                    Err(e) => {
                        tracing::warn!(error = %e, "LEONIDA_LISTS_NOTED: a thread that carries the calls out was not started");
                        false
                    }
                }
            })
            .count()
    }

    pub(super) fn side_by_side(&self) -> bool {
        self.side_by_side.load(Ordering::Relaxed)
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The queue was changed: how many lists can be taken, and a carrier woken if one sleeps by one of them.
    fn changed(&self, queue: std::sync::MutexGuard<'_, Queue>) {
        let free = queue.free();
        self.free.store(free, Ordering::SeqCst);
        let wake = free > 0 && queue.asleep > 0;
        drop(queue);
        if wake {
            self.asked_for.notify_one();
        }
    }

    /// Puts a list into the queue, unless it is there or a thread has its turn.
    pub(super) fn ask(&self, notes: &Arc<Notes>) {
        let mut queue = self.queue();
        let Some(number) = notes.asked_for() else { return };
        queue.lists.push_back(Asked { notes: Arc::clone(notes), number, row: notes.row.load(Ordering::Relaxed) });
        self.changed(queue);
    }

    fn next(&self) -> Asked {
        // (Behind the lists carried out last, and only with nothing asked for: the frame waits for this thread.)
        if self.free.load(Ordering::SeqCst) == 0 {
            ends::look();
        }
        for _ in 0..LOOKS {
            if self.free.load(Ordering::Relaxed) != 0 {
                let mut queue = self.queue();
                if let Some(next) = queue.next() {
                    self.changed(queue);
                    return next;
                }
            }
            std::hint::spin_loop();
        }
        let mut queue = self.queue();
        loop {
            if let Some(next) = queue.next() {
                self.changed(queue);
                return next;
            }
            queue.asleep += 1;
            queue = self.asked_for.wait(queue).unwrap_or_else(|e| e.into_inner());
            queue.asleep -= 1;
        }
    }

    fn carry(&self, carriers: usize) {
        crate::host::frame_thread();
        let raised = first_in_turn(is_raised(std::env::var_os(RAISED).as_deref(), carriers));
        tracing::info!(raised, "command lists: the carrier's priority above normal ({RAISED})");
        loop {
            let next = self.next();
            // (Not taken: another thread was at it since, and left nothing.)
            if next.notes.take(next.number) {
                next.notes.carry_out();
            }
            let mut queue = self.queue();
            queue.busy.retain(|&row| row != next.row);
            self.changed(queue);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_a_carrier_for_each_phase_unless_another_number_is_asked_for() {
        let asked = [None, Some(""), Some("x"), Some("0"), Some("3"), Some(" 5 "), Some("99")];
        assert_eq!(asked.map(|value| wanted(value, 1)), [1, 1, 1, 1, 3, 5, 6]);
        assert_eq!(asked.map(|value| wanted(value, 3)), [3, 3, 3, 1, 3, 5, 6]);
    }

    #[test]
    fn one_carrier_alone_goes_first_and_only_when_asked() {
        let raised = |value: &str, carriers| is_raised(Some(value.as_ref()), carriers);
        assert!(!is_raised(None, 1));
        assert_eq!(["1", " on ", "TRUE", "yes"].map(|v| raised(v, 1)), [true; 4]);
        assert_eq!(["", "0", " OFF ", "False", "no"].map(|v| raised(v, 1)), [false; 5]);
        assert!(!raised("1", 2));
    }

    #[test]
    fn a_carrier_is_above_the_titles_threads_when_asked() {
        use windows_sys::Win32::System::Threading as t;
        let wine = crate::host::on_wine();
        for asked in [false, true] {
            let (on, priority) = std::thread::spawn(move || {
                let on = first_in_turn(asked);
                // SAFETY: the pseudo-handle is the calling thread's.
                (on, unsafe { t::GetThreadPriority(t::GetCurrentThread()) })
            })
            .join()
            .unwrap();
            assert_eq!(on, asked && !wine);
            assert_eq!(priority, if on { t::THREAD_PRIORITY_ABOVE_NORMAL } else { 0 });
        }
    }

    #[test]
    fn two_lists_of_a_row_are_not_carried_out_at_once() {
        let mut queue = Queue { lists: VecDeque::new(), busy: Vec::new(), asleep: 0 };
        let notes = Arc::new(Notes::new());
        for (number, row) in [(3, 1), (4, 1), (5, 2), (6, 1), (7, 3), (8, 2)] {
            queue.lists.push_back(Asked { notes: Arc::clone(&notes), number, row });
        }
        let mut next = |done: Option<Row>| {
            queue.busy.retain(|&row| Some(row) != done);
            let free = queue.free();
            let next = queue.next().map(|asked| asked.number);
            assert_eq!(free == 0, next.is_none());
            next
        };
        assert_eq!([None, None, None, None].map(&mut next), [Some(3), Some(5), Some(7), None]);
        assert_eq!([Some(3), Some(1), None, Some(2), Some(1), Some(1)].map(&mut next), [None, Some(4), None, Some(8), Some(6), None]);
    }

    /// Another thread may ask for a list while the title notes it (an object's end does): the title finds it asked for only
    /// when it stands in the queue, or the list it begins next would stand ahead of it.
    #[test]
    fn a_list_is_asked_for_as_it_goes_into_the_queue() {
        use super::super::FREE;
        let notes = Arc::new(Notes::new());
        notes.tape.begin();
        std::thread::scope(|scope| {
            let queue = OURS.queue();
            let asks = scope.spawn(|| notes.ask());
            std::thread::sleep(std::time::Duration::from_millis(50));
            let turn = notes.turn.load(Ordering::SeqCst);
            drop(queue);
            asks.join().unwrap();
            assert_eq!(turn, FREE, "asked for, and nowhere in the queue");
        });
    }
}
