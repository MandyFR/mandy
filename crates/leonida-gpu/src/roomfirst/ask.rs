//! Room for a larger render size, asked of the streamed textures
//! (`LEONIDA_RESIZE_ASK_ROOM`, on by default).
//!
//! On an 8 GB card the streamed textures and their heaps take what the rest leaves,
//! so a larger size asked for in play never found room: at 1440p from Quality to
//! Ultra Quality, 264 MB more with 75 of the budget free. A start in that size
//! works: its surfaces are there first, and the textures take what is left. So what
//! is short is asked of them before a change is refused, once the choice stands:
//! - the layer aims for that much less of the card (`crate::cardmem::aim`): what it
//!   keeps of textures nothing shows goes, and their heaps are emptied into each
//!   other down to one free ([`FREE_HEAP`]);
//! - what that does not give, and only that, comes off the title's own budget for
//!   its largest category of textures (`crate::pager::thin`): the title then takes those
//!   that matter least a band down, as it does in every frame a category uses more than
//!   its budget. Never under [`LEAST_OF_TEXTURES`] of that budget, at which
//!   our pictures showed no blur; and its pool is not let grow into what they leave.
//!
//! No frame waits for it: the card is looked at every [`EVERY`], and the change is
//! made as soon as there is room, or refused as before after [`LONGEST`], or at once
//! where all of it would not do. What was asked is given back then, or where the
//! player picks another size.
//!
//! **After the change** the textures' budget stays where it is, as the larger size
//! needs that room for as long as it lasts. It comes back whole when a size no
//! larger than the one it was asked from is taken, and by steps while the card has
//! room to spare.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Free heap of the streamed textures left to them (`crate::texheap`).
const FREE_HEAP: u64 = 64 << 20;
/// The least of the title's budget for its textures, in eighths: 743 MB of the 1,190
/// an 8 GB card has. Runs with the budgets of a pool of 2,500 MB, which are those
/// 743 MB, showed no blur.
const LEAST_OF_TEXTURES: u64 = 5;
const EVERY: Duration = Duration::from_millis(250);
/// How long the card is waited for once the title's textures came down to what was
/// asked, before they are asked for more, and how near is there.
const STEP: Duration = Duration::from_secs(1);
const NEAR: u64 = 16 << 20;
const LONGEST: Duration = Duration::from_secs(10);
/// How long the layer's aim outlasts the frame reset, whose surfaces take the room.
const SETTLES: Duration = Duration::from_secs(5);
/// What comes back at once while the card has room, and how often that is looked at.
const BACK: u64 = 64 << 20;
const BACK_EVERY: Duration = Duration::from_secs(2);

/// Whether the card has room for a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Room {
    There,
    /// It is asked for, or can be.
    Coming,
    No,
}

/// The card as a change finds it, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Card {
    /// What is missing for the next surfaces; 0: nothing.
    pub(super) short: u64,
    /// The use they need the card to come down to.
    pub(super) aim: u64,
    /// The streamed textures' heaps, what is taken in them, and what of that nothing
    /// shows.
    pub(super) heaps: u64,
    pub(super) taken: u64,
    pub(super) kept: u64,
    /// The title's budget for its largest category of textures, whole, and what they use
    /// of it (`crate::pager::textures`); 0 where they are not known.
    pub(super) budget: u64,
    pub(super) shown: u64,
}

impl Card {
    /// What is there for the asking without touching what the title shows.
    fn idle(&self) -> u64 {
        self.heaps.saturating_sub(self.taken).saturating_sub(FREE_HEAP) + self.kept
    }

    /// The least the textures' budget is lowered to.
    fn least(&self) -> u64 {
        self.budget / 8 * LEAST_OF_TEXTURES
    }

    fn can_give(&self) -> bool {
        self.budget != 0 && self.short <= self.idle() + self.shown.saturating_sub(self.least())
    }
}

/// What is taken of the title's textures: `less` than the `shown` they used when they
/// were first asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Thin {
    shown: u64,
    less: u64,
}

