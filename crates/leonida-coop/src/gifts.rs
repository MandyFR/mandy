//! What the players hold out to each other: a weapon, money, to come beside them. Written for
//! Leonida.
//!
//! Nothing gets into anybody's game by being sent: it waits for that player's yes, a few seconds,
//! and is gone if they say nothing. Nothing is taken from the giver either. The giver says it each
//! second until it is answered, and one who was asked answers each time it is said again, so that a
//! lost packet changes nothing. After a yes, the answer is what became of it in the game ([`given`]). What passes at all is `crate::guard`'s.
//!
//! A weapon another player put down is the other way round: this player asks for the one at their
//! feet, and its owner's word gives it, only while it is asked for.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use menyoo_mp_proto::{Offer, OfferKind, Reply, ShareMsg, Thing};

/// How long something is held out, and how often that is said.
pub const HELD_FOR: Duration = Duration::from_secs(20);
const SAID_EVERY: Duration = Duration::from_secs(1);
/// How long an answer is remembered: longer than the giver asks.
const ANSWERED_FOR: Duration = Duration::from_secs(60);
const CALLS_AGAIN: Duration = Duration::from_secs(10);
/// How long the game may take to give what was taken, before it is said that it could not.
const GIVEN_WITHIN: Duration = Duration::from_secs(6);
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
    /// They said yes, and their game could not give it to them.
    Failed { by: u32, offer: Offer },
    /// This weapon of another player's lies at this player's feet.
    AtFeet { weapon: u32 },
    /// The weapon asked for is this player's.
    Got { offer: Offer },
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
    /// None while the game is giving it, until `until`.
    reply: Option<Reply>,
    until: Instant,
    /// To be said (again).
    due: bool,
}

/// A weapon asked of its owner, who has not answered yet.
#[derive(Clone, Copy, Debug)]
struct Asking {
    owner: u32,
    id: u16,
    offer: Offer,
    until: Instant,
    said: Option<Instant>,
}

/// How long one is asked for, and how often.
const ASKING_FOR: Duration = Duration::from_secs(4);
const ASKED_EVERY: Duration = Duration::from_millis(400);

struct Gifts {
    last_id: u16,
    giving: Vec<Giving>,
    held: Vec<Held>,
    answered: Vec<Answered>,
    happened: Vec<Happened>,
    /// The weapon at this player's feet: whose, their number of it, and what it is.
    feet: Option<(u32, u16, Offer)>,
    asking: Option<Asking>,
    /// Weapons of this player's that others ask for, and what they are to be told.
    asked_for: Vec<(u32, u16)>,
    handed_over: Vec<(u32, u16)>,
}

