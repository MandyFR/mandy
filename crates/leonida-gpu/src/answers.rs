//! What a thread remembers of its asks "which host copy answers for this
//! title memory" ([`crate::shadow::found`]): some answers, each good for
//! every ask of a stretch of memory, until a change told meets it.
//!
//! The table of title buffers is asked by every recording thread behind one
//! lock they share: two writes of one line of memory all of them want, and a
//! search or two of a tree of some ten thousand buffers. An answer kept costs
//! none of that. It stood before only until the table was opened for any
//! change, which the title does many times a frame while it streams; here a
//! change ends the answers it meets and no other.

/// An answer: every ask `[address, end)` with `from <= address < until` and
/// `end <= self.end` finds the same buffer, whose copy is `copy`
/// (`crate::shadow` `holding_from`, `next_above`, say why).
pub(crate) struct Answer<C> {
    pub(crate) from: u64,
    pub(crate) until: u64,
    pub(crate) end: u64,
    pub(crate) copy: C,
}

impl<C> Answer<C> {
    #[inline]
    fn answers(&self, address: u64, end: u64) -> bool {
        self.from <= address && address < self.until && end <= self.end
    }
}

/// The changes of what the table answers, as they are told
/// (`crate::descriptor::stage::changed`), in the order of a count.
pub(crate) trait Changes {
    /// The count of those of title memory. Read before [`Changes::seq`], it
    /// is of no change that the log up to `seq` lacks.
    fn memory(&self) -> u64;
    /// The count the log goes by.
    fn seq(&self) -> u64;
    /// Each change of memory with a count in `(after, upto]`; false where
    /// the log has not all of them any more, or they are too many to go
    /// through.
    fn each(&self, after: u64, upto: u64, f: impl FnMut(u64, u64)) -> bool;
}

/// The answers a thread keeps, `most` at a time.
pub(crate) struct Answers<C> {
    /// With whether each answered an ask since its place was last looked at
    /// for another.
    kept: Vec<(Answer<C>, bool)>,
    /// Where the next one goes when all places are taken.
    next: usize,
    /// The one that answered last: the next ask is most often of it too.
    last: usize,
    /// The counts of changes the answers stand by.
    seq: u64,
    memory: u64,
}

impl<C> Answers<C> {
    pub(crate) const fn new() -> Self {
        Answers {
            kept: Vec::new(),
            next: 0,
            last: 0,
            seq: 0,
            memory: 0,
        }
    }

    /// Lets go the answers a change told since met. To be called before
    /// [`Answers::find`], and before the table is asked for an answer that
    /// is kept: a change told in between then ends that one the next time.
    ///
    /// A change ends an answer where it meets `[from, end)`, which holds
    /// every ask it answers and the end of the buffer they find. The buffer
    /// that answers an ask is the first, going down from its address, that
    /// ends at or past its end: only one that holds the whole ask can take
    /// its place, and it is told with its whole range as it comes, as the
    /// buffer itself is as it goes.
    #[inline]
    pub(crate) fn catch_up(&mut self, changes: &impl Changes) {
        let memory = changes.memory();
        if memory != self.memory {
            self.go_through(memory, changes);
        }
    }

    #[cold]
    fn go_through(&mut self, memory: u64, changes: &impl Changes) {
        let seq = changes.seq();
        if !self.kept.is_empty() {
            let kept = &mut self.kept;
            let all = changes.each(self.seq, seq, |start, end| {
                kept.retain(|(k, _)| end <= k.from || k.end <= start);
            });
            if !all {
                self.kept.clear();
            }
        }
        (self.memory, self.seq) = (memory, seq);
    }

    /// The copy an answer kept gives the ask `[address, end)`.
    #[inline]
    pub(crate) fn find(&mut self, address: u64, end: u64) -> Option<&C> {
        let at = match self.kept.get(self.last) {
            Some((k, _)) if k.answers(address, end) => self.last,
            _ => self.kept.iter().position(|(k, _)| k.answers(address, end))?,
        };
        self.last = at;
        let (answer, used) = &mut self.kept[at];
        *used = true;
        Some(&answer.copy)
    }

