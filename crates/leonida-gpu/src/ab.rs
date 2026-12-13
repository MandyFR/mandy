//! Diagnostics: switches that change while the title runs, so that one run
//! measures both sides in the same scene. `LEONIDA_AB=<seconds>,<switch>[,<switch>..]`:
//! every so many seconds, at a present, the next phase begins; switch number
//! n is on in the phases whose number has bit n, so that all combinations
//! come one after another, again and again. Each phase's frame times are
//! logged at its end (the frames of its first second left out). A switch
//! named here does not go by its own variable any more. Builds with `diagnostics` only;
//! `tools/measure/ab_phases.py` reads the phase lines. Left out of Mandy's: the counters line
//! (this base has no running totals for those counters) and the hooks of other crates (none
//! here). Ported from Mandy's tree, tag `avant-fork-0912`: `d3d12/crates/leonida-gpu/src/ab.rs`
//! and `scripts/ab_cpu.py`. Only `LEONIDA_GUARD_HOT` (`watch::hot`), `LEONIDA_ANTILAG2`
//! (`antilag`) and `LEONIDA_DLSS_NR` (`dlssnr`) read their switch here; any other name labels phases while nothing switches.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

struct Asked {
    seconds: f64,
    switches: Vec<String>,
}

fn parse(text: &str) -> Option<Asked> {
    let mut parts = text.split(',').map(str::trim);
    let seconds = parts
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s > 1.0)?;
    let switches: Vec<String> = parts
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    (!switches.is_empty() && switches.len() <= 8).then_some(Asked { seconds, switches })
}

fn asked() -> Option<&'static Asked> {
    #[cfg(test)]
    if let Some(asked) = ASKED_FOR_TEST.with(std::cell::Cell::get) {
        return Some(asked);
    }
    static ASKED: OnceLock<Option<Asked>> = OnceLock::new();
    ASKED
        .get_or_init(|| parse(&std::env::var("LEONIDA_AB").ok()?))
        .as_ref()
}

/// The switches that are on now, a bit each.
static BITS: AtomicU32 = AtomicU32::new(0);

/// Whether `switch` is on now, if it is one of those that change.
pub(crate) fn pick(switch: &str) -> Option<bool> {
    bit(switch).map(on)
}

/// The number of `switch` among those that change.
pub(crate) fn bit(switch: &str) -> Option<u32> {
    Some(asked()?.switches.iter().position(|s| s == switch)? as u32)
}

/// Whether `LEONIDA_AB` is on (the CPU counters only add up then).
pub(crate) fn active() -> bool {
    asked().is_some()
}

/// The CPU counters a phase reports, as they are now: list calls (ns), tables asked, searching
/// (ns), submitting threads' user and kernel time (us). Reuses `copystat`'s counters.
fn cpu_totals() -> [u64; 5] {
    use crate::copystat::{C, submit_cpu_us, total};
    let [user, kernel] = submit_cpu_us();
    [
        total(C::RecordNs),
        total(C::DynamicAsked),
        total(C::DynamicNs),
        user,
        kernel,
    ]
}

/// The phase's CPU block per frame of `frames`: `cpu: list_calls=..ms tables=.. search=..ms
/// submit_user=..ms submit_kernel=..ms` (`scripts/ab_cpu.py` reads it).
fn cpu_line(from: &[u64; 5], to: &[u64; 5], frames: usize) -> String {
    let n = frames.max(1) as f64;
    let d = |i: usize| to[i].saturating_sub(from[i]) as f64 / n;
    format!(
        "cpu: list_calls={:.3}ms tables={:.2} search={:.3}ms submit_user={:.3}ms submit_kernel={:.3}ms",
        d(0) / 1e6,
        d(1),
        d(2) / 1e6,
        d(3) / 1e3,
        d(4) / 1e3
    )
}

