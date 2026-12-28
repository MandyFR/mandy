//! What the engine aims to have of each kind of thing on a card with little memory ("Streamed resources" in docs/PC_SYSTEM.md).
//!
//! The engine shows less of a kind that is over its budget: of textures, up to half of their size in both directions. For a card with less than
//! 10 GiB the budgets begin at a part of the console's. From there on they follow the room the card really has: while some is left, a kind the game
//! wants more of gets it, a little each second, up to what the console gives it; when the card comes near its limit, all of them give some back.
//! While the game loads nobody gets more: the card looks empty then, and what the world itself takes of it is still to come.
//!
//! The budgets alone change little. The engine only goes through what it shows, to see what can do with less, after its pool refused something, and a pool
//! as large as the console's never does here. So while textures are over their budget and the card is full, the engine is told to ([`Press`]).
use std::time::Duration;

use super::memory::PAGE;

pub(super) const KINDS: usize = 10;
/// Textures. The engine takes 200 MiB off their budget before it compares, and makes them no larger while less than 50 are left.
pub(super) const TEXTURES: usize = 0;
const TEXTURES_LEFT: u64 = 250 << 20;
/// From this kind's budget the engine also works out the size of something else: it stays what it was at the start.
const FIXED: usize = 2;
/// So many steps lead from the least to the most.
const STEPS: u64 = 16;
/// Bytes the card has to have left for another step: what the last ones asked for is still on its way.
const ROOM: i64 = 128 << 20;

/// The world has to have been drawn for so long before what the card has left says how much there is for more.
const STANDS: Duration = Duration::from_secs(12);

/// Whether it has. `drawn`: how long ago that began. (origin: NOTICE.md)
pub(super) fn stands(drawn: Option<Duration>) -> bool {
    drawn.is_some_and(|drawn| drawn >= STANDS)
}

/// What the desktop and small programs hold of a card beside a game as a rule: a third of the card leaves room for that.
const USUAL: u64 = 1280 << 20;

/// How much less there is to begin with than a card of `card` bytes says, of which the game may have `may`: what others hold of it past the usual, unless
/// that lies in what the game leaves alone anyway. (origin: NOTICE.md)
pub(super) fn taken(others: u64, card: u64, may: u64) -> u64 {
    others.saturating_sub(USUAL).saturating_sub(card.saturating_sub(may))
}

/// Where it begins when others have `taken` so much: half the pool at the least, if it would begin with as much without them.
pub(super) fn beginning(target: u64, taken: u64, pool: u64) -> u64 {
    target.saturating_sub(taken).max((pool / 2).min(target))
}

/// A budget of the engine's for one kind, when it is to aim for `target` instead of the `pool` it has.
pub(super) fn lowered(share: u64, target: u64, pool: u64) -> u64 {
    ((u128::from(share) * u128::from(target) / u128::from(pool)) as u64) & !(PAGE as u64 - 1)
}

/// So much less than its budgets the engine aims for while it is pressed. (It would stop and begin again all the time where the two are the same.)
pub(super) const SLACK: i64 = 32 << 20;

/// How much more there may be of textures (below nought: how much is too much). What other kinds have past their budget comes off it. A kind without a
/// budget does not count: the console has none for it either.
pub(super) fn room(used: [u64; KINDS], budgets: [u64; KINDS]) -> i64 {
    let over: u64 = (0..KINDS).filter(|&i| i != TEXTURES && budgets[i] > 0).map(|i| used[i].saturating_sub(budgets[i])).sum();
    budgets[TEXTURES] as i64 - used[TEXTURES] as i64 - over as i64
}

/// Whether the engine is to show less of what matters least, until it is within its budgets. (After an earlier port's, origin: NOTICE.md, which goes by
/// the pool alone.)
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Press {
    pub(super) on: bool,
    /// For the log: how often it began, how many seconds it was so, and the most that was too much.
    pub(super) times: u64,
    pub(super) seconds: u64,
    pub(super) most: u64,
}

