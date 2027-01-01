//! Whether instances name structures that are not built yet when their list goes to the card: counted for the report on a lost card and for the log, and
//! nothing else is changed by it. (Only with the crash record, `LEONIDA_NATIVE_D3D12_DRED=1`, where every instance is read already.)
//!
//! Where the processor keeps the list of places ([`super::rays`]) it enters a structure as it records the build. So an instance of one passes as good from then
//! on, whether the card has built it or not. On one queue lists run in the order they go: what was built in one that went before is there. It is not if two
//! lists are recorded on two threads and the instances' goes first, or if the two go to two queues and neither waits for the other.
//!
//! What this cannot see: what the card does with the order it is given, and whether an address means the structure of geometry that begins there now or one
//! that began there before. One that was built before and is built again where it is counts as there, and so does a smaller copy, whatever became of what it
//! was made from. Where two queues write the same word, whoever waits for it is taken to go on behind the first of them that wrote enough; so it is too if
//! a word fell and the card still had what it said before, or if one queue waits for another that waited for somebody unseen (the log counts both beside its
//! waits), and if memory said enough as the word was first written: that lets a queue go on ahead of that write. And of a word only the last [`VALUES`] writes
//! are known.
//!
//! An instance is written down as its list is prepared. If that structure of instances is left out in the end, for want of room, it is counted all the same.
//!
//! What was built on another queue without a wait may be there all the same: the card can be through with it before the instances' list begins, and nobody
//! knows when that is. Such an instance is one nothing keeps from coming too early, not one that did.
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::crash;
use super::submit::{QUEUES, lock};

/// For so long every frame is looked at once the world is drawn; from then on one in so many.
const EVERY_FRAME: Duration = Duration::from_secs(10);
/// (Odd: what is built every other frame has its turn as well.)
const ONE_IN: u64 = 31;
/// The log has a line when that time is over, and then as often as this.
const SAID: Duration = Duration::from_secs(60);
/// So many of the last values of a word are kept.
const VALUES: usize = 64;

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Book) -> T) -> Option<T> {
    crash::asked().then(|| f(lock(&BOOK).get_or_insert_default()))
}

/// How long the world has been drawn, if it has.
fn up() -> Option<Duration> {
    static SINCE: OnceLock<Instant> = OnceLock::new();
    super::frames::world_drawn().then(|| SINCE.get_or_init(Instant::now).elapsed())
}

/// Whether the instances of this frame are looked at.
fn looks(frame: u64, up: Option<Duration>) -> bool {
    up.is_none_or(|up| up < EVERY_FRAME) || frame.is_multiple_of(ONE_IN)
}

/// Our list `number` is begun: nothing is in it, whatever was in the one of that number that never went.
pub(super) fn begins(number: usize) {
    with(|b| b.begins(number));
}

/// Our list `number` builds a structure of geometry at `address`. `first`: nothing was built there since its memory was dealt out.
pub(super) fn builds(number: usize, address: u64, first: bool) {
    with(|b| b.builds(number, address, first));
}

/// Our list `number` builds a structure whose instances name these addresses. `others`: those of them where no such structure lies any more.
/// `left`: so many more instances name nothing of ours, or could not be read.
pub(super) fn names(number: usize, frame: u64, names: Vec<u64>, others: &[u64], left: u64) {
    if crash::asked() && looks(frame, up()) {
        with(|b| b.names(number, frame, names, others, left));
    }
}

/// These lists of ours go to a queue, in this order. `done`: how far each queue has come in its signals; `there`: whether a word says so much by now.
pub(super) fn went(queue: usize, numbers: impl Iterator<Item = usize>, done: impl FnOnce() -> [u64; QUEUES], there: impl Fn(u64, u64) -> bool) {
    let line = with(|b| {
        if !b.goes(queue, numbers, done(), there) {
            return None;
        }
        let now = Instant::now();
        let due = up().is_some_and(|up| up >= EVERY_FRAME) && b.said.is_none_or(|said| now - said >= SAID);
        due.then(|| {
            b.said = Some(now);
            b.seen.to_string()
        })
    });
    if let Some(Some(line)) = line {
        tracing::info!("PC renderer: {line}");
    }
}

