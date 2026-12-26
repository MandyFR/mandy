//! The F4 menu's Together page (`together.*`), in a session with other players only, and what this player took of what
//! they hold out: given here, on the title's thread, by the same functions as the menu's own Weapons and Player pages.
//! With the menu or without it (`online.rs`): what a friend gives is taken with a key or in F1. And, session or not, cash
//! the title is asked for ([`Money`]).

use std::sync::{Mutex, MutexGuard};
use std::sync::atomic::{AtomicBool, Ordering};

use leonida_hle::online::share::{self, ObjectSaid};
use leonida_hle::online::together::{self, Gift, Given, Offer, OfferKind, Taken, TogetherSaid, pocket};
use leonida_menu::model::Value;
use leonida_menu::together as page;

use super::{Game, effects, log, peds, weapons};

/// The title's updates between two looks at who is there.
const LOOK_EVERY: u64 = 10;

/// The page showed a session at the last look.
static SHOWN: AtomicBool = AtomicBool::new(false);

/// What came of something asked: in the menu while it is open, over the game for who asked in F1.
fn tell(line: &str, warns: bool) {
    if leonida_menu::is_open() {
        leonida_menu::knobs::tell(line, warns);
    } else {
        together::tell(leonida_menu::i18n_trainer::tr(line));
    }
}

/// Whether the page is to be looked at, in a session, and once after it, or cash the title was asked for. Waits for
/// nobody.
pub(super) fn waits(frame: u64) -> bool {
    (frame.is_multiple_of(LOOK_EVERY) && SHOWN.load(Ordering::Relaxed) && !share::on())
        || MONEY.try_lock().is_ok_and(|money| money.is_some())
}

/// Once an update of the title: what the page shows, what came of what was asked, and what this player took.
///
/// # Safety
/// On the title's thread, from the deferred call, in the world.
pub(super) unsafe fn step(game: &Game, frame: u64) {
    let on = share::on();
    let cash_waits = look_at_cash(frame);
    if !on && !SHOWN.load(Ordering::Relaxed) {
        return;
    }
    if frame.is_multiple_of(LOOK_EVERY) {
        SHOWN.store(on, Ordering::Relaxed);
        if on {
            // SAFETY: forwarded from this function's contract.
            share::own_people(&unsafe { peds::mine(game) });
        }
        page::set(on.then(|| page::Session {
            decides: together::decides(),
            friends: together::friends(),
            held: together::held(),
        }));
    }
    if !on {
        return;
    }
    if let Some(said) = share::object_said() {
        match said {
            ObjectSaid::Placed => {}
            ObjectSaid::Nothing => tell("No object close enough in front of you.", true),
            ObjectSaid::TooMany => tell("You have placed 20 already.", true),
            ObjectSaid::Not => tell("The game did not make it.", true),
        }
    }
    if let Some(said) = together::said() {
        match said {
            TogetherSaid::Asked => tell("They are asked.", false),
            TogetherSaid::NotThere => tell("They are not in the world now.", true),
            TogetherSaid::TooSoon => tell("Wait a moment.", true),
        }
    }
    if let Some(weapon) = share::weapon_put_away() {
        // SAFETY: forwarded from this function's contract.
        if let Ok(carried) = unsafe { weapons::carries(game, weapon) } {
            share::weapon_gone(weapon, !carried);
        }
    }
    // (One at a time, so that it is known whose the cash is.)
    if cash_waits {
        return;
    }
    if let Some(taken) = together::taken() {
        // SAFETY: forwarded from this function's contract.
        let done = unsafe { take(game, taken.offer, frame) };
        log(&format!("update {frame}: a gift taken: {done:?}"));
        tracing::info!("online: a gift taken ({:?}): {done:?}", taken.offer.kind);
        match done {
            Ok(Took::Later { before }) => {
                *money() = Some(Money { whose: Whose::Gift(taken), before, until: frame + MONEY_WAIT });
            }
            Ok(Took::There(_)) => together::given(taken, true),
            Ok(Took::Not(_)) | Err(_) => together::given(taken, false),
        }
    }
}

