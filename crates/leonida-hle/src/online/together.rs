//! What the F4 menu's « Together » page does in a session, and what is held out to this player: the friends by name,
//! going to them, calling them, the effects, the game of tag, shared stars, and gifts, taken with a key or from that
//! page. The rules are the engine's (`leonida_coop::guard`, `gifts`); this says them in the player's words.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use leonida_coop::gifts::{self, Happened};
use leonida_coop::hook::{self, TogetherAsk};
use leonida_coop::{coop, guard};

pub use leonida_coop::hook::{LEONIDA_CASH_MOST as CASH_MOST, TogetherSaid};
pub use leonida_coop::{Offer, OfferKind};

use super::{format, hosting, printable, t};
use crate::modules::gameinput::mouse;

/// The letters of a name shown here.
const NAME: usize = 24;
/// The rounds that go with a weapon.
const ROUNDS: u32 = 250;
/// How long the game of tag lasts, in seconds.
const TAG_FOR: u32 = 180;
/// When what is held out is told a second time.
const REMIND_AFTER: Duration = Duration::from_secs(9);

/// The others, by the number the engine has of them, as the title's last update left the session.
pub fn friends() -> Vec<(u32, String)> {
    let view = super::share::on().then(coop::hud_view).flatten();
    view.map(|v| v.players.iter().map(|p| (p.id, printable(&p.name, NAME))).collect()).unwrap_or_default()
}

fn name_of(id: u32) -> String {
    friends().into_iter().find(|f| f.0 == id).map_or_else(|| "?".to_owned(), |f| f.1)
}

/// Whether this player hosts, and so decides for everyone: effects, tag, shared stars.
pub fn decides() -> bool {
    hosting()
}

/// This player beside player `id`, at the title's next update.
pub fn go_to(id: u32) {
    hook::leonida_ask_together(TogetherAsk::GoTo(id));
}

/// The others beside this player: those of a host come, others are asked.
pub fn bring() {
    hook::leonida_ask_together(TogetherAsk::Bring);
}

/// The effect number `at` of [`guard::EFFECTS`], for everyone.
pub fn effect(at: usize) {
    if let Some(id) = guard::EFFECTS.get(at) {
        hook::leonida_ask_together(TogetherAsk::Effect(*id));
    }
}

pub fn effects_off() {
    hook::leonida_ask_together(TogetherAsk::EffectsOff);
}

/// What came of the last thing asked, once.
pub fn said() -> Option<TogetherSaid> {
    hook::leonida_together_said()
}

pub fn tagging() -> bool {
    coop::party_hud_snapshot().tag_active
}

pub fn set_tagging(on: bool) -> bool {
    if on { coop::start_infected_tag(TAG_FOR, 0) } else { coop::stop_infected_tag() }
}

/// Whether the stars of one are everybody's.
pub fn stars_shared() -> bool {
    coop::effective_shared_wanted()
}

pub fn share_stars(on: bool) {
    if decides() {
        coop::set_shared_wanted(on);
    }
}

/// What a player can give another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gift {
    /// Another of the weapon in this player's hand, with its rounds.
    Weapon,
    Heal,
    Money(u32),
}

/// What came of [`give`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Given {
    Asked,
    /// No weapon in this player's hand.
    EmptyHand,
    /// One that is not on the menu's list: nobody is given it.
    NotThisOne,
    /// They have not answered to that yet, or to too much else.
    Waits,
}

/// Holds `gift` out to player `to`. Nothing leaves this player's own pockets.
pub fn give(to: u32, gift: Gift) -> Given {
    let plain = |kind| Offer { kind, item: 0, amount: 0 };
    let offer = match gift {
        Gift::Weapon => match weapon_to_give(hook::leonida_weapon_in_hand()) {
            Ok(offer) => offer,
            Err(why) => return why,
        },
        Gift::Heal => plain(OfferKind::Health),
        Gift::Money(amount) => Offer { amount, ..plain(OfferKind::Money) },
    };
    if super::share::on() && gifts::give(to, offer) { Given::Asked } else { Given::Waits }
}

/// The weapon in this player's hand, held out: one of the menu's list, or none.
fn weapon_to_give(item: u32) -> Result<Offer, Given> {
    if item == 0 {
        return Err(Given::EmptyHand);
    }
    if weapon(item).is_none() {
        tracing::info!("online: weapon {item:08x} is not on the menu's list: it is not held out to anybody");
        return Err(Given::NotThisOne);
    }
    Ok(Offer { kind: OfferKind::Weapon, item, amount: ROUNDS })
}

/// The offer in the player's words.
fn words(offer: Offer) -> String {
    match offer.kind {
        OfferKind::Weapon => weapon(offer.item).map_or_else(|| t("online.gift.weapon").to_owned(), str::to_owned),
        OfferKind::Money => format("online.gift.money", &[&offer.amount]),
        _ => t("online.gift.heal").to_owned(),
    }
}

fn weapon(hash: u32) -> Option<&'static str> {
    leonida_menu::weapons::named(hash).map(|w| w.label)
}

