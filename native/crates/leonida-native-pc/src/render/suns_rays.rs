//! Which structures of instances the three programs of the sun's ray-traced shadows are given, for the log and for the report on a lost card.
//!
//! Several Radeon cards were lost with one of the three as the last work begun, and no log said what it went through. So the first dispatch of each is told of once: by which place of
//! which table, built in which frame, of how many instances. What each was given in the last frames is kept for the report, with what became of the structures' own memory since, whether
//! a wait stands behind their builds, and when both went to the card. This says what they were given. It does not say why a card was lost.
//!
//! Frames and "since" are of the order of recording. Lists are recorded beside each other and the card comes behind: a structure may have been built anew by the time the rays go. And
//! these programs take their number of groups from the card's memory, where it may be nought: then no ray went. Where a build went to the card behind the dispatch, the rays found what
//! was there before it: a whole structure, if one was built there before, or what is left of anything ("the first there").
use std::sync::{Mutex, MutexGuard};

/// One ray for 8 points, for 4 and for 2: the game takes one of them by its settings.
const PROGRAMS: [u64; 3] = [0x7ec1_22fc_9eed_f367, 0x693d_1d78_7d4a_22eb, 0xffd9_788b_a9fe_c033];
/// So many structures of instances are kept in mind. (The engine has five or so.)
const MOST: usize = 16;
/// What was given in so many frames is kept: the card is up to [`super::ends::BEHIND`] behind the one that is recorded.
const FRAMES: u64 = super::ends::BEHIND as u64 + 1;
/// And no more than so many dispatches of a program. (Each of the three was not seen in a recorded frame here; two others of the sun's run once in one.)
const KEPT: usize = 8;

/// A place a program reads a structure by, the table and the entry, and the structure it was given there.
pub(super) type Place = (u8, u32, u64);

/// Which of the three a compute program is.
#[inline]
pub(super) fn which(compute: Option<u64>) -> Option<usize> {
    PROGRAMS.iter().position(|&program| Some(program) == compute)
}

/// See the module.
#[derive(Default)]
pub(super) struct Suns(Mutex<Book>);

/// The book of the program. (Of a thread, in tests: they run beside each other.)
pub(super) fn suns() -> &'static Suns {
    #[cfg(test)]
    {
        thread_local!(static HERE: &'static Suns = Box::leak(Box::default()));
        HERE.with(|here| *here)
    }
    #[cfg(not(test))]
    {
        static ALL: Suns = Suns(Mutex::new(Book { built: Vec::new(), last: [const { None }; 3], calls: 0 }));
        &ALL
    }
}

#[derive(Default)]
struct Book {
    /// Structures of instances, the one built last behind all others.
    built: Vec<Top>,
    last: [Option<Last>; 3],
    /// So many times lists went to a queue.
    calls: u64,
}

/// A structure of instances, from a build of it on.
#[derive(Clone, Copy)]
struct Top {
    at: u64,
    /// The bytes it has, and those the driver asked for.
    bytes: [u64; 2],
    frame: u64,
    instances: u32,
    list: List,
    /// A wait stands behind its build.
    waited: bool,
    /// No whole one was known to lie there when it was built.
    first: bool,
    /// The next build there: in which frame, and in which list.
    anew: Option<(u64, List)>,
    /// In which frame its memory became another thing last, by [`Since`].
    since: [Option<u64>; 3],
}

/// What can become of a structure's memory.
#[derive(Clone, Copy)]
enum Since {
    Back,
    Dealt,
    Over,
}
const SINCE: [&str; 3] = ["given back", "dealt out", "built over"];

/// The list a build or a dispatch is in, and where that went to a queue.
#[derive(Clone, Copy)]
struct List {
    /// (Nobody's once it was begun anew without having gone.)
    number: Option<usize>,
    went: Option<Went>,
}

/// With which call, as which of its lists, and to which queue.
#[derive(Clone, Copy)]
struct Went {
    call: u64,
    nth: usize,
    queue: usize,
}

/// What a program was given lately, the newest behind all others, and how often it was given anything.
struct Last {
    times: u64,
    given: Vec<Given>,
}

struct Given {
    frame: u64,
    list: List,
    /// The list's number in the log ([`super::stood`]); 0: it has no marks.
    name: u32,
    places: Vec<(Place, What)>,
}

#[derive(Clone, Copy)]
enum What {
    Built(Top),
    /// The one of ours that stands for none, and for one that is not built.
    Empty,
    /// Built so long ago, or so many others since, that it is not in mind. Or never recorded, whatever other books say.
    Unknown,
}

impl Top {
    /// What became of its memory since it was built. Nothing: nothing did. `rays`: the list they are in, for the report. (Built anew in front of them it is the new one they went through.)
    fn since(&self, rays: Option<&List>) -> String {
        let anew = self.anew.map(|(frame, list)| format!(", built anew in frame {frame}{}", rays.map(|rays| format!(" ({})", list.behind(rays))).unwrap_or_default()));
        anew.into_iter().chain(SINCE.iter().zip(self.since).filter_map(|(what, frame)| frame.map(|frame| format!(", {what} in frame {frame}")))).collect()
    }