/// A queue signals `n` behind all that went to it.
pub(super) fn ends(queue: usize, n: u64) {
    with(|b| b.ends(queue, n));
}

/// A queue is about to write a word, behind all that went to it. `there`: whether the word says so much already.
pub(super) fn writes(queue: usize, address: u64, value: u64, there: impl Fn(u64) -> bool) {
    with(|b| {
        let over = b.over(queue);
        b.written(address, value, over, Some(queue), there);
    });
}

/// The processor wrote a word: it knows no more than what the card is through with.
pub(super) fn told(address: u64, value: u64, done: impl FnOnce() -> [u64; QUEUES], there: impl Fn(u64) -> bool) {
    with(|b| {
        b.come(done());
        let lists = std::array::from_fn(|i| b.queues[i].through);
        b.written(address, value, Over { lists, ..Over::default() }, None, there);
    });
}

/// A queue waits for a word. `there`: it says so already.
pub(super) fn waits(queue: usize, address: u64, value: u64, there: bool) {
    with(|b| b.waits(queue, address, value, there));
}

/// For the report on a lost card. (Nobody is waited for: whoever holds the books may be the one that stands.)
pub(super) fn report() -> String {
    if !crash::asked() {
        return String::new();
    }
    match super::stood::soon(&BOOK) {
        Some(book) => format!("; {}", book.as_ref().map(|b| b.seen).unwrap_or_default()),
        None => "; whether instances named structures that were not built yet is not known, for another thread has the books".into(),
    }
}

/// What a list does, in its order.
enum Did {
    /// The build's number, by which a later one at the same address is told from it.
    Builds { address: u64, build: u64 },
    Names { frame: u64, names: Vec<u64>, others: u64, left: u64 },
}

/// The structure at an address: its first build, and which of the lists that went to each queue was the first that builds it. (0: none.)
#[derive(Default)]
struct There {
    first: u64,
    went: [u64; QUEUES],
}

/// What is over once a word has its value: so many of each queue's lists, so many that may be ([`Line::maybe`]), and what these words stand for, which the
/// queue that wrote it waited for itself, and which nobody had written by then.
#[derive(Clone, Default)]
struct Over {
    lists: [u64; QUEUES],
    maybe: [u64; QUEUES],
    waits: Vec<(u64, u64)>,
}

#[derive(Default)]
struct Line {
    /// So many lists went there, and the card is through with so many.
    went: u64,
    through: u64,
    /// Its signals the card has not come to, and how many lists went before each.
    ends: VecDeque<(u64, u64)>,
    /// So many of each other queue's lists are over before what goes to this one now.
    behind: [u64; QUEUES],
    /// And so many may be: it waited for a word, and nobody was seen to write it.
    maybe: [u64; QUEUES],
    /// Words it waits for that nobody has written yet, by address: until they say this, and how many lists had gone to it by then.
    waits: HashMap<u64, (u64, u64)>,
}

#[derive(Default)]
struct Book {
    open: HashMap<usize, Vec<Did>>,
    built: HashMap<u64, There>,
    builds: u64,
    queues: [Line; QUEUES],
    /// The last values of each word, and what is over once it has them.
    words: HashMap<u64, VecDeque<(u64, Over)>>,
    seen: Seen,
    said: Option<Instant>,
}

/// What was counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Seen {
    /// Structures of instances, the instances in them that name a place of ours, and all others.
    tops: u64,
    looked: u64,
    left: u64,
    /// Instances of a structure whose build had not gone; whose build had gone to another queue that nothing is waited for on; and either of them where there
    /// is a wait for a word nobody was seen to write yet, so that nobody here knows.
    unsent: u64,
    apart: u64,
    unsure: u64,
    /// Of one nobody built (they get one of ours with nothing in it instead, `instances` of `rays.hlsl`, and do no harm), and of one that was built and is given
    /// back, whether or not something else lies there by now.
    never: u64,
    others: u64,
    /// The last frame with one of the first two; and the last that was looked at.
    last: Option<u64>,
    frame: u64,
}

