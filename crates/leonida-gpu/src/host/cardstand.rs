//! Where the host queues stand in a wait for the card that does not end.
//!
//! "not ended after 10 s" is the same line for a shader that never ends and for two queues that each wait for the
//! other. Said with it: what each queue's fence has reached of what was sent, what each queue was last told to wait for
//! on the other, and the pipelines of the oldest submission each has not finished. A thread that stands may hold any
//! lock: they are only tried, and what could not be read is said to be.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::fmt::Write;
use std::sync::atomic::Ordering;

use super::{Flight, LINE, at_once, flights_of, host_if_initialized};

/// Pipelines of a list, and lists of a submission, named at most.
const NAMED: usize = 16;

/// The first submission of a host queue that its fence has not reached.
struct Oldest {
    number: u64,
    queue: usize,
    fence: u64,
    /// The pipelines of each list, or none where another thread holds them.
    lists: Vec<Option<Vec<String>>>,
}

/// Says where the queues stand, for the wait `what`.
pub(super) fn say(what: &str) {
    let Some(host) = host_if_initialized() else { return };
    let [graphics, compute] = &host.fences;
    // SAFETY: plain queries of our fences.
    let reached = [graphics, compute, &host.copy_fence].map(|f| unsafe { f.GetCompletedValue() });
    let [graphics, compute] = &host.signalled;
    let sent = [graphics, compute, &host.copy_sent].map(|v| v.load(Ordering::Acquire));
    let waited = at_once(&host.waited).map(|w| *w);
    // Read whole before a line is written: a log that stands must not keep the line of flights with it.
    let oldest = at_once(&LINE).map(|line| {
        let flights = flights_of(&line);
        let sent = flights.iter().map(|f| (f.queue, f.fence));
        unfinished(sent, [reached[0], reached[1]]).into_iter().map(|i| of(flights[i])).collect::<Vec<_>>()
    });
    tracing::warn!("{}", queues(what, reached, sent, waited));
    match oldest {
        None => tracing::warn!("card wait: the unfinished submissions cannot be read (another thread holds their line)"),
        Some(oldest) => {
            for line in oldest.iter().flat_map(lines) {
                tracing::warn!("{line}");
            }
        }
    }
}

fn of(flight: &Flight) -> Oldest {
    let lists = flight.order.iter().filter_map(|&i| flight.lists.get(i)).take(NAMED);
    let named = |list: &crate::list::Detached| {
        at_once(&list.host().pipelines).map(|p| p.iter().take(NAMED).cloned().collect())
    };
    Oldest { number: flight.number, queue: flight.queue, fence: flight.fence, lists: lists.map(named).collect() }
}

/// The places in `flights` (each one's queue and fence value, in the order they were sent) of the first one that each
/// queue has not finished, its fence at `reached`.
fn unfinished(flights: impl Iterator<Item = (usize, u64)> + Clone, reached: [u64; 2]) -> Vec<usize> {
    let first = |queue: usize| flights.clone().position(|(q, fence)| q == queue && fence > reached[queue]);
    (0..2).filter_map(first).collect()
}

fn queues(what: &str, reached: [u64; 3], sent: [u64; 3], waited: Option<[u64; 2]>) -> String {
    let mut text = format!("card wait: {what}:");
    for ((queue, reached), sent) in ["graphics", "compute", "copy"].iter().zip(reached).zip(sent) {
        let _ = match reached {
            u64::MAX => write!(text, " the {queue} queue is gone (sent {sent});"),
            _ => write!(text, " the {queue} queue has reached {reached} of {sent};"),
        };
    }
    let _ = match waited {
        Some([graphics, compute]) => {
            write!(text, " last told to wait: graphics for compute {graphics}, compute for graphics {compute};")
        }
        None => write!(text, " what they were last told to wait for cannot be read (another thread holds it);"),
    };
    let _ = write!(text, " submissions started {}, finished {}", super::started(), super::finished());
    text
}

fn lines(oldest: &Oldest) -> Vec<String> {
    let Oldest { number, queue, fence, lists } = oldest;
    let head = format!("card wait: the {} queue has not finished submission {number} (fence {fence})", crate::queues::name(*queue));
    if lists.is_empty() {
        return vec![format!("{head}, without a list")];
    }
    let list = |(n, pipelines): (usize, &Option<Vec<String>>)| match pipelines {
        Some(p) => format!("{head}, list {}: pipelines {p:?}", n + 1),
        None => format!("{head}, list {}: pipelines not read (another thread holds them)", n + 1),
    };
    lists.iter().enumerate().map(list).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queues::{COMPUTE, GRAPHICS};

    #[test]
    fn the_oldest_submission_each_queue_has_not_finished_is_found() {
        let sent = [(GRAPHICS, 10), (COMPUTE, 5), (GRAPHICS, 11), (COMPUTE, 6)];
        let at = |reached| unfinished(sent.into_iter(), reached);
        assert_eq!(at([9, 4]), [0, 1]);
        assert_eq!(at([10, 5]), [2, 3]);
        assert_eq!(at([11, 5]), [3]);
        assert!(at([11, 6]).is_empty());
        assert!(at([u64::MAX; 2]).is_empty());
    }

    #[test]
    fn the_line_has_what_each_queue_reached_and_waits_for() {
        let text = queues("the relay", [120, 87, 9], [124, 90, 9], Some([88, 121]));
        for part in [
            "card wait: the relay: the graphics queue has reached 120 of 124; the compute queue has reached 87 of 90;",
            "the copy queue has reached 9 of 9;",
            "graphics for compute 88, compute for graphics 121",
            "submissions started ",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        let text = queues("the relay", [u64::MAX, 1, 2], [3, 1, 2], None);
        assert!(text.contains("the graphics queue is gone (sent 3)") && text.contains("cannot be read"), "{text}");
    }

    #[test]
    fn a_submission_names_its_lists_pipelines_or_says_they_are_held() {
        let of = |lists| Oldest { number: 7, queue: COMPUTE, fence: 88, lists };
        let said = lines(&of(vec![Some(vec!["a".into(), "b".into()]), None]));
        assert_eq!(said[0], "card wait: the compute queue has not finished submission 7 (fence 88), list 1: pipelines [\"a\", \"b\"]");
        assert!(said[1].ends_with("list 2: pipelines not read (another thread holds them)"), "{}", said[1]);
        assert_eq!(lines(&of(Vec::new())).len(), 1);
    }

    #[test]
    fn without_a_device_nothing_is_asked_nor_made() {
        // The library's tests run where no device was made too: saying it must not make one.
        if host_if_initialized().is_none() {
            say("a test");
        }
    }
}