/// What came of a gift.
#[derive(Debug)]
enum Took {
    There(String),
    Not(String),
    /// The title was asked for cash; the player carried this much `before`.
    Later { before: i64 },
}

/// Cash the title was asked for: it comes some updates later.
#[derive(Clone, Copy, Debug)]
struct Money {
    whose: Whose,
    before: i64,
    until: u64,
}

/// Who asked for it.
#[derive(Clone, Copy, Debug)]
enum Whose {
    /// A friend's gift.
    Gift(Taken),
    /// The Player page's own item.
    Player,
}

static MONEY: Mutex<Option<Money>> = Mutex::new(None);
/// The updates the title may take to give it: a second or two.
const MONEY_WAIT: u64 = 90;

fn money() -> MutexGuard<'static, Option<Money>> {
    MONEY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether cash the title was asked for still waits; who asked is told once it is there or was not given.
fn look_at_cash(frame: u64) -> bool {
    let mut money = money();
    let Some(waits) = *money else { return false };
    let carried = pocket().map(|p| p.1);
    let Some(there) = waits.look(carried, frame) else { return true };
    *money = None;
    drop(money);
    let what = if there { "there" } else { "the game did not give it" };
    match waits.whose {
        Whose::Gift(taken) => {
            log(&format!("update {frame}: a gift of cash: {what}"));
            tracing::info!("online: a gift of cash: {what}");
            // (The session may be over: there is nobody to tell.)
            if share::on() {
                together::given(taken, there);
            }
        }
        Whose::Player => {
            log(&format!("update {frame}: cash asked of the game: {what}, {carried:?} $ carried"));
            match carried.filter(|_| there) {
                Some(now) => tell(&carries(now), false),
                None => tell(NOT_GIVEN, true),
            }
        }
    }
    false
}

const NOT_GIVEN: &str = "The game did not give the money.";

fn carries(dollars: i64) -> String {
    format!("You carry {dollars} $ now.")
}

/// The Player page's own item where there is no cash of the character's to write over: the title is asked for it, session or
/// not, and the player told what came of it, some updates later.
///
/// # Safety
/// As [`step`].
pub(super) unsafe fn cash_for_player(dollars: u32) -> Result<String, String> {
    let frame = super::FRAMES.load(Ordering::Relaxed);
    let done = ask_for_player(&mut money(), pocket().map(|p| p.1), || together::ask_cash(dollars), frame);
    match done {
        Ok(None) => Ok("the game is asked for it".into()),
        Ok(Some(carried)) => {
            tell(&carries(carried), false);
            Ok(format!("{carried} $ carried already"))
        }
        Err(line) => {
            tell(line, true);
            Err("the game took no request for it".into())
        }
    }
}

/// [`cash_for_player`] with what they carry by the title's count and how the title is asked: `None`, it was, and `money`
/// waits for it; else what they carry already, or what the player is told.
fn ask_for_player(
    money: &mut Option<Money>,
    carried: Option<i64>,
    ask: impl FnOnce() -> bool,
    frame: u64,
) -> Result<Option<i64>, &'static str> {
    if money.is_some() {
        return Err("Wait a moment.");
    }
    let before = carried.ok_or(NOT_GIVEN)?;
    if before >= together::CASH_MOST {
        return Ok(Some(before));
    }
    if !ask() {
        return Err(NOT_GIVEN);
    }
    *money = Some(Money { whose: Whose::Player, before, until: frame + MONEY_WAIT });
    Ok(None)
}

impl Money {
    /// Whether it is there, once that is known; `carried` by the title's own count.
    fn look(self, carried: Option<i64>, frame: u64) -> Option<bool> {
        match carried {
            Some(now) if now > self.before => Some(true),
            _ => (frame >= self.until).then_some(false),
        }
    }
}

