//! Diagnostics: switches that change while the title runs, so that one run
//! measures both sides in the same scene. `LEONIDA_AB=<seconds>,<switch>[,<switch>..]`:
//! every so many seconds, at a present, the next phase begins; switch number
//! n is on in the phases whose number has bit n, so that all combinations
//! come one after another, again and again. Each phase's frame times are
//! logged at its end (the frames of its first second left out). A switch
//! named here does not go by its own variable any more.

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
    BITS.load(Relaxed) >> bit & 1 != 0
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
    /// The submitting thread's worked microseconds (`crate::host::worked`) when the phase's
    /// frames began to count (its second second).
    worked_from: Option<u64>,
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
    let now = std::time::Instant::now();
    let mut phase = PHASE.lock().unwrap_or_else(|e| e.into_inner());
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
/// switches' bits `on_now` (in a test, its own).
fn presented_in(
    asked: &Asked,
    now: std::time::Instant,
    phases: &Mutex<Option<Phase>>,
    on_now: &AtomicU32,
    change: impl Fn(&str, bool, bool),
) {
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
        worked_from: None,
    });
    if (now - p.began).as_secs_f64() > 1.0 {
        p.frames.push((now - p.last).as_secs_f32() * 1000.0);
        p.draws += drawn.saturating_sub(p.drawn);
        // (From the end of the frame before the first counted one: the counted frames' span.)
        p.worked_from.get_or_insert_with(crate::host::worked);
    }
    (p.last, p.drawn) = (now, drawn);
    let number = ((now - p.started).as_secs_f64() / asked.seconds) as u64;
    if number == p.number {
        return;
    }
    let bits = |number: u64| (number % (1 << asked.switches.len())) as u32;
    let (was, will) = (bits(p.number), bits(number));
    let (title_jitter, title_spread) = jitter(&p.frames);
    let (shown_jitter, shown_spread) = jitter(&p.shown);
    let shown_mean = p.shown.iter().sum::<f32>() / p.shown.len().max(1) as f32;
    let (mean, median, most) = summary(&mut p.frames);
    let worked = p.worked_from.map_or(0.0, |from| {
        crate::host::worked().saturating_sub(from) as f32 / 1e3 / p.frames.len().max(1) as f32
    });
    let tail = tail_line(&p.frames);
    let on: Vec<&str> = asked
        .switches
        .iter()
        .enumerate()
        .filter(|(n, _)| was >> n & 1 != 0)
        .map(|(_, s)| s.as_str())
        .collect();
    tracing::info!(
        "A/B phase {} bits {was} on [{}]: {} frames, mean {mean:.1} ms, median {median:.1}, p90 {most:.1}, {:.0} draws a frame; \
         title presents jitter {title_jitter:.1} ms spread {title_spread:.1}; host presents {} mean {shown_mean:.1} ms jitter {shown_jitter:.1} spread {shown_spread:.1}; \
         submitting thread worked {worked:.1}; {tail}",
        p.number,
        on.join(" "),
        p.frames.len(),
        p.draws as f64 / p.frames.len().max(1) as f64,
        p.shown.len(),
    );
    for (n, switch) in asked.switches.iter().enumerate() {
        change(switch, was >> n & 1 != 0, will >> n & 1 != 0);
    }
    on_now.store(will, Relaxed);
    (p.number, p.began, p.draws) = (number, now, 0);
    p.frames.clear();
    p.shown.clear();
    p.worked_from = None;
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(parse("inf,LEONIDA_A").is_none());
        assert!(parse("-inf,LEONIDA_A").is_none());
        assert!(parse("nan,LEONIDA_A").is_none());
        assert_eq!(summary(&mut [30.0, 10.0, 20.0]), (20.0, 20.0, 30.0));
        assert_eq!(summary(&mut []), (0.0, 0.0, 0.0));
        assert_eq!(jitter(&[70.0]), (0.0, 0.0));
        assert_eq!(jitter(&[60.0, 80.0, 60.0, 80.0]), (20.0, 10.0));
        assert_eq!(pick("LEONIDA_NONE_SUCH"), None);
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

    /// The phase under way and the switches' bits in
    /// [`a_present_that_begins_a_phase_changes_the_switch_once`].
    static PHASES: Mutex<Option<Phase>> = Mutex::new(None);
    static ON_NOW: AtomicU32 = AtomicU32::new(0);

    /// The present that begins another phase tells `change` of the switch, once, before it
    /// changed; the presents within a phase tell it nothing.
    #[test]
    fn a_present_that_begins_a_phase_changes_the_switch_once() {
        use std::time::Duration;
        let asked = parse("2,LEONIDA_A").unwrap();
        let changes = Mutex::new(Vec::new());
        let start = std::time::Instant::now();
        let present = |ms| {
            presented_in(
                &asked,
                start + Duration::from_millis(ms),
                &PHASES,
                &ON_NOW,
                |switch, was, will| {
                    changes.lock().unwrap().push((
                        switch.to_owned(),
                        was,
                        will,
                        ON_NOW.load(Relaxed),
                    ))
                },
            )
        };
        present(0);
        present(1000);
        present(1900);
        assert!(
            changes.lock().unwrap().is_empty(),
            "nothing within the first phase"
        );
        present(2100);
        assert_eq!(
            *changes.lock().unwrap(),
            [("LEONIDA_A".to_owned(), false, true, 0)],
            "change told before"
        );
        assert_eq!(ON_NOW.load(Relaxed), 1, "the switch on from then");
        present(2200);
        present(3900);
        assert_eq!(changes.lock().unwrap().len(), 1, "told once");
        present(4100);
        assert_eq!(
            changes.lock().unwrap()[1],
            ("LEONIDA_A".to_owned(), true, false, 1),
            "and the change back"
        );
        assert!(!on(0));
    }
}
