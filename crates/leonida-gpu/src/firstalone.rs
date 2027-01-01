//! The first draw with one of two mesh programs runs alone on the card (RTX 50 series). A trial: nobody has seen it help.
//!
//! Most reports of an RTX 50 card lost in play name one pair of programs in the list the card had begun and not finished,
//! the first of [`PROGRAMS`] and a pixel program, and those that tell its age say that it was drawn there for the first time.
//! The second is of the same animated models, drawn without holes, and as new as the first in the report that tells of both;
//! the card notes the last program it has begun, and that was one behind the pair. What stops the card is not known: it may
//! be the first use of either, what runs beside it, every draw, or something else. This keeps the first use apart from
//! everything else, no more, and says each time that it does and that the card came through ([`go`], [`Alone::ran`]). A card
//! lost with it never comes back from there: the run ends with the report of the loss, which names it ([`said`]).
//!
//! - the draw goes into a host list of its own (`crate::list`, cut there as at a wait of the title's: what the title set is
//!   set again, its open queries go on), between two barriers for everything;
//! - that list is sent once the card has done all it was given before, on the queues for graphics, compute and copies, and
//!   nothing of the title's is sent before it is done (`crate::host::Host::execute_apart`): two waits of the thread that
//!   submits. The first ends after [`AT_MOST`] where something beside the title's lists goes on, and after [`WAITS`] such
//!   ends none goes alone any more in this run, so that a queue that is never free cannot hold the game up for good.
//!
//! Each pipeline made with the program has a first draw, a variant and one made anew as well ([`First`]). The title records
//! its lists side by side and runs them in another order: until one such list has run to its end, the first draw with that
//! pipeline in every list goes alone, for none of them is known to run first. An empty draw that binds a pipeline ahead
//! (`crate::pipeline::apart`) goes alone too, and the first real one after it all the same. An indirect draw may be of
//! nothing, which only the card knows: a direct one behind it goes alone as well, and after [`INDIRECT`] of them the pipeline
//! is taken for drawn.
//!
//! Not every program's first draw: a frame of a street has up to 342 mesh pipelines, and each would be two waits for an idle
//! card. These two programs have seven in the pipeline book of a PC.
//!
//! On by itself on the RTX 50 series alone (`crate::by_generation::is_blackwell`: by the card's PCI number, and a card not
//! known is none). `LEONIDA_FIRST_DRAW_ALONE=0`: off; `1`: on any card, for a try. The presents of a frame generator's own
//! thread are not held back.

use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::list::Detached;
use crate::pipeline::host::HostPipeline;

pub(crate) const PROGRAMS: [&str; 2] = ["6ce785f9a3e65af2", "6004555f2283c316"];
/// After so many indirect draws alone a pipeline is taken for drawn.
const INDIRECT: u32 = 8;
const SWITCH: &str = "LEONIDA_FIRST_DRAW_ALONE";
/// The longest wait for what runs beside the title's lists.
pub(crate) const AT_MOST: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 2000 });
/// After so many waits that ended so, none goes alone any more.
const WAITS: u32 = 3;

#[cfg(test)]
thread_local! {
    /// For the tests on this thread: on or off, whatever the card and the switch say.
    pub(crate) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// The same for what [`failed`] counts.
    static TEST_FAILED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Whether such draws go alone here.
#[inline]
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    static ASKED: OnceLock<Option<bool>> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on(SWITCH);
        set.then_some(on)
    });
    // (The card is asked each time: known once the host's device is there.)
    on_for(crate::by_generation::is_blackwell(), asked)
}

/// [`on`], on an RTX 50 or not, with the switch as `asked` for, or not set.
fn on_for(rtx_50: bool, asked: Option<bool>) -> bool {
    asked.unwrap_or(rtx_50)
}

/// A pipeline's first draw, kept in the pipeline: nothing for one without the program.
#[derive(Default)]
pub(crate) struct First(OnceLock<Option<Arc<Told>>>);