impl std::fmt::Display for Seen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Seen { tops, looked, left, unsent, apart, unsure, never, others, last, frame } = self;
        let every = EVERY_FRAME.as_secs();
        write!(f, "{looked} instances looked at in {tops} structures up to frame {frame} (each frame for {every} seconds, then one in {ONE_IN}): ")?;
        write!(f, "{unsent} named a structure whose build had not gone as their list went, {apart} one whose build had gone to another queue with no wait for it")?;
        if let Some(last) = last {
            write!(f, " (it may have been through; the last of both in frame {last})")?;
        }
        write!(f, ", {unsure} are not known for a wait for a word nobody was seen to write; ")?;
        write!(f, "{never} named one nobody built (no harm: they get an empty one of ours instead), {others} one that was given back; ")?;
        write!(f, "{left} more name nothing of ours")
    }
}

impl Book {
    fn begins(&mut self, number: usize) {
        self.open.remove(&number);
    }

    fn builds(&mut self, number: usize, address: u64, first: bool) {
        self.builds += 1;
        let build = self.builds;
        let there = self.built.entry(address).or_default();
        if first {
            *there = There { first: build, ..There::default() };
        }
        self.open.entry(number).or_default().push(Did::Builds { address, build });
    }

    fn names(&mut self, number: usize, frame: u64, names: Vec<u64>, others: &[u64], left: u64) {
        let others = others.iter().filter(|at| self.built.contains_key(at)).count() as u64;
        self.open.entry(number).or_default().push(Did::Names { frame, names, others, left });
    }

    /// These lists go to a queue. Whether they were looked at: of a card that is gone every fence says that all is done, which it is not.
    fn goes(&mut self, queue: usize, numbers: impl Iterator<Item = usize>, done: [u64; QUEUES], there: impl Fn(u64, u64) -> bool) -> bool {
        if done.contains(&u64::MAX) {
            return false;
        }
        self.come(done);
        // (What it waited for is behind it if the word says so, or if something that went after it is over: the word may have fallen since.)
        let q = &mut self.queues[queue];
        let (open, through) = (q.waits.len(), q.through);
        q.waits.retain(|&address, &mut (value, went)| through <= went && !there(address, value));
        if q.waits.len() < open {
            self.passes(queue);
        }
        numbers.for_each(|number| self.went(queue, number));
        true
    }

    fn ends(&mut self, queue: usize, n: u64) {
        let q = &mut self.queues[queue];
        q.ends.push_back((n, q.went));
    }

    fn went(&mut self, queue: usize, number: usize) {
        self.queues[queue].went += 1;
        let now = self.queues[queue].went;
        for did in self.open.remove(&number).unwrap_or_default() {
            match did {
                Did::Builds { address, build } => {
                    if let Some(there) = self.built.get_mut(&address).filter(|there| build >= there.first && there.went[queue] == 0) {
                        there.went[queue] = now;
                    }
                }
                Did::Names { frame, names, others, left } => {
                    self.seen.others += others;
                    self.seen.left += left;
                    self.look(queue, frame, &names);
                }
            }
        }
    }

    fn look(&mut self, queue: usize, frame: u64, names: &[u64]) {
        let (q, seen) = (&self.queues[queue], &mut self.seen);
        (seen.tops, seen.looked, seen.frame) = (seen.tops + 1, seen.looked + names.len() as u64, frame);
        for name in names {
            let Some(there) = self.built.get(name) else {
                seen.never += 1;
                continue;
            };
            let went = || there.went.iter().copied().enumerate().filter(|(_, n)| *n != 0);
            if went().any(|(other, n)| other == queue || n <= self.queues[other].through || n <= q.behind[other]) {
                continue;
            }
            if !q.waits.is_empty() || went().any(|(other, n)| n <= q.maybe[other]) {
                seen.unsure += 1;
                continue;
            } else if went().next().is_none() {
                seen.unsent += 1;
            } else {
                seen.apart += 1;
            }
            seen.last = Some(frame);
        }
    }

    /// The card has come to these signals. (Of a card that is gone every fence says that all is done, which it is not.)
    fn come(&mut self, done: [u64; QUEUES]) {
        for (q, done) in self.queues.iter_mut().zip(done).filter(|(_, done)| *done != u64::MAX) {
            while let Some(&(_, went)) = q.ends.front().filter(|(n, _)| *n <= done) {
                q.through = went;
                q.ends.pop_front();
            }
        }
    }

