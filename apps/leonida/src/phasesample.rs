//! Where the recording threads are while they record the two longest render
//! phases (`LEONIDA_PHASE_SAMPLE=1`, with `LEONIDA_PHASE_STATS=1`; or the
//! phases' numbers, `1,78`): every 2 ms each is asked for its stack
//! (`leonida_loader::sample`), and every 20 s a few lines say, per phase, in
//! which modules and functions it was, with whose call.
//!
//! The figures are shares of the asks, so of the phase's time, waits
//! included: a thread that waits is in the system's function it waits in. For
//! measuring only: each ask stops the thread for some microseconds.
//!
//! Beside the phases' numbers the frame's own threads can be named
//! ([`leonida_gpu::betweenruns::Who`]): `between`, the render thread outside its
//! phases; `waiting`, the render thread in them and in none of its own;
//! `update`, the update thread while the render thread is outside its phases;
//! `submit`, the thread in the title's queue calls and present; `tick`, the
//! thread of `LEONIDA_MIP_TICK_BESIDE` while it makes a tick.

use std::collections::{HashMap, HashSet};

use leonida_gpu::betweenruns::{self, Who};
use leonida_gpu::phasework;
use leonida_loader::sample::{Sampler, function_at, name_at};

const EVERY: std::time::Duration = std::time::Duration::from_millis(2);
const SAY: std::time::Duration = std::time::Duration::from_secs(20);
/// Functions given of each kind.
const MOST: usize = 28;

/// Whose stack is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum What {
    /// The thread that records a phase.
    Phase(usize),
    Frame(Who),
    /// The thread that makes the textures' tick (`LEONIDA_MIP_TICK_BESIDE`),
    /// while it makes one: `tick`.
    Tick,
}

const TICK: &str = "tick";

/// The names of the frame's own threads, as asked for and as said.
const FRAME: [(&str, Who); 4] =
    [("between", Who::Between), ("waiting", Who::Waiting), ("update", Who::Update), ("submit", Who::Submit)];

impl What {
    fn of(text: &str) -> Option<What> {
        if text.eq_ignore_ascii_case(TICK) {
            return Some(What::Tick);
        }
        let frame = FRAME.iter().find(|f| f.0.eq_ignore_ascii_case(text)).map(|f| What::Frame(f.1));
        frame.or_else(|| text.parse().ok().map(What::Phase))
    }

    /// The thread, while it is there. (Asked with the thread stopped: takes no
    /// lock and allocates nothing.)
    fn thread(self) -> Option<u32> {
        match self {
            What::Phase(id) => phasework::recorder(id),
            What::Frame(who) => betweenruns::at(who),
            What::Tick => crate::mips::ticking(),
        }
    }
}

impl std::fmt::Display for What {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            What::Phase(id) => id.fmt(f),
            What::Tick => f.write_str(TICK),
            What::Frame(who) => f.write_str(FRAME.iter().find(|n| n.1 == *who).map_or("?", |n| n.0)),
        }
    }
}