/// Whether a draw with a pipeline has run alone to its end.
pub(crate) struct Told {
    name: String,
    done: AtomicBool,
    /// Indirect draws with it that have.
    indirect: AtomicU32,
}

impl Told {
    fn new(name: &str) -> Arc<Told> {
        Arc::new(Told { name: name.to_owned(), done: AtomicBool::new(false), indirect: AtomicU32::new(0) })
    }
}

/// What such a draw is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Nothing: it binds the pipeline ahead (`crate::pipeline::apart`).
    #[default]
    Ahead,
    /// So many groups.
    Direct(u32),
    /// As many as its record says on the card.
    Indirect,
}

impl Kind {
    fn says(self) -> String {
        match self {
            Kind::Ahead => "an empty draw that binds it ahead".to_owned(),
            Kind::Direct(1) => "1 group".to_owned(),
            Kind::Direct(n) => format!("{n} groups"),
            Kind::Indirect => "indirect: as many groups as the card finds, perhaps none".to_owned(),
        }
    }
}

/// How many waits before such a draw ended with the card still at something, `more` of them now.
fn failed(more: u32) -> u32 {
    #[cfg(test)]
    return TEST_FAILED.with(|n| {
        n.set(n.get() + more);
        n.get()
    });
    #[cfg(not(test))]
    {
        static FAILED: AtomicU32 = AtomicU32::new(0);
        FAILED.fetch_add(more, Relaxed) + more
    }
}

/// Whether none goes alone any more in this run ([`WAITS`]).
pub(crate) fn given_up() -> bool {
    failed(0) >= WAITS
}

impl First {
    /// For the pipeline `name` made of `programs`: who is to be told, while no draw with it has run alone to its end.
    fn waits<'a>(&self, name: &str, programs: impl IntoIterator<Item = &'a str>) -> Option<&Arc<Told>> {
        let told = self.0.get_or_init(|| {
            let ours = programs.into_iter().any(|program| PROGRAMS.iter().any(|one| program.eq_ignore_ascii_case(one)));
            ours.then(|| Told::new(name))
        });
        told.as_ref().filter(|told| !told.done.load(Acquire) && !given_up())
    }
}

/// Such a draw is in a host list, alone there: kept by that list until it has run, or is reset.
pub(crate) struct Alone {
    told: Arc<Told>,
    kind: Kind,
}

/// How many there are, so that a submission with none asks one number.
static ALONE: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn any() -> bool {
    ALONE.load(Relaxed) != 0 && !given_up()
}

/// The last one sent, until the card is through with it. For the report of a lost card.
static NOW: Mutex<Option<Sent>> = Mutex::new(None);

#[derive(Clone)]
struct Sent {
    /// Its name with what it is of.
    what: String,
    at: Instant,
    /// Whether the card had done all it was given before.
    idle: bool,
}

/// How many the card came through with.
static THROUGH: AtomicUsize = AtomicUsize::new(0);

fn now() -> std::sync::MutexGuard<'static, Option<Sent>> {
    NOW.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The list with `alone` is the next to be sent; the card was waited for, for `waited`, and has done all it was given before
/// (`idle`), or not in that time.
pub(crate) fn go(alone: &[Alone], idle: bool, waited: Duration) {
    alone.iter().for_each(|alone| alone.goes(idle));
    if !idle && let Some(line) = none_any_more(failed(1), &alone.iter().map(Alone::says).collect::<Vec<_>>().join(", "), waited) {
        tracing::warn!("{line}");
    }
}

/// The line behind the last of the waits that `failed`.
fn none_any_more(failed: u32, what: &str, waited: Duration) -> Option<String> {
    (failed == WAITS).then(|| {
        let s = waited.as_secs_f64();
        format!("first draw alone: a queue was still busy after {s:.1} s before {what}; {WAITS} waits have ended so, and none goes alone any more in this run")
    })
}

impl Alone {
    fn new(told: Arc<Told>, kind: Kind) -> Self {
        ALONE.fetch_add(1, Relaxed);
        Self { told, kind }
    }

    fn says(&self) -> String {
        format!("{} ({})", self.told.name, self.kind.says())
    }