/// # Safety
/// As [`step`].
unsafe fn take(game: &Game, offer: Offer, frame: u64) -> Result<Took, String> {
    match offer.kind {
        OfferKind::Weapon => {
            // SAFETY: forwarded from this function's contract.
            let (given, line) = unsafe { weapons::give_one(game, offer.item, offer.amount) }?;
            Ok(if given { Took::There(line) } else { Took::Not(line) })
        }
        OfferKind::Money => cash(game, offer.amount),
        OfferKind::Health => {
            // SAFETY: as above. (Here, and not asked of the menu's own work: that one is there with the menu alone.)
            unsafe { game.perform(&super::Request::Cheat(super::CHEAT_HEALTH), frame) }.map(Took::There)
        }
        other => Err(format!("{other:?} is not given")),
    }
}

/// Cash for the character played: more of what they carry, as the Player page's own item does it; and if they carry none,
/// or if the title does not count that as theirs, the title is asked to give it.
fn cash(game: &Game, dollars: u32) -> Result<Took, String> {
    let Some((inventory, before)) = pocket() else {
        // SAFETY: on the title's thread, by the contract of [`step`], this function's one way in.
        return unsafe { effects::add_cash(game, dollars) }.map(Took::There);
    };
    if before >= together::CASH_MOST {
        return Ok(Took::Not(format!("{before} $ carried already")));
    }
    // SAFETY: as above.
    let written = unsafe { effects::add_cash_of(game, inventory, dollars) };
    if let Ok(written) = &written {
        let now = pocket().map_or(before, |p| p.1);
        if now > before {
            return Ok(Took::There(format!("cash {before} -> {now} $")));
        }
        written.undo();
    }
    if together::ask_cash(dollars) {
        return Ok(Took::Later { before });
    }
    Err(match written {
        Err(why) => format!("{why}, and the game took no request for it"),
        Ok(_) => "the game does not count it as the player's, and took no request for it".into(),
    })
}

pub(super) fn available(id: &str) -> Option<Result<(), String>> {
    id.starts_with("together.").then(|| {
        if share::on() { Ok(()) } else { Err("Only in a session with other players.".to_owned()) }
    })
}

pub(super) fn value(id: &str) -> Option<Value> {
    Some(match id {
        "together.tag" => Value::Bool(together::tagging()),
        "together.stars" => Value::Bool(together::stars_shared()),
        _ => return None,
    })
}

