//! The F4 menu's Together page (`together.*`), in a session with other players only, and what this player took of what
//! they hold out: given here, on the title's thread, by the same functions as the menu's own Weapons and Player pages.

use std::sync::atomic::{AtomicBool, Ordering};

use leonida_hle::online::share::{self, ObjectSaid};
use leonida_hle::online::together::{self, Gift, Given, Offer, OfferKind, TogetherSaid};
use leonida_menu::knobs::tell;
use leonida_menu::model::Value;
use leonida_menu::together as page;

use super::{Game, effects, log, peds, weapons};

/// The title's updates between two looks at who is there.
const LOOK_EVERY: u64 = 10;

/// The page showed a session at the last look.
static SHOWN: AtomicBool = AtomicBool::new(false);

/// Whether the page is to be looked at: in a session, and once after it. Lock-free.
pub(super) fn waits(frame: u64) -> bool {
    frame.is_multiple_of(LOOK_EVERY) && SHOWN.load(Ordering::Relaxed) && !share::on()
}

/// Once an update of the title: what the page shows, what came of what was asked, and what this player took.
///
/// # Safety
/// On the title's thread, from the deferred call, in the world.
pub(super) unsafe fn step(game: &Game, frame: u64) {
    let on = share::on();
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
    if let Some(offer) = together::taken() {
        // SAFETY: forwarded from this function's contract.
        let done = unsafe { take(game, offer) };
        log(&format!("update {frame}: a gift taken: {done:?}"));
    }
}

/// # Safety
/// As [`step`].
unsafe fn take(game: &Game, offer: Offer) -> Result<String, String> {
    match offer.kind {
        // SAFETY: forwarded from this function's contract.
        OfferKind::Weapon => unsafe { weapons::give_one(game, offer.item, offer.amount) },
        // SAFETY: as above.
        OfferKind::Money => unsafe { effects::add_cash(game, offer.amount) },
        OfferKind::Health => {
            super::ask(super::Request::Cheat(super::CHEAT_HEALTH));
            Ok("health and armour".into())
        }
        other => Err(format!("{other:?} is not given")),
    }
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