    /// Its list is the next to be sent, and the card has done all it was given before (`idle`), or is not known to have.
    /// (The log is written line by line, so this one is there whatever comes of it.)
    pub(crate) fn goes(&self, idle: bool) {
        let what = self.says();
        tracing::info!("{}", before_it(&what, idle));
        crate::shells::first_goes(&self.told.name);
        *now() = Some(Sent { what, at: Instant::now(), idle });
    }

    /// Its list has run to its end, `took` after the wait before it began. (Where the card is lost with it, nobody comes
    /// here: the thread that finds the loss ends the run.)
    pub(crate) fn ran(self, took: Duration) {
        let line = behind_it(&self.says(), took);
        *now() = None;
        THROUGH.fetch_add(1, Relaxed);
        crate::shells::first_ran(&self.told.name, crate::frame::current());
        match self.kind {
            Kind::Ahead => {}
            Kind::Direct(_) => self.told.done.store(true, Release),
            Kind::Indirect => {
                if self.told.indirect.fetch_add(1, Relaxed) + 1 >= INDIRECT {
                    self.told.done.store(true, Release);
                }
            }
        }
        tracing::info!("{line}");
    }
}

fn before_it(what: &str, idle: bool) -> String {
    let before = if idle {
        "alone: it has done all it was given before"
    } else {
        "perhaps not alone: it is not known to have done all it was given before"
    };
    format!("first draw alone: {what} goes to the card now, {before} ({SWITCH}=0: drawn as any other)")
}

fn behind_it(what: &str, took: Duration) -> String {
    let ms = took.as_secs_f64() * 1e3;
    format!("first draw alone: the card is through with {what}, {ms:.1} ms with the waits before and behind it")
}

/// For the report of a lost card; `None` where no draw goes alone. Waits for no thread.
pub(crate) fn said() -> Option<String> {
    if !on() {
        return None;
    }
    let through = THROUGH.load(Relaxed);
    let now = match NOW.try_lock() {
        Ok(now) => now.clone(),
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner().clone(),
        Err(std::sync::TryLockError::WouldBlock) => return Some(format!("first draws alone: {through} so far; whether one was on the card is not known")),
    };
    let end = if given_up() { format!("; NONE HAS GONE ALONE SINCE, after {WAITS} waits for a queue that stayed busy") } else { String::new() };
    Some(match now {
        None => format!("first draws alone: the card came through with all {through}{end}"),
        Some(Sent { what, at, idle }) => format!(
            "first draws alone: the card came through with {through}; SENT {} {} ms ago and not known to be done: {what}{end}",
            if idle { "ALONE" } else { "PERHAPS NOT ALONE" },
            at.elapsed().as_millis()
        ),
    })
}

/// For the tests: the submissions started and landed, each time the card was found idle for such a list.
#[cfg(test)]
pub(crate) static SEEN: std::sync::Mutex<Vec<(u64, u64)>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
impl Alone {
    pub(crate) fn for_a_test() -> Self {
        Self::new(Told::new("a test's"), Kind::Direct(1))
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        ALONE.fetch_sub(1, Relaxed);
    }
}

/// What becomes of the mesh draw being recorded.
#[derive(Default)]
enum Draw {
    /// Recorded where it is.
    #[default]
    AsAny,
    /// It may ask for a host list of its own ([`Recording::may_ask`]).
    MayAsk,
    /// It did, and was not recorded.
    Asks,
    /// It has that list; with whom to tell once it is prepared, and what it is of.
    Has(Option<(Arc<Told>, Kind)>),
}

/// Of one recording of a title list, in its draw state (`crate::draw::State`).
#[derive(Default)]
pub(crate) struct Recording {
    draw: Draw,
    /// What the draw being recorded is of, by the title's call.
    kind: Kind,
    /// The pipelines drawn alone in it, and whether by a direct draw: behind that list every other draw with them is, but a
    /// direct one behind an indirect one goes alone too.
    had: Vec<(Arc<Told>, bool)>,
}