/// `LEONIDA_PHASE_SAMPLE` (`text`): off, the two longest phases (none
/// named), or what is named.
fn asked(text: Option<&str>) -> Option<Vec<What>> {
    match text?.trim() {
        "" | "0" => None,
        "1" => Some(Vec::new()),
        list => Some(list.split(',').filter_map(|n| What::of(n.trim())).collect()),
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
    /// The asks that found it waiting in the system, by who waits: the
    /// places the wait was called from ([`waits`]).
    waits: HashMap<[usize; CALLERS], u64>,
}

/// Callers given of a wait.
const CALLERS: usize = 3;

/// Who waits in a stack (each frame's address and its function's name, the
/// innermost first): the places in the nearest functions that are the
/// layer's or the title's (`known`), without the standard library's part of a
/// lock. `None` if the thread is in no wait of the system's.
fn waits(stack: &[(usize, &str)], known: impl Fn(&str) -> bool) -> Option<[usize; CALLERS]> {
    const WAITS: [&str; 6] = ["ZwWaitFor", "NtWaitFor", "ZwDelayExecution", "NtDelayExecution", "ZwSignalAndWait", "NtSignalAndWait"];
    let inner = stack.first()?.1;
    if known(inner) || !WAITS.iter().any(|w| inner.contains(w)) {
        return None;
    }
    let mut by = [0; CALLERS];
    let callers = stack.iter().filter(|(_, f)| known(f) && !f.contains(" std::") && !f.contains(" core::"));
    for (to, &(at, _)) in by.iter_mut().zip(callers) {
        *to = at;
    }
    Some(by)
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

fn run(phases: &[What], base: usize) {
    let here = name_at(run as *const () as usize);
    let (ours, title) = (module(&here), module(&name_at(function_at(base + 0x1000))));
    let mut names: HashMap<usize, String> = HashMap::new();
    let mut samplers: HashMap<u32, Option<Sampler>> = HashMap::new();
    let mut seen: HashMap<What, Seen> = HashMap::new();
    let mut said = std::time::Instant::now();
    loop {
        std::thread::sleep(EVERY);
        let longest = phasework::longest();
        let now: Vec<What> = if phases.is_empty() {
            longest.iter().flatten().copied().map(What::Phase).collect()
        } else {
            phases.to_vec()
        };
        for id in now {
            let Some(thread) = id.thread() else {
                continue;
            };
            let Some(sampler) = samplers
                .entry(thread)
                .or_insert_with(|| Sampler::open(thread))
            else {
                continue;
            };
            let at: Vec<usize> =
                sampler.frames(|| id.thread() == Some(thread)).iter().map(|&f| f as usize).collect();
            let stack: Vec<usize> = at.iter().map(|&f| function_at(f)).collect();
            for &f in &stack {
                names.entry(f).or_insert_with(|| name_at(f));
            }
            let of = |f: usize, m: &str| names.get(&f).is_some_and(|n| module(n) == m);
            seen.entry(id)
                .or_default()
                .add(&stack, |f| of(f, &ours), |f| of(f, &title));
            let named: Vec<(usize, &str)> =
                at.iter().zip(&stack).map(|(&at, f)| (at, names.get(f).map_or("", String::as_str))).collect();
            if let Some(by) = waits(&named, |n| module(n) == ours || module(n) == title) {
                *seen.entry(id).or_default().waits.entry(by).or_default() += 1;
            }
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
            let waited: u64 = s.waits.values().sum();
            let mut by: Vec<_> = s.waits.iter().collect();
            by.sort_by_key(|w| (std::cmp::Reverse(*w.1), *w.0));
            let share = |n: u64| n as f64 * 100.0 / s.asks.max(1) as f64;
            let by: Vec<String> = (by.iter().take(MOST))
                .map(|(by, n)| {
                    let callers: Vec<String> = by.iter().filter(|&&at| at != 0).map(|&at| name_at(at)).collect();
                    format!("{:.1}% {}", share(**n), callers.join(" < "))
                })
                .collect();
            tracing::info!("phase samples [{id}], waiting {:.1}%, by who waits: {}", share(waited), by.join("; "));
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
        assert_eq!(asked(Some("1, 78")), Some(vec![What::Phase(1), What::Phase(78)]));
        // Phases and the frame's own threads together; what is neither is left out.
        let named = asked(Some("62,between, Submit,nobody")).unwrap();
        assert_eq!(named, [What::Phase(62), What::Frame(Who::Between), What::Frame(Who::Submit)]);
        assert_eq!(named.iter().map(What::to_string).collect::<Vec<_>>(), ["62", "between", "submit"]);
        assert_eq!((What::of("tick"), What::Tick.to_string().as_str()), (Some(What::Tick), "tick"));
        assert!(FRAME.iter().all(|&(name, who)| What::of(name) == Some(What::Frame(who))));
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
    fn a_wait_is_named_by_who_called_the_lock() {
        let known = |n: &str| n.starts_with("ours+") || n.starts_with("title+");
        let lock = [
            (9, "ntdll.dll+0x1 ZwWaitForAlertByThreadId"),
            (8, "ntdll.dll+0x2 RtlWaitOnAddress"),
            (7, "ours+0x3 std::sys::sync::mutex::futex::Mutex::lock_contended"),
            (6, "ours+0x4 layer::takes"),
            (5, "ours+0x5 layer::binds"),
            (4, "title+0x6"),
            (3, "title+0x7"),
        ];
        assert_eq!(waits(&lock, known), Some([6, 5, 4]));
        // The title's own wait, with fewer callers than places.
        assert_eq!(waits(&[lock[0], lock[6]], known), Some([3, 0, 0]));
        // Running, in the system or in a function of ours that has such a name.
        assert_eq!(waits(&lock[1..2], |_| false), None);
        assert_eq!(waits(&[(1, "ours+0x9 layer::WaitForThing")], known), None);
        assert_eq!(waits(&[], known), None);
    }

    #[test]
    fn the_most_come_first_as_shares() {
        let by = HashMap::from([(1, 1), (2, 3)]);
        assert_eq!(most(&by, 4, &mut |f| format!("f{f}")), "75.0% f2; 25.0% f1");
        assert_eq!(module("a.dll+0x10 name"), "a.dll");
    }
}
