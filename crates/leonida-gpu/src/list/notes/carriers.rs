//! The threads that carry the noted calls out ([`super`]): `LEONIDA_LISTS_NOTED_THREADS`, 1 unless it says more, 6 at most.
//!
//! They take lists from one queue in the order they were asked for. The title's thread asks while it still notes a list,
//! every few draws, so a list is asked for several times, and one carrier alone goes through the lists as the title
//! records them: a list is asked for at its close, before the next one is begun.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use super::{Notes, ends};

/// Looks at the queue before a carrier sleeps: some 20 microseconds, less than what Windows takes to wake it. The next
/// draws are often noted by then.
const LOOKS: u32 = 1000;
const MOST: usize = 6;

struct Queue {
    /// The lists, each with the number it was asked for by.
    lists: VecDeque<(Arc<Notes>, u32)>,
    asleep: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { lists: VecDeque::new(), asleep: 0 });
static ASKED_FOR: Condvar = Condvar::new();
/// The lists in the queue, to be looked at without its lock.
static LEFT: AtomicUsize = AtomicUsize::new(0);

fn queue() -> std::sync::MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The carriers there are, started when first asked for.
pub(super) fn count() -> usize {
    static STARTED: OnceLock<usize> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let wanted = wanted(std::env::var("LEONIDA_LISTS_NOTED_THREADS").ok().as_deref());
        (0..wanted)
            .take_while(|n| {
                // (A title thread that records has a megabyte and more of its own.)
                let thread = std::thread::Builder::new().name(format!("leonida-lists-{n}")).stack_size(8 << 20);
                match thread.spawn(crate::ending::waited_for(carry)) {
                    Ok(_) => true,
                    Err(e) => {
                        tracing::warn!(error = %e, "LEONIDA_LISTS_NOTED: a thread that carries the calls out was not started");
                        false
                    }
                }
            })
            .count()
    })
}

fn wanted(value: Option<&str>) -> usize {
    value.and_then(|v| v.trim().parse::<usize>().ok()).map_or(1, |n| n.clamp(1, MOST))
}

/// Puts a list into the queue, unless it is there or a thread has its turn.
pub(super) fn ask(notes: &Arc<Notes>) {
    let mut queue = queue();
    let Some(asked) = notes.asked_for() else { return };
    queue.lists.push_back((Arc::clone(notes), asked));
    LEFT.store(queue.lists.len(), Ordering::SeqCst);
    let wake = queue.asleep > 0;
    drop(queue);
    if wake {
        ASKED_FOR.notify_one();
    }
}

fn next() -> (Arc<Notes>, u32) {
    // (Behind the lists carried out last, and only with nothing asked for: the frame waits for this thread.)
    if LEFT.load(Ordering::SeqCst) == 0 {
        ends::look();
    }
    for _ in 0..LOOKS {
        if LEFT.load(Ordering::Relaxed) != 0 {
            let mut queue = queue();
            if let Some(next) = queue.lists.pop_front() {
                LEFT.store(queue.lists.len(), Ordering::SeqCst);
                return next;
            }
        }
        std::hint::spin_loop();
    }
    let mut queue = queue();
    loop {
        if let Some(next) = queue.lists.pop_front() {
            LEFT.store(queue.lists.len(), Ordering::SeqCst);
            return next;
        }
        queue.asleep += 1;
        queue = ASKED_FOR.wait(queue).unwrap_or_else(|e| e.into_inner());
        queue.asleep -= 1;
    }
}

fn carry() {
    crate::host::frame_thread();
    loop {
        let (notes, asked) = next();
        // (Not taken: another thread was at it since, and left nothing.)
        if notes.take(asked) {
            notes.carry_out();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn there_is_one_carrier_unless_more_are_asked_for() {
        use super::wanted;
        assert_eq!([None, Some(""), Some("x"), Some("0"), Some("3"), Some(" 5 "), Some("99")].map(wanted), [1, 1, 1, 1, 3, 5, 6]);
    }

    /// Another thread may ask for a list while the title notes it (an object's end does): the title finds it asked for only
    /// when it stands in the queue, or the list it begins next would stand ahead of it.
    #[test]
    fn a_list_is_asked_for_as_it_goes_into_the_queue() {
        use super::super::FREE;
        use super::*;
        let notes = Arc::new(Notes::new());
        notes.tape.begin();
        std::thread::scope(|scope| {
            let queue = queue();
            let asks = scope.spawn(|| notes.ask());
            std::thread::sleep(std::time::Duration::from_millis(50));
            let turn = notes.turn.load(Ordering::SeqCst);
            drop(queue);
            asks.join().unwrap();
            assert_eq!(turn, FREE, "asked for, and nowhere in the queue");
        });
    }
}