impl Thin {
    /// `more` taken besides, as far as they may go.
    fn and(self, more: u64, card: &Card) -> Thin {
        if more == 0 {
            return self;
        }
        let shown = if self.less == 0 { card.shown } else { self.shown };
        Thin { shown, less: (self.less + more).min(shown.saturating_sub(card.least())).max(self.less) }
    }

    /// The budget they are to have of `budget`.
    fn of(self, budget: u64) -> u64 {
        if self.less == 0 { budget } else { budget.min(self.shown - self.less) }
    }

    /// `back` of it given back.
    fn without(self, back: u64) -> Thin {
        if self.less <= back { Thin::default() } else { Thin { less: self.less - back, ..self } }
    }
}

/// What is asked now.
struct Ask {
    /// The choice it is for (`crate::dlss`), and the size it was asked from.
    choice: u64,
    from: f32,
    since: Instant,
    looked: Instant,
    /// Since when the textures are where they were asked to be.
    there: Option<Instant>,
    thin: Thin,
}

/// What stays off the textures after a change.
struct Held {
    thin: Thin,
    /// The least size it was asked from.
    from: f32,
    looked: Instant,
    /// When the layer's aim is its own again.
    settles: Option<Instant>,
}

struct State {
    ask: Option<Ask>,
    held: Option<Held>,
}

static STATE: Mutex<State> = Mutex::new(State { ask: None, held: None });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a step asks for: the use the layer aims for ([`None`]: its own), and what is
/// taken of the textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asks {
    aim: Option<u64>,
    thin: Thin,
}

impl State {
    fn thin(&self) -> Thin {
        self.ask.as_ref().map(|a| a.thin).or(self.held.as_ref().map(|h| h.thin)).unwrap_or_default()
    }

    /// The choice `choice` stands and the card is `card` at `now`.
    fn look(&mut self, choice: u64, from: f32, card: Card, now: Instant) -> (Room, Option<Asks>) {
        if card.short == 0 {
            return (Room::There, None);
        }
        let aim = Some(card.aim);
        match &mut self.ask {
            Some(a) if a.choice == choice => {
                if now.saturating_duration_since(a.since) >= LONGEST {
                    return (Room::No, Some(self.give_back()));
                }
                a.looked = now;
                if card.shown > a.thin.of(card.budget) + NEAR {
                    a.there = None;
                } else if now.saturating_duration_since(*a.there.get_or_insert(now)) >= STEP {
                    // They gave what was asked, and the card is short still.
                    (a.there, a.thin) = (None, a.thin.and(card.short.max(BACK), &card));
                }
                (Room::Coming, Some(Asks { aim, thin: a.thin }))
            }
            _ => {
                if !card.can_give() {
                    return (Room::No, None);
                }
                let held = self.held.as_ref().map_or(Thin::default(), |h| h.thin);
                let thin = held.and(card.short.saturating_sub(card.idle()), &card);
                self.ask = Some(Ask { choice, from, since: now, looked: now, there: None, thin });
                (Room::Coming, Some(Asks { aim, thin }))
            }
        }
    }

    /// What was asked goes back to what held before.
    fn give_back(&mut self) -> Asks {
        self.ask = None;
        Asks { aim: None, thin: self.thin() }
    }

    /// The title takes a choice of size `to` (`None`: its own upscaler's) at `now`.
    fn taken(&mut self, choice: u64, to: Option<f32>, now: Instant) -> Option<Asks> {
        const WHOLE: Asks = Asks { aim: None, thin: Thin { shown: 0, less: 0 } };
        let (ask, held) = (self.ask.take(), self.held.take());
        let mine = ask.as_ref().filter(|a| a.choice == choice);
        let from = [mine.map(|a| a.from), held.as_ref().map(|h| h.from)].into_iter().flatten().reduce(f32::min);
        let Some(from) = from.filter(|&from| to.is_none_or(|to| to > from)) else {
            return (ask.is_some() || held.is_some()).then_some(WHOLE);
        };
        let thin = mine.map(|a| a.thin).or(held.as_ref().map(|h| h.thin)).unwrap_or_default();
        let settles = mine.map(|_| now + SETTLES).or(held.and_then(|h| h.settles));
        self.held = Some(Held { thin, from, looked: now, settles });
        // (One asked for another choice is over.)
        (ask.is_some() && mine.is_none()).then_some(Asks { aim: None, thin })
    }