    /// Forgets the answer [`Answers::find`] gave last: its copy is gone.
    pub(crate) fn forget_last(&mut self) {
        if self.last < self.kept.len() {
            self.kept.swap_remove(self.last);
        }
    }

    /// Keeps `answer`; with `most` kept, in the place of the oldest that
    /// answered nothing since it was last passed over.
    pub(crate) fn keep(&mut self, answer: Answer<C>, most: usize) {
        if self.kept.len() < most {
            self.last = self.kept.len();
            self.kept.push((answer, false));
            return;
        }
        // (Twice round at most: the first time takes the marks away.)
        loop {
            self.next = (self.next + 1) % self.kept.len();
            let (_, used) = &mut self.kept[self.next];
            if !std::mem::take(used) {
                break;
            }
        }
        self.kept[self.next] = (answer, false);
        self.last = self.next;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.kept.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    struct Random(u64);

    impl Random {
        fn below(&mut self, most: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) % most
        }
    }

    /// The table of title buffers and its log: by (start, resource) the end
    /// and the copy.
    #[derive(Default)]
    struct Table {
        map: BTreeMap<(u64, usize), (u64, u32)>,
        told: RefCell<Vec<(u64, u64)>>,
        /// How many of the last changes the log still has.
        long: usize,
        copies: u32,
    }

    impl Changes for Table {
        fn memory(&self) -> u64 {
            self.told.borrow().len() as u64
        }
        fn seq(&self) -> u64 {
            self.told.borrow().len() as u64
        }
        fn each(&self, after: u64, upto: u64, mut f: impl FnMut(u64, u64)) -> bool {
            let told = self.told.borrow();
            if (after as usize) + self.long < told.len() {
                return false;
            }
            told[after as usize..upto as usize].iter().for_each(|&(start, end)| f(start, end));
            true
        }
    }

    impl Table {
        fn come(&mut self, start: u64, resource: usize, end: u64) {
            self.copies += 1;
            let old = self.map.insert((start, resource), (end, self.copies));
            let end = old.map_or(end, |(old, _)| old.max(end));
            self.told.borrow_mut().push((start, end));
        }
        fn go(&mut self, key: (u64, usize)) {
            let (end, _) = self.map.remove(&key).expect("there");
            self.told.borrow_mut().push((key.0, end));
        }
        /// As `crate::shadow` `holding_from` and `next_above` find it.
        fn ask(&self, address: u64, end: u64) -> Option<Answer<u32>> {
            let (mut from, mut passed) = (None, 0);
            for (k, &(e, copy)) in self.map.range(..=(address, usize::MAX)).rev() {
                let from = *from.get_or_insert(k.0);
                if e >= end {
                    let until = self
                        .map
                        .range((std::ops::Bound::Excluded((address, usize::MAX)), std::ops::Bound::Unbounded))
                        .next()
                        .map_or(u64::MAX, |(k, _)| k.0);
                    return Some(Answer { from: u64::max(from, passed), until, end: e, copy });
                }
                passed = passed.max(e);
            }
            None
        }
    }