    /// Nothing was seen to become of it, and its list may still go or went.
    fn is_whole(&self) -> bool {
        self.since.iter().all(Option::is_none) && !self.list.is_lost()
    }

    fn lies_in(&self, at: u64, len: u64) -> bool {
        at < self.at + self.bytes[0] && self.at < at + len
    }
}

impl List {
    fn of(number: usize) -> List {
        List { number: Some(number), went: None }
    }

    fn goes(&mut self, number: usize, went: Went) {
        if self.number == Some(number) {
            *self = List { number: None, went: Some(went) };
        }
    }

    /// It was thrown away, and never ran.
    fn is_lost(&self) -> bool {
        self.number.is_none() && self.went.is_none()
    }

    /// Where a build stands in this list that was recorded behind the rays in `other`. (In words of its own, so that it is not taken for the order of the structure they were given. None
    /// of them is a finding by itself: programs are given the structure of the frame before in good order, and go through the new one then.)
    fn behind(&self, other: &List) -> &'static str {
        match (self.went, other.went) {
            (None, _) => "which had not gone to the card",
            (Some(build), Some(rays)) if build.queue != rays.queue => "on another queue, its order with the rays is not known",
            (Some(build), Some(rays)) if (build.call, build.nth) >= (rays.call, rays.nth) => "behind the rays",
            _ => "in front of the rays",
        }
    }

    /// Where a build in this list stands for a dispatch in `other`.
    fn before(&self, other: &List) -> String {
        let (Some(build), Some(dispatch)) = (self.went, other.went) else {
            return match (self.went, other.went) {
                (None, None) => "neither had gone to the card",
                (None, _) => "its BUILD HAD NOT GONE to the card",
                _ => "the dispatch had not gone to the card",
            }
            .into();
        };
        let queue = if build.queue == dispatch.queue { "" } else { " on another queue" };
        match build.call.cmp(&dispatch.call) {
            std::cmp::Ordering::Less => format!("in an earlier submission{queue}"),
            std::cmp::Ordering::Equal if build.nth <= dispatch.nth => "in the same submission".into(),
            std::cmp::Ordering::Equal => "in the same submission, its build BEHIND the dispatch".into(),
            std::cmp::Ordering::Greater => format!("in a LATER submission{queue}"),
        }
    }
}

impl Given {
    /// `later`: for the report, where more is known than at the dispatch itself.
    fn says(&self, later: bool) -> String {
        let one = |&((table, entry, at), what): &(Place, What)| {
            let what = match what {
                What::Built(top) => {
                    let Top { frame, instances, bytes: [has, takes], .. } = top;
                    let mut text = format!("one of {instances} instances at {at:#x}, built in frame {frame}, {} frames before", self.frame.saturating_sub(frame));
                    if later {
                        let first = if top.first { ", the first there" } else { "" };
                        let wait = if top.waited { "waited for" } else { "NO WAIT BEHIND IT" };
                        text += &format!("{first}, taking {takes:#x} of its {has:#x} bytes, {wait}, {}", top.list.before(&self.list));
                    }
                    let since = top.since(later.then_some(&self.list));
                    text + if later && since.is_empty() { ", untouched since" } else { &since }
                }
                What::Empty => "the empty one of ours".into(),
                What::Unknown => format!("one at {at:#x} whose build is not in mind"),
            };
            format!("table {table} place {entry} has {what}")
        };
        self.places.iter().map(one).collect::<Vec<_>>().join("; ")
    }
}

impl Book {
    /// All that are in mind: as they are now, and as the last dispatches were given them.
    fn tops(&mut self) -> impl Iterator<Item = &mut Top> {
        let given = self.last.iter_mut().flatten().flat_map(|last| &mut last.given).flat_map(|given| &mut given.places);
        self.built.iter_mut().chain(given.filter_map(|(_, what)| if let What::Built(top) = what { Some(top) } else { None }))
    }

    /// This becomes of the memory of those that are meant.
    fn becomes(&mut self, what: Since, frame: u64, of: impl Fn(&Top) -> bool) {
        self.tops().filter(|top| of(top)).for_each(|top| top.since[what as usize] = Some(frame));
    }

    /// All lists that something in mind stands in.
    fn lists(&mut self, mut f: impl FnMut(&mut List)) {
        self.tops().for_each(|top| {
            f(&mut top.list);
            top.anew.iter_mut().for_each(|(_, list)| f(list));
        });
        self.last.iter_mut().flatten().flat_map(|last| &mut last.given).for_each(|given| f(&mut given.list));
    }
}

