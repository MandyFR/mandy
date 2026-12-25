//! `LEONIDA_EVEN_WAITS`: every wave of a thread group passes as many group waits.
//!
//! A group of more than 64 threads is several console waves, each cut here in two host waves of 32
//! lanes that wait for the whole group to trade their halves (`lower::exchange_halves`). The
//! console lets each of its waves take a branch by itself, with no wait in it. One that jumps over
//! a block here jumps over the waits the trades there make too, so its next waits meet earlier ones
//! of the others. The trades still come out right (both halves of a console wave always go the
//! same way), but the program's own wait does not: it lets that wave go on while the others have
//! yet to write what it reads next in the group's memory.
//!
//! Here, both ways through a branch the waves of a group may take differently, up to where they
//! meet again, get as many waits: the shorter one the missing ones, in a block of their own
//! ([`Module::even_waits`]). A wait more changes no value by itself. Left as they are: a loop that
//! waits as often as it turns, which no count evens, and ways behind which no wait follows (a wave
//! that ended is not waited for).
// Adapted: see docs/credits.md.

use super::uniform_analysis::{Level, Scope};
use super::{Module, Op, Term, V, successors};

/// A wait of the whole group, with the fence of its memory: what a trade of halves waits with.
const WAIT: u32 = 1 | 8;
/// The bit of a barrier's mode that makes the threads wait.
const THREADS_WAIT: u32 = 1;

/// The blocks from a branch up to where its ways meet.
struct Between {
    /// The first block both ways run again.
    meet: usize,
    /// Per block: the fewest and the most waits from it to `meet`; none for a block outside.
    waits: Vec<Option<(usize, usize)>>,
}

impl Module {
    /// Evens the waits of the waves of each group; how many were added.
    pub(crate) fn even_waits(&mut self) -> usize {
        let Some(wait) = self.a_group_wait() else {
            return 0;
        };
        let mut added = 0;
        // (each turn evens one branch, which nothing later makes uneven again)
        for _ in 0..self.blocks.len() {
            let Some((from, to, missing)) = self.uneven_way() else {
                break;
            };
            self.wait_on_the_way(from, to, wait, missing);
            added += missing;
        }
        added
    }

    /// The function a group wait of the module calls.
    fn a_group_wait(&self) -> Option<u32> {
        self.blocks
            .iter()
            .flat_map(|b| &b.body)
            .find_map(|&i| match self.insts[i as usize].op {
                Op::Call(f, _) if self.waits_for_the_group(i) => Some(f),
                _ => None,
            })
    }

    fn waits_for_the_group(&self, inst: u32) -> bool {
        self.barrier_mode(inst)
            .is_some_and(|mode| mode & THREADS_WAIT != 0)
    }

    /// A way out of a branch (from, to) that has fewer waits than the other, and how many it
    /// misses: of a branch each wave takes by itself, or of any between such a branch and where
    /// its ways meet, the innermost first.
    fn uneven_way(&self) -> Option<(usize, usize, usize)> {
        let waits: Vec<usize> = self
            .blocks
            .iter()
            .map(|b| {
                b.body
                    .iter()
                    .filter(|&&i| self.waits_for_the_group(i))
                    .count()
            })
            .collect();
        let next: Vec<Vec<usize>> = self
            .blocks
            .iter()
            .map(|b| successors(b.term).to_vec())
            .collect();
        let order = self.dominator_tree().order;
        let after = Meets::of(&next, &order);
        let levels = self.uniform_analysis(Scope::tables());
        let even = |b: usize| {
            let between = after.between(b, &next, &waits)?;
            let &[x, y] = &next[b][..] else { return None };
            let (one, other) = (between.from(x)?, between.from(y)?);
            Some((one, other, x, y))
        };
        for &b in &order {
            let Some(Term::CondBr(cond, x, y)) = self.blocks[b].term else {
                continue;
            };
            if x == y || levels.at(cond, b) == Level::Group {
                continue;
            }
            let Some((one, other, ..)) = even(b) else {
                continue;
            };
            let waits_after = |meet| {
                reached(&next, &[meet], None)
                    .iter()
                    .zip(&waits)
                    .any(|(&on, &waits)| on && waits != 0)
            };
            if one.0 == one.1 && one == other || !after.0[b].is_some_and(waits_after) {
                continue;
            }
            let Some(within) = after.between(b, &next, &waits) else {
                continue;
            };
            let short = order
                .iter()
                .rev()
                .filter(|&&c| c == b || within.waits[c].is_some())
                .find_map(|&c| {
                    let (one, other, x, y) = even(c)?;
                    let known = x != y && one.0 == one.1 && other.0 == other.1 && one != other;
                    known.then(|| {
                        if one < other {
                            (c, x, other.0 - one.0)
                        } else {
                            (c, y, one.0 - other.0)
                        }
                    })
                });
            if short.is_some() {
                return short;
            }
        }
        None
    }