pub(super) fn apply(id: &str, value: Value) -> Option<Result<Option<String>, String>> {
    let rest = id.strip_prefix("together.")?;
    if !share::on() {
        return Some(Err("Only in a session with other players.".into()));
    }
    let sent = Ok(Some("Sent to the game.".to_owned()));
    let gift = |gift| match page::to() {
        None => Err("Nobody else is here yet.".to_owned()),
        Some((to, _)) => match together::give(to, gift) {
            Given::Asked => Ok(Some("Your friend can take it now.".to_owned())),
            Given::EmptyHand => Err("Take the weapon in your hand first.".to_owned()),
            Given::NotThisOne => Err("This weapon cannot be given.".to_owned()),
            Given::Waits => Err("They have not answered to the last one yet.".to_owned()),
        },
    };
    Some(match (rest, value) {
        ("bring", _) => {
            together::bring();
            sent
        }
        ("yes" | "no", _) => {
            together::answer(rest == "yes");
            page::answered();
            sent
        }
        ("to", _) => {
            page::next();
            Ok(None)
        }
        ("give.weapon", _) => gift(Gift::Weapon),
        ("give.heal", _) => gift(Gift::Heal),
        ("tag", Value::Bool(on)) => {
            together::set_tagging(on);
            Ok(None)
        }
        ("stars", Value::Bool(on)) => {
            together::share_stars(on);
            Ok(None)
        }
        ("object", _) => {
            share::copy_object();
            sent
        }
        ("object.undo", _) => {
            share::take_objects(false);
            sent
        }
        ("effect.off", _) => {
            together::effects_off();
            sent
        }
        _ => match (rest.strip_prefix("goto."), rest.strip_prefix("give.money."), rest.strip_prefix("effect.")) {
            (Some(id), ..) => id.parse().map_or(Err("Nobody else is here yet.".into()), |id| {
                together::go_to(id);
                sent
            }),
            (_, Some(dollars), _) => gift(Gift::Money(dollars.parse().unwrap_or_default())),
            (.., Some(at)) => {
                together::effect(at.parse().unwrap_or(usize::MAX));
                sent
            }
            _ => return None,
        },
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A session was on at the last look.
    pub(in crate::game_actions) fn as_after_a_session() {
        SHOWN.store(true, Ordering::Relaxed);
    }

    /// Health is there when it is taken, whoever has the menu: it was asked of the menu's own work, which nobody did
    /// without it. A title without its cheats is not asked, and the player hears that it was not given.
    #[test]
    fn health_that_is_taken_is_given_at_once_and_refused_where_the_title_cannot() {
        use super::super::online::tests::{RUN, title_without};
        let offer = Offer { kind: OfferKind::Health, item: 0, amount: 0 };
        // SAFETY: a title of the tests' own.
        let done = unsafe { take(&title_without(&[]), offer, 7) };
        assert!(matches!(done, Ok(Took::There(_))), "{done:?}");
        assert_eq!(RUN.swap(u32::MAX, Ordering::SeqCst), super::super::CHEAT_HEALTH);
        let bare = Game { sites: Default::default(), ..title_without(&[]) };
        // SAFETY: as above.
        assert!(unsafe { take(&bare, offer, 7) }.is_err());
        assert_eq!(RUN.load(Ordering::SeqCst), u32::MAX);
    }

    /// The title gives the cash some updates after it was asked, or not at all.
    #[test]
    fn cash_is_there_once_the_title_counts_it_and_given_up_after_a_while() {
        let offer = Offer { kind: OfferKind::Money, item: 0, amount: 5_000 };
        let money = Money { whose: Whose::Gift(Taken { offer, of: Some((5, 1)) }), before: 0, until: 190 };
        assert_eq!([money.look(Some(0), 100), money.look(None, 189)], [None, None], "not yet");
        assert_eq!(money.look(Some(5_000), 101), Some(true));
        assert_eq!(money.look(Some(10), 101), Some(true), "they spent some meanwhile");
        assert_eq!([money.look(Some(0), 190), money.look(None, 500)], [Some(false); 2]);
    }

    /// The Player page's item for who carries nothing: the title is asked once, and never while something is on its way.
    #[test]
    fn who_carries_nothing_has_the_title_asked_once_from_the_player_page() {
        let mut money = None;
        assert_eq!(ask_for_player(&mut money, None, || panic!("asked"), 100), Err(NOT_GIVEN), "no character now");
        assert_eq!(ask_for_player(&mut money, Some(20_000), || panic!("asked"), 100), Ok(Some(20_000)));
        assert_eq!(ask_for_player(&mut money, Some(0), || false, 100), Err(NOT_GIVEN));
        assert!(money.is_none(), "nothing is waited for");
        assert_eq!(ask_for_player(&mut money, Some(0), || true, 100), Ok(None));
        let waits = money.expect("it is waited for");
        assert!(matches!(waits.whose, Whose::Player));
        assert_eq!([waits.look(Some(0), 189), waits.look(Some(20_000), 104), waits.look(Some(0), 190)], [None, Some(true), Some(false)]);
        assert_eq!(ask_for_player(&mut money, Some(0), || panic!("asked"), 101), Err("Wait a moment."));
        // What the player is told reads in their language.
        for line in [carries(20_000).as_str(), NOT_GIVEN, "Wait a moment."] {
            assert_ne!(leonida_menu::i18n_trainer::tr_in("fr", line), line);
        }
    }
}