impl Suns {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A build of a structure stands in this list, in this frame. `bytes`: those it has at `at`, and those the driver asked for. `instances`: of how many, if it is one of those; else
    /// it is one of geometry, or a smaller copy that is put there.
    pub(super) fn built(&self, at: u64, bytes: [u64; 2], frame: u64, list: usize, instances: Option<u32>) {
        let mut book = self.book();
        let itself = |top: &Top| instances.is_some() && top.at == at;
        // (The first one behind what was given: whether rays went through that one is the question, not through those behind it.)
        book.tops().filter(|top| itself(top)).for_each(|top| _ = top.anew.get_or_insert((frame, List::of(list))));
        book.becomes(Since::Over, frame, |top| !itself(top) && top.lies_in(at, bytes[0]));
        let Some(instances) = instances else { return };
        let built = &mut book.built;
        let first = !built.iter().any(|top| top.at == at && top.is_whole());
        built.retain(|top| top.at != at);
        if built.len() == MOST {
            built.remove(0);
        }
        built.push(Top { at, bytes, frame, instances, list: List::of(list), waited: false, first, anew: None, since: [None; 3] });
    }

    /// A wait stands behind the last build at `at`.
    pub(super) fn waited(&self, at: u64) {
        self.book().tops().filter(|top| top.at == at && top.anew.is_none()).for_each(|top| top.waited = true);
    }

    /// One of the three ([`which`]) is given these, in this list: its place among the lists and its number in the log (0: none). `empty`: where the structure lies that stands for none.
    /// What to say of it, the first time.
    pub(super) fn given(&self, sun: usize, frame: u64, (list, name): (usize, u32), empty: u64, places: &[Place]) -> Option<String> {
        let mut book = self.book();
        let Book { built, last, .. } = &mut *book;
        let what = |at: u64| match built.iter().find(|top| top.at == at) {
            _ if at == empty => What::Empty,
            Some(top) => What::Built(*top),
            None => What::Unknown,
        };
        let given = Given { frame, list: List::of(list), name, places: places.iter().map(|&place| (place, what(place.2))).collect() };
        let last = last[sun].get_or_insert(Last { times: 0, given: Vec::new() });
        last.times += 1;
        let said = (last.times == 1).then(|| format!("the sun's rays for the first time, cs={:016x} in frame {frame}: {}", PROGRAMS[sun], given.says(false)));
        last.given.retain(|before| before.frame + FRAMES > frame);
        if last.given.len() == KEPT {
            last.given.remove(0);
        }
        last.given.push(given);
        said
    }

    /// The memory at `at` is given back.
    pub(super) fn given_back(&self, at: u64, frame: u64) {
        self.book().becomes(Since::Back, frame, |top| top.at == at);
    }

    /// So many bytes at `at` are dealt out for a structure.
    pub(super) fn dealt_out(&self, at: u64, len: u64, frame: u64) {
        self.book().becomes(Since::Dealt, frame, |top| top.lies_in(at, len));
    }

    /// A list is begun under this number. What the last one had that did not go never will.
    pub(super) fn begins(&self, number: usize) {
        let mut book = self.book();
        book.lists(|list| {
            if list.number == Some(number) {
                list.number = None;
            }
        });
        book.tops().for_each(|top| top.anew = top.anew.filter(|(_, list)| !list.is_lost()));
    }

    /// These lists go to a queue, in one call.
    pub(super) fn went(&self, queue: usize, numbers: impl IntoIterator<Item = usize>) {
        let mut book = self.book();
        book.calls += 1;
        let call = book.calls;
        for (nth, number) in numbers.into_iter().enumerate() {
            book.lists(|list| list.goes(number, Went { call, nth, queue }));
        }
    }

    /// The report in one piece.
    #[cfg(test)]
    pub(super) fn told(&self, now: u64, stood: &[u32]) -> String {
        self.report(now, stood).join(" | ")
    }

