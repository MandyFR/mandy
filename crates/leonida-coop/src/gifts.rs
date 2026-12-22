//! What the players hold out to each other: a weapon, money, to come beside them. Written for
//! Leonida.
//!
//! Nothing gets into anybody's game by being sent: it waits for that player's yes, a few seconds,
//! and is gone if they say nothing. Nothing is taken from the giver either. The giver says it each
//! second until it is answered, and one who was asked answers each time it is said again, so that a
//! lost packet changes nothing. What passes at all is `crate::guard`'s.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use menyoo_mp_proto::{Offer, OfferKind, ShareMsg};

/// How long something is held out, and how often that is said.
pub const HELD_FOR: Duration = Duration::from_secs(20);
const SAID_EVERY: Duration = Duration::from_secs(1);
/// How long an answer is remembered: longer than the giver asks.
const ANSWERED_FOR: Duration = Duration::from_secs(60);
/// What this player holds out at once, and what is held out to them: by one player, and in all.
const GIVING_MOST: usize = 8;
const HELD_BY_ONE: usize = 2;
const HELD_MOST: usize = 4;

/// Something that happened to a gift, for this player to be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Happened {
    /// Another player holds this out.
    Held { from: u32, offer: Offer },
    Taken { by: u32, offer: Offer },
    Refused { by: u32, offer: Offer },
    NoAnswer { by: u32, offer: Offer },
}

#[derive(Clone, Copy, Debug)]
struct Giving {
    to: u32,
    id: u16,
    offer: Offer,
    until: Instant,
    said: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
struct Held {
    from: u32,
    id: u16,
    offer: Offer,
    until: Instant,
}

#[derive(Debug)]
struct Answered {
    from: u32,
    id: u16,
    yes: bool,
    until: Instant,
    /// To be said (again).
    due: bool,
}

struct Gifts {
    last_id: u16,
    giving: Vec<Giving>,
    held: Vec<Held>,
    answered: Vec<Answered>,
    happened: Vec<Happened>,
}

impl Gifts {
    const NEW: Gifts =
        Gifts { last_id: 0, giving: Vec::new(), held: Vec::new(), answered: Vec::new(), happened: Vec::new() };

    fn give(&mut self, to: u32, offer: Offer, now: Instant) -> bool {
        let same = |g: &Giving| (g.to, g.offer) == (to, offer);
        if to == 0 || self.giving.len() >= GIVING_MOST || self.giving.iter().any(same) {
            return false;
        }
        self.last_id = self.last_id.wrapping_add(1).max(1);
        self.giving.push(Giving { to, id: self.last_id, offer, until: now + HELD_FOR, said: None });
        true
    }

    /// A packet of player `from`, for this one.
    fn hear(&mut self, from: u32, msg: &ShareMsg, now: Instant) {
        match *msg {
            ShareMsg::Offer { id, offer, .. } => {
                if let Some(a) = self.answered.iter_mut().find(|a| (a.from, a.id) == (from, id)) {
                    a.due = true;
                    return;
                }
                let by_one = self.held.iter().filter(|h| h.from == from).count();
                // To come beside a player is asked once, in whatever way they ask.
                let same = |h: &Held| h.id == id || h.offer.kind == OfferKind::Come && h.offer == offer;
                let known = self.held.iter().any(|h| h.from == from && same(h));
                if known || by_one >= HELD_BY_ONE || self.held.len() >= HELD_MOST {
                    return;
                }
                self.held.push(Held { from, id, offer, until: now + HELD_FOR });
                self.happened.push(Happened::Held { from, offer });
            }
            ShareMsg::Answer { id, yes, .. } => {
                if let Some(i) = self.giving.iter().position(|g| (g.to, g.id) == (from, id)) {
                    let Giving { offer, .. } = self.giving.remove(i);
                    self.happened.push(if yes {
                        Happened::Taken { by: from, offer }
                    } else {
                        Happened::Refused { by: from, offer }
                    });
                }
            }
            ShareMsg::Things { .. } | ShareMsg::Take { .. } | ShareMsg::Taken { .. } => {}
        }
    }