impl Recording {
    /// The next draw, of `kind`, is recorded for the first time, with its host list to be another if it asks.
    pub(crate) fn may_ask(&mut self, kind: Kind) {
        self.draw = Draw::MayAsk;
        self.kind = kind;
    }

    /// Whether the draw being recorded asked, and is to be made again.
    #[inline]
    pub(crate) fn asks(&self) -> bool {
        matches!(self.draw, Draw::Asks)
    }

    /// The same at its end: the next draw is as any.
    pub(crate) fn asked(&mut self) -> bool {
        matches!(std::mem::take(&mut self.draw), Draw::Asks)
    }

    /// The draw that asked is recorded again, in a host list that has nothing yet.
    pub(crate) fn has_its_own(&mut self) {
        self.draw = Draw::Has(None);
    }

    /// A draw is about to be prepared with `p`: false where it asks for a host list of its own, and nothing of it is
    /// recorded then.
    #[inline]
    pub(crate) fn goes(&mut self, p: &HostPipeline) -> bool {
        !matches!(self.draw, Draw::MayAsk) || self.goes_with(&p.first_alone, &p.name, programs(p))
    }

    fn goes_with<'a>(&mut self, first: &First, name: &str, programs: impl IntoIterator<Item = &'a str>) -> bool {
        if self.waits(first, name, programs).is_none() {
            return true;
        }
        self.draw = Draw::Asks;
        false
    }

    /// A draw, or an empty one, is prepared with `p`, and recorded next.
    #[inline]
    pub(crate) fn prepared(&mut self, p: &HostPipeline, empty: bool) {
        if matches!(self.draw, Draw::Has(_)) {
            self.prepared_with(&p.first_alone, empty, &p.name, programs(p));
        }
    }

    fn prepared_with<'a>(&mut self, first: &First, empty: bool, name: &str, programs: impl IntoIterator<Item = &'a str>) {
        let kind = if empty { Kind::Ahead } else { self.kind };
        self.draw = Draw::Has(self.waits(first, name, programs).map(|told| (told, kind)));
    }

    fn waits<'a>(&self, first: &First, name: &str, programs: impl IntoIterator<Item = &'a str>) -> Option<Arc<Told>> {
        let indirect = self.kind == Kind::Indirect;
        let had = |told: &Arc<Told>| self.had.iter().any(|(had, direct)| Arc::ptr_eq(had, told) && (*direct || indirect));
        first.waits(name, programs).filter(|told| !had(told)).cloned()
    }

    /// The draw that asked was made again: what its host list keeps, if it was recorded. The next one is as any.
    pub(crate) fn drawn(&mut self) -> Option<Alone> {
        let Draw::Has(Some((told, kind))) = std::mem::take(&mut self.draw) else { return None };
        if kind != Kind::Ahead {
            self.had.push((told.clone(), kind != Kind::Indirect));
        }
        Some(Alone::new(told, kind))
    }

    /// Another recording begins.
    pub(crate) fn clear(&mut self) {
        self.draw = Draw::AsAny;
        self.had.clear();
    }
}

fn programs(p: &HostPipeline) -> impl Iterator<Item = &str> {
    p.stages.iter().map(|stage| stage.shader.hash.as_str())
}

/// Lists of one submission that are sent together.
pub(crate) struct Group {
    pub(crate) lists: Vec<Detached>,
    /// The order they run in.
    pub(crate) order: Vec<usize>,
    /// What those with such a draw keep; then the group is sent with nothing beside it.
    pub(crate) alone: Vec<Alone>,
}

