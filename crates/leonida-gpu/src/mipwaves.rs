//! The mip handles' copies in waves (`LEONIDA_MIPS_SEND_WAVES=1`, off by
//! default): which of `Host::mips_send`'s copies, in their order, one barrier
//! call serves.
//!
//! A copy needs its source in the copy-source state and its destination in
//! the copy-destination state. Copies that follow each other form a wave as
//! long as none needs a texture in another state than an earlier one of the
//! wave does; ahead of the wave every texture of it goes to its state, in one
//! call. So a copy that reads what another wrote, or writes what another
//! read, has the barrier between the two that it had when each copy brought
//! its own, and every copy stays in its place in the order. Two writes of a
//! texture one after the other had no barrier between them, and have none.

use std::ops::Range;

/// A copy: the textures it reads (none for an upload) and writes, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) from: Option<usize>,
    pub(crate) into: usize,
}

/// The waves of `steps`, copies of `textures` textures, in order and without
/// a gap; each step its own with `together` off.
pub(crate) fn waves(steps: impl Iterator<Item = Step>, textures: usize, together: bool) -> Vec<Range<usize>> {
    // The wave each texture was last read and written in, from 1.
    let mut used = vec![[0usize; 2]; textures];
    const READ: usize = 0;
    const WRITTEN: usize = 1;
    let mut waves: Vec<Range<usize>> = Vec::new();
    for (n, step) in steps.enumerate() {
        let now = waves.len();
        let joins = together
            && now > 0
            && step.from != Some(step.into)
            && used[step.into][READ] != now
            && step.from.is_none_or(|from| used[from][WRITTEN] != now);
        if joins {
            waves[now - 1].end = n + 1;
        } else {
            waves.push(n..n + 1);
        }
        let now = waves.len();
        used[step.into][WRITTEN] = now;
        if let Some(from) = step.from {
            used[from][READ] = now;
        }
    }
    waves
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: fn(usize) -> Step = |into| Step { from: None, into };
    const COPY: fn(usize, usize) -> Step = |from, into| Step { from: Some(from), into };

    fn of(steps: &[Step], together: bool) -> Vec<Range<usize>> {
        waves(steps.iter().copied(), 8, together)
    }

    #[test]
    fn a_wave_ends_where_a_texture_changes_its_part() {
        assert!(of(&[], true).is_empty());
        // Uploads of different textures, and two of one: no barrier between.
        assert_eq!(of(&[UP(0), UP(1), UP(0)], true), [0..3]);
        // The read of an upload's texture, then a write of what was read.
        assert_eq!(of(&[UP(0), UP(1), COPY(0, 2), COPY(1, 3), UP(0)], true), [0..2, 2..4, 4..5]);
        // One source of several copies.
        assert_eq!(of(&[COPY(0, 1), COPY(0, 2), COPY(0, 3)], true), [0..3]);
        assert_eq!(of(&[UP(0), UP(1)], false), [0..1, 1..2]);
    }

    /// The commands of a walk as `Host::mips_send` records them: every copy
    /// with its textures in the states it needs, the copies in their order,
    /// and for each texture the same barriers between its uses as with a
    /// barrier at each copy.
    #[test]
    fn every_copy_finds_its_textures_as_it_does_with_its_own_barrier() {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        enum Part {
            Rest,
            Read,
            Written,
        }
        // What each texture went through: (a barrier to this part) or (a use
        // by the step).
        type Life = Vec<Result<Part, usize>>;
        let walk = |steps: &[Step], together: bool| -> (Vec<Life>, usize) {
            let mut state = [Part::Rest; 8];
            let mut lives: Vec<Life> = vec![Vec::new(); 8];
            let mut order = Vec::new();
            let mut calls = 0;
            for wave in of(steps, together) {
                let mut moved = false;
                let mut needs = Vec::new();
                for step in &steps[wave.clone()] {
                    needs.extend(step.from.map(|from| (from, Part::Read)));
                    needs.push((step.into, Part::Written));
                }
                for (texture, part) in needs {
                    if state[texture] != part {
                        state[texture] = part;
                        lives[texture].push(Ok(part));
                        moved = true;
                    }
                }
                calls += usize::from(moved);
                for n in wave {
                    let step = steps[n];
                    if let Some(from) = step.from {
                        assert_eq!(state[from], Part::Read, "step {n} of {steps:?}");
                        lives[from].push(Err(n));
                    }
                    assert_eq!(state[step.into], Part::Written, "step {n} of {steps:?}");
                    lives[step.into].push(Err(n));
                    order.push(n);
                }
            }
            assert!(order.iter().copied().eq(0..steps.len()), "every copy once, in order");
            (lives, calls)
        };
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        let mut below = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 9) % n
        };
        let mut saved = 0;
        for _ in 0..3000 {
            let n = below(40) as usize;
            let steps: Vec<Step> = (0..n)
                .map(|_| {
                    let into = below(8) as usize;
                    let from = (into + 1 + below(7) as usize) % 8;
                    if below(2) == 0 { UP(into) } else { COPY(from, into) }
                })
                .collect();
            let (one, calls) = walk(&steps, false);
            let (together, fewer) = walk(&steps, true);
            assert_eq!(one, together, "{steps:?}");
            assert!(fewer <= calls);
            saved += calls - fewer;
        }
        assert!(saved > 10_000, "{saved} barrier calls fewer");
    }
}