/// The phase's tail, `frames` sorted: `tail: p99=..ms max=..ms over100=N` (the frames over 100 ms),
/// for the spikes the mean hides (`scripts/ab_cpu.py` reads it).
fn tail_line(frames: &[f32]) -> String {
    let Some(&max) = frames.last() else {
        return "tail: p99=0.0ms max=0.0ms over100=0".to_owned();
    };
    let p99 = frames[(frames.len() * 99 / 100).min(frames.len() - 1)];
    let over = frames.iter().filter(|f| **f > 100.0).count();
    format!("tail: p99={p99:.1}ms max={max:.1}ms over100={over}")
}

/// Whether the switch of that number is on now.
pub(crate) fn on(bit: u32) -> bool {
    #[cfg(test)]
    if let Some(bits) = ON_FOR_TEST.with(std::cell::Cell::get) {
        return bits >> bit & 1 != 0;
    }
    BITS.load(Relaxed) >> bit & 1 != 0
}

#[cfg(test)]
thread_local! {
    static ASKED_FOR_TEST: std::cell::Cell<Option<&'static Asked>> = const { std::cell::Cell::new(None) };
    static ON_FOR_TEST: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// For tests, on this thread only: `LEONIDA_AB` as if it were `asked` (`""`: as it is) and the
/// switches on from now `bits`, a bit each, as a phase's change sets them ([`presented`]).
#[cfg(test)]
pub(crate) fn set_for_test(asked: &str, bits: u32) {
    let asked = parse(asked).map(|a| &*Box::leak(Box::new(a)));
    ASKED_FOR_TEST.with(|a| a.set(asked));
    ON_FOR_TEST.with(|b| b.set(asked.map(|_| bits)));
}

/// What the run has seen of the phase under way.
struct Phase {
    started: std::time::Instant,
    number: u64,
    began: std::time::Instant,
    last: std::time::Instant,
    drawn: u64,
    frames: Vec<f32>,
    draws: u64,
    /// When the host last handed a frame over to be shown ([`shown`]), and the intervals between
    /// those of the phase, in order (ms).
    shown_last: Option<std::time::Instant>,
    shown: Vec<f32>,
    /// Leonida: the card's idle microseconds so far (`crate::host::CARD_IDLE_TOTAL_US`) when the
    /// phase's frames began to count (its second second), for its card idle and busy time a frame;
    /// and the submitting thread's worked microseconds then (`crate::host::worked`).
    idle_from: Option<u64>,
    worked_from: Option<u64>,
    /// [`cpu_totals`] then.
    cpu_from: Option<[u64; 5]>,
}

static PHASE: Mutex<Option<Phase>> = Mutex::new(None);

/// The frames' mean, median and nine tenths.
fn summary(frames: &mut [f32]) -> (f32, f32, f32) {
    if frames.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mean = frames.iter().sum::<f32>() / frames.len() as f32;
    frames.sort_by(f32::total_cmp);
    (
        mean,
        frames[frames.len() / 2],
        frames[frames.len() * 9 / 10],
    )
}

/// Intervals in order: the mean change from one to the next (jitter) and their spread (standard
/// deviation), ms.
fn jitter(intervals: &[f32]) -> (f32, f32) {
    if intervals.len() < 2 {
        return (0.0, 0.0);
    }
    let n = intervals.len() as f32;
    let jitter = intervals
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .sum::<f32>()
        / (n - 1.0);
    let mean = intervals.iter().sum::<f32>() / n;
    let spread = (intervals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
    (jitter, spread)
}

/// The host hands a frame over to be shown (right before its present, on the presenting
/// thread): the intervals between these are what the phase's line says of how evenly frames come.
pub(crate) fn shown() {
    if asked().is_none() {
        return;
    }
    shown_in(std::time::Instant::now(), &PHASE);
}

/// [`shown`] at `now`, with the phase under way `phases` (in a test, its own).
fn shown_in(now: std::time::Instant, phases: &Mutex<Option<Phase>>) {
    let mut phase = phases.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = phase.as_mut() else { return };
    if let Some(last) = p.shown_last
        && (now - p.began).as_secs_f64() > 1.0
    {
        p.shown.push((now - last).as_secs_f32() * 1000.0);
    }
    p.shown_last = Some(now);
}

/// The title's present ends on this thread. `change`: called when another
/// phase begins, before any switch changes, with what `switch` is and what it
/// will be.
pub(crate) fn presented(change: impl Fn(&str, bool, bool)) {
    let Some(asked) = asked() else {
        return;
    };
    presented_in(asked, std::time::Instant::now(), &PHASE, &BITS, change);
}

/// [`presented`] for the switch list `asked` at `now`, with the phase under way `phases` and the
/// switches' bits `on_now` (in a test, its own). The phase's line when one ended (for tests).
fn presented_in(
    asked: &Asked,
    now: std::time::Instant,
    phases: &Mutex<Option<Phase>>,
    on_now: &AtomicU32,
    change: impl Fn(&str, bool, bool),
) -> Option<String> {
    let drawn = crate::draw::drawn();
    let mut phase = phases.lock().unwrap_or_else(|e| e.into_inner());
    let p = phase.get_or_insert_with(|| Phase {
        started: now,
        number: 0,
        began: now,
        last: now,
        drawn,
        frames: Vec::new(),
        draws: 0,
        shown_last: None,
        shown: Vec::new(),
        idle_from: None,
        worked_from: None,
        cpu_from: None,
    });
    if (now - p.began).as_secs_f64() > 1.0 {
        p.frames.push((now - p.last).as_secs_f32() * 1000.0);
        p.draws += drawn.saturating_sub(p.drawn);
        // (From the end of the frame before the first counted one: the counted frames' span.)
        p.idle_from
            .get_or_insert(crate::host::CARD_IDLE_TOTAL_US.load(Relaxed));
        p.worked_from.get_or_insert_with(crate::host::worked);
        p.cpu_from.get_or_insert_with(cpu_totals);
    }
    (p.last, p.drawn) = (now, drawn);
    let number = ((now - p.started).as_secs_f64() / asked.seconds) as u64;
    if number == p.number {
        return None;
    }
    let bits = |number: u64| (number % (1 << asked.switches.len())) as u32;
    let (was, will) = (bits(p.number), bits(number));
    let (title_jitter, title_spread) = jitter(&p.frames);
    let (shown_jitter, shown_spread) = jitter(&p.shown);
    let shown_mean = p.shown.iter().sum::<f32>() / p.shown.len().max(1) as f32;
    let (mean, median, most) = summary(&mut p.frames);
    // The card's idle time a frame over the counted frames, and what is left of their mean.
    let idle = p.idle_from.map_or(0.0, |from| {
        crate::host::CARD_IDLE_TOTAL_US
            .load(Relaxed)
            .saturating_sub(from) as f32
            / 1e3
            / p.frames.len().max(1) as f32
    });
    let worked = p.worked_from.map_or(0.0, |from| {
        crate::host::worked().saturating_sub(from) as f32 / 1e3 / p.frames.len().max(1) as f32
    });
    let cpu = p.cpu_from.take().map_or_else(String::new, |from| {
        format!("; {}", cpu_line(&from, &cpu_totals(), p.frames.len()))
    });
    let tail = tail_line(&p.frames);
    let on: Vec<&str> = asked
        .switches
        .iter()
        .enumerate()
        .filter(|(n, _)| was >> n & 1 != 0)
        .map(|(_, s)| s.as_str())
        .collect();
    let line = format!(
        "A/B phase {} bits {was} on [{}]: {} frames, mean {mean:.1} ms, median {median:.1}, p90 {most:.1}, {:.0} draws a frame; \
         title presents jitter {title_jitter:.1} ms spread {title_spread:.1}; host presents {} mean {shown_mean:.1} ms jitter {shown_jitter:.1} spread {shown_spread:.1}; \
         card idle {idle:.1} ms a frame, busy {:.1}; submitting thread worked {worked:.1}; {tail}{cpu}",
        p.number,
        on.join(" "),
        p.frames.len(),
        p.draws as f64 / p.frames.len().max(1) as f64,
        p.shown.len(),
        (mean - idle).max(0.0)
    );
    tracing::info!("{line}");
    for (n, switch) in asked.switches.iter().enumerate() {
        change(switch, was >> n & 1 != 0, will >> n & 1 != 0);
    }
    on_now.store(will, Relaxed);
    (p.number, p.began, p.draws) = (number, now, 0);
    p.frames.clear();
    p.shown.clear();
    p.idle_from = None;
    p.worked_from = None;
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn switches_and_seconds_are_read_and_frames_summed_up() {
        let a = parse("10, LEONIDA_A,LEONIDA_B").unwrap();
        assert_eq!(
            (a.seconds, a.switches),
            (10.0, vec!["LEONIDA_A".to_string(), "LEONIDA_B".to_string()])
        );
        assert!(parse("10").is_none());
        assert!(parse("x,LEONIDA_A").is_none());
        assert!(parse("0,LEONIDA_A").is_none());
        assert!(parse("1,LEONIDA_A").is_none(), "more than a second");
        assert!(parse("1.5,LEONIDA_A").is_some());
        assert!(parse("inf,LEONIDA_A").is_none());
        assert!(parse("-inf,LEONIDA_A").is_none());
        assert!(parse("nan,LEONIDA_A").is_none());
        assert!(parse("10,A,B,C,D,E,F,G,H").is_some(), "eight switches");
        assert!(parse("10,A,B,C,D,E,F,G,H,I").is_none(), "not nine");
        assert_eq!(summary(&mut [30.0, 10.0, 20.0]), (20.0, 20.0, 30.0));
        let mut ten: Vec<f32> = (1..=10).rev().map(|n| n as f32).collect();
        assert_eq!(summary(&mut ten), (5.5, 6.0, 10.0));
        assert_eq!(summary(&mut []), (0.0, 0.0, 0.0));
        assert_eq!(jitter(&[70.0]), (0.0, 0.0));
        assert_eq!(jitter(&[60.0, 80.0, 60.0, 80.0]), (20.0, 10.0));
        assert_eq!(pick("LEONIDA_NONE_SUCH"), None);
    }

    #[test]
    fn the_cpu_block_has_one_exact_format_per_frame() {
        let from = [1_000_000, 10, 500_000, 2_000, 100];
        let to = [9_000_000, 50, 2_500_000, 10_000, 1_700];
        assert_eq!(
            cpu_line(&from, &to, 4),
            "cpu: list_calls=2.000ms tables=10.00 search=0.500ms submit_user=2.000ms submit_kernel=0.400ms"
        );
        assert_eq!(
            cpu_line(&to, &from, 0),
            "cpu: list_calls=0.000ms tables=0.00 search=0.000ms submit_user=0.000ms submit_kernel=0.000ms"
        );
    }

    #[test]
    fn the_tail_block_has_p99_max_and_the_frames_over_100_ms() {
        let mut frames: Vec<f32> = (1..=100).map(|n| n as f32).collect();
        assert_eq!(
            tail_line(&frames),
            "tail: p99=100.0ms max=100.0ms over100=0"
        );
        frames.extend([130.5, 250.0]);
        assert_eq!(
            tail_line(&frames),
            "tail: p99=130.5ms max=250.0ms over100=2"
        );
        assert_eq!(tail_line(&[]), "tail: p99=0.0ms max=0.0ms over100=0");
    }

    #[test]
    fn a_switch_is_picked_only_when_named_and_by_its_phase() {
        set_for_test("20,LEONIDA_A,LEONIDA_B", 0b10);
        assert_eq!(
            (pick("LEONIDA_A"), pick("LEONIDA_B"), pick("LEONIDA_C")),
            (Some(false), Some(true), None)
        );
        assert!(active());
        set_for_test("", 0);
        assert_eq!(pick("LEONIDA_B"), None);
    }

    /// The phase under way and the switches' bits in
    /// [`a_present_that_begins_a_phase_changes_the_switch_once`].
    static PHASES: Mutex<Option<Phase>> = Mutex::new(None);
    static ON_NOW: AtomicU32 = AtomicU32::new(0);

    /// The present that begins another phase tells `change` of the switch, once, before it
    /// changed; the presents within a phase tell it nothing. The first second of a phase is left
    /// out of its frames and of its host presents, a phase's frames are its own, and the card's
    /// idle time is shared out over them.
    #[test]
    fn a_present_that_begins_a_phase_changes_the_switch_once() {
        let asked = parse("2,LEONIDA_A").unwrap();
        let changes = Mutex::new(Vec::new());
        let start = std::time::Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let present = |ms| {
            presented_in(&asked, at(ms), &PHASES, &ON_NOW, |switch, was, will| {
                changes
                    .lock()
                    .unwrap()
                    .push((switch.to_owned(), was, will, ON_NOW.load(Relaxed)))
            })
        };
        for ms in [0, 500, 900] {
            assert_eq!(present(ms), None);
        }
        for ms in [200, 500, 1200, 1300, 1400] {
            shown_in(at(ms), &PHASES);
        }
        assert_eq!(present(1100), None);
        crate::host::CARD_IDLE_TOTAL_US.fetch_add(3_000, Relaxed);
        for ms in [1200, 1300, 1400] {
            assert_eq!(present(ms), None);
        }
        assert!(
            changes.lock().unwrap().is_empty(),
            "nothing within the first phase"
        );
        let line = present(2100).expect("the first phase ends");
        assert!(
            line.starts_with("A/B phase 0 bits 0 on []: 5 frames,"),
            "{line}"
        );
        assert!(line.contains("host presents 3 mean"), "{line}");
        assert!(line.contains("card idle 0.6 ms a frame"), "{line}");
        assert_eq!(
            *changes.lock().unwrap(),
            [("LEONIDA_A".to_owned(), false, true, 0)],
            "change told before"
        );
        assert_eq!(ON_NOW.load(Relaxed), 1, "the switch on from then");
        for ms in [2200, 3200, 3300] {
            assert_eq!(present(ms), None);
        }
        assert_eq!(changes.lock().unwrap().len(), 1, "told once");
        let line = present(4100).expect("the second phase ends");
        assert!(
            line.starts_with("A/B phase 1 bits 1 on [LEONIDA_A]: 3 frames,"),
            "{line}"
        );
        assert!(line.contains("host presents 0 mean"), "{line}");
        assert_eq!(
            changes.lock().unwrap()[1],
            ("LEONIDA_A".to_owned(), true, false, 1),
            "and the change back"
        );
        assert_eq!(ON_NOW.load(Relaxed), 0);
    }

    static PHASES_2: Mutex<Option<Phase>> = Mutex::new(None);
    static ON_NOW_2: AtomicU32 = AtomicU32::new(0);

    /// With two switches the phases go through all four combinations, then again.
    #[test]
    fn two_switches_go_through_all_four_combinations() {
        let asked = parse("2,LEONIDA_A,LEONIDA_B").unwrap();
        let start = std::time::Instant::now();
        let mut lines = Vec::new();
        let mut bits = Vec::new();
        for ms in (0..=10_000).step_by(100) {
            if let Some(line) = presented_in(
                &asked,
                start + Duration::from_millis(ms + 50),
                &PHASES_2,
                &ON_NOW_2,
                |_, _, _| {},
            ) {
                lines.push(line);
                bits.push(ON_NOW_2.load(Relaxed));
            }
        }
        assert_eq!(bits, [1, 2, 3, 0, 1]);
        let on: Vec<&str> = lines.iter().map(|l| &l[..l.find(':').unwrap()]).collect();
        assert_eq!(
            on,
            [
                "A/B phase 0 bits 0 on []",
                "A/B phase 1 bits 1 on [LEONIDA_A]",
                "A/B phase 2 bits 2 on [LEONIDA_B]",
                "A/B phase 3 bits 3 on [LEONIDA_A LEONIDA_B]",
                "A/B phase 4 bits 0 on []",
            ]
        );
    }
}
