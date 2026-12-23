//! Whether the card's device is gone, and what was on the card then, in an order that still ends with a report where
//! the driver no longer answers.
//!
//! `GetDeviceRemovedReason` can stand in the driver once the device is lost. Asked first, before a failure was claimed
//! (`crate::ending`), it kept the thread that had found the loss with nothing said and nothing to end the run. The
//! fences are read before it: at `u64::MAX` they prove the removal by themselves. The pipelines in flight are said next,
//! from memory alone, and only then is the driver asked for its reason, bounded by the claim.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use super::{Host, HostList, LINE, at_once, fail, flights_of};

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

/// [`check`], of the host's device.
pub(crate) fn gone(host: &Host) -> bool {
    // SAFETY: plain queries on our fences and device.
    let completed = host.fences.each_ref().map(|f| unsafe { f.GetCompletedValue() });
    // SAFETY: as above.
    check(completed, || unsafe { host.device.GetDeviceRemovedReason() })
}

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
            if start.elapsed() > Duration::from_secs(8) {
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
        assert!(saved.contains("list 0: pipelines [\"test-pipeline\"]"), "{log}");
    }
}
