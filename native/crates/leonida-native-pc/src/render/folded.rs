//! A dispatch of more groups in y than Direct3D promises, folded into z.
//!
//! Direct3D promises 65,535 groups along each axis. The engine asks for more in y of one program: the one that has leaves come off plants where
//! something goes through them ([`LEAVES`]). It is dispatched once for each box that does, by numbers the processor has, with a group for each 64 plants
//! along x and one for each random point of the box along y. That is the box's volume times the effect's density, and nothing bounds it. (That this call is
//! this program's goes by what it binds and by its shape in recorded frames, 2 x 52, not by watching it.) 1 x 140,559 was met at the end of the airport's
//! heist, and an RTX 5070 ran none of it (another project's finding, origin: NOTICE.md; that it was this program there is a second conclusion, from the shape
//! of that call).
//!
//! So such a dispatch is given as `(x, y / k, k)`, every side within the promise, and the pack's program puts the number of its group together again, as
//! `y | z << 16` (`emit/folded_groups.rs` of the converter). Up to 65,535 in y nothing is folded, and the program's output is the same to the bit. Over that
//! each number comes up once, and not in one row as the engine's: the program takes it as the seed of a random point and for nothing else, so they
//! are other points, as many.
//!
//! **Rounded down**, so that no group runs that was not asked for: up to `k - 1` points are missing, one of 140,950. The program could not leave early
//! by the true number, for nothing tells it that.
//!
//! **A count gone wild.** A card that ran none of so many would run them all now. So a dispatch of more than [`MOST`] groups in all has its y held to that,
//! but never under 65,535, and the log says so once.
//!
//! Numbers the card reads stay as they are: to fold them takes a program of ours and a wait in front of each such call. This program is not known to be
//! called so, and nothing here would see it: nobody reads such numbers back without a wait.

/// The program, by its number. The converter has the same one (`emit/folded_groups.rs`; a test of the pack holds the two together).
const LEAVES: u64 = 0xe75a_b410_050a_e3e0;
/// The most groups along an axis that Direct3D promises.
const AXIS: u32 = 65_535;
/// The most groups of a folded dispatch.
const MOST: u32 = 1 << 22;

/// Whether the dispatches of a compute program may be folded.
pub(super) fn folds(compute: Option<u64>) -> bool {
    compute == Some(LEAVES)
}

/// What is dispatched for so many.
fn fold([x, y, z]: [u32; 3]) -> [u32; 3] {
    if y <= AXIS || z != 1 {
        return [x, y, z];
    }
    let y = y.min((MOST / x.max(1)).max(AXIS));
    let k = y.div_ceil(AXIS);
    [x, y / k, k]
}

/// Whether more is missing than the rounding leaves out.
fn is_held(asked: [u32; 3], run: [u32; 3]) -> bool {
    run != asked && u64::from(run[1]) * u64::from(run[2]) + u64::from(run[2]) <= u64::from(asked[1])
}

/// What is dispatched where the engine asks for `groups`. `read`: the card reads its numbers, and they stay. `folds`: whether the program is one whose
/// dispatch may be folded ([`folds`]).
#[inline]
pub(super) fn given(groups: [u32; 3], read: bool, folds: impl FnOnce() -> bool) -> [u32; 3] {
    if groups[1] > AXIS && !read && folds() { gives(groups) } else { groups }
}

/// [`fold`], said in the log the first time, and the first time that not all are given.
#[cold]
fn gives(asked: [u32; 3]) -> [u32; 3] {
    static FOLDED: std::sync::Once = std::sync::Once::new();
    static HELD: std::sync::Once = std::sync::Once::new();
    let run = fold(asked);
    FOLDED.call_once(|| tracing::info!(?asked, ?run, "PC renderer: the leaves that come off plants ask for more than 65,535 groups in y, which come in z as well (said once)"));
    if is_held(asked, run) {
        HELD.call_once(|| tracing::warn!(?asked, ?run, "PC renderer: the leaves that come off plants ask for more groups than are given, there are fewer leaves (said once)"));
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing else than before where the promise holds, whatever x and z are.
    #[test]
    fn a_dispatch_within_the_promise_is_not_folded() {
        for groups in [[0; 3], [1; 3], [2, 52, 1], [17, 3000, 1], [1, AXIS, 1], [1024, AXIS, 1], [AXIS; 3], [259_200, 1, 1]] {
            assert_eq!(fold(groups), groups);
            assert!(!is_held(groups, fold(groups)));
        }
        // (No call of the engine's: its z is 1, and the program would take another for a fold.)
        for groups in [[1, 70_000, 0], [1, 70_000, 2]] {
            assert!(fold(groups) == groups && !is_held(groups, groups), "{groups:?}");
        }
        assert!(folds(Some(LEAVES)) && !folds(Some(LEAVES + 1)) && !folds(None));
    }

    /// Only a call of this program's, by numbers the processor has, and only over the promise. And the recorder makes its dispatch with what comes of that,
    /// behind the particles' rule. (That the card gets it so is a test of the recorder's, `too_many_groups_in_y_are_folded_into_z`, which wants a real card:
    /// Windows' software one has no window as large as the renderer's.)
    #[test]
    fn only_a_call_of_this_program_s_is_folded() {
        let long = [1, 140_559, 1];
        assert_eq!(given(long, false, || true), [1, 46_853, 3]);
        assert_eq!(given(long, true, || true), long, "the card's own numbers");
        assert_eq!(given(long, false, || false), long, "another program");
        assert_eq!(given([1, AXIS, 1], false, || panic!("asked for nothing")), [1, AXIS, 1]);
        let recorder = include_str!("recorder.rs");
        let place = |what: &str| recorder.find(what).unwrap_or_else(|| panic!("{what}"));
        let given = place("let groups = super::folded::given(groups, indirect.is_some(), || self.program.as_ref().is_some_and(|(_, program)| program.folds));");
        assert!(place("runaway::bounded(asked)") < given && given < place("None => list.Dispatch(groups[0], groups[1], groups[2]),"));
        assert!(include_str!("programs.rs").contains(" folds: super::folded::folds(of.compute), "));
    }

    /// No side over the promise, no group that was not asked for, fewer missing than there are folds: every y from the first over the promise to some
    /// millions.
    #[test]
    fn a_folded_dispatch_is_within_the_promise_and_never_more_than_asked() {
        for x in [0, 1, 2, 17, 29, 64, 1024] {
            let room = (MOST / x.max(1)).max(AXIS);
            for y in AXIS + 1..=5_000_000 {
                let run = fold([x, y, 1]);
                let [_, rows, k] = run;
                let points = rows * k;
                assert!(run[0] == x && rows <= AXIS && k <= 255, "{x} x {y}: {run:?}");
                let most = y.min(room);
                assert!(points <= most && most - points < k, "{x} x {y}: {run:?}");
                assert_eq!(is_held([x, y, 1], run), y > room && y - points >= k, "{x} x {y}: {run:?}");
            }
        }
        for (asked, run) in [
            ([1, 65_536, 1], [1, 32_768, 2]),
            ([1, 65_537, 1], [1, 32_768, 2]),
            ([1, 140_559, 1], [1, 46_853, 3]),
            ([1, 140_950, 1], [1, 46_983, 3]),
            ([17, 140_559, 1], [17, 46_853, 3]),
            ([1024, 140_559, 1], [1024, AXIS, 1]),
            ([1, u32::MAX, 1], [1, MOST / 65, 65]),
            ([u32::MAX, u32::MAX, 1], [u32::MAX, AXIS, 1]),
        ] {
            assert_eq!(fold(asked), run);
        }
    }
}