    /// What is held out to this player first.
    fn first(&self) -> Option<(u32, Offer)> {
        self.held.first().map(|h| (h.from, h.offer))
    }

    /// This player's answer to it: what they took, or refused.
    fn answer(&mut self, yes: bool, now: Instant) -> Option<(u32, Offer)> {
        if self.held.is_empty() {
            return None;
        }
        let Held { from, id, offer, .. } = self.held.remove(0);
        // (0: an invitation of the original engine, which waits for no answer.)
        if id != 0 {
            self.answered.push(Answered { from, id, yes, until: now + ANSWERED_FOR, due: true });
        }
        Some((from, offer))
    }

    /// What is to be said now, the players being those `there`.
    fn say(&mut self, there: &[u32], now: Instant) -> Vec<ShareMsg> {
        self.held.retain(|h| now < h.until && there.contains(&h.from));
        self.answered.retain(|a| now < a.until && there.contains(&a.from));
        let happened = &mut self.happened;
        self.giving.retain(|g| {
            let waits = now < g.until && there.contains(&g.to);
            if !waits {
                happened.push(Happened::NoAnswer { by: g.to, offer: g.offer });
            }
            waits
        });
        let mut out = Vec::new();
        for g in &mut self.giving {
            if g.said.is_none_or(|at| now.saturating_duration_since(at) >= SAID_EVERY) {
                g.said = Some(now);
                out.push(ShareMsg::Offer { to: g.to, id: g.id, offer: g.offer });
            }
        }
        for a in self.answered.iter_mut().filter(|a| a.due) {
            a.due = false;
            out.push(ShareMsg::Answer { to: a.from, id: a.id, yes: a.yes });
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.giving.is_empty() && self.held.is_empty() && self.answered.is_empty()
    }
}

static GIFTS: Mutex<Gifts> = Mutex::new(Gifts::NEW);
/// Something is held out, one way or the other, or is still to be answered. Lock-free.
static ANY: AtomicBool = AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut Gifts) -> R) -> R {
    let mut gifts = GIFTS.lock().unwrap_or_else(|e| e.into_inner());
    let out = f(&mut gifts);
    ANY.store(!gifts.is_empty() || !gifts.happened.is_empty(), Ordering::Release);
    out
}

/// Holds `offer` out to player `to`. False when they already have that or too much to answer.
pub fn give(to: u32, offer: Offer) -> bool {
    with(|g| g.give(to, offer, Instant::now()))
}

/// What another player holds out to this one, the first of it. Lock-free when there is nothing.
pub fn held() -> Option<(u32, Offer)> {
    if ANY.load(Ordering::Acquire) { with(|g| g.first()) } else { None }
}

/// This player's yes or no to [`held`], and what it was to.
pub fn answer(yes: bool) -> Option<(u32, Offer)> {
    if ANY.load(Ordering::Acquire) { with(|g| g.answer(yes, Instant::now())) } else { None }
}

/// What happened since the last call.
pub fn happened() -> Vec<Happened> {
    if ANY.load(Ordering::Acquire) { with(|g| std::mem::take(&mut g.happened)) } else { Vec::new() }
}

pub(crate) fn hear(from: u32, msg: &ShareMsg) {
    with(|g| g.hear(from, msg, Instant::now()));
}

pub(crate) fn say(there: &[u32]) -> Vec<ShareMsg> {
    if ANY.load(Ordering::Acquire) { with(|g| g.say(there, Instant::now())) } else { Vec::new() }
}

