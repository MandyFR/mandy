//! Whether the card's device is gone, and what was on the card then, in an order that still ends with a report where
//! the driver no longer answers.
//!
//! `GetDeviceRemovedReason` can stand in the driver once the device is lost. Asked first, before a failure was claimed
//! (`crate::ending`), it kept the thread that had found the loss with nothing said and nothing to end the run. The
//! fences are read before it: at `u64::MAX` they prove the removal by themselves. The pipelines in flight are said next,
//! from memory alone, and only then is the driver asked for its reason, bounded by the claim.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicBool, Ordering};

use super::{Flight, Host, HostList, LINE, at_once, fail, flights_of};

/// The pipelines of one list, or none where another thread holds them.
type Names = Option<Vec<String>>;

/// The lists named at most, and the bytes of their names.
const LISTS_NAMED: usize = 64;
const LIMIT: usize = 12 << 10;

/// Whether the device is removed: its queues' fences at `completed`, or the driver's reason, asked by `query` only
/// where they do not say so. (Some runtimes leave the fences at their last good value after a removal.)
fn check(completed: [u64; 2], query: impl FnOnce() -> windows::core::Result<()>) -> bool {
    completed.contains(&u64::MAX) || query().is_err()
}

/// Whether the device was found removed, by whoever asked first.
static GONE: AtomicBool = AtomicBool::new(false);

fn reached(host: &Host) -> [u64; 2] {
    // SAFETY: plain queries on our fences.
    host.fences.each_ref().map(|f| unsafe { f.GetCompletedValue() })
}

/// [`check`], of the host's device.
pub(crate) fn gone(host: &Host) -> bool {
    // SAFETY: a plain query on our device.
    let gone = check(reached(host), || unsafe { host.device.GetDeviceRemovedReason() });
    if gone {
        GONE.store(true, Ordering::Relaxed);
    }
    gone
}

/// Whether the device is known to be gone with nothing asked of the driver: it was found so before, or its fences say it.
/// Never makes the device to ask it.
pub(crate) fn known() -> bool {
    GONE.load(Ordering::Relaxed) || super::host_if_initialized().is_some_and(|host| reached(host).contains(&u64::MAX))
}

/// The report's first part, from memory alone and waiting for no thread: what happened around the game, what the layer did
/// last, and the flights still in the line with how the card stood to each of their lists (`crate::standing`).
///
/// It came last, behind what is asked of the driver, and an Arc B580's never came: the driver kept the thread that asked it
/// for the fault, the run was ended thirteen seconds later, and the one submission that had been named was one the card had
/// run whole. The lists it stood in were in the line.
#[cold]
pub(crate) fn say_first() {
    // Windows writes its own part a moment after the loss; another thread reads it.
    crate::outside::card_lost();
    tracing::error!("{}", crate::outside::said());
    if let Some(clocks) = crate::cardclock::said() {
        tracing::error!("{clocks}");
    }
    super::log_removal_context();
}

/// Of the flights in the line, oldest first and each with its queue: the first of each queue. A queue runs its flights one
/// after the other, so that a card that stands does in one of these.
fn firsts<T: Copy>(flights: impl Iterator<Item = (usize, T)>) -> Vec<T> {
    let mut seen = Vec::new();
    flights.filter(|(queue, _)| !seen.contains(queue) && { seen.push(*queue); true }).map(|(_, flight)| flight).collect()
}

/// The lines for a flight the card has not finished: each of its lists that binds something or that the card has begun.
fn standing_lines(flight: &Flight) -> Vec<String> {
    let mut lines = Vec::new();
    for (k, &i) in flight.order.iter().enumerate() {
        let Some(list) = flight.lists.get(i).map(|l| l.host()) else { continue };
        let (stood, names) = (list.list.stood(), names(list));
        if stood.is_empty() && names.as_ref().is_some_and(Vec::is_empty) {
            continue;
        }
        let names = names.map_or_else(|| "not known, another thread holds them".to_owned(), |names| format!("{names:?}"));
        lines.push(format!(
            "submission {} ({} queue), list {i} ({} of {} as they run): {stood}pipelines {names}",
            flight.number,
            crate::queues::name(flight.queue),
            k + 1,
            flight.order.len()
        ));
    }
    lines
}