/// What is held out to this player first, as it is said; else another's weapon at their feet.
pub fn held() -> Option<String> {
    let offer = gifts::held().map(|(from, offer)| held_text(&name_of(from), offer));
    offer.or_else(|| gifts::feet().map(weapon_words))
}

/// What [`held`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldAs {
    Gift,
    /// A friend calls this player to them.
    Call,
    /// A weapon on the ground, which nobody asks anything about.
    Ground,
}

pub fn held_as() -> Option<HeldAs> {
    match gifts::held() {
        Some((_, offer)) if offer.kind == OfferKind::Come => Some(HeldAs::Call),
        Some(_) => Some(HeldAs::Gift),
        None => gifts::feet().map(|_| HeldAs::Ground),
    }
}

fn weapon_words(hash: u32) -> String {
    words(Offer { kind: OfferKind::Weapon, item: hash, amount: 0 })
}

fn held_text(from: &str, offer: Offer) -> String {
    match offer.kind {
        OfferKind::Come => format("online.hud.calls", &[&from]),
        _ => format("online.hud.gives", &[&from, &words(offer)]),
    }
}

/// What this player took and does not have yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    pub offer: Offer,
    /// Who gives it and their number of it; none for a weapon off the ground.
    pub of: Option<(u32, u16)>,
}

/// The application's to give, on the title's thread ([`taken`], then [`given`]).
static TAKEN: Mutex<VecDeque<Taken>> = Mutex::new(VecDeque::new());

/// This player's yes or no to [`held`].
pub fn answer(yes: bool) -> bool {
    let Some((from, id, offer)) = gifts::answer(yes) else { return yes && gifts::pick_up() };
    match offer.kind {
        _ if !yes => {}
        OfferKind::Come => go_to(from),
        _ => lock(&TAKEN).push_back(Taken { offer, of: Some((from, id)) }),
    }
    true
}

/// The next of what this player took, once.
pub fn taken() -> Option<Taken> {
    TAKEN.try_lock().ok().and_then(|mut t| t.pop_front())
}

/// The inventory of the character played and the cash in their pocket, by the title's own count, in a session or not. On
/// the title's thread.
pub fn pocket() -> Option<(usize, i64)> {
    let (base, table) = super::the_title()?;
    hook::leonida_pocket(base, &table).map(|(inventory, cash)| (inventory as usize, cash))
}

/// Asks the title for `dollars` more there ([`hook::leonida_ask_cash`]), in a session or not. On the title's thread.
pub fn ask_cash(dollars: u32) -> bool {
    super::the_title().is_some_and(|(base, table)| hook::leonida_ask_cash(base, &table, dollars))
}

/// Says over the game what came of something asked in F1, or in the F4 menu since closed.
pub fn tell(what: String) {
    crate::online_hud::tell(what);
}

