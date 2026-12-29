//! The streaming budget changed in F1 while the title runs.
//!
//! The title reads its budgets anew all the time: the pool's at every hand-out, each category's once a frame, in the
//! stream tick that has the owners of a category over its budget go to a coarser band. So they can be written again,
//! and end as a start with that choice leaves them ([`goal`]). A higher budget is there at once. Under a lower one the
//! categories' go down at once, the title lets textures go for them, and the pool's own budget follows its use down
//! ([`toward`]), never under it: under it the title asks for what it is refused without end and sheds slowly.
//!
//! Everything is done where a frame begins, on the thread that writes the budgets as the title runs
//! ([`super::frame_begins`]); the menu only says that there is something new.

use super::*;

/// What the start found before it changed anything, in bytes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Own {
    pub(super) pool: u64,
    pub(super) categories: [u64; CATEGORIES],
    /// The system's budget of the card then, and the card's own memory; 0: not known.
    pub(super) system: u64,
    pub(super) card: super::OwnMemory,
}

static OWN: OnceLock<Own> = OnceLock::new();
/// The menu asked for another budget, of the streaming or of the whole card.
static CHANGED: AtomicBool = AtomicBool::new(false);
/// Where the pool's budget is on its way down to; 0: nowhere.
static GOAL: AtomicU64 = AtomicU64::new(0);

/// The budgets as the title set them, before the start's choice.
pub(super) fn start(own: Own) {
    let _ = OWN.set(own);
}

/// Whether a budget asked for now reaches the title: its own are known.
pub fn follows() -> bool {
    OWN.get().is_some_and(|own| own.pool != 0)
}

/// The pool's budget was raised over `base`, its choice (`super::waited`): it follows the use down there again. (The
/// elastic budget comes down by its own steps.)
pub(super) fn follow_down(base: u64) {
    if elastic_armed(&ELASTIC).is_none() {
        GOAL.store(base, Relaxed);
    }
}

/// The menu's streaming budget in bytes, none for what this card has by itself.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    again();
}

/// The card's budget was changed, which the streaming budget the card has by itself goes by.
pub(crate) fn again() {
    CHANGED.store(true, Relaxed);
}

/// The budgets to go by and what they come from, in bytes ([`goal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Goal {
    /// The pool's and the categories', and whether the pool's is lower than the title's own.
    pub(super) pool: u64,
    pub(super) categories: [u64; CATEGORIES],
    pub(super) lower: bool,
    /// What the pool gets by itself on such a card, without a streaming budget of the player's; 0: the title's own.
    pub(super) auto: u64,
    /// What the title may have of the card, by the system and by the limit.
    pub(super) process: u64,
    /// The player's streaming budget, and the limit of the whole card as it was named; 0: none.
    pub(super) launch: u64,
    pub(super) limit: u64,
}

/// The budgets for the streaming budget `launch` asked for and the whole card's `limit`, `ours` of it the title's (0:
/// none).
fn goal(
    own: &Own,
    launch: u64,
    [limit, ours]: [u64; 2],
    auto: impl Fn(u64, u64, OwnMemory, u64) -> u64,
) -> Goal {
    let launch = launch & !0xFFFF;
    let process = if ours == 0 {
        own.system
    } else {
        own.system.min(ours)
    };
    let by_itself = auto(0, process, own.card, limit);
    let asked = if launch == 0 { by_itself } else { launch };
    let lower = asked != 0 && asked < own.pool;
    let lowered = |c| category_budget(c, asked, own.pool);
    Goal {
        pool: if lower { asked } else { own.pool },
        categories: if lower {
            own.categories.map(lowered)
        } else {
            own.categories
        },
        lower,
        auto: by_itself,
        process,
        launch,
        limit,
    }
}

/// [`goal`] for what is asked for now, by the launch or by the menu since. The start and every change in play go by
/// this one, so that what a player sees after a change is what a start with it gives.
pub(super) fn now(own: &Own) -> Goal {
    let launch = ASKED.load(Relaxed);
    goal(own, launch, crate::cardmem::limit(), auto_stream_budget)
}

/// The pool's budget on its way down to `goal`, with `used` of it in use.
fn toward(goal: u64, used: u64) -> u64 {
    if used <= goal { goal } else { used.div_ceil(ELASTIC_STEP) * ELASTIC_STEP }
}