/// Of `flight`, a line for each list the card has begun and not finished: what it asked of the card ([`crate::stoodin`]).
pub(super) fn stood_in(flight: &Flight) -> Vec<String> {
    let lists = flight.order.iter().filter_map(|&i| Some((i, flight.lists.get(i)?.host())));
    lists
        .filter_map(|(i, list)| {
            let names = at_once(&list.pipelines).map(|p| p.clone()).unwrap_or_default();
            Some(format!("submission {}, list {i}, begun and not finished: {}", flight.number, list.list.asked_in(&names)?))
        })
        .collect()
}

/// The card has been waited for `ms` and has not answered: says what it was given and has not finished, and what happened
/// around the game, while there is still a process to say it. Windows resets a card after two seconds, and a driver may end
/// the process with it: a player's report of a card that stood for ten seconds had not one word of what it stood in.
#[cold]
pub(crate) fn say_standing(ms: u64) {
    let started = super::started();
    let head = format!("the card has not answered for {ms} ms: submissions started {started}, finished {}", super::finished());
    // (Read whole before a line is written: a log that stands must not keep the line of flights with it.)
    let lines = at_once(&LINE).map(|line| {
        let flights = flights_of(&line);
        // (What the lists it stood in asked for ahead: the lines behind it may be cut.)
        let firsts = firsts(flights.iter().map(|&f| (f.queue, f)));
        firsts.iter().flat_map(|f| stood_in(f)).chain(firsts.iter().flat_map(|f| standing_lines(f))).collect::<Vec<_>>()
    });
    tracing::warn!("{head}; {}{}", crate::outside::said(), crate::rt::told_of_instances());
    match lines {
        None => tracing::warn!("not answered: what it was given is not said, another thread holds the line"),
        Some(lines) if lines.is_empty() => tracing::warn!("not answered: no submission in the line that binds anything"),
        Some(lines) => {
            let mut left = STANDING_LIMIT;
            for line in lines {
                if line.len() > left {
                    tracing::warn!("not answered: more lists (cut)");
                    break;
                }
                left -= line.len();
                tracing::warn!("not answered: {line}");
            }
        }
    }
}

/// The bytes of the lines of a card that stands.
const STANDING_LIMIT: usize = 48 << 10;

/// The lines that name the pipelines of `lists`, [`LIMIT`] bytes of them at most.
fn lines(lists: impl Iterator<Item = Names>) -> Vec<String> {
    let mut left = LIMIT;
    let mut lines = Vec::new();
    for (i, names) in lists.take(LISTS_NAMED).enumerate() {
        let line = match names {
            Some(names) => format!("in flight at the failure, list {i}: pipelines {names:?}"),
            None => format!("in flight at the failure, list {i}: its pipelines cannot be read (another thread holds them)"),
        };
        if line.len() > left {
            lines.push("in flight at the failure: more lists (cut)".to_owned());
            break;
        }
        left -= line.len();
        lines.push(line);
    }
    lines
}

fn names(list: &HostList) -> Names {
    at_once(&list.pipelines).map(|p| p.iter().cloned().collect())
}

/// This thread reports the failure `text`; what was on the card is in the log before the driver is asked anything.
#[cold]
fn claim(text: &str, lists: impl FnOnce() -> Vec<Names>) {
    GONE.store(true, Ordering::Relaxed);
    crate::ending::claim(text);
    for line in lines(lists().into_iter()) {
        tracing::error!("{line}");
    }
}