    /// Between changes: the aim ends when the surfaces are there, and the textures get
    /// back what is theirs while `spare` bytes are free besides what a change needs.
    fn later(&mut self, now: Instant, spare: impl FnOnce() -> u64) -> Option<Asks> {
        if self.ask.is_some() {
            return None;
        }
        let held = self.held.as_mut()?;
        if let Some(at) = held.settles {
            if now < at {
                return None;
            }
            (held.settles, held.looked) = (None, now);
        } else {
            if now.saturating_duration_since(held.looked) < BACK_EVERY {
                return None;
            }
            held.looked = now;
            if spare() >= BACK {
                held.thin = held.thin.without(BACK);
            }
        }
        let thin = held.thin;
        if thin.less == 0 {
            self.held = None;
        }
        Some(Asks { aim: None, thin })
    }
}

fn carry_out(asks: Option<Asks>) {
    if let Some(Asks { aim, thin }) = asks {
        crate::cardmem::aim(aim);
        let [budget, _] = crate::pager::textures();
        crate::pager::thin(budget - thin.of(budget), thin.less);
    }
}

/// Whether `card` can take a change: judged alone, nothing asked yet.
pub(super) fn judged(card: Card) -> Room {
    match () {
        () if card.short == 0 => Room::There,
        () if crate::perf_flags::resize_ask_room() && card.can_give() => Room::Coming,
        () => Room::No,
    }
}

/// Whether the room for `choice` is asked for and the card was looked at less than
/// [`EVERY`] ago.
pub(super) fn looked_just_now(choice: u64, now: Instant) -> bool {
    state().ask.as_ref().is_some_and(|a| a.choice == choice && now.saturating_duration_since(a.looked) < EVERY)
}

/// The room for `choice`, from the render size `from`, asked for where it is short of
/// it on `card`.
pub(super) fn asked(choice: u64, from: f32, card: Card, now: Instant) -> Room {
    let mut state = state();
    let began = state.ask.as_ref().map(|a| a.since);
    let (room, asks) = if crate::perf_flags::resize_ask_room() {
        state.look(choice, from, card, now)
    } else {
        (judged(card), None)
    };
    carry_out(asks);
    let less_mb = state.thin().less >> 20;
    drop(state);
    let mb = |b: u64| b >> 20;
    let after_ms = began.map_or(0, |at| now.saturating_duration_since(at).as_millis() as u64);
    let words = match (room, began) {
        (Room::Coming, Some(_)) => return room,
        (Room::Coming, None) => "asked of the streamed textures",
        (Room::There, None) => return room,
        (Room::There, Some(_)) => "found",
        (Room::No, _) => "not enough: the change waits for the next start",
    };
    tracing::info!(
        short_mb = mb(card.short),
        idle_mb = mb(card.idle()),
        textures_mb = mb(card.shown),
        textures_budget_mb = mb(card.budget),
        taken_of_them_mb = less_mb,
        after_ms,
        "render size: room for the next one's surfaces (LEONIDA_RESIZE_ASK_ROOM): {words}"
    );
    room
}

/// Whether the room for `choice` is asked for now.
pub(crate) fn coming(choice: u64) -> bool {
    state().ask.as_ref().is_some_and(|a| a.choice == choice)
}

/// The title takes `choice`, of render size `to`, at its frame reset.
pub(crate) fn taken(choice: u64, to: Option<f32>) {
    let mut state = state();
    carry_out(state.taken(choice, to, Instant::now()));
}