impl Press {
    /// A second has passed. `room`: see [`room`]; `left`: what the card has left before it is near its limit, nothing if nobody knows. It begins when both
    /// are below nought, and ends when either is well above. Whether it began or ended just now.
    pub(super) fn step(&mut self, room: i64, left: Option<i64>) -> bool {
        let was = self.on;
        self.on = left.is_some_and(|left| if was { left < ROOM && room < 2 * SLACK } else { left < 0 && room < 0 });
        self.times += u64::from(self.on && !was);
        self.seconds += u64::from(self.on);
        if self.on {
            self.most = self.most.max(room.min(0).unsigned_abs());
        }
        self.on != was
    }
}

/// What the engine is told it may have in all as it works out what has to go: it takes `used`, which is all there is in the pool, off that. While it is
/// not pressed any more, detail comes back as the budgets allow, or half of what the card has to spare if that is more: all of it at once, and the
/// card would be full again. Never more than the pool has.
pub(super) fn allowed(used: u64, pool: u64, room: i64, pressed: bool, left: Option<i64>) -> u64 {
    let room = if pressed { room } else { left.map_or(i64::MAX, |left| if left > ROOM { room.max((left - ROOM) / 2) } else { room }) };
    pool.min(used.saturating_add_signed(room))
}

/// How much room it is to make beyond that, in the end. When the pool itself is full that is for the engine to say, as on the console: all there is.
pub(super) fn beyond(used: u64, pool: u64) -> u64 {
    if pool.saturating_sub(used) < SLACK as u64 { pool } else { SLACK as u64 }
}

/// The budgets of all kinds.
#[derive(Clone, Debug)]
pub(super) struct Aim {
    least: [u64; KINDS],
    most: [u64; KINDS],
    pub(super) now: [u64; KINDS],
}

impl Aim {
    /// `most`: the engine's own.
    pub(super) fn new(most: [u64; KINDS], target: u64, pool: u64) -> Aim {
        let least = most.map(|share| lowered(share, target.min(pool), pool));
        Aim { least, most, now: least }
    }

    /// It begins at `start` instead, below the least, until the world [`stands`].
    pub(super) fn from(mut self, start: u64, pool: u64) -> Aim {
        for i in (0..KINDS).filter(|&i| i != FIXED) {
            self.now[i] = lowered(self.most[i], start, pool).min(self.least[i]);
        }
        self
    }

    /// A second has passed. `used`: bytes there are of each kind; `left`: what the card has left before it is near its limit (below nought: what is
    /// over), nothing if nobody knows; `more`: whether there may be more at all, for the PC has memory left and the world [`stands`]. Whether a budget
    /// is another one now. `known`: the world stands, so Windows' figures are the real ones, and what began below the least goes up to it, whatever
    /// they are.
    pub(super) fn step(&mut self, used: [u64; KINDS], left: Option<i64>, more: bool, known: bool) -> bool {
        let before = self.now;
        for (i, now) in self.now.iter_mut().enumerate().filter(|&(i, _)| i != FIXED) {
            let (least, most) = (self.least[i], self.most[i]);
            let step = ((most - least) / STEPS).next_multiple_of(PAGE as u64);
            if *now < least {
                if known {
                    *now = (*now + step).min(least);
                }
                continue;
            }
            let near = if i == TEXTURES { TEXTURES_LEFT } else { *now / 8 };
            match left {
                Some(left) if left < 0 => *now = now.saturating_sub(2 * step).max(least),
                Some(left) if left >= ROOM && more && used[i] + near >= *now => *now = (*now + step).min(most),
                _ => {}
            }
        }
        self.now != before
    }