/// Ends the run with `text`, the device found removed by a thread that waits: the lists of the flights in the line are
/// named, where no other thread holds it.
#[cold]
pub(crate) fn fail_in_flight(text: String) -> ! {
    // (Read whole before a line is written: a log that stands must not keep the line of flights with it.)
    claim(&text, || {
        let Some(line) = at_once(&LINE) else { return Vec::new() };
        let flights = flights_of(&line);
        let lists = flights.iter().flat_map(|f| f.order.iter().filter_map(|&i| f.lists.get(i)));
        lists.take(LISTS_NAMED).map(|list| names(list.host())).collect()
    });
    fail(format_args!("{text}"))
}

/// Ends the run with `text`: the lists `runs` went to the card, and the signal behind them failed.
#[cold]
pub(super) fn fail_sent(runs: &[&HostList], text: String) -> ! {
    claim(&text, || runs.iter().take(LISTS_NAMED).map(|run| names(run)).collect());
    fail(format_args!("{text}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_HUNG;

    #[test]
    fn either_removed_fence_defers_the_query_and_ordinary_fences_still_probe() {
        for completed in [[u64::MAX, 1], [1, u64::MAX], [u64::MAX; 2]] {
            assert!(check(completed, || panic!("early query")));
        }
        assert!(!check([1, 2], || Ok(())));
        assert!(check([1, 2], || Err(DXGI_ERROR_DEVICE_HUNG.into())));
    }

    #[test]
    fn a_card_stands_in_the_first_flight_of_a_queue() {
        // Oldest first: the graphics queue's 7 and 9, the compute queue's 8 and 10.
        assert_eq!(firsts([(0, 7), (1, 8), (0, 9), (1, 10)].into_iter()), [7, 8]);
        assert_eq!(firsts([(1, 3), (1, 4)].into_iter()), [3]);
        assert!(firsts(std::iter::empty::<(usize, u32)>()).is_empty());
    }

    #[test]
    fn the_lists_are_named_up_to_a_limit() {
        let named = |name: &str| Some(vec![name.to_owned()]);
        let said = lines([named("a"), None].into_iter());
        assert_eq!(said[0], "in flight at the failure, list 0: pipelines [\"a\"]");
        assert!(said[1].contains("list 1") && said[1].contains("cannot be read"));
        let long = "p".repeat(LIMIT / 3);
        let said = lines((0..10).map(|_| named(&long)));
        assert_eq!(said.len(), 3);
        assert!(said[2].ends_with("(cut)"));
        assert_eq!(lines((0..500).map(|_| named("a"))).len(), LISTS_NAMED);
    }

    #[test]
    fn stuck_removal_query_keeps_pipelines_and_exits_on_deadline() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        const CHILD: &str = "LEONIDA_TEST_STUCK_REMOVAL_CHILD";
        if std::env::var_os(CHILD).is_some() {
            leonida_core::logging::init();
            crate::ending::tests::prepare_deadline(Duration::from_millis(500), |what| eprintln!("saved: {what}"));
            assert!(check([0, u64::MAX], || panic!("early query")));
            claim("relay fences", || vec![Some(vec!["test-pipeline".into()])]);
            eprintln!("query entered");
            loop {
                std::thread::park();
            }
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "host::removal::tests::stuck_removal_query_keeps_pipelines_and_exits_on_deadline", "--nocapture"])
            .env(CHILD, "1")
            .env_remove("LEONIDA_LOG")
            .env_remove("RUST_LOG")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(20) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("stuck removal report outlived the deadline");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let out = child.wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code().map(|c| c as u32), Some(0x887A_0005), "{log}");
        let (saved, _) = log.split_once("query entered").expect("the fake query ran");
        assert!(saved.contains("saved: relay fences"), "{log}");
        // The first part is there though the driver never answers: the layer's last steps, then the line of flights.
        for part in ["around the game", "device removal: the submitting thread was"] {
            assert!(saved.contains(part), "{part}: {log}");
        }
        assert_eq!(log.matches("device removal: the submitting thread was").count(), 1, "said once");
        assert!(saved.contains("list 0: pipelines [\"test-pipeline\"]"), "{log}");
    }
}
