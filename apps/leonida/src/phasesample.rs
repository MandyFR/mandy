//! Where the recording threads are while they record the two longest render
//! phases (`LEONIDA_PHASE_SAMPLE=1`, with `LEONIDA_PHASE_STATS=1`; or the
//! phases' numbers, `1,78`): every 2 ms each is asked for its stack
//! (`leonida_loader::sample`), and every 20 s a few lines say, per phase, in
//! which modules and functions it was, with whose call.
//!
//! The figures are shares of the asks, so of the phase's time, waits
//! included: a thread that waits is in the system's function it waits in. For
//! measuring only: each ask stops the thread for some microseconds.

use std::collections::{HashMap, HashSet};

use leonida_gpu::phasework;
use leonida_loader::sample::{Sampler, function_at, name_at};

const EVERY: std::time::Duration = std::time::Duration::from_millis(2);
const SAY: std::time::Duration = std::time::Duration::from_secs(20);
/// Functions given of each kind.
const MOST: usize = 28;

/// `LEONIDA_PHASE_SAMPLE` (`text`): off, the two longest phases (none
/// named), or those named.
fn asked(text: Option<&str>) -> Option<Vec<usize>> {
    match text?.trim() {
        "" | "0" => None,
        "1" => Some(Vec::new()),
        list => Some(
            list.split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect(),
        ),
    }
}

/// A phase's asks since the last lines: how many, and by function (its
/// start) the innermost one, ours and the title's nearest to it, and each of
/// the title's on the stack.
#[derive(Default)]
struct Seen {
    asks: u64,
    inner: HashMap<usize, u64>,
    ours: HashMap<usize, u64>,
    title: HashMap<usize, u64>,
    title_within: HashMap<usize, u64>,
}

impl Seen {
    /// Adds a stack (its functions' starts, the innermost first).
    fn add(
        &mut self,
        stack: &[usize],
        ours: impl Fn(usize) -> bool,
        title: impl Fn(usize) -> bool,
    ) {
        let Some(&inner) = stack.first() else { return };
        self.asks += 1;
        *self.inner.entry(inner).or_default() += 1;
        if let Some(&f) = stack.iter().find(|&&f| ours(f)) {
            // (the phase's own hook is ours and around all of it: the title's
            // code between it and what is innermost is the title's)
            let first_title = stack.iter().position(|&f| title(f)).unwrap_or(usize::MAX);
            if stack
                .iter()
                .position(|&g| g == f)
                .is_some_and(|at| at < first_title)
            {
                *self.ours.entry(f).or_default() += 1;
            }
        }
        if let Some(&f) = stack.iter().find(|&&f| title(f)) {
            *self.title.entry(f).or_default() += 1;
        }
        let mut once = HashSet::new();
        for &f in stack.iter().filter(|&&f| title(f)) {
            if once.insert(f) {
                *self.title_within.entry(f).or_default() += 1;
            }
        }
    }
}