/// A session is over: nothing is held out any more.
pub(crate) fn forget() {
    if ANY.load(Ordering::Acquire) {
        with(|g| *g = Gifts { last_id: g.last_id, ..Gifts::NEW });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: u32 = 1;
    const FRIEND: u32 = 2;
    const MONEY: Offer = Offer { kind: OfferKind::Money, item: 0, amount: 5_000 };
    const GUN: Offer = Offer { kind: OfferKind::Weapon, item: 77, amount: 60 };

    /// What `from` says reaches `to`, but every packet `lost` says.
    fn talk(from: (&mut Gifts, u32), to: (&mut Gifts, u32), now: Instant, lost: bool) {
        for msg in from.0.say(&[to.1], now) {
            if !lost {
                to.0.hear(from.1, &msg, now);
            }
        }
    }

    #[test]
    fn a_gift_waits_for_a_yes_and_is_taken_once_whatever_is_lost() {
        let (mut me, mut friend, start) = (Gifts::NEW, Gifts::NEW, Instant::now());
        assert!(me.give(FRIEND, MONEY, start) && !me.give(FRIEND, MONEY, start), "once is enough");
        let mut taken = 0;
        for s in 0..15u64 {
            let now = start + Duration::from_secs(s);
            // The first three are lost, and so is the first answer.
            talk((&mut me, ME), (&mut friend, FRIEND), now, s < 3);
            if s < 3 {
                assert!(friend.first().is_none() && friend.answer(true, now).is_none());
            }
            if s == 5 {
                assert_eq!(friend.first(), Some((ME, MONEY)));
                assert_eq!(friend.answer(true, now), Some((ME, MONEY)));
            }
            talk((&mut friend, FRIEND), (&mut me, ME), now, s == 5);
            taken += me.happened.drain(..).filter(|h| *h == Happened::Taken { by: FRIEND, offer: MONEY }).count();
        }
        assert_eq!(friend.happened, [Happened::Held { from: ME, offer: MONEY }], "told once");
        assert!(taken == 1 && me.giving.is_empty() && friend.held.is_empty());
    }

    #[test]
    fn no_and_silence_are_told_and_leave_nothing() {
        let (mut me, mut friend, start) = (Gifts::NEW, Gifts::NEW, Instant::now());
        assert!(me.give(FRIEND, MONEY, start) && me.give(FRIEND, GUN, start));
        talk((&mut me, ME), (&mut friend, FRIEND), start, false);
        assert_eq!(friend.answer(false, start), Some((ME, MONEY)));
        talk((&mut friend, FRIEND), (&mut me, ME), start, false);
        assert_eq!(me.happened, [Happened::Refused { by: FRIEND, offer: MONEY }]);
        let late = start + HELD_FOR;
        talk((&mut me, ME), (&mut friend, FRIEND), late, false);
        talk((&mut friend, FRIEND), (&mut me, ME), late, false);
        assert_eq!(me.happened[1..], [Happened::NoAnswer { by: FRIEND, offer: GUN }]);
        assert!(friend.first().is_none() && me.giving.is_empty(), "too late to take it");
        // One who left has nothing to give, and is waited for no more.
        assert!(me.give(FRIEND, GUN, late));
        assert!(me.say(&[9], late).is_empty() && me.giving.is_empty());
    }

    #[test]
    fn one_player_cannot_bury_another_under_gifts() {
        let (mut me, now) = (Gifts::NEW, Instant::now());
        for id in 1..=500u16 {
            me.hear(FRIEND, &ShareMsg::Offer { to: ME, id, offer: MONEY }, now);
        }
        assert_eq!((me.held.len(), me.happened.len()), (HELD_BY_ONE, HELD_BY_ONE));
        for from in 3..=100 {
            me.hear(from, &ShareMsg::Offer { to: ME, id: 1, offer: MONEY }, now);
        }
        assert_eq!(me.held.len(), HELD_MOST);
        // An answer to what was not asked, or of another player, is none.
        assert!(me.give(FRIEND, GUN, now));
        me.happened.clear();
        me.hear(3, &ShareMsg::Answer { to: ME, id: 1, yes: true }, now);
        me.hear(FRIEND, &ShareMsg::Answer { to: ME, id: 9, yes: true }, now);
        assert!(me.happened.is_empty() && me.giving.len() == 1);
    }
}