    /// What is over once a queue has done all that went to it.
    fn over(&self, queue: usize) -> Over {
        let q = &self.queues[queue];
        let mut lists = q.behind;
        lists[queue] = q.went;
        Over { lists, maybe: q.maybe, waits: q.waits.iter().map(|(&address, &(value, _))| (address, value)).collect() }
    }

    /// A word is about to be written: `over` is over by then. `by`: the queue that writes it. `there`: whether it says so much already.
    fn written(&mut self, address: u64, value: u64, over: Over, by: Option<usize>, there: impl Fn(u64) -> bool) {
        // (A word that falls begins anew: what it said before is no answer to who waits from now on.)
        if self.words.get(&address).is_some_and(|values| values.back().is_some_and(|(last, _)| *last > value)) {
            self.falls(address);
        }
        let values = self.words.entry(address).or_default();
        if values.len() == VALUES {
            values.pop_front();
        }
        values.push_back((value, over.clone()));
        // (A queue that waits for a word cannot write it before it goes on.)
        for queue in (0..QUEUES).filter(|&queue| Some(queue) != by) {
            let Some(&(wanted, _)) = self.queues[queue].waits.get(&address).filter(|(wanted, _)| *wanted <= value) else { continue };
            self.queues[queue].waits.remove(&address);
            // (If it says so already it was somebody unseen who let it go on.)
            if there(wanted) { self.passes(queue) } else { self.knows(queue, over.clone()) }
        }
    }

    fn waits(&mut self, queue: usize, address: u64, value: u64, there: bool) {
        match self.said(address, value) {
            Some(over) => self.knows(queue, over),
            None if there => self.passes(queue),
            None => self.queues[queue].stands(address, value),
        }
    }

    /// What is over once a word has come to this value, as far as somebody was seen to write it: the first write that is enough lets go on who waits.
    fn said(&self, address: u64, value: u64) -> Option<Over> {
        first(self.words.get(&address)?, value).cloned()
    }

    /// A word begins anew. Who waited for what it said before, and wrote another word since, has what was over by then.
    fn falls(&mut self, address: u64) {
        let Some(before) = self.words.remove(&address) else { return };
        for (_, over) in self.words.values_mut().flatten() {
            let (its, others): (Vec<_>, Vec<_>) = std::mem::take(&mut over.waits).into_iter().partition(|(at, _)| *at == address);
            over.waits = others;
            for (_, value) in its {
                match first(&before, value) {
                    Some(more) => {
                        most(&mut over.lists, &more.lists);
                        most(&mut over.maybe, &more.maybe);
                        over.waits.extend(more.waits.iter().filter(|(at, _)| *at != address));
                    }
                    None => over.waits.push((address, value)),
                }
            }
        }
    }

    /// A queue goes on behind all of this. What the one before it waited for it waits for too; some of that was written since.
    fn knows(&mut self, queue: usize, over: Over) {
        let (mut left, mut met) = (vec![over], Vec::new());
        while let Some(over) = left.pop() {
            let q = &mut self.queues[queue];
            most(&mut q.behind, &over.lists);
            most(&mut q.maybe, &over.maybe);
            for (address, value) in over.waits {
                if met.contains(&(address, value)) {
                    continue;
                }
                met.push((address, value));
                match self.said(address, value) {
                    Some(more) => left.push(more),
                    None => self.queues[queue].stands(address, value),
                }
            }
        }
    }

    /// A queue comes past a word that nobody was seen to write: all that went by now may be over for it.
    fn passes(&mut self, queue: usize) {
        self.queues[queue].maybe = std::array::from_fn(|i| self.queues[i].went);
    }
}

impl Line {
    fn stands(&mut self, address: u64, value: u64) {
        let (wanted, went) = self.waits.entry(address).or_default();
        (*wanted, *went) = ((*wanted).max(value), self.went);
    }
}

/// The first write of a word that is enough.
fn first(values: &VecDeque<(u64, Over)>, value: u64) -> Option<&Over> {
    values.iter().find(|(is, _)| *is >= value).map(|(_, over)| over)
}

fn most(have: &mut [u64; QUEUES], more: &[u64; QUEUES]) {
    have.iter_mut().zip(more).for_each(|(have, more)| *have = (*have).max(*more));
}

#[cfg(test)]
#[path = "unbuilt_tests.rs"]
mod tests;