/// The lists `lists` of a submission, which run in `order`, in groups that run one after the other: each list with such a
/// draw is one of its own. A submission that names a list twice stays whole: its host list is taken once.
pub(crate) fn groups(lists: Vec<Detached>, order: Vec<usize>) -> Vec<Group> {
    let bounds = bounds(&order, lists.len(), |i| lists[i].host().is_alone());
    let mut lists: Vec<Option<Detached>> = lists.into_iter().map(Some).collect();
    let mut groups: Vec<Group> = bounds
        .into_iter()
        .map(|(from, to)| {
            let mine: Vec<usize> = order[from..to].to_vec();
            let mut group = Group { lists: Vec::new(), order: Vec::new(), alone: Vec::new() };
            let mut places: Vec<(usize, usize)> = Vec::new();
            for i in mine {
                if let Some(list) = lists[i].take() {
                    group.alone.extend(list.host().takes_alone());
                    places.push((i, group.lists.len()));
                    group.lists.push(list);
                }
                group.order.extend(places.iter().find(|p| p.0 == i).map(|p| p.1));
            }
            group
        })
        .collect();
    // (A list taken and never run: let go with the last.)
    if let Some(last) = groups.last_mut() {
        last.lists.extend(lists.into_iter().flatten());
    }
    groups
}

