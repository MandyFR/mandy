//! The Together page: what the players of a session do with each other. It is on the main page only while the runtime
//! says there is a session ([`set`]), with what the page needs of it; what its lines do is the runtime's (`together.*`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::model::{Item, Kind};
use crate::shelf::lasting;

/// The session as the page shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// This player hosts: the effects, the game of tag and the stars are theirs to choose.
    pub decides: bool,
    /// The others: the engine's number and the name.
    pub friends: Vec<(u32, String)>,
    /// What is held out to this player, in the language shown.
    pub held: Option<String>,
}

struct State {
    session: Option<Session>,
    /// The number of the friend gifts go to.
    to: u32,
}

static STATE: Mutex<State> = Mutex::new(State { session: None, to: 0 });
/// Grows when a session begins or ends: the main page changes then.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The session now; none without one.
pub fn set(session: Option<Session>) {
    let mut state = state();
    if state.session.is_some() != session.is_some() {
        GENERATION.fetch_add(1, Ordering::Release);
    }
    state.session = session;
}

pub(crate) fn on() -> bool {
    state().session.is_some()
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

impl State {
    fn chosen(&self) -> Option<(u32, String)> {
        let friends = &self.session.as_ref()?.friends;
        friends.iter().find(|f| f.0 == self.to).or(friends.first()).cloned()
    }
}

/// Who gifts go to: the friend chosen, else the first.
pub fn to() -> Option<(u32, String)> {
    state().chosen()
}

/// Chooses the next friend.
pub fn next() {
    let mut state = state();
    let now = state.chosen();
    let Some(friends) = state.session.as_ref().map(|s| &s.friends) else { return };
    let at = friends.iter().position(|f| now.as_ref().is_some_and(|n| n.0 == f.0)).unwrap_or(0);
    if let Some(next) = friends.get((at + 1) % friends.len().max(1)).map(|f| f.0) {
        state.to = next;
    }
}

/// What was held out is answered: not shown again until the runtime says so.
pub fn answered() {
    if let Some(session) = &mut state().session {
        session.held = None;
    }
}

const fn action(id: &'static str, label: &'static str, help: &'static str) -> Item {
    Item::new(id, label, help, Kind::Action)
}

/// The pages the page opens, by their place in the menu.
#[derive(Clone, Copy)]
pub(crate) struct Pages {
    pub(crate) go_to: usize,
    pub(crate) give: usize,
    pub(crate) effects: usize,
}

pub(crate) fn items(pages: Pages) -> Vec<Item> {
    let Some(session) = state().session.clone() else { return Vec::new() };
    let mut out = Vec::new();
    if let Some(held) = &session.held {
        out.push(action("together.yes", "Accept", lasting(held)));
        out.push(action("together.no", "Refuse", lasting(held)));
    }
    let page = |id, label, help, to| Item::new(id, label, help, Kind::Submenu(to));
    let toggle = |id, label, help| Item::new(id, label, help, Kind::Toggle);
    out.push(page("go.together.goto", "Go to a player", "You are put beside them.", pages.go_to));
    out.push(action("together.bring", "Bring everyone here", "Your friends come beside you."));
    out.push(page("go.together.give", "Give something", "Your friend takes it or not. You lose nothing.", pages.give));
    if session.decides {
        out.push(page("go.together.effects", "Effects for everyone", "They end by themselves.", pages.effects));
        out.push(toggle("together.tag", "Game of tag", "Come close to a friend to pass it on. 3 minutes."));
        out.push(toggle("together.stars", "Shared stars", "When one of you is wanted, all of you are."));
    }
    out.push(action("together.object", "Copy the object ahead", "Another of the closest one in front of you, for all to see."));
    out.push(action("together.object.undo", "Remove my last object", "All of them go at the end of the session."));
    out
}

pub(crate) fn go_to_items() -> Vec<Item> {
    let friends = state().session.as_ref().map(|s| s.friends.clone()).unwrap_or_default();
    let one = |(id, name): (u32, String)| action(lasting(&format!("together.goto.{id}")), lasting(&name), "You are put beside them.");
    friends.into_iter().map(one).collect()
}

pub(crate) fn give_items() -> Vec<Item> {
    let Some((_, name)) = to() else { return Vec::new() };
    vec![
        action("together.to", lasting(&format!("To: {name}")), "Press again for another friend."),
        action("together.give.weapon", "The weapon in your hand", "With its ammunition. You keep yours."),
        action("together.give.heal", "Heal and armour", "Full health and armour."),
        action("together.give.money.5000", "Money: 5 000 $", "20 000 $ at most in their pocket."),
        action("together.give.money.20000", "Money: 20 000 $", "20 000 $ at most in their pocket."),
    ]
}

/// The effects, in the order of the engine's (`leonida_coop::guard::EFFECTS`).
pub const EFFECTS: [&str; 9] = [
    "Coloured sky",
    "Moon gravity",
    "Slow motion",
    "Everything faster",
    "Tiny or giant",
    "The cars jump",
    "The cars change colour",
    "The passers-by change clothes",
    "Meteors",
];

pub(crate) fn effect_items() -> Vec<Item> {
    let one = |(at, label): (usize, &&'static str)| {
        action(lasting(&format!("together.effect.{at}")), label, "At everyone's.")
    };
    let mut out: Vec<Item> = EFFECTS.iter().enumerate().map(one).collect();
    out.push(action("together.effect.off", "Stop the effects", "At everyone's."));
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::i18n_trainer;

    /// One session at a time for the tests that show one.
    pub(crate) static ALONE: Mutex<()> = Mutex::new(());

    pub(crate) fn a_session(decides: bool) -> Session {
        let friends = vec![(7, "Tweek".to_owned()), (9, "Moon".to_owned())];
        Session { decides, friends, held: Some("Tweek te donne : 5000 $".to_owned()) }
    }

    #[test]
    fn the_page_is_short_and_a_guest_has_no_line_that_is_the_hosts() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let pages = Pages { go_to: 1, give: 2, effects: 3 };
        set(None);
        assert!(items(pages).is_empty() && go_to_items().is_empty() && give_items().is_empty() && to().is_none());
        let before = generation();
        set(Some(a_session(true)));
        set(Some(a_session(true)));
        assert_eq!(generation(), before + 1, "when it begins only");
        let ids = || items(pages).iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids()[..2], ["together.yes", "together.no"]);
        answered();
        assert_eq!(ids().len(), 8);
        // Who gifts go to: one after the other, and somebody who is there.
        assert_eq!(to().unwrap().1, "Tweek");
        next();
        assert_eq!((to().unwrap().0, give_items()[0].label), (9, "To: Moon"));
        next();
        assert_eq!(to().unwrap().0, 7);
        set(Some(Session { held: None, friends: vec![(9, "Moon".into())], decides: false }));
        assert_eq!(to().unwrap().0, 9, "the one chosen left");
        let guest = ids();
        assert!(guest.len() == 5 && !guest.iter().any(|id| id.contains("effect") || id.contains("tag") || id.contains("stars")));
        set(None);
    }

    #[test]
    fn every_text_of_it_is_translated() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        set(Some(Session { held: None, ..a_session(true) }));
        let mut all = items(Pages { go_to: 1, give: 2, effects: 3 });
        all.extend(give_items());
        all.extend(effect_items());
        set(None);
        for text in all.iter().flat_map(|i| [i.label, i.help]) {
            assert!(i18n_trainer::has(text) || i18n_trainer::tr_in("fr", text) != text, "{text}");
        }
        for text in ["Accept", "Refuse", "Together", "Nobody else is here yet."] {
            assert!(i18n_trainer::has(text), "{text}");
        }
    }
}