impl Gifts {
    const NEW: Gifts = Gifts {
        last_id: 0,
        giving: Vec::new(),
        held: Vec::new(),
        answered: Vec::new(),
        happened: Vec::new(),
        feet: None,
        asking: None,
        asked_for: Vec::new(),
        handed_over: Vec::new(),
    };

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
                let was = |a: &&mut Answered| (a.from, a.id) == (from, id) && now < a.until;
                if let Some(a) = self.answered.iter_mut().find(was) {
                    a.due = id != 0;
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
            ShareMsg::Answer { id, reply, .. } => {
                if let Some(i) = self.giving.iter().position(|g| (g.to, g.id) == (from, id)) {
                    let Giving { offer, .. } = self.giving.remove(i);
                    self.happened.push(match reply {
                        Reply::Yes => Happened::Taken { by: from, offer },
                        Reply::No => Happened::Refused { by: from, offer },
                        Reply::Failed => Happened::Failed { by: from, offer },
                    });
                }
            }
            ShareMsg::Take { id, .. } => {
                if self.asked_for.len() < HELD_MOST && !self.asked_for.contains(&(from, id)) {
                    self.asked_for.push((from, id));
                }
            }
            ShareMsg::Taken { id, .. } => {
                if let Some(a) = self.asking.take_if(|a| (a.owner, a.id) == (from, id) && now < a.until) {
                    self.happened.push(Happened::Got { offer: a.offer });
                }
            }
            ShareMsg::Things { .. } => {}
        }
    }

    /// What lies at this player's feet now.
    fn at_feet(&mut self, weapon: Option<(u32, Thing)>) {
        let now = weapon.map(|(owner, t)| {
            let offer = Offer { kind: OfferKind::Weapon, item: t.item, amount: u32::from(t.amount) };
            (owner, t.id, offer)
        });
        // (Told again for another weapon, not for another number of rounds.)
        let what = |at: Option<(u32, u16, Offer)>| at.map(|(owner, id, offer)| (owner, id, offer.item));
        if what(now) != what(self.feet) {
            self.happened.extend(now.map(|(.., offer)| Happened::AtFeet { weapon: offer.item }));
        }
        self.feet = now;
    }

    /// Asks for the weapon at this player's feet.
    fn pick_up(&mut self, now: Instant) -> bool {
        let Some((owner, id, offer)) = self.feet else { return false };
        if self.asking.is_none_or(|a| now >= a.until) {
            self.asking = Some(Asking { owner, id, offer, until: now + ASKING_FOR, said: None });
        }
        true
    }

    /// What is held out to this player first.
    fn first(&self) -> Option<(u32, Offer)> {
        self.held.first().map(|h| (h.from, h.offer))
    }

    /// This player's answer to it: whose it is, under which number, and what they took, or refused. What they took and
    /// the game is to give is only answered once it did ([`Gifts::given`]).
    fn answer(&mut self, yes: bool, now: Instant) -> Option<(u32, u16, Offer)> {
        if self.held.is_empty() {
            return None;
        }
        let Held { from, id, offer, .. } = self.held.remove(0);
        // (0: an invitation of the original engine, which waits for no answer and says it with each packet: not asked
        // again for a while. After a yes, sooner: the next one may be from another place.)
        let (reply, kept) = match yes {
            true if id == 0 => (Some(Reply::Yes), CALLS_AGAIN),
            true if offer.kind != OfferKind::Come => (None, GIVEN_WITHIN),
            true => (Some(Reply::Yes), ANSWERED_FOR),
            false => (Some(Reply::No), ANSWERED_FOR),
        };
        self.answered.push(Answered { from, id, reply, until: now + kept, due: id != 0 });
        Some((from, id, offer))
    }

    /// What this player took of `from`, under their number `id`, is there, or could not be given.
    fn given(&mut self, from: u32, id: u16, there: bool, now: Instant) {
        let being_given = |a: &&mut Answered| (a.from, a.id, a.reply) == (from, id, None);
        if let Some(a) = self.answered.iter_mut().find(being_given) {
            a.reply = Some(if there { Reply::Yes } else { Reply::Failed });
            (a.until, a.due) = (now + ANSWERED_FOR, true);
        }
    }

    /// What is to be said now, the players being those `there`.
    fn say(&mut self, there: &[u32], now: Instant) -> Vec<ShareMsg> {
        self.held.retain(|h| now < h.until && there.contains(&h.from));
        for a in self.answered.iter_mut().filter(|a| a.reply.is_none() && now >= a.until) {
            (a.reply, a.until, a.due) = (Some(Reply::Failed), now + ANSWERED_FOR, true);
        }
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
        self.asking.take_if(|a| now >= a.until || !there.contains(&a.owner));
        if let Some(a) = &mut self.asking
            && a.said.is_none_or(|at| now.saturating_duration_since(at) >= ASKED_EVERY)
        {
            a.said = Some(now);
            out.push(ShareMsg::Take { owner: a.owner, id: a.id });
        }
        out.extend(self.handed_over.drain(..).map(|(by, id)| ShareMsg::Taken { by, id }));
        for a in self.answered.iter_mut().filter(|a| a.due) {
            if let Some(reply) = a.reply {
                a.due = false;
                out.push(ShareMsg::Answer { to: a.from, id: a.id, reply });
            }
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.giving.is_empty()
            && self.held.is_empty()
            && self.answered.is_empty()
            && self.asking.is_none()
            && self.feet.is_none()
            && self.asked_for.is_empty()
            && self.handed_over.is_empty()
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

/// This player's yes or no to [`held`], and what it was to: whose, their number of it, and the thing. What they took is
/// the application's to give, and to say what became of it: [`given`].
pub fn answer(yes: bool) -> Option<(u32, u16, Offer)> {
    if ANY.load(Ordering::Acquire) { with(|g| g.answer(yes, Instant::now())) } else { None }
}

/// What this player took of `from`, under their number `id`, is there, or the game could not give it: they are told.
pub fn given(from: u32, id: u16, there: bool) {
    with(|g| g.given(from, id, there, Instant::now()));
}

/// What happened since the last call.
pub fn happened() -> Vec<Happened> {
    if ANY.load(Ordering::Acquire) { with(|g| std::mem::take(&mut g.happened)) } else { Vec::new() }
}

/// The weapon at this player's feet, another's.
pub fn feet() -> Option<u32> {
    if ANY.load(Ordering::Acquire) { with(|g| g.feet.map(|f| f.2.item)) } else { None }
}

/// Asks its owner for it. False when there is none.
pub fn pick_up() -> bool {
    ANY.load(Ordering::Acquire) && with(|g| g.pick_up(Instant::now()))
}

pub(crate) fn at_feet(weapon: Option<(u32, Thing)>) {
    if weapon.is_some() || ANY.load(Ordering::Acquire) {
        with(|g| g.at_feet(weapon));
    }
}

/// The weapons of this player's that others ask for: who, and its number.
pub(crate) fn asked_for() -> Vec<(u32, u16)> {
    if ANY.load(Ordering::Acquire) { with(|g| std::mem::take(&mut g.asked_for)) } else { Vec::new() }
}

/// It is theirs, and they are told.
pub(crate) fn hand_over(by: u32, id: u16) {
    with(|g| g.handed_over.push((by, id)));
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
                assert_eq!(friend.answer(true, now), Some((ME, 1, MONEY)));
            }
            if s == 6 {
                assert_eq!(me.happened, [], "it is not there yet");
                friend.given(ME, 1, true, now);
            }
            talk((&mut friend, FRIEND), (&mut me, ME), now, s == 6);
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
        assert_eq!(friend.answer(false, start), Some((ME, 1, MONEY)));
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

    /// The friend's game cannot give it, or says nothing: who gave it is told, and not that they have it.
    #[test]
    fn what_a_game_could_not_give_is_told_to_who_gave_it() {
        for says in [true, false] {
            let (mut me, mut friend, start) = (Gifts::NEW, Gifts::NEW, Instant::now());
            assert!(me.give(FRIEND, MONEY, start));
            talk((&mut me, ME), (&mut friend, FRIEND), start, false);
            assert!(friend.answer(true, start).is_some());
            for ms in (0..=7_000).step_by(500) {
                let now = start + Duration::from_millis(ms);
                if says && ms == 1_000 {
                    friend.given(ME, 1, false, now);
                }
                talk((&mut me, ME), (&mut friend, FRIEND), now, false);
                talk((&mut friend, FRIEND), (&mut me, ME), now, false);
            }
            assert_eq!(me.happened, [Happened::Failed { by: FRIEND, offer: MONEY }]);
            // Too late to say another thing.
            friend.given(ME, 1, true, start + Duration::from_secs(8));
            assert!(friend.answered.iter().all(|a| a.reply == Some(Reply::Failed)));
        }
    }

    #[test]
    fn a_weapon_on_the_ground_is_given_by_its_owner_to_one_who_asks_for_it() {
        let (mut me, now) = (Gifts::NEW, Instant::now());
        let gun = Thing { id: 4, item: 77, amount: 30, ..Thing::default() };
        let taken = ShareMsg::Taken { by: ME, id: 4 };
        // Not asked for: whatever they say, it is not this player's.
        me.at_feet(Some((FRIEND, gun)));
        me.hear(FRIEND, &taken, now);
        assert_eq!(me.happened, [Happened::AtFeet { weapon: 77 }]);
        me.at_feet(Some((FRIEND, gun)));
        assert_eq!(me.happened.len(), 1, "told once");
        // Asked for: the owner's word, for that one, once.
        assert!(me.pick_up(now) && me.pick_up(now));
        assert_eq!(me.say(&[FRIEND], now), [ShareMsg::Take { owner: FRIEND, id: 4 }]);
        me.hear(3, &taken, now);
        me.hear(FRIEND, &ShareMsg::Taken { by: ME, id: 5 }, now);
        assert_eq!(me.happened.len(), 1);
        me.hear(FRIEND, &taken, now);
        me.hear(FRIEND, &taken, now);
        let offer = Offer { kind: OfferKind::Weapon, item: 77, amount: 30 };
        assert_eq!(me.happened[1..], [Happened::Got { offer }]);
        // No answer: asked for a while, and an answer after that is too late.
        assert!(me.pick_up(now));
        assert_eq!(me.say(&[FRIEND], now + ASKED_EVERY).len(), 1);
        let late = now + ASKING_FOR;
        me.hear(FRIEND, &taken, late);
        assert!(me.say(&[FRIEND], late).is_empty() && me.happened.len() == 2);
        me.at_feet(None);
        assert!(!me.pick_up(late) && me.is_empty());
        // The owner's side: each who asks is asked about once.
        for _ in 0..50 {
            me.hear(FRIEND, &ShareMsg::Take { owner: ME, id: 1 }, now);
        }
        assert_eq!(std::mem::take(&mut me.asked_for), [(FRIEND, 1)]);
    }

    /// An invitation of the original engine comes with each packet, and has no number of its own.
    #[test]
    fn a_no_to_an_invitation_without_a_number_holds() {
        let (mut me, start) = (Gifts::NEW, Instant::now());
        let come = Offer { kind: OfferKind::Come, item: 0, amount: 0 };
        let mut asked = |yes: bool, seconds: std::ops::Range<u64>| {
            let mut asked = 0;
            for ms in (seconds.start * 1_000..seconds.end * 1_000).step_by(100) {
                let now = start + Duration::from_millis(ms);
                me.hear(FRIEND, &ShareMsg::Offer { to: ME, id: 0, offer: come }, now);
                asked += u32::from(me.answer(yes, now).is_some());
                assert!(me.say(&[FRIEND], now).is_empty(), "nothing is answered to it");
            }
            assert_eq!(me.happened.drain(..).count(), asked as usize);
            asked
        };
        assert_eq!(asked(false, 0..59), 1, "no, once and for a minute");
        assert_eq!(asked(true, 61..70), 1);
        assert_eq!(asked(false, 72..80), 1, "after a yes they may be called to another place soon");
    }

    #[test]
    fn rounds_that_change_do_not_fill_the_messages() {
        let mut me = Gifts::NEW;
        for amount in 0..300 {
            me.at_feet(Some((FRIEND, Thing { id: 4, item: 77, amount, ..Thing::default() })));
        }
        assert_eq!(me.happened, [Happened::AtFeet { weapon: 77 }]);
        assert_eq!(me.feet.unwrap().2.amount, 299, "what is given is what is there now");
        me.at_feet(Some((FRIEND, Thing { id: 5, item: 77, ..Thing::default() })));
        assert_eq!(me.happened.len(), 2, "another one");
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
        me.hear(3, &ShareMsg::Answer { to: ME, id: 1, reply: Reply::Yes }, now);
        me.hear(FRIEND, &ShareMsg::Answer { to: ME, id: 9, reply: Reply::Yes }, now);
        assert!(me.happened.is_empty() && me.giving.len() == 1);
    }
}