    /// `missing` waits on the way from block `from` to `to`, in a block of their own.
    fn wait_on_the_way(&mut self, from: usize, to: usize, wait: u32, missing: usize) {
        let Some(Term::CondBr(cond, x, y)) = self.blocks[from].term else {
            return;
        };
        let way = self.new_block();
        let (code, mode) = (self.i32(80), self.i32(WAIT));
        for _ in 0..missing {
            self.call(way, V::Func(wait), vec![code, mode]);
        }
        self.terminate(way, Term::Br(to));
        let turned = |b| if b == to { way } else { b };
        self.terminate(from, Term::CondBr(cond, turned(x), turned(y)));
        for join in self.blocks[to].phis.clone() {
            if let Op::Phi(incoming) = &mut self.insts[join as usize].op {
                incoming
                    .iter_mut()
                    .filter(|e| e.1 == from)
                    .for_each(|e| e.1 = way);
            }
        }
    }
}

/// The blocks run from those of `from` on, but not past `until`.
fn reached(next: &[Vec<usize>], from: &[usize], until: Option<usize>) -> Vec<bool> {
    let mut on = vec![false; next.len()];
    let mut work = from.to_vec();
    while let Some(b) = work.pop() {
        if Some(b) != until && !std::mem::replace(&mut on[b], true) {
            work.extend(&next[b]);
        }
    }
    on
}

/// Where the ways out of each block meet again: its closest post-dominator, none where that is
/// only the end of the program.
struct Meets(Vec<Option<usize>>);

impl Meets {
    fn of(next: &[Vec<usize>], order: &[usize]) -> Self {
        // Every block's post-dominators, itself among them: those of all its ways, from the ends up.
        let n = next.len();
        let mut on: Vec<Vec<bool>> = vec![vec![true; n]; n];
        let mut changed = true;
        while std::mem::take(&mut changed) {
            for &b in order.iter().rev() {
                let mut new = vec![!next[b].is_empty(); n];
                for &s in &next[b] {
                    new.iter_mut()
                        .zip(&on[s])
                        .for_each(|(all, &there)| *all &= there);
                }
                new[b] = true;
                if new != on[b] {
                    on[b] = new;
                    changed = true;
                }
            }
        }
        // The closest has all the others among its own.
        let of = |b: usize| on[b].iter().filter(|&&there| there).count();
        let closest = |b: usize| {
            order
                .iter()
                .copied()
                .filter(|&p| p != b && on[b][p])
                .max_by_key(|&p| of(p))
        };
        let mut meets = vec![None; n];
        for &b in order {
            meets[b] = closest(b);
        }
        Self(meets)
    }

    /// The blocks between `b` and where its ways meet, with the waits from each up to there; none
    /// where they do not meet, or where a wait among them is in a loop.
    fn between(&self, b: usize, next: &[Vec<usize>], waits: &[usize]) -> Option<Between> {
        let meet = self.0[b]?;
        let on = reached(next, &next[b], Some(meet));
        let inside: Vec<usize> = (0..next.len()).filter(|&x| on[x]).collect();
        if inside
            .iter()
            .any(|&x| waits[x] != 0 && reached(next, &next[x], Some(meet))[x])
        {
            return None;
        }
        // Each block's own waits and those of its ways, until nothing changes: what turns has none.
        let mut found: Vec<Option<(usize, usize)>> = vec![None; next.len()];
        let mut changed = true;
        while std::mem::take(&mut changed) {
            for &x in inside.iter().rev() {
                let ways = next[x]
                    .iter()
                    .filter_map(|&s| if s == meet { Some((0, 0)) } else { found[s] });
                let new = ways
                    .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
                    .map(|w| (w.0 + waits[x], w.1 + waits[x]));
                if new != found[x] {
                    found[x] = new;
                    changed = true;
                }
            }
        }
        Some(Between { meet, waits: found })
    }
}