/// A title frame begins: a change is taken, and the pool's budget goes on down.
pub(super) fn frame_begins() {
    if CHANGED.load(Relaxed) && CHANGED.swap(false, Relaxed) {
        take();
    }
    let goal = GOAL.load(Relaxed);
    if goal == 0 {
        return;
    }
    let (used, budget) = title_use();
    if budget <= goal {
        GOAL.store(0, Relaxed);
    } else if toward(goal, used) < budget {
        elastic_apply(&Locked::take(), |used, _| toward(goal, used));
    }
}

fn take() {
    let Some(own) = OWN.get().filter(|own| own.pool != 0) else {
        return;
    };
    let Goal {
        pool,
        categories,
        lower,
        auto,
        process,
        launch,
        ..
    } = now(own);
    BY_ITSELF.store(by_itself(own.pool, auto), Relaxed);
    waited::budget_is(if lower { pool } else { 0 }, own.pool);
    let t = title();
    // What the render size's change took off for a while (`super::thin`) is taken off the new budgets, by it.
    let mut whole = WHOLE.lock().unwrap_or_else(|e| e.into_inner());
    let thinned = whole
        .as_mut()
        .map(|whole| *whole = [categories[0], pool])
        .is_some();
    drop(whole);
    for (i, budget) in categories.iter().enumerate().skip(usize::from(thinned)) {
        // SAFETY: the title's ten budgets, aligned writes of eight bytes each in its mapped image, which its stream
        // tick reads once a frame.
        unsafe { ((t.categories + i * 8) as *mut u64).write_volatile(*budget) };
    }
    // The elastic budget of a card's own choice: off with one of the player's, armed anew without.
    ELASTIC[0].store(0, std::sync::atomic::Ordering::Release);
    let from = if lower {
        elastic_arm(
            launch,
            pool,
            own.pool,
            pool > third(process, own.card.bytes).max(super::STARTS_WITH),
        )
    } else {
        BUDGET_TITLES
    };
    BUDGET_FROM.store(from, Relaxed);
    // (The loads refused under the last choice are not this one's.)
    STARVED_SAID.store(false, Relaxed);
    let (used, budget) = title_use();
    if thinned || elastic_armed(&ELASTIC).is_some() && budget >= pool {
        GOAL.store(0, Relaxed);
    } else if budget <= pool {
        GOAL.store(0, Relaxed);
        // SAFETY: the title's pool budget, as in [`super::frame_begins`]: a higher one needs no lock.
        unsafe { (t.budget as *mut u64).write_volatile(pool) };
        park::freed();
    } else {
        GOAL.store(pool, Relaxed);
    }
    tracing::info!(
        "streamed memory: the menu's budget taken in play: the pool's {} MB ({}; it had {} MB, {} MB in use), its first \
         category's {} MB",
        pool >> 20,
        budget_from(from),
        budget >> 20,
        used >> 20,
        categories[0] >> 20,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn own() -> Own {
        let mut categories = [100 * MB; CATEGORIES];
        (categories[0], categories[9]) = (2_800 * MB, 8 * MB);
        Own {
            pool: 4_000 * MB,
            categories,
            system: 7_300 * MB,
            card: crate::pager::OwnMemory { bytes: 8_188 * MB, shared: false },
        }
    }

    /// What a goal has the title go by.
    fn budgets(goal: Goal) -> (u64, [u64; CATEGORIES], bool) {
        (goal.pool, goal.categories, goal.lower)
    }

    /// As the start does it (`lower_budget`), without its switches.
    fn auto(launch: u64, process: u64, card: OwnMemory, _: u64) -> u64 {
        stream_budget_of(launch, process, card.bytes, || false)
    }

    #[test]
    fn a_change_in_play_ends_where_a_start_with_it_does() {
        let own = own();
        // The player's: the categories in its ratio, the small one whole.
        let (pool, categories, lower) = budgets(goal(&own, 3_000 * MB, [0; 2], auto));
        assert_eq!((pool, lower), (3_000 * MB, true));
        assert_eq!(
            (categories[0], categories[1], categories[9]),
            (2_100 * MB, 75 * MB, 8 * MB)
        );
        // One at or over the title's own leaves the title's, whole.
        for more in [4_000, 6_000] {
            let (pool, categories, lower) = budgets(goal(&own, more * MB, [0; 2], auto));
            assert_eq!(
                (pool, categories, lower),
                (own.pool, own.categories, false),
                "{more}"
            );
        }
        // Back to what the card has by itself; which goes by the card's budget too, where that is lower.
        assert_eq!(
            goal(&own, 0, [0; 2], auto).pool,
            third(own.system, own.card.bytes)
        );
        assert_eq!(
            goal(&own, 0, [6_144 * MB; 2], auto).pool,
            third(6_144 * MB, own.card.bytes)
        );
        assert_eq!(
            goal(&own, 0, [12_288 * MB; 2], auto).pool,
            third(own.system, own.card.bytes)
        );
        assert_eq!(
            goal(&own, 3_000 * MB, [6_144 * MB; 2], auto).pool,
            3_000 * MB,
            "the player's streaming budget stands"
        );
    }

    /// A card of 24 GB as a Series X.
    fn large() -> Own {
        Own {
            pool: 6_236 * MB,
            categories: [1855, 246, 200, 80, 100, 64, 8, 64, 1, 0].map(|mb| mb * MB),
            system: 23_554 * MB,
            card: OwnMemory {
                bytes: 24_322 * MB,
                shared: false,
            },
        }
    }

    /// Held to a limit it streams as a card of the size named, by the title's part of it; the player's own streaming
    /// budget stands, and the menu still knows what there would be without.
    #[test]
    fn a_limit_lowers_a_large_cards_streaming_to_a_card_of_that_sizes() {
        let own = large();
        // Whatever part of the limit is the title's.
        for (eighths, wanted) in [(6, [3_686, 1_096]), (7, [4_000, 1_189])] {
            let asked = [8_192 * MB, 1_024 * eighths * MB];
            let held = goal(&own, 0, asked, auto_stream_budget);
            assert_eq!([held.pool / MB, held.categories[0] / MB], wanted);
            assert_eq!(
                (held.lower, held.categories[6]),
                (true, 8 * MB),
                "a small one stays whole"
            );
            let players = goal(&own, 5_000 * MB, asked, auto_stream_budget);
            assert_eq!([players.pool / MB, players.auto / MB], [5_000, wanted[0]]);
        }
        let none = goal(&own, 0, [0, 0], auto_stream_budget);
        assert_eq!(budgets(none), (own.pool, own.categories, false));
        assert_eq!((none.auto, none.process), (0, own.system));
    }

    /// The way from the menu to the title: the limit is read as it was named, the rest of the card's others taken off
    /// what there is and not off the size, and lifted all of it is back. (Of 7,800 MB 6,825 are the title's: a card of
    /// that size would get a third, 2,275.)
    #[test]
    fn what_the_menu_asks_reaches_the_start_and_a_change_in_play() {
        let own = large();
        let at = |limit: Option<u64>| {
            crate::cardmem::with_limit(limit.map(|mb| mb * MB), 3_800 * MB, || now(&own))
        };
        let held = at(Some(7_800));
        assert_eq!(
            [held.limit, held.process, held.pool].map(|b| b / MB),
            [7_800, 6_825, 4_000]
        );
        assert_eq!(at(Some(6_144)).pool / MB, 1_792);
        let lifted = at(None);
        assert_eq!(budgets(lifted), (own.pool, own.categories, false));
        assert_eq!([lifted.limit, lifted.process], [0, own.system]);
    }

    /// An integrated GPU started with a limit and lifted out of it has the title's own again: what the system lets it
    /// have is kept, not what the limit left of that.
    #[test]
    fn an_integrated_gpu_has_all_of_it_back_too() {
        let own = Own {
            system: 15 << 30,
            card: OwnMemory::of(512 * MB, Some(true), 15 << 30),
            ..large()
        };
        let held = goal(&own, 0, [8_192 * MB, 7_168 * MB], auto_stream_budget);
        assert_eq!((held.pool / MB, held.lower), (2_389, true));
        assert_eq!(goal(&own, 0, [0, 0], auto_stream_budget).pool, own.pool);
    }

    #[test]
    fn a_lower_budget_follows_the_use_down_and_is_never_under_it() {
        let goal = 2_000 * MB;
        for used in [3_990, 3_100, 2_049, 2_001, 2_000, 1_500, 0] {
            let budget = toward(goal, used * MB);
            assert!(budget >= used * MB && budget >= goal, "{used}");
            assert!(
                budget < used * MB + ELASTIC_STEP || budget == goal,
                "{used}: no room for what was refused"
            );
        }
        assert_eq!(toward(goal, 1_999 * MB), goal);
    }
}