/// The most of `by`, as shares of `asks` in percent.
fn most(by: &HashMap<usize, u64>, asks: u64, name: &mut impl FnMut(usize) -> String) -> String {
    let mut by: Vec<(usize, u64)> = by.iter().map(|(&f, &n)| (f, n)).collect();
    by.sort_by_key(|&(f, n)| (std::cmp::Reverse(n), f));
    by.truncate(MOST);
    let part = |n: u64| n as f64 * 100.0 / asks.max(1) as f64;
    by.iter()
        .map(|&(f, n)| format!("{:.1}% {}", part(n), name(f)))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The module of a [`name_at`].
fn module(name: &str) -> String {
    name.split('+').next().unwrap_or(name).to_owned()
}

/// Starts the thread that asks, if `LEONIDA_PHASE_SAMPLE` says so. The title
/// is mapped at `base`.
pub fn start(base: usize) {
    let Some(phases) = asked(std::env::var("LEONIDA_PHASE_SAMPLE").ok().as_deref()) else {
        return;
    };
    if !leonida_gpu::phasestats::on() {
        tracing::warn!("LEONIDA_PHASE_SAMPLE: needs LEONIDA_PHASE_STATS=1 too, nothing is sampled");
        return;
    }
    let started = std::thread::Builder::new()
        .name("phase samples".into())
        .spawn(move || run(&phases, base));
    if let Err(error) = started {
        tracing::warn!(%error, "LEONIDA_PHASE_SAMPLE: no thread");
    }
}

fn run(phases: &[usize], base: usize) {
    let here = name_at(run as *const () as usize);
    let (ours, title) = (module(&here), module(&name_at(function_at(base + 0x1000))));
    let mut names: HashMap<usize, String> = HashMap::new();
    let mut samplers: HashMap<u32, Option<Sampler>> = HashMap::new();
    let mut seen: HashMap<usize, Seen> = HashMap::new();
    let mut said = std::time::Instant::now();
    loop {
        std::thread::sleep(EVERY);
        let longest = phasework::longest();
        let now: Vec<usize> = if phases.is_empty() {
            longest.iter().flatten().copied().collect()
        } else {
            phases.to_vec()
        };
        for id in now {
            let Some(thread) = phasework::recorder(id) else {
                continue;
            };
            let Some(sampler) = samplers
                .entry(thread)
                .or_insert_with(|| Sampler::open(thread))
            else {
                continue;
            };
            let stack: Vec<usize> = sampler
                .frames(|| phasework::recorder(id) == Some(thread))
                .iter()
                .map(|&f| function_at(f as usize))
                .collect();
            for &f in &stack {
                names.entry(f).or_insert_with(|| name_at(f));
            }
            let of = |f: usize, m: &str| names.get(&f).is_some_and(|n| module(n) == m);
            seen.entry(id)
                .or_default()
                .add(&stack, |f| of(f, &ours), |f| of(f, &title));
        }
        if said.elapsed() < SAY {
            continue;
        }
        said = std::time::Instant::now();
        for (id, s) in seen.drain() {
            let mut name = |f: usize| names.get(&f).cloned().unwrap_or_default();
            let mut modules: HashMap<String, u64> = HashMap::new();
            for (&f, &n) in &s.inner {
                *modules.entry(module(&name(f))).or_default() += n;
            }
            let mut modules: Vec<_> = modules.into_iter().collect();
            modules.sort_by_key(|m| std::cmp::Reverse(m.1));
            let modules: Vec<String> = modules
                .iter()
                .take(12)
                .map(|(m, n)| format!("{:.1}% {m}", *n as f64 * 100.0 / s.asks.max(1) as f64))
                .collect();
            tracing::info!(
                "phase samples [{id}], {} asks, by module: {}",
                s.asks,
                modules.join("; ")
            );
            tracing::info!(
                "phase samples [{id}], innermost: {}",
                most(&s.inner, s.asks, &mut name)
            );
            tracing::info!(
                "phase samples [{id}], in or under ours: {}",
                most(&s.ours, s.asks, &mut name)
            );
            tracing::info!(
                "phase samples [{id}], nearest of the title's: {}",
                most(&s.title, s.asks, &mut name)
            );
            tracing::info!(
                "phase samples [{id}], title's, callees included: {}",
                most(&s.title_within, s.asks, &mut name)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads() {
        assert_eq!(asked(None), None);
        assert_eq!(asked(Some("0")), None);
        assert_eq!(asked(Some("1")), Some(vec![]));
        assert_eq!(asked(Some("1, 78")), Some(vec![1, 78]));
    }

    /// Starts below 100 are ours, up to 200 the title's, others the system's.
    #[test]
    fn a_stack_is_counted_by_whose_code_is_nearest() {
        let mut s = Seen::default();
        let (ours, title) = (|f: usize| f < 100, |f: usize| (100..200).contains(&f));
        // The system under ours, under the title's, under our phase hook.
        s.add(&[300, 10, 110, 120, 110, 1], ours, title);
        // The title's own code: our hook around it is not "under ours".
        s.add(&[130, 120, 1], ours, title);
        // The title waits in the system.
        s.add(&[300, 120, 1], ours, title);
        assert_eq!(s.asks, 3);
        assert_eq!(s.inner, HashMap::from([(300, 2), (130, 1)]));
        assert_eq!(s.ours, HashMap::from([(10, 1)]));
        assert_eq!(s.title, HashMap::from([(110, 1), (130, 1), (120, 1)]));
        assert_eq!(
            s.title_within,
            HashMap::from([(110, 1), (120, 3), (130, 1)])
        );
        s.add(&[], ours, title);
        assert_eq!(s.asks, 3, "a stack that could not be read counts nothing");
    }

    #[test]
    fn the_most_come_first_as_shares() {
        let by = HashMap::from([(1, 1), (2, 3)]);
        assert_eq!(most(&by, 4, &mut |f| format!("f{f}")), "75.0% f2; 25.0% f1");
        assert_eq!(module("a.dll+0x10 name"), "a.dll");
    }
}