    /// For the report on a lost card, in frame `now`: what each was given lately, that in a list of these first, which the card had begun and not finished, then the newest. (Nobody waits
    /// for long there.) A line for each program: the launcher takes the middle out of one with more than 24,000 letters.
    pub(super) fn report(&self, now: u64, stood: &[u32]) -> Vec<String> {
        let Some(book) = super::stood::soon(&self.0) else {
            return vec!["not known, for another thread has the books".into()];
        };
        let all: Vec<String> = PROGRAMS
            .iter()
            .zip(&book.last)
            .filter_map(|(program, last)| last.as_ref().map(|last| (program, last)))
            .map(|(program, Last { times, given })| {
                let is_it = |given: &&Given| stood.contains(&given.name);
                let one = |given: &Given| {
                    let list = match given.name {
                        0 => "a list without marks".into(),
                        name => format!("list {name}{}", if is_it(&given) { ", WHICH THE CARD HAD BEGUN AND NOT FINISHED" } else { "" }),
                    };
                    format!("in {list}, frame {}, {} frames before this: {}", given.frame, now.saturating_sub(given.frame), given.says(true))
                };
                let (first, others): (Vec<&Given>, Vec<&Given>) = given.iter().rev().partition(is_it);
                format!("cs={program:016x}, given {times} times in all: {}", first.into_iter().chain(others).map(one).collect::<Vec<_>>().join("; "))
            })
            .collect();
        if all.is_empty() { vec!["nothing".into()] } else { all }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: u64 = 0x100;
    const NEAR: u64 = 0x3_6bc8_4400;
    const FAR: u64 = 0x3_6c5f_0400;
    const LEN: u64 = 0x1_0000;

    /// One of instances, in list `list`, that takes all but 0x100 of its bytes.
    fn top(suns: &Suns, at: u64, frame: u64, list: usize, instances: u32) {
        suns.built(at, [LEN, LEN - 0x100], frame, list, Some(instances));
        suns.waited(at);
    }

    /// One of geometry, or a smaller copy.
    fn other(suns: &Suns, at: u64, len: u64, frame: u64) {
        suns.built(at, [len, 0], frame, 9, None);
    }

    /// Two structures as the engine has them: one of this frame, and one of some frames ago.
    fn suns() -> Suns {
        let suns = Suns::default();
        top(&suns, FAR, 498, 3, 1076);
        top(&suns, NEAR, 512, 4, 5091);
        suns
    }

    /// The report's words for the one place the first program was given last, behind its number of instances.
    fn of_the_place(suns: &Suns) -> String {
        let said = suns.told(600, &[]);
        said.split(" instances at 0x36bc84400, ").nth(1).expect("the place").split("; ").next().unwrap().to_owned()
    }

    #[test]
    fn the_suns_three_are_known_and_no_other() {
        assert_eq!([0x7ec1_22fc_9eed_f367, 0x693d_1d78_7d4a_22eb, 0xffd9_788b_a9fe_c033].map(|cs| which(Some(cs))), [Some(0), Some(1), Some(2)]);
        // (Two more of the sun's, the lamps', and a draw.)
        assert_eq!([Some(0xe8c9_6235_8d86_2e3f), Some(0xafee_a48b_bb99_13ad), Some(0x559d_9f01_84e1_5fe3), Some(0), None].map(which), [None; 5]);
    }

    #[test]
    fn the_first_dispatch_of_each_is_told_of_once() {
        let suns = suns();
        let places = [(1, 3, NEAR), (1, 1, FAR)];
        let said = suns.given(0, 512, (4, 0), EMPTY, &places).expect("told of");
        assert_eq!(
            said,
            "the sun's rays for the first time, cs=7ec122fc9eedf367 in frame 512: table 1 place 3 has one of 5091 instances at 0x36bc84400, built in frame 512, 0 frames before; \
             table 1 place 1 has one of 1076 instances at 0x36c5f0400, built in frame 498, 14 frames before"
        );
        assert_eq!(suns.given(0, 513, (4, 0), EMPTY, &places), None, "said once");
        // Another of the three has a first time of its own.
        assert!(suns.given(2, 600, (4, 0), EMPTY, &places).is_some_and(|said| said.contains("cs=ffd9788ba9fec033 in frame 600")));
    }

    #[test]
    fn the_report_has_the_last_dispatch_of_each() {
        let suns = suns();
        assert_eq!(suns.told(5, &[]), "nothing");
        suns.given(0, 512, (4, 0), EMPTY, &[(1, 3, NEAR), (1, 1, FAR)]);
        suns.given(1, 520, (4, 0), EMPTY, &[(1, 3, FAR)]);
        top(&suns, NEAR, 530, 5, 77);
        suns.given(0, 531, (5, 0), EMPTY, &[(1, 3, NEAR)]);
        suns.went(0, [3]);
        suns.went(0, [4, 5]);
        assert_eq!(
            suns.told(534, &[]),
            "cs=7ec122fc9eedf367, given 2 times in all: in a list without marks, frame 531, 3 frames before this: table 1 place 3 has one of 77 instances at 0x36bc84400, \
             built in frame 530, 1 frames before, taking 0xff00 of its 0x10000 bytes, waited for, in the same submission, untouched since | \
             cs=693d1d787d4a22eb, given 1 times in all: in a list without marks, frame 520, 14 frames before this: table 1 place 3 has one of 1076 instances at 0x36c5f0400, built in frame 498, 22 frames before, the first there, \
             taking 0xff00 of its 0x10000 bytes, waited for, in an earlier submission, untouched since"
        );
    }

    /// One that is not built, or that the engine does not name, is the empty one of ours by then. And one that is there though nobody here knows its build is no empty one.
    #[test]
    fn the_empty_one_and_one_of_unknown_age_are_told_apart() {
        let said = suns().given(0, 7, (4, 0), EMPTY, &[(1, 3, EMPTY), (1, 1, 0x5000)]).expect("told of");
        assert!(said.ends_with("table 1 place 3 has the empty one of ours; table 1 place 1 has one at 0x5000 whose build is not in mind"), "{said}");
    }

    #[test]
    fn what_is_kept_in_mind_has_an_end() {
        let suns = Suns::default();
        top(&suns, NEAR, 1, 1, 10);
        top(&suns, FAR, 2, 1, 20);
        // (Built again it counts as the newest.)
        top(&suns, NEAR, 3, 1, 30);
        (0..MOST as u64 - 1).for_each(|n| suns.built(0x1_0000 + 0x100 * n, [0x100, 0x100], 4, 1, Some(1)));
        let said = suns.given(0, 5, (1, 0), EMPTY, &[(1, 3, NEAR), (1, 1, FAR)]).expect("told of");
        assert!(said.contains("one of 30 instances at 0x36bc84400, built in frame 3, 2 frames before") && said.ends_with("has one at 0x36c5f0400 whose build is not in mind"), "{said}");
        assert_eq!(suns.0.lock().unwrap().built.len(), MOST);
    }

    /// What lies in the structure's own memory by then may be another thing: something is built there, a smaller copy is put there, or the engine gives it back or to another.
    #[test]
    fn what_becomes_of_the_structures_own_memory_is_told() {
        let after = |happens: &dyn Fn(&Suns)| {
            let suns = suns();
            suns.given(0, 512, (4, 0), EMPTY, &[(1, 3, NEAR)]);
            happens(&suns);
            of_the_place(&suns).rsplit_once(" card, ").expect("where its lists are").1.to_owned()
        };
        assert_eq!(after(&|_| {}), "untouched since");
        // One of geometry, or a copy, over its first byte, over its last, and over all of it. And the same dealt out.
        for (at, len) in [(NEAR - 0x100, 0x101), (NEAR + LEN - 1, 0x100), (NEAR - 0x100, 2 * LEN), (NEAR, 0x100)] {
            assert_eq!(after(&|s| other(s, at, len, 514)), "built over in frame 514", "{at:#x}");
            assert_eq!(after(&|s| s.dealt_out(at, len, 514)), "dealt out in frame 514", "{at:#x}");
        }
        // Right in front of it, and right behind it.
        for (at, len) in [(NEAR - 0x100, 0x100), (NEAR + LEN, 0x100)] {
            assert_eq!(after(&|s| other(s, at, len, 514)), "untouched since", "{at:#x}");
            assert_eq!(after(&|s| s.dealt_out(at, len, 514)), "untouched since", "{at:#x}");
        }
        // Another one of instances over its middle; itself, built anew; given back; all of it.
        assert_eq!(after(&|s| top(s, NEAR + 0x100, 515, 9, 3)), "built over in frame 515");
        assert_eq!(after(&|s| top(s, NEAR, 513, 9, 5000)), "built anew in frame 513 (which had not gone to the card)");
        assert_eq!(after(&|s| s.given_back(NEAR, 516)), "given back in frame 516");
        assert_eq!(after(&|s| s.given_back(NEAR + 0x100, 516)), "untouched since", "another's address");
        assert_eq!(
            after(&|s| {
                s.given_back(NEAR, 516);
                s.dealt_out(NEAR, 0x200, 516);
                other(s, NEAR - 0x100, 0x200, 517);
                other(s, NEAR - 0x100, 0x200, 518);
            }),
            "given back in frame 516, dealt out in frame 516, built over in frame 518"
        );
    }

    /// It may have been built over before the dispatch, too: then the program was given something that is not that structure any more.
    #[test]
    fn one_that_was_built_over_before_the_dispatch_is_told_of_at_once() {
        let suns = suns();
        other(&suns, NEAR + 0x100, 0x100, 513);
        let said = suns.given(0, 514, (4, 0), EMPTY, &[(1, 3, NEAR)]).expect("told of");
        assert!(said.ends_with("built in frame 512, 2 frames before, built over in frame 513"), "{said}");
        assert!(of_the_place(&suns).ends_with(", built over in frame 513"));
        // Built anew it is a structure again.
        top(&suns, NEAR, 515, 4, 8);
        suns.given(0, 515, (4, 0), EMPTY, &[(1, 3, NEAR)]);
        assert!(of_the_place(&suns).ends_with(", untouched since"), "{}", of_the_place(&suns));
    }

    #[test]
    fn when_the_build_and_the_dispatch_went_to_the_card_is_told() {
        let after = |happens: &dyn Fn(&Suns)| {
            let suns = suns();
            suns.given(0, 512, (7, 0), EMPTY, &[(1, 3, NEAR)]);
            happens(&suns);
            of_the_place(&suns).split_once("waited for, ").expect("a wait").1.to_owned()
        };
        let is = |how: &str| format!("{how}, untouched since");
        assert_eq!(after(&|_| {}), is("neither had gone to the card"));
        assert_eq!(after(&|s| s.went(0, [7])), is("its BUILD HAD NOT GONE to the card"));
        assert_eq!(after(&|s| s.went(0, [4])), is("the dispatch had not gone to the card"));
        assert_eq!(after(&|s| s.went(0, [1, 4, 7])), is("in the same submission"));
        assert_eq!(after(&|s| s.went(0, [7, 1, 4])), is("in the same submission, its build BEHIND the dispatch"));
        let apart = |first: (usize, usize), then: (usize, usize)| {
            after(&|s| {
                s.went(first.0, [first.1]);
                s.went(then.0, [then.1]);
                // (The number of a list is another list's later on.)
                s.went(0, [4, 7]);
            })
        };
        assert_eq!(apart((0, 4), (0, 7)), is("in an earlier submission"));
        assert_eq!(apart((0, 7), (0, 4)), is("in a LATER submission"));
        assert_eq!(apart((1, 4), (0, 7)), is("in an earlier submission on another queue"));
        assert_eq!(apart((0, 7), (1, 4)), is("in a LATER submission on another queue"));
    }

    /// A list that is thrown away never runs, and its number is another's: what stood in the first one did not go with the second.
    #[test]
    fn what_stood_in_a_list_that_never_ran_has_not_gone_with_the_next_of_its_number() {
        let suns = suns();
        suns.given(0, 512, (7, 0), EMPTY, &[(1, 3, NEAR)]);
        suns.begins(4);
        suns.went(0, [4, 7]);
        assert!(of_the_place(&suns).contains("its BUILD HAD NOT GONE to the card"), "{}", of_the_place(&suns));
        // (What went stays where it went, whoever has the number then.)
        top(&suns, NEAR, 513, 4, 5091);
        suns.given(0, 513, (7, 0), EMPTY, &[(1, 3, NEAR)]);
        suns.went(0, [4, 7]);
        suns.begins(4);
        suns.begins(7);
        assert!(of_the_place(&suns).contains("in the same submission, "), "{}", of_the_place(&suns));
    }

    /// The wait behind a batch of builds stands at its end: whoever does not get so far leaves none.
    #[test]
    fn a_build_without_a_wait_behind_it_is_told_of() {
        let suns = suns();
        suns.built(NEAR, [LEN, LEN], 513, 4, Some(5091));
        suns.given(0, 513, (4, 0), EMPTY, &[(1, 3, NEAR)]);
        assert!(of_the_place(&suns).contains("bytes, NO WAIT BEHIND IT, "), "{}", of_the_place(&suns));
        // The wait behind the next build there is not this one's.
        top(&suns, NEAR, 514, 4, 5091);
        assert!(of_the_place(&suns).contains("bytes, NO WAIT BEHIND IT, "), "{}", of_the_place(&suns));
        // (And one that comes behind the dispatch is no less told of.)
        suns.built(NEAR, [LEN, LEN], 515, 4, Some(5091));
        suns.given(0, 515, (4, 0), EMPTY, &[(1, 3, NEAR)]);
        suns.waited(NEAR);
        assert!(of_the_place(&suns).contains("bytes, waited for, "), "{}", of_the_place(&suns));
    }

    /// Where the rays went in front of the build the card read what was there before: a whole structure, or what was left of anything.
    #[test]
    fn whether_a_whole_structure_was_there_before_the_build_is_told() {
        let after = |happens: &dyn Fn(&Suns)| {
            let suns = suns();
            happens(&suns);
            top(&suns, NEAR, 513, 4, 5091);
            suns.given(0, 513, (4, 0), EMPTY, &[(1, 3, NEAR)]);
            of_the_place(&suns).contains("0 frames before, the first there, taking")
        };
        assert!(!after(&|_| {}), "built there in the frame before");
        // What was there is gone, or may be: given back, dealt out, built over.
        assert!(after(&|s| s.given_back(NEAR, 512)));
        assert!(after(&|s| s.dealt_out(NEAR, 0x100, 512)));
        assert!(after(&|s| other(s, NEAR + 0x100, 0x100, 512)));
        // The list of the build before was thrown away: it never was there.
        assert!(after(&|s| s.begins(4)));
        // Built twice since: there is a whole one again.
        assert!(!after(&|s| {
            s.given_back(NEAR, 512);
            top(s, NEAR, 512, 4, 5091);
        }));
    }

    /// The card is some frames behind what is recorded. So the last frames are kept, and the one whose list the card stood in comes first.
    #[test]
    fn what_was_given_to_the_list_the_card_stood_in_comes_first() {
        let suns = suns();
        for frame in 512..520 {
            top(&suns, NEAR, frame, 4, frame as u32);
            suns.given(0, frame, (4, 48_000 + frame as u32), EMPTY, &[(1, 3, NEAR)]);
            suns.went(0, [4]);
            suns.begins(4);
        }
        let told = |stood: &[u32]| {
            let said = suns.told(520, stood);
            let (head, all) = said.split_once("given 8 times in all: ").expect("how often");
            assert!(head.ends_with("cs=7ec122fc9eedf367, "), "{head}");
            all.split("; in list ").map(|one| one.trim_start_matches("in list ").split(" before this").next().unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(told(&[]), ["48519, frame 519, 1 frames", "48518, frame 518, 2 frames", "48517, frame 517, 3 frames", "48516, frame 516, 4 frames"], "four frames, the newest first");
        assert_eq!(
            told(&[7, 48_517]),
            ["48517, WHICH THE CARD HAD BEGUN AND NOT FINISHED, frame 517, 3 frames", "48519, frame 519, 1 frames", "48518, frame 518, 2 frames", "48516, frame 516, 4 frames"]
        );
        // Each with the structure it was given, and not the newest one's.
        assert!(suns.told(520, &[48_517]).contains("3 frames before this: table 1 place 3 has one of 517 instances at 0x36bc84400, built in frame 517, "));
        // A list without marks has no number.
        suns.given(1, 519, (5, 0), EMPTY, &[(1, 3, NEAR)]);
        assert!(suns.told(520, &[48_517]).contains("cs=693d1d787d4a22eb, given 1 times in all: in a list without marks, frame 519, "), "{}", suns.told(520, &[48_517]));
    }

    /// One that runs more than once in a frame has as many frames told of, until there are too many.
    #[test]
    fn what_is_kept_of_the_last_frames_has_an_end() {
        let suns = suns();
        let kept = |suns: &Suns| suns.told(700, &[]).split(", frame ").skip(1).map(|one| one.split(',').next().unwrap().parse().unwrap()).collect::<Vec<u64>>();
        (600..610).for_each(|frame| (0..2).for_each(|n| _ = suns.given(0, frame, (4, 2 * frame as u32 + n), EMPTY, &[(1, 3, NEAR)])));
        assert_eq!(kept(&suns), [609, 609, 608, 608, 607, 607, 606, 606]);
        (0..5).for_each(|n| _ = suns.given(0, 610, (4, n), EMPTY, &[(1, 3, NEAR)]));
        assert_eq!(kept(&suns), [610, 610, 610, 610, 610, 609, 609, 608], "eight at the most");
        // One that did not run for a while: the last is kept, however old.
        suns.given(0, 700, (4, 1), EMPTY, &[(1, 3, NEAR)]);
        assert_eq!(kept(&suns), [700]);
    }

    /// Lists are recorded beside each other: the next build there may go to the card in front of the rays, and then they went through that one.
    #[test]
    fn a_build_anew_says_whether_it_went_in_front_of_the_rays() {
        let suns = suns();
        suns.given(0, 513, (7, 0), EMPTY, &[(1, 3, NEAR)]);
        top(&suns, NEAR, 513, 5, 5091);
        suns.went(0, [4]);
        suns.went(0, [5]);
        suns.went(0, [7]);
        assert!(of_the_place(&suns).ends_with(", in an earlier submission, built anew in frame 513 (in front of the rays)"), "{}", of_the_place(&suns));
        // The next ones say nothing of that: the first of them is the one that may.
        top(&suns, NEAR, 514, 5, 5091);
        suns.went(0, [5]);
        assert!(of_the_place(&suns).ends_with(", built anew in frame 513 (in front of the rays)"), "{}", of_the_place(&suns));
        // Behind them: in a later call, later in theirs, or in their own list, where it was recorded behind them. None of the words that say it of the structure they were given: who
        // searches reports for those finds no build anew.
        for (anew, lists) in [(5, vec![vec![4, 7], vec![5]]), (5, vec![vec![4, 7, 5]]), (7, vec![vec![4, 7]])] {
            let suns = self::suns();
            suns.given(0, 513, (7, 0), EMPTY, &[(1, 3, NEAR)]);
            top(&suns, NEAR, 513, anew, 5091);
            lists.iter().for_each(|call| suns.went(0, call.iter().copied()));
            assert!(of_the_place(&suns).ends_with(", waited for, in the same submission, built anew in frame 513 (behind the rays)"), "{lists:?}: {}", of_the_place(&suns));
        }
        // In front of them in one call, and the rays not there yet.
        let suns = self::suns();
        suns.given(0, 513, (7, 0), EMPTY, &[(1, 3, NEAR)]);
        top(&suns, NEAR, 513, 5, 5091);
        suns.went(0, [4, 5]);
        assert!(of_the_place(&suns).ends_with(", built anew in frame 513 (in front of the rays)"), "{}", of_the_place(&suns));
        // On another queue the order of the calls says nothing of what runs beside what.
        for (first, then) in [((0, 7), (1, 5)), ((1, 5), (0, 7))] {
            let suns = self::suns();
            suns.given(0, 513, (7, 0), EMPTY, &[(1, 3, NEAR)]);
            top(&suns, NEAR, 513, 5, 5091);
            [(0, 4), first, then].into_iter().for_each(|(queue, list)| suns.went(queue, [list]));
            assert!(of_the_place(&suns).ends_with(", built anew in frame 513 (on another queue, its order with the rays is not known)"), "{first:?}: {}", of_the_place(&suns));
        }
        // One whose list was thrown away is none, and the next one counts.
        let suns = self::suns();
        suns.given(0, 513, (7, 0), EMPTY, &[(1, 3, NEAR)]);
        top(&suns, NEAR, 513, 5, 5091);
        suns.begins(5);
        assert!(of_the_place(&suns).ends_with(", untouched since"), "{}", of_the_place(&suns));
        top(&suns, NEAR, 514, 5, 5091);
        suns.went(0, [4, 5, 7]);
        assert!(of_the_place(&suns).ends_with(", built anew in frame 514 (in front of the rays)"), "{}", of_the_place(&suns));
    }

    /// The thread that stands may be the one that has the books.
    #[test]
    fn the_report_does_not_wait_for_who_has_the_books() {
        let suns = suns();
        let held = suns.0.lock().unwrap();
        assert_eq!(suns.told(600, &[]), "not known, for another thread has the books");
        drop(held);
    }

    /// The launcher takes the middle out of a line with more than 24,000 letters. So each program has a line of its own, and the longest is far from that: eight dispatches, two
    /// structures each, with all that can become of one, and numbers as long as they get.
    #[test]
    fn no_line_of_the_report_gets_too_long() {
        const HIGH: u64 = 0xffff_fff1_0000_0000;
        let (suns, late) = (Suns::default(), 9_999_999_990);
        for sun in 0..3 {
            for n in 0..2 * KEPT as u64 {
                let places = [HIGH, HIGH + LEN].map(|at| {
                    suns.built(at, [0xffff_ffff; 2], late + n / 2, 4, Some(u32::MAX));
                    (255, u32::MAX, at)
                });
                suns.given(sun, late + n / 2, (7, u32::MAX), EMPTY, &places);
                suns.given_back(HIGH, late);
                suns.dealt_out(HIGH, 2 * LEN, late);
                other(&suns, HIGH, 2 * LEN, late);
            }
        }
        suns.went(0, [7]);
        suns.went(1, [4]);
        let lines = suns.report(u64::MAX, &[u32::MAX]);
        let longest = lines.iter().map(String::len).max().unwrap();
        println!("the longest line: {longest} letters");
        assert!(lines.len() == 3 && lines[0].matches("WHICH THE CARD HAD").count() == KEPT && lines[0].matches(" instances at ").count() == 2 * KEPT, "{}", lines[0]);
        assert!((6_500..8_000).contains(&longest), "{longest}");
    }

    /// In the log of a lost card, beside the other lines that can be long, and once.
    #[test]
    fn the_report_on_a_lost_card_has_these_lines() {
        let crash = include_str!("crash.rs");
        let behind = crash.split("super::stood::which().iter()").nth(1).expect("the lines of their own");
        let lines = "super::suns_rays::suns().report(super::first_drawn::frames(), &super::stood::unfinished()).iter()";
        assert!(behind.split("let known = known(device);").next().is_some_and(|there| there.contains(lines)) && crash.matches(lines).count() == 1);
    }

    /// What a dispatch of any other program pays for this, and a build of geometry with all the book has in mind.
    #[test]
    #[ignore = "a measurement"]
    fn what_asking_which_program_it_is_costs() {
        // (The fastest of many short rounds: whatever else this PC does makes a round longer, never shorter.)
        let fastest = |what: &str, times: u64, f: &dyn Fn(u64)| {
            let round = |_| {
                let began = std::time::Instant::now();
                (0..times).for_each(f);
                began.elapsed().as_nanos() as f64 / times as f64
            };
            println!("  {what}: {:.2} ns each", (0..2000).map(round).fold(f64::MAX, f64::min));
        };
        let asks = |compute: Option<u64>| move |_| assert!(which(std::hint::black_box(compute)).is_none());
        fastest("another compute program", 10_000, &asks(Some(0xe8c9_6235_8d86_2e3f)));
        fastest("a draw", 10_000, &asks(None));
        let suns = Suns::default();
        // (As a game has it: five structures, and one of the three programs in each frame.)
        (1..=5).for_each(|n| top(&suns, 0x10_0000 * n, 20, 1, 1));
        (20..24).for_each(|frame| _ = suns.given(0, frame, (1, 1), EMPTY, &[(1, 3, 0x10_0000), (1, 1, 0x20_0000)]));
        fastest("a build of geometry", 1000, &|n| other(&suns, std::hint::black_box(0x5000_0000 + n), 0x100, 24));
        fastest("memory dealt out", 1000, &|n| suns.dealt_out(std::hint::black_box(0x5000_0000 + n), 0x100, 24));
        fastest("a list begun", 1000, &|n| suns.begins(std::hint::black_box(100 + n as usize)));
        fastest("four lists that go in one call", 1000, &|n| suns.went(0, std::hint::black_box(100 + n as usize)..104 + n as usize));
    }
}