/// What was taken is there, or the game could not give it: both players are told, over the game.
pub fn given(taken: Taken, there: bool) {
    if let Some((from, id)) = taken.of {
        gifts::given(from, id, there);
    }
    if !there {
        crate::online_hud::tell(format("online.hud.not_given", &[&words(taken.offer)]));
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The key that says yes, as shown; none when none does.
fn key_text() -> Option<String> {
    mouse::shown_binding("online_accept").filter(|key| key != "none" && key != "(unbound)")
}

/// A poll of the keyboard over the game: the key says yes to what is held out, when it goes down.
pub(crate) fn poll_key(raw_vks: &[u8], typing: bool) {
    static DOWN: AtomicBool = AtomicBool::new(false);
    if !super::active() {
        return;
    }
    let down = !typing && mouse::accept_key_held(raw_vks);
    if down && !DOWN.swap(down, Ordering::Relaxed) {
        answer(true);
    }
    DOWN.store(down, Ordering::Relaxed);
}

/// When what is held out is told again.
static REMIND: Mutex<Option<Instant>> = Mutex::new(None);
/// Who was « it » at the last look: this player (0), another, or nobody.
static IT: Mutex<Option<u32>> = Mutex::new(None);

/// What happened since the last step, said over the game.
pub(super) fn step() {
    let tell = crate::online_hud::tell;
    let ask = |what: String| match key_text() {
        Some(key) => format!("{what} ({})", format("online.hud.accept", &[&key])),
        // (F1 asks it too, for who has no F4 menu.)
        None if !leonida_menu::enabled() => format!("{what} ({})", mouse::key_name(mouse::menu_key())),
        None => format!("{what} ({})", crate::settings::trainer_key_text()),
    };
    let now = Instant::now();
    for happened in gifts::happened() {
        tell(match happened {
            Happened::AtFeet { weapon } => ask(weapon_words(weapon)),
            Happened::Got { offer } => {
                lock(&TAKEN).push_back(Taken { offer, of: None });
                continue;
            }
            Happened::Held { from, offer } => {
                *lock(&REMIND) = Some(now + REMIND_AFTER);
                ask(held_text(&name_of(from), offer))
            }
            Happened::Taken { by, .. } => format("online.hud.taken", &[&name_of(by)]),
            Happened::Refused { by, .. } => format("online.hud.refused", &[&name_of(by)]),
            Happened::NoAnswer { by, .. } => format("online.hud.no_answer", &[&name_of(by)]),
            Happened::Failed { by, .. } => format("online.hud.not_got", &[&name_of(by)]),
        });
    }
    let due = lock(&REMIND).take_if(|at| now >= *at).is_some();
    if due && let Some(what) = held() {
        tell(ask(what));
    }
    if let Some(host) = hook::leonida_summoned_by() {
        tell(format("online.hud.summoned", &[&printable(&host, NAME)]));
    }
    if let Some(it) = coop::leonida_tag()
        && std::mem::replace(&mut *lock(&IT), it) != it
        && super::shares_everything()
    {
        tell(match it {
            Some(0) => t("online.hud.tag.you").to_owned(),
            Some(id) => format("online.hud.tag.is", &[&name_of(id)]),
            None => t("online.hud.tag.over").to_owned(),
        });
    }
}

/// A session is over: nothing it left waits.
pub(super) fn forget() {
    lock(&TAKEN).clear();
    *lock(&REMIND) = None;
    *lock(&IT) = None;
}

/// For tests, `together:` and what follows it.
pub fn asked(what: &str) -> Result<String, String> {
    let friend = || friends().first().map(|f| f.0).ok_or("nobody else is here");
    match what.split(':').collect::<Vec<_>>()[..] {
        ["together"] => {}
        ["together", "goto"] => go_to(friend()?),
        ["together", "bring"] => bring(),
        ["together", "effect", n] => match n.parse() {
            Ok(n) if n < guard::EFFECTS.len() => effect(n),
            _ => effects_off(),
        },
        ["together", "tag", n @ ("0" | "1")] => {
            set_tagging(n == "1");
        }
        ["together", "stars", n @ ("0" | "1")] => share_stars(n == "1"),
        ["together", "give", what] => {
            let gift = match what {
                "weapon" => Gift::Weapon,
                "heal" => Gift::Heal,
                dollars => Gift::Money(dollars.parse().map_err(|_| "give: weapon, heal or dollars")?),
            };
            return Ok(format!("{:?}", give(friend()?, gift)));
        }
        ["together", "answer", n @ ("0" | "1")] => return Ok(format!("{}", answer(n == "1"))),
        _ => {
            return Err(format!(
                "{what}: not together, or together: goto, bring, effect:<0 to 8, off>, tag:<0 or 1>, stars:<0 or 1>, \
                 give:<weapon, heal or dollars>, answer:<0 or 1>"
            ));
        }
    }
    Ok(format!(
        "{} others, held out: {}, tag {}, stars {}",
        friends().len(),
        held().is_some(),
        tagging(),
        stars_shared()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gift_is_said_in_the_players_words() {
        let offer = |kind, item, amount| Offer { kind, item, amount };
        let gun = &leonida_menu::weapons::KINDS[0].1[0];
        assert!(held_text("Tweek", offer(OfferKind::Weapon, gun.hash, 9)).contains(gun.label));
        assert!(!held_text("Tweek", offer(OfferKind::Weapon, 1, 9)).contains("{"), "one we have no name of");
        let money = held_text("Tweek", offer(OfferKind::Money, 0, 5_000));
        assert!(money.starts_with("Tweek") && money.contains("5000"), "{money}");
        assert!(held_text("Tweek", offer(OfferKind::Come, 0, 0)).contains("Tweek"));
    }

    #[test]
    fn only_a_weapon_of_the_list_is_held_out() {
        let listed = leonida_menu::weapons::KINDS[0].1[0].hash;
        assert_eq!(weapon_to_give(listed), Ok(Offer { kind: OfferKind::Weapon, item: listed, amount: ROUNDS }));
        assert_eq!((weapon_to_give(0), weapon_to_give(0x11)), (Err(Given::EmptyHand), Err(Given::NotThisOne)));
    }

    /// What the game could not give is said to this player, whoever it came from.
    #[test]
    fn what_could_not_be_given_is_told() {
        let offer = Offer { kind: OfferKind::Money, item: 0, amount: 5_000 };
        let said = |there| crate::online_hud::said_by(|| given(Taken { offer, of: Some((5, 1)) }, there));
        assert!(said(true).is_empty());
        let said = said(false);
        assert!(said.len() == 1 && said[0].contains("5000"), "{said:?}");
    }

    #[test]
    fn alone_there_is_nobody_and_nothing_is_done() {
        assert!(friends().is_empty() && held().is_none() && held_as().is_none() && !answer(true) && taken().is_none());
        assert_eq!(give(5, Gift::Heal), Given::Waits);
        assert!(!set_tagging(true) && !tagging() && !stars_shared());
        share_stars(true);
        assert!(!coop::shared_wanted_enabled(), "no host, no rule");
        poll_key(b"U", false);
        for bad in ["together:effect", "together:give:gold", "together:goto", "together:x"] {
            assert!(asked(bad).is_err(), "{bad}");
        }
        assert_eq!(asked("together").as_deref(), Ok("0 others, held out: false, tag false, stars false"));
    }
}