impl Between {
    fn from(&self, way: usize) -> Option<(usize, usize)> {
        if way == self.meet {
            Some((0, 0))
        } else {
            self.waits[way]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Ty, pred};
    use super::*;

    /// A module with a value each wave has its own of and one the whole group shares.
    struct Made {
        m: Module,
        entry: usize,
        own: V,
        shared: V,
    }

    fn dx(m: &mut Module, b: usize, name: &str, ret: Ty, opcode: u32, args: &[V]) -> V {
        let mut params = vec![m.int(32)];
        params.extend(args.iter().map(|&a| m.type_of(a)));
        let ty = m.func_ty(ret, params);
        let f = m.function(name, ty, Some(Attr::NoDuplicate), false);
        let mut all = vec![m.i32(opcode)];
        all.extend_from_slice(args);
        m.call(b, f, all)
    }

    fn made() -> Made {
        let mut m = Module::default();
        let void = m.void();
        let main = m.func_ty(void, vec![]);
        m.ptr(main);
        m.function("main", main, None, true);
        let entry = m.new_block();
        let i32t = m.int(32);
        let zero = m.i32(0);
        let one = m.i32(1);
        let thread = dx(
            &mut m,
            entry,
            "dx.op.flattenedThreadIdInGroup.i32",
            i32t,
            96,
            &[],
        );
        let first = dx(
            &mut m,
            entry,
            "dx.op.waveReadLaneFirst.i32",
            i32t,
            118,
            &[thread],
        );
        let own = m.cmp(entry, pred::IUGT, first, one);
        let group = dx(&mut m, entry, "dx.op.groupId.i32", i32t, 94, &[zero]);
        let shared = m.cmp(entry, pred::IUGT, group, one);
        Made {
            m,
            entry,
            own,
            shared,
        }
    }

    impl Made {
        fn blocks<const N: usize>(&mut self) -> [usize; N] {
            [(); N].map(|()| self.m.new_block())
        }

        fn wait(&mut self, block: usize, times: usize) {
            let void = self.m.void();
            for _ in 0..times {
                let mode = self.m.i32(WAIT);
                dx(&mut self.m, block, "dx.op.barrier", void, 80, &[mode]);
            }
        }

        /// The waits along each way from the entry to an end, each block passed at most twice.
        fn ways(&self) -> Vec<usize> {
            let mut all = Vec::new();
            let mut work = vec![(self.entry, 0, vec![0u8; self.m.blocks.len()])];
            while let Some((b, waits, mut passed)) = work.pop() {
                passed[b] += 1;
                let here = self.m.blocks[b]
                    .body
                    .iter()
                    .filter(|&&i| self.m.waits_for_the_group(i))
                    .count();
                let next = successors(self.m.blocks[b].term);
                if next.is_empty() {
                    all.push(waits + here);
                }
                for &s in next.iter().filter(|&&s| passed[s] < 2) {
                    work.push((s, waits + here, passed.clone()));
                }
            }
            all.sort_unstable();
            all
        }
    }

    #[test]
    fn a_wave_that_jumps_over_a_trade_waits_as_often_as_the_others() {
        let mut p = made();
        let [trade, join] = p.blocks();
        p.m.terminate(p.entry, Term::CondBr(p.own, trade, join));
        p.wait(trade, 2);
        p.m.terminate(trade, Term::Br(join));
        let i32t = p.m.int(32);
        let traded = p.m.phi(join, i32t);
        let [x, y] = [5, 6].map(|v| p.m.i32(v));
        p.m.set_phi(traded, vec![(x, trade), (y, p.entry)]);
        p.wait(join, 1);
        p.m.terminate(join, Term::Ret);
        assert_eq!(p.ways(), [1, 3]);
        assert_eq!(p.m.even_waits(), 2);
        p.m.verify_after("even_waits");
        assert_eq!(p.ways(), [3, 3]);
        assert_eq!(p.m.even_waits(), 0, "a second time");
    }

    #[test]
    fn both_ways_with_waits_get_the_larger_number() {
        let mut p = made();
        let [one, other, join] = p.blocks();
        p.m.terminate(p.entry, Term::CondBr(p.own, one, other));
        p.wait(one, 3);
        p.wait(other, 1);
        p.m.terminate(one, Term::Br(join));
        p.m.terminate(other, Term::Br(join));
        p.wait(join, 1);
        p.m.terminate(join, Term::Ret);
        assert_eq!(p.m.even_waits(), 2);
        p.m.verify_after("even_waits");
        assert_eq!(p.ways(), [4, 4]);
    }

    #[test]
    fn a_branch_the_whole_group_takes_is_evened_only_inside_one_of_a_wave() {
        // Alone, every wave goes the same way: as it is.
        let mut p = made();
        let [trade, join] = p.blocks();
        p.m.terminate(p.entry, Term::CondBr(p.shared, trade, join));
        p.wait(trade, 2);
        p.m.terminate(trade, Term::Br(join));
        p.wait(join, 1);
        p.m.terminate(join, Term::Ret);
        assert_eq!((p.m.even_waits(), p.ways()), (0, vec![1, 3]));
        // Behind a branch of a wave's own, the waves that jumped over it cannot tell how many.
        let mut p = made();
        let [under, trade, close, join] = p.blocks();
        p.m.terminate(p.entry, Term::CondBr(p.own, under, join));
        p.wait(under, 1);
        p.m.terminate(under, Term::CondBr(p.shared, trade, close));
        p.wait(trade, 2);
        p.m.terminate(trade, Term::Br(close));
        p.m.terminate(close, Term::Br(join));
        p.wait(join, 1);
        p.m.terminate(join, Term::Ret);
        assert_eq!(p.m.even_waits(), 5);
        p.m.verify_after("even_waits");
        assert_eq!(p.ways(), [4, 4, 4]);
    }

    #[test]
    fn a_loop_that_waits_and_a_wave_that_ends_are_left_as_they_are() {
        // Each wave turns as often as it likes, with a wait a turn.
        let mut p = made();
        let [turn, after] = p.blocks();
        p.m.terminate(p.entry, Term::Br(turn));
        p.wait(turn, 1);
        p.m.terminate(turn, Term::CondBr(p.own, turn, after));
        p.wait(after, 1);
        p.m.terminate(after, Term::Ret);
        let ways = p.ways();
        assert_eq!((p.m.even_waits(), p.ways()), (0, ways));
        // A wave that ends is waited for no more.
        let mut p = made();
        let [end, on] = p.blocks();
        p.m.terminate(p.entry, Term::CondBr(p.own, end, on));
        p.m.terminate(end, Term::Ret);
        p.wait(on, 2);
        p.m.terminate(on, Term::Ret);
        assert_eq!((p.m.even_waits(), p.ways()), (0, vec![0, 2]));
        // Nor is one that has nothing left to wait for.
        let mut p = made();
        let [trade, join] = p.blocks();
        p.wait(p.entry, 1);
        p.m.terminate(p.entry, Term::CondBr(p.own, trade, join));
        p.wait(trade, 2);
        p.m.terminate(trade, Term::Br(join));
        p.m.terminate(join, Term::Ret);
        assert_eq!((p.m.even_waits(), p.ways()), (0, vec![1, 3]));
    }

    #[test]
    fn a_loop_without_a_wait_does_not_hide_a_missing_one() {
        let mut p = made();
        let [turn, trade, join] = p.blocks();
        p.m.terminate(p.entry, Term::CondBr(p.own, turn, join));
        p.m.terminate(turn, Term::CondBr(p.own, turn, trade));
        p.wait(trade, 1);
        p.m.terminate(trade, Term::Br(join));
        p.wait(join, 1);
        p.m.terminate(join, Term::Ret);
        assert_eq!(p.m.even_waits(), 1);
        p.m.verify_after("even_waits");
        assert!(p.ways().iter().all(|&waits| waits == 2), "{:?}", p.ways());
    }
}