    /// Whether everything is at its most or at its least; neither: nothing.
    pub(super) fn end(&self) -> Option<bool> {
        let at = |of: &[u64; KINDS]| (0..KINDS).filter(|&i| i != FIXED).all(|i| self.now[i] == of[i]);
        if at(&self.least) { Some(false) } else { at(&self.most).then_some(true) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;
    /// The smaller console's.
    const OWN: [u64; KINDS] = [1029 * MIB, 96 * MIB, 100 * MIB, 80 * MIB, 100 * MIB, 16 * MIB, 8 * MIB, 16 * MIB, MIB, 0];
    const POOL: u64 = 3977 * MIB;

    fn small() -> Aim {
        Aim::new(OWN, 2672 * MIB, POOL)
    }

    #[test]
    fn budgets_begin_lower_by_the_same_ratio() {
        assert_eq!(lowered(1000 * MIB, 2500 * MIB, 5000 * MIB), 500 * MIB);
        assert_eq!(lowered(MIB, MIB, 3 * MIB), 0x5_0000);
        assert_eq!(small().now[TEXTURES] / MIB, 691);
        assert_eq!(small().end(), Some(false));
        assert_eq!(Aim::new(OWN, 5000 * MIB, POOL).now, OWN, "never more than the engine's own");
    }

    #[test]
    fn a_kind_the_game_wants_more_of_gets_it_while_the_card_has_room() {
        let mut aim = small();
        let begin = aim.now;
        let mut used = [0; KINDS];
        used[TEXTURES] = 500 * MIB;
        assert!(aim.step(used, Some(ROOM), true, true));
        assert!(aim.now[TEXTURES] > begin[TEXTURES] && aim.now[TEXTURES] < begin[TEXTURES] + 25 * MIB);
        assert_eq!(aim.now[1..9], begin[1..9], "nobody wants more of the others");
        // The game takes what it gets.
        for _ in 0..STEPS {
            used = aim.now;
            used[TEXTURES] -= 200 * MIB;
            aim.step(used, Some(ROOM), true, true);
        }
        let mut most = OWN;
        most[FIXED] = begin[FIXED];
        assert_eq!(aim.now, most);
        assert_eq!(aim.end(), Some(true));
        assert!(!aim.step(used, Some(10 * ROOM), true, true), "the console's are the most");
    }

    #[test]
    fn nothing_grows_without_room_or_want() {
        let mut aim = small();
        let full = OWN;
        assert!(!aim.step(full, Some(ROOM - 1), true, true), "the card is nearly full");
        assert!(!aim.step(full, Some(ROOM), false, true), "the PC has no memory left");
        assert!(!aim.step(full, None, true, true), "nobody knows");
        assert!(!aim.step([0; KINDS], Some(10 * ROOM), true, true), "nobody wants more");
    }

    #[test]
    fn while_the_world_is_not_there_yet_nothing_grows_and_a_full_card_still_gets_some_back() {
        let drawn = [None, Some(0), Some(11), Some(12), Some(3600)].map(|s| s.map(Duration::from_secs));
        assert_eq!(drawn.map(stands), [false, false, false, true, true]);
        let mut aim = small();
        let begin = aim.now;
        // Forty seconds of loading on a card that looks empty, and the first of the world.
        for _ in 0..40 {
            assert!(!aim.step(OWN, Some(4 << 30), stands(None), true));
        }
        assert!(!aim.step(OWN, Some(ROOM), stands(drawn[2]), true));
        assert!(aim.step(OWN, Some(ROOM), stands(drawn[3]), true));
        assert!(aim.step(OWN, Some(-1), false, true));
        assert_eq!(aim.now, begin);
    }

    #[test]
    fn others_on_the_card_make_it_begin_lower_and_only_begin() {
        let of = |others: u64, card: u64, may: u64| taken(others * MIB, card * MIB, may * MIB) / MIB;
        assert_eq!([of(0, 8188, 8188), of(1003, 8188, 8188), of(1843, 8188, 8188)], [0, 0, 563], "the usual desktop changes nothing");
        assert_eq!([of(3000, 24576, 8192), of(20000, 24576, 8192)], [0, 2336], "a large card has it beside what the player lets the game have");
        let start = |target: u64, taken: u64| beginning(target * MIB, taken * MIB, POOL) / MIB;
        assert_eq!([start(2672, 0), start(2672, 563), start(2672, 6000)], [2672, 2109, 1988]);
        assert_eq!(start(1365, 6000), 1365, "a card of 4 GB begins with less than half anyway");

        let least = small().now;
        let mut aim = small().from(2109 * MIB, POOL);
        assert!(aim.now[TEXTURES] < least[TEXTURES] && aim.now[FIXED] == least[FIXED]);
        assert_eq!(small().from(2672 * MIB, POOL).now, least);
        let begin = aim.now;
        // Nothing moves it while the game loads: neither room nor the want of it.
        assert!(!aim.step(OWN, Some(4 << 30), true, false) && !aim.step(OWN, Some(-1), false, false));
        assert_eq!(aim.now, begin);
        // Then it is where it always began within some seconds, on a full card too, and follows the room from there.
        for _ in 0..STEPS {
            aim.step(OWN, Some(-1), true, true);
        }
        assert_eq!(aim.now, least);
        assert!(aim.step(OWN, Some(ROOM), true, true) && aim.now[TEXTURES] > least[TEXTURES]);
    }

    #[test]
    fn what_other_kinds_have_too_much_of_comes_off_the_room_for_textures() {
        let budgets = small().now;
        let mut used = [0; KINDS];
        used[TEXTURES] = budgets[TEXTURES] - 100 * MIB;
        assert_eq!(room(used, budgets), 100 * MIB as i64, "what others leave is not for textures");
        used[3] = budgets[3] + 30 * MIB;
        used[9] = 5 * MIB;
        assert_eq!(room(used, budgets), 70 * MIB as i64, "and one without a budget does not count");
        used[TEXTURES] += 200 * MIB;
        assert_eq!(room(used, budgets), -130 * MIB as i64);
    }

    #[test]
    fn the_engine_is_pressed_only_over_its_budgets_on_a_full_card_and_does_not_swing() {
        const M: i64 = MIB as i64;
        let mut press = Press::default();
        assert!(!press.step(-60 * M, None), "nobody knows how full the card is");
        assert!(!press.step(-60 * M, Some(0)), "the card has room");
        assert!(!press.step(0, Some(-400 * M)), "it is something else that fills the card");
        assert!(press.step(-60 * M, Some(-400 * M)) && press.on);
        // It goes on where the engine aims for, however long the card stays full, and while there is only a little room.
        for (room, left) in [(-190 * M, -300 * M), (SLACK, -300 * M), (SLACK, ROOM - 1), (2 * SLACK - 1, -1)] {
            assert!(!press.step(room, Some(left)) && press.on);
        }
        assert!(press.step(-10 * M, Some(ROOM)) && !press.on);
        assert!(!press.step(-10 * M, Some(1)) && press.step(-1, Some(-1)) && press.step(2 * SLACK, Some(-1)));
        assert_eq!((press.on, press.times, press.seconds, press.most), (false, 2, 6, 190 * MIB));
    }

    #[test]
    fn the_engine_hears_what_it_may_have_in_all() {
        const M: i64 = MIB as i64;
        let (used, pool) = (3600 * MIB, 6236 * MIB);
        let of = |room: i64, pressed: bool, left: Option<i64>| allowed(used, pool, room * M, pressed, left.map(|l| l * M)) / MIB;
        assert_eq!(of(-190, true, Some(-400)), 3410, "that much has to go, whatever the pool has");
        assert_eq!(of(-190, false, Some(-1)), 3410, "nothing comes back while the card is full");
        assert_eq!(of(50, false, Some(0)), 3650);
        assert_eq!(of(50, false, Some(1128)), 4100, "half of what the card has to spare");
        assert_eq!([of(50, false, None), of(9000, true, Some(0))], [6236; 2], "never more than there is");
        assert_eq!(allowed(pool, pool, i64::MAX, false, Some(i64::MAX)), pool);
        assert_eq!([beyond(used, pool), beyond(pool - MIB, pool), beyond(pool + 1, pool)], [32 * MIB, pool, pool]);
    }

    #[test]
    fn a_card_that_fills_up_gets_them_back_and_never_more_than_was_given() {
        let mut aim = small();
        let begin = aim.now;
        while aim.step(OWN, Some(ROOM), true, true) {}
        assert!(aim.step(OWN, Some(-1), true, true));
        assert_eq!(aim.end(), None);
        assert!(!aim.step(OWN, Some(0), true, true), "it stays there until there is room");
        for _ in 0..STEPS {
            aim.step(OWN, Some(-1), true, true);
        }
        assert_eq!(aim.now, begin);
        assert!(!aim.step(OWN, Some(i64::MIN), true, true));
    }
}