/// Where the groups of `order` begin and end, of `lists` lists, those `alone` says so of by themselves.
fn bounds(order: &[usize], lists: usize, alone: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut named = vec![false; lists];
    if order.iter().any(|&i| std::mem::replace(&mut named[i], true)) {
        return vec![(0, order.len())];
    }
    let mut bounds = Vec::new();
    let mut from = 0;
    for (at, &i) in order.iter().enumerate() {
        if alone(i) {
            if from < at {
                bounds.push((from, at));
            }
            bounds.push((at, at + 1));
            from = at + 1;
        }
    }
    if from < order.len() {
        bounds.push((from, order.len()));
    }
    bounds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_on_by_itself_on_an_rtx_50_alone() {
        assert!(on_for(true, None) && !on_for(false, None));
        assert!(!on_for(true, Some(false)) && on_for(false, Some(true)));
    }

    const OURS: &str = PROGRAMS[0];

    #[test]
    fn each_pipeline_made_with_either_program_waits_until_a_draw_has_run_alone() {
        for program in PROGRAMS {
            let (first, other, anew) = (First::default(), First::default(), First::default());
            assert!(other.waits("another", ["7affbd5bbaa830f3", "a5650efaef2741c6"]).is_none(), "the pixel program alone");
            let told = first.waits("ours", [program, "a5650efaef2741c6"]).expect("not drawn yet").clone();
            let waits = || first.waits("ours", [program]).is_some();
            let ran = |kind| Alone::new(told.clone(), kind).ran(Default::default());
            ran(Kind::Ahead);
            assert!(waits(), "an empty draw is not the first");
            drop(Alone::new(told.clone(), Kind::Direct(3)));
            assert!(waits(), "its list was reset before it ran");
            ran(Kind::Direct(3));
            assert!(!waits());
            assert!(anew.waits("ours", [&program.to_ascii_uppercase()[..]]).is_some(), "the same programs, made anew");
        }
    }

    #[test]
    fn an_indirect_draw_does_not_use_the_first_one_up() {
        let first = First::default();
        let told = first.waits("ours", [OURS]).expect("not drawn yet").clone();
        for n in 1..=INDIRECT {
            assert!(first.waits("ours", [OURS]).is_some(), "after {} of them", n - 1);
            Alone::new(told.clone(), Kind::Indirect).ran(Default::default());
        }
        assert!(first.waits("ours", [OURS]).is_none(), "nobody waits for a direct one for ever");
    }

    /// Something beside the title's lists keeps a queue busy for good: the third wait that ends so is the last.
    #[test]
    fn none_goes_alone_after_three_waits_for_a_queue_that_is_never_free() {
        let (first, other) = (First::default(), First::default());
        let told = first.waits("ours", [OURS]).expect("not drawn yet").clone();
        let recorded = [Alone::new(told.clone(), Kind::Direct(3))];
        TEST_ON.set(Some(true));
        let report = || said().expect("said where it is on");
        for n in 1..=WAITS {
            assert!(first.waits("ours", [OURS]).is_some() && other.waits("another", [OURS]).is_some() && any(), "wait {n}");
            assert!(!report().contains("SINCE"), "{}", report());
            go(&recorded, true, Duration::ZERO);
            go(&recorded, false, AT_MOST);
        }
        assert!(first.waits("ours", [OURS]).is_none() && other.waits("another", [OURS]).is_none(), "with no pipeline");
        assert!(!any(), "nor a list that was recorded before");
        assert!(report().ends_with("; NONE HAS GONE ALONE SINCE, after 3 waits for a queue that stayed busy"), "{}", report());
        let line = |n| none_any_more(n, "ours (3 groups)", Duration::from_millis(2004));
        assert!(line(WAITS).is_some_and(|l| l.contains("2.0 s before ours (3 groups)") && l.contains("none goes alone any more")));
        assert_eq!([1, 2, 4].map(line), [None, None, None], "said once");
        *now() = None;
        TEST_FAILED.set(0);
        TEST_ON.set(None);
    }

    #[test]
    fn a_draw_asks_once_a_recording() {
        let first = First::default();
        let mut of = Recording::default();
        let goes = |of: &mut Recording| of.goes_with(&first, "ours", [OURS]);
        // An empty draw ahead, an indirect one, then a direct one, each alone.
        for (empty, asked, kind) in
            [(true, Kind::Direct(0), Kind::Ahead), (false, Kind::Indirect, Kind::Indirect), (false, Kind::Direct(7), Kind::Direct(7))]
        {
            of.may_ask(asked);
            assert!(!goes(&mut of) && of.asks() && of.asked() && !of.asks(), "{kind:?}");
            of.has_its_own();
            of.prepared_with(&first, empty, "ours", [OURS]);
            assert_eq!(of.drawn().map(|alone| alone.kind), Some(kind));
            if kind == Kind::Indirect {
                of.may_ask(Kind::Indirect);
                assert!(goes(&mut of) && !of.asked(), "one indirect draw a recording");
            }
        }
        for kind in [Kind::Direct(7), Kind::Indirect] {
            of.may_ask(kind);
            assert!(goes(&mut of) && !of.asked(), "{kind:?} behind the first in this recording");
        }
        of.clear();
        of.may_ask(Kind::Direct(7));
        assert!(!goes(&mut of) && of.asked(), "another recording, and none has run yet");
        // Given its list and not recorded after all: it asks again.
        of.has_its_own();
        assert!(of.drawn().is_none());
        of.may_ask(Kind::Direct(7));
        assert!(!goes(&mut of) && of.asked());
    }

    #[test]
    fn a_line_before_and_one_behind_say_what_became_of_it() {
        let holds = |line: &str, parts: &[&str]| assert!(parts.iter().all(|part| line.contains(part)), "{line}");
        let took = Duration::from_micros(12_345);
        holds(&before_it("the pair (3 groups)", true), &["the pair (3 groups) goes to the card now, alone: it has done all"]);
        holds(&before_it("the pair", false), &["goes to the card now, perhaps not alone: it is not known"]);
        holds(&behind_it("the pair", took), &["the card is through with the pair", "12.3 ms"]);
        assert_eq!([Kind::Direct(1), Kind::Direct(583)].map(Kind::says), ["1 group", "583 groups"]);
        assert!(Kind::Indirect.says().contains("perhaps none") && Kind::Ahead.says().contains("empty"));
    }

    #[test]
    fn a_submission_is_parted_around_such_lists() {
        let at = |order: &[usize], alone: &[usize]| bounds(order, 5, |i| alone.contains(&i));
        assert_eq!(at(&[0, 1, 2, 3, 4], &[]), [(0, 5)]);
        assert_eq!(at(&[0, 1, 2, 3, 4], &[2]), [(0, 2), (2, 3), (3, 5)]);
        assert_eq!(at(&[2, 0, 1], &[2]), [(0, 1), (1, 3)], "the first to run");
        assert_eq!(at(&[0, 1, 2], &[1, 2]), [(0, 1), (1, 2), (2, 3)], "side by side");
        assert_eq!(at(&[0, 2, 0], &[2]), [(0, 3)], "one named twice: whole");
        assert_eq!(at(&[4], &[4]), [(0, 1)]);
    }
}