/// The render thread begins a frame, with `choice` asked for (`None`: what the title
/// was answered with): what was asked for another is given back.
pub(crate) fn frame(choice: Option<u64>) {
    let mut state = state();
    let gone = state.ask.as_ref().is_some_and(|a| Some(a.choice) != choice);
    if gone {
        let asks = state.give_back();
        carry_out(Some(asks));
        return;
    }
    if state.held.is_some() {
        let spare = || {
            let f = crate::cardmem::figures();
            f.map_or(0, |f| f.unplanned.saturating_sub(f.used).saturating_sub(2 * super::SPARE))
        };
        carry_out(state.later(Instant::now(), spare));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;
    const ULTRA: u64 = 77;
    const NATIVE: u64 = 100;

    /// An 8 GB card in play at 1440p, `short` MB missing for the next size.
    fn card(short: u64) -> Card {
        let [heaps, taken, kept, budget, shown] = [1_300, 1_100, 10, 1_190, 1_000].map(|mb| mb * MB);
        Card { short: short * MB, aim: 6_285 * MB, heaps, taken, kept, budget, shown }
    }

    fn new() -> State {
        State { ask: None, held: None }
    }

    fn at(began: Instant, ms: u64) -> Instant {
        began + Duration::from_millis(ms)
    }

    /// The textures of 1,000 MB with `less` taken of them, and the budget that is.
    fn asks(aim: bool, less: u64) -> Asks {
        let thin = if less == 0 { Thin::default() } else { Thin { shown: 1_000 * MB, less: less * MB } };
        assert_eq!(thin.of(1_190 * MB) / MB, if less == 0 { 1_190 } else { 1_000 - less });
        Asks { aim: aim.then_some(6_285 * MB), thin }
    }

    #[test]
    fn what_the_textures_can_give_ends_at_five_eighths_of_their_budget() {
        let c = card(0);
        // 200 MB free less a heap, and what nothing shows; at least 743.75 of the budget.
        assert_eq!((c.idle() / MB, c.least() / MB), (146, 743));
        assert!(card(402).can_give() && !card(403).can_give());
        // Textures that use less than that: nothing to take of them.
        assert!(!Card { shown: 700 * MB, ..card(147) }.can_give() && Card { shown: 700 * MB, ..card(146) }.can_give());
        // Not the title's allocator, nothing known: refused as before.
        assert!(!Card { budget: 0, ..card(1) }.can_give());
        assert_eq!([judged(card(0)), judged(card(900))], [Room::There, Room::No]);
        let taken = Thin::default().and(200 * MB, &c).and(200 * MB, &c);
        assert_eq!((taken.less / MB, taken.of(c.budget)), (256, c.least()));
        assert_eq!(taken.without(500 * MB), Thin::default());
    }

    #[test]
    fn the_heaps_are_asked_first_and_the_textures_for_the_rest_alone() {
        let began = Instant::now();
        assert_eq!(new().look(ULTRA, 0.667, card(120), began), (Room::Coming, Some(asks(true, 0))), "the heaps alone do");
        assert_eq!(new().look(ULTRA, 0.667, card(317), began), (Room::Coming, Some(asks(true, 171))));
        assert_eq!(new().look(NATIVE, 0.667, card(1_046), began), (Room::No, None), "nothing is asked in vain");
        assert_eq!(new().look(ULTRA, 0.667, card(0), began), (Room::There, None));
    }

    /// More is asked of the textures only a second after they came down and the card is
    /// short still, never past the least; all of it comes back when time is up.
    #[test]
    fn what_gives_too_little_is_asked_for_more_down_to_the_least_and_given_back() {
        let (mut s, began) = (new(), Instant::now());
        s.look(ULTRA, 0.667, card(317), began);
        let mut less = Vec::new();
        for ms in (250..10_000).step_by(250) {
            // The title takes two seconds to come down, then does so at once.
            let shown = if ms < 2_000 { 1_000 * MB } else { s.thin().of(1_190 * MB) };
            let (room, asks) = s.look(ULTRA, 0.667, Card { shown, ..card(70) }, at(began, ms));
            assert_eq!(room, Room::Coming);
            less.push((ms, asks.expect("asked").thin.less / MB));
        }
        let changes: Vec<_> = less.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| w[1]).collect();
        assert_eq!((less[0].1, changes), (171, vec![(3_000, 241), (4_250, 256)]));
        assert_eq!(s.look(ULTRA, 0.667, card(70), at(began, 10_000)), (Room::No, Some(asks(false, 0))));
        assert!(s.ask.is_none() && s.held.is_none());
    }

    #[test]
    fn what_was_asked_stays_with_the_larger_size_and_goes_with_it() {
        let (mut s, began) = (new(), Instant::now());
        s.look(ULTRA, 0.667, card(317), began);
        assert_eq!(s.look(ULTRA, 0.667, card(0), at(began, 3_000)).0, Room::There);
        assert_eq!(s.taken(ULTRA, Some(0.77), at(began, 3_050)), None, "the aim lasts while the surfaces are made");
        assert_eq!(s.later(at(began, 8_000), || u64::MAX), None);
        assert_eq!(s.later(at(began, 8_050), || panic!("the aim first")), Some(asks(false, 171)));
        // No room to spare: it stays.
        assert_eq!(s.later(at(began, 8_100), || panic!("too soon")), None);
        assert_eq!(s.later(at(began, 10_050), || BACK - 1), Some(asks(false, 171)));
        // Room, a step of it.
        assert_eq!(s.later(at(began, 12_050), || BACK), Some(asks(false, 107)));
        // A larger one still, asked from there: what is taken counts.
        let there = Card { shown: 893 * MB, ..card(200) };
        assert_eq!(s.look(NATIVE, 0.77, there, at(began, 13_000)).1, Some(asks(true, 161)));
        assert_eq!(s.later(at(began, 20_000), || panic!("while it is asked")), None);
        // Given up: back to what the size taken needs.
        assert_eq!(s.give_back(), asks(false, 107));
        s.look(NATIVE, 0.77, there, at(began, 21_000));
        assert_eq!(s.taken(NATIVE, Some(1.0), at(began, 22_000)), None);
        // Down to the one in between, larger than the first: it stays off.
        assert_eq!(s.taken(ULTRA, Some(0.77), at(began, 60_000)), None);
        assert_eq!(s.thin(), asks(false, 161).thin);
        // Back where it was first asked from: whole again.
        assert_eq!(s.taken(1, Some(0.667), at(began, 90_000)), Some(asks(false, 0)));
        assert!(s.held.is_none() && s.taken(1, Some(0.5), at(began, 99_000)).is_none());
    }

    #[test]
    fn all_of_it_comes_back_by_steps_where_the_card_has_room() {
        let (mut s, began) = (new(), Instant::now());
        s.look(ULTRA, 0.667, card(317), began);
        s.taken(ULTRA, Some(0.77), began);
        let back: Vec<Asks> = (1..=5).map_while(|n| s.later(at(began, 5_000 * n), || u64::MAX)).collect();
        assert_eq!(back, [171, 107, 43, 0].map(|less| asks(false, less)));
    }

    /// A change that was not the one asked for, as the title's own reset.
    #[test]
    fn another_choice_taken_gives_back_what_was_asked() {
        let (mut s, began) = (new(), Instant::now());
        s.look(ULTRA, 0.667, card(317), began);
        assert_eq!(s.taken(NATIVE, Some(1.0), began), Some(asks(false, 0)));
        assert!(s.ask.is_none() && s.held.is_none());
        // Nothing asked, nothing held: nothing to do.
        assert_eq!(s.taken(ULTRA, Some(0.77), began), None);
        // The heaps alone gave: the aim ends all the same.
        s.look(ULTRA, 0.667, card(120), began);
        assert_eq!(s.taken(ULTRA, Some(0.77), began), None);
        assert_eq!(s.later(at(began, 5_000), || panic!("not looked at")), Some(asks(false, 0)));
        assert!(s.held.is_none());
    }
}