    /// Buffers that come, go and take one another's place, over and inside
    /// one another, asked for by a thread that keeps its answers: each is
    /// what the table gives at that moment.
    #[test]
    fn an_answer_kept_is_what_the_table_gives() {
        for (seed, long, most) in [(1u64, usize::MAX, 16), (2, 3, 16), (3, usize::MAX, 4), (4, 40, 1), (5, usize::MAX, 16)] {
            let mut random = Random(0x9e37_79b9 * seed);
            let mut table = Table { long, ..Default::default() };
            if long == usize::MAX {
                table.long = 1 << 40;
            }
            let mut answers = Answers::<u32>::new();
            let (mut hits, mut asks, mut none) = (0, 0, 0);
            for turn in 0..60_000 {
                match random.below(100) {
                    0..6 => {
                        let start = random.below(64) * 16;
                        let most = [60, 60, 60, 700][random.below(4) as usize];
                        let len = 16 + random.below(most);
                        table.come(start, random.below(3) as usize, start + len);
                    }
                    6..10 if !table.map.is_empty() => {
                        let n = random.below(table.map.len() as u64) as usize;
                        let key = *table.map.keys().nth(n).expect("counted");
                        table.go(key);
                    }
                    _ => {
                        let address = random.below(1100);
                        let end = address + 1 + random.below(40);
                        answers.catch_up(&table);
                        let truth = table.ask(address, end);
                        asks += 1;
                        match answers.find(address, end) {
                            Some(&copy) => {
                                hits += 1;
                                assert_eq!(Some(copy), truth.map(|t| t.copy), "turn {turn}: [{address}, {end})");
                            }
                            None => match truth {
                                Some(truth) => answers.keep(truth, most),
                                None => none += 1,
                            },
                        }
                        assert!(answers.len() <= most);
                    }
                }
            }
            assert!(hits > 500, "{hits} of {asks} asks answered by what was kept, {none} of nothing");
        }
    }

    /// Changes elsewhere leave an answer as it is; one that meets it, by a
    /// byte, ends it; and a log that has lost some ends them all.
    #[test]
    fn a_change_ends_the_answers_it_meets_and_no_other() {
        let mut table = Table { long: 1 << 40, ..Default::default() };
        let mut answers = Answers::<u32>::new();
        let ask = |answers: &mut Answers<u32>, table: &Table, at: u64| {
            answers.catch_up(table);
            answers.find(at, at + 8).copied()
        };
        table.come(100, 0, 200);
        table.come(300, 0, 400);
        for at in [120, 320] {
            assert_eq!(ask(&mut answers, &table, at), None);
            answers.keep(table.ask(at, at + 8).expect("there"), 16);
        }
        assert_eq!((ask(&mut answers, &table, 192), ask(&mut answers, &table, 300)), (Some(1), Some(2)));
        for (start, end, both) in [(0, 100, true), (200, 300, true), (400, 900, true), (199, 200, false)] {
            table.told.borrow_mut().push((start, end));
            assert_eq!(ask(&mut answers, &table, 150).is_some(), both, "{start}..{end}");
            assert_eq!(ask(&mut answers, &table, 350), Some(2), "{start}..{end}");
        }
        answers.keep(table.ask(150, 158).expect("there"), 16);
        table.told.borrow_mut().push((90, 101));
        assert_eq!(ask(&mut answers, &table, 150), None, "met by its first byte");
        // Three changes elsewhere, of a log that keeps two.
        table.long = 2;
        (0..3).for_each(|_| table.told.borrow_mut().push((900, 901)));
        assert_eq!(ask(&mut answers, &table, 350), None);
    }

    /// With every place taken, one that answered nothing goes first.
    #[test]
    fn an_answer_in_use_stays_longer_than_one_that_is_not() {
        let mut answers = Answers::<u32>::new();
        let at = |n: u32| u64::from(n) * 100;
        let answer = |n: u32| Answer { from: at(n), until: at(n) + 100, end: at(n) + 100, copy: n };
        (0..16).for_each(|n| answers.keep(answer(n), 16));
        // 3 and 7 are asked for all the time, 40 others once each.
        for n in 100..140 {
            for used in [3, 7] {
                assert_eq!(answers.find(at(used), at(used) + 1), Some(&used), "with {n} kept");
            }
            answers.keep(answer(n), 16);
            assert_eq!(answers.find(at(n), at(n) + 1), Some(&n));
        }
        answers.forget_last();
        assert_eq!(answers.find(at(139), at(139) + 1), None);
        assert_eq!(answers.len(), 15);
    }
}
