//! Whether the card's device is gone, and what was on the card then, in an order that still ends with a report where
//! the driver no longer answers.
//!
//! `GetDeviceRemovedReason` can stand in the driver once the device is lost. Asked first, before a failure was claimed
//! (`crate::ending`), it kept the thread that had found the loss with nothing said and nothing to end the run. The
//! fences are read before it: at `u64::MAX` they prove the removal by themselves. The pipelines in flight are said next,
//! from memory alone, and only then is the driver asked for its reason, bounded by the claim.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{Flight, Host, HostList, LINE, at_once, fail, flights_of};
use crate::standing::Stood;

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
        let said = list.list.said();
        lines.push(format!(
            "submission {} ({} queue), list {i} ({} of {} as they run): {said}pipelines {names}",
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
        let lists = firsts.iter().flat_map(|f| stood_in(f)).chain(firsts.iter().flat_map(|f| standing_lines(f)));
        present_lines(&flights).into_iter().chain(lists).collect::<Vec<_>>()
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

/// A present as the report sees it: how the card stood to the list that fills the window's picture and whether all before
/// that was done (none: the list had no mark), and, by number, that list's submission and the last one started when the call
/// came back (0: it has not).
struct Present {
    picture: Option<(Stood, Option<bool>)>,
    own: u64,
    back: u64,
    /// Intel's swap chain took it.
    xess: bool,
}

/// A line for each of `presents`, oldest first, by its own marks and by what else is in flight on the graphics queue: `sent`,
/// each submission's number and how the card stood to those of its lists that have a mark, as they run.
fn told_of_presents(presents: &[Present], sent: &[(u64, Vec<(Stood, Option<bool>)>)]) -> Vec<String> {
    let told = |(i, p): (usize, &Present)| {
        let picture = match p.picture {
            None => "not known, its list had no mark",
            Some((Stood::NotBegun, _)) => "not begun",
            Some((Stood::In, Some(false))) => "BEGUN AND NOT FINISHED, nor was the work before it (it may only have been under way)",
            Some((Stood::In, _)) => "BEGUN AND NOT FINISHED",
            Some((Stood::Done, _)) => "finished",
        };
        let mut line = format!("the window's picture, submission {}: {picture}", p.own);
        if p.xess {
            line += "; what XeSS does in its present (the pictures it generates): ";
            line += &of_xess(p, presents.get(i + 1), sent);
            if p.back == 0 {
                line += "; the call has not come back";
            }
        }
        line
    };
    presents.iter().enumerate().map(told).collect()
}

/// How the card stood to what XeSS sent within the present `p`, which has no mark of its own: by the first list surely sent
/// behind it, the picture of the present after it (`later`) at the latest.
fn of_xess(p: &Present, later: Option<&Present>, sent: &[(u64, Vec<(Stood, Option<bool>)>)]) -> String {
    let next = if p.back == 0 {
        None
    } else {
        let mut behind = sent.iter().filter(|(number, _)| *number > p.back && later.is_none_or(|l| *number < l.own));
        behind.find_map(|(_, lists)| lists.first().copied()).or(later.and_then(|l| l.picture))
    };
    if let Some((Stood::Done, _) | (_, Some(true))) = next {
        return "finished".to_owned();
    }
    match p.picture {
        None => return "not known, the picture's list had no mark".to_owned(),
        Some((Stood::Done, _)) => {}
        Some(_) => return "not known, the card was not through the picture".to_owned(),
    }
    // One started behind the picture and before the call came back was sent before XeSS' work or behind it: it has its number
    // before it waits for the queue, which the call holds.
    let mut about = sent.iter().filter(|(number, _)| *number > p.own && (p.back == 0 || *number <= p.back));
    if let Some((number, _)) = about.find(|(_, lists)| lists.iter().any(|(stood, _)| *stood != Stood::Done)) {
        return format!("not known, submission {number} was handed over about then and is not finished either");
    }
    match next {
        None => "not known, no list with a mark behind it",
        Some((Stood::NotBegun, _)) => "not known, the list behind it was not begun (the card stood in it, or its queue waited)",
        Some((_, Some(false))) => "NOT FINISHED (that, or a list without a mark ahead of the next one that has one)",
        Some(_) => "not known, the list behind it does not say",
    }
    .to_owned()
}

/// A present as it is noted: the mark of the list that fills the window's picture, and the rest as in [`Present`].
struct Noted {
    picture: Option<crate::standing::Mark>,
    own: u64,
    back: u64,
    xess: bool,
}

/// The last [`PRESENTS`] presents, oldest first.
static NOTED: Mutex<VecDeque<Noted>> = Mutex::new(VecDeque::new());
const PRESENTS: usize = 4;

/// The window's picture is sent, by the list with the mark `picture` (its flight names no list) and as submission `own`, and
/// the present comes next, by Intel's swap chain or not (`xess`). What comes back goes to [`present_returned`] behind it.
/// Nothing where the card marks no lists.
pub(super) fn picture_sent(picture: Option<crate::standing::Mark>, own: u64, xess: bool) -> Option<u64> {
    crate::standing::marks_lists().then(|| {
        let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
        if noted.len() == PRESENTS {
            noted.pop_front();
        }
        noted.push_back(Noted { picture, own, back: 0, xess });
        own
    })
}

/// The present's call came back.
pub(super) fn present_returned(own: Option<u64>) {
    let Some(own) = own else { return };
    let back = super::started();
    if let Some(p) = NOTED.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().rev().find(|p| p.own == own) {
        p.back = back;
    }
}

/// [`told_of_presents`], of the last ones and of `flights`. Waits for no thread.
pub(super) fn present_lines(flights: &[&Flight]) -> Vec<String> {
    let Some(noted) = at_once(&NOTED) else { return vec!["the last presents: not known, another thread holds them".to_owned()] };
    let presents: Vec<_> = noted
        .iter()
        .map(|p| Present { picture: p.picture.and_then(crate::standing::told), own: p.own, back: p.back, xess: p.xess })
        .collect();
    drop(noted);
    let sent: Vec<_> = flights
        .iter()
        .filter(|f| f.queue == crate::queues::GRAPHICS)
        .map(|f| (f.number, f.order.iter().filter_map(|&i| f.lists.get(i)?.host().list.stood_as()).collect()))
        .collect();
    told_of_presents(&presents, &sent)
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
    fn each_line_of_a_list_says_how_long_it_was() {
        for (source, what) in [(include_str!("../host.rs"), "a loss"), (include_str!("removal.rs"), "a card that stands")] {
            let lines: Vec<&str> = source.lines().filter(|l| l.contains(concat!("as they", " run): {"))).collect();
            assert_eq!(lines.len(), 1, "{what}: {lines:?}");
            assert!(lines[0].contains(concat!("as they", " run): {said}")), "{what}: {}", lines[0]);
            assert!(source.contains(concat!("list.list.", "said()")), "{what}");
        }
    }

    #[test]
    fn either_removed_fence_defers_the_query_and_ordinary_fences_still_probe() {
        for completed in [[u64::MAX, 1], [1, u64::MAX], [u64::MAX; 2]] {
            assert!(check(completed, || panic!("early query")));
        }
        assert!(!check([1, 2], || Ok(())));
        assert!(check([1, 2], || Err(DXGI_ERROR_DEVICE_HUNG.into())));
    }

    /// Three presents with XeSS: their pictures are submissions 10, 20 and 30, and the middle call came back when 21 was
    /// started.
    fn three(pictures: [(Stood, Option<bool>); 3], sent: &[(u64, Vec<(Stood, Option<bool>)>)]) -> Vec<String> {
        let backs = [(10, 10), (20, 21), (30, 30)];
        let presents: Vec<_> = pictures.into_iter().zip(backs).map(|(p, (own, back))| Present { picture: Some(p), own, back, xess: true }).collect();
        told_of_presents(&presents, sent)
    }
    const OF_XESS: &str = "; what XeSS does in its present (the pictures it generates): ";

    /// The picture's flight names no list: a card that stands in it is told by its own mark, and XeSS is not blamed for it.
    #[test]
    fn a_card_in_the_windows_picture_is_not_said_to_be_in_xess_work() {
        use Stood::{Done, In, NotBegun};
        // 19 is the title's before it, done; 22 the title's next, begun ahead of its turn.
        let sent = [(19, vec![(Done, Some(true))]), (20, vec![]), (22, vec![(In, Some(false))]), (30, vec![])];
        let told = three([(Done, Some(true)), (In, Some(true)), (NotBegun, Some(false))], &sent);
        assert_eq!(told[0], format!("the window's picture, submission 10: finished{OF_XESS}finished"));
        assert_eq!(
            told[1],
            format!("the window's picture, submission 20: BEGUN AND NOT FINISHED{OF_XESS}not known, the card was not through the picture")
        );
        assert_eq!(told[2], format!("the window's picture, submission 30: not begun{OF_XESS}not known, the card was not through the picture"));
    }

    /// 21 was started while the call was made: it has its number, and may have waited for the queue until the call was over.
    #[test]
    fn a_card_in_a_list_handed_over_about_then_is_not_said_to_be_in_xess_work() {
        use Stood::{Done, In, NotBegun};
        let pictures = [(Done, Some(true)), (Done, Some(true)), (NotBegun, Some(false))];
        let sent = |about| [(20, vec![]), (21, vec![(Done, Some(true)), about]), (22, vec![(In, Some(false))]), (30, vec![])];
        let either = "not known, submission 21 was handed over about then and is not finished either";
        for about in [(In, Some(true)), (In, Some(false)), (NotBegun, Some(false))] {
            let told = three(pictures, &sent(about));
            assert_eq!(told[1], format!("the window's picture, submission 20: finished{OF_XESS}{either}"), "{about:?}");
        }
        // That one is through, and what comes behind both is not free yet: XeSS' own work it is.
        let told = three(pictures, &sent((Done, Some(true))));
        assert!(told[1].contains(&format!("{OF_XESS}NOT FINISHED (that, or a list without a mark")), "{told:?}");
    }

    /// The first list surely behind it tells, the next present's picture at the latest, and never one behind that.
    #[test]
    fn what_xess_does_is_told_by_the_first_list_behind_it() {
        use Stood::{Done, In, NotBegun};
        let xess = |pictures, sent: &[(u64, Vec<(Stood, Option<bool>)>)]| {
            three(pictures, sent).iter().map(|l| l.split_once(OF_XESS).unwrap().1.to_owned()).collect::<Vec<_>>()
        };
        let all = [(Done, Some(true)); 3];
        // Nothing but the pictures is in flight, and the card stands behind the last one: 31 speaks for that alone.
        let told = xess(all, &[(31, vec![(In, Some(false))])]);
        assert!(told[0] == "finished" && told[1] == "finished" && told[2].starts_with("NOT FINISHED"), "{told:?}");
        assert_eq!(xess(all, &[(31, vec![(In, Some(true))])])[2], "finished");
        assert_eq!(xess(all, &[(31, vec![(Done, None)])])[2], "finished");
        assert_eq!(xess(all, &[(31, vec![(In, None)])])[2], "not known, the list behind it does not say");
        assert_eq!(xess(all, &[])[2], "not known, no list with a mark behind it");
        // The next picture is what comes behind it: begun, and not all before it done.
        let last = |picture| xess([all[0], all[1], picture], &[(20, vec![]), (30, vec![]), (31, vec![(NotBegun, Some(false))])]);
        assert!(last((In, Some(false)))[1].starts_with("NOT FINISHED"), "{:?}", last((In, Some(false))));
        assert_eq!(last((In, Some(true)))[1], "finished");
        // Not begun proves nothing: the queue may wait for the other one.
        assert!(last((NotBegun, Some(false)))[1].starts_with("not known, the list behind it was not begun"));
        // A call that has not come back, a list without a mark, and a present of another swap chain.
        let one = |picture, back, xess| told_of_presents(&[Present { picture, own: 40, back, xess }], &[(41, vec![(Done, Some(true))])]);
        assert!(one(Some(all[0]), 0, true)[0].ends_with("not known, no list with a mark behind it; the call has not come back"));
        assert!(one(None, 40, true)[0].starts_with("the window's picture, submission 40: not known, its list had no mark"));
        assert_eq!(one(Some((In, None)), 40, false), ["the window's picture, submission 40: BEGUN AND NOT FINISHED"]);
        assert!(one(Some((In, Some(false))), 40, true)[0].contains("nor was the work before it (it may only have been under way)"));
    }

    /// The picture's mark is taken while its list is at hand, and the present noted around its call; the report has both.
    #[test]
    fn each_present_is_noted_around_its_call() {
        let host = include_str!("../host.rs").replace("\r\n", "\n");
        let mut at = 0;
        for piece in [
            "copy.close();\n",
            "let picture = copy.list.mark();",
            "= match slot {",
            "removal::picture_sent(picture, if flown == 0 { started() } else { flown }, xefg)",
            "crate::xefg::before_present();",
            "let result = crate::reflex::around_present(||",
            "removal::present_returned(",
            "presented(result);",
        ] {
            at += host[at..].find(piece).unwrap_or_else(|| panic!("no {piece} in its place"));
        }
        let of = |source: &str, head: &str| source[source.find(head).unwrap()..].split_once("\n}\n").unwrap().0.to_owned();
        assert!(of(&host, "\nfn say_flights(").contains("removal::present_lines(flights)"));
        assert!(of(&include_str!("removal.rs").replace("\r\n", "\n"), "\npub(crate) fn say_standing(").contains("present_lines(&flights)"));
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
