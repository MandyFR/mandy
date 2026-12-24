// Who is hurt and who dies in the host's cars: included into `hook.rs`. Written for Leonida.
//
// A guest that shot a driver of the host's killed them here, and nothing came of it at the host's: a driver goes by a number
// of their own ([`crate::coop::number_of`]), which only the engine's own list of streets gave to somebody, and that is not
// made for a guest that has a list of its own. Nor was a driver the host had shot any different at a guest's: they sat there
// alive, and drove on. And a passenger could not be hurt at a guest's at all.
//
// So the host keeps who sits in the cars it tells of by those numbers ([`the_rider`]), and says who of them is dead, a tenth
// of a second later at the most ([`who_is_dead`]). At a guest's those die in their seats, and one who is dead here alone is
// made again after a while ([`share_the_fate_of_the_hosts`]). What a guest's player does to one is told as that of anybody in
// the street ([`tell_harm_of_riders`]), and whatever else happens to one here is undone.

/// One who sits in one of the host's cars that are told of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rides {
    car: u32,
    seat: u8,
    ped: u64,
    /// The title's own number of them.
    number: u32,
}

static RIDES: Mutex<Vec<Rides>> = Mutex::new(Vec::new());

fn rides() -> std::sync::MutexGuard<'static, Vec<Rides>> {
    RIDES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The host's side: who a guest means by the number `net_id`, if that very one is still there.
fn the_rider(base: u64, rvas: &RvaTable, net_id: u32) -> Option<u64> {
    let one = *rides().iter().find(|r| crate::coop::number_of(r.car, r.seat) == net_id)?;
    (still_stands(base, rvas, one.ped, one.number) && !is_going(one.ped)).then_some(one.ped)
}

/// The host's side: in which of its cars somebody is dead, and in which seats, a bit each.
fn who_is_dead(base: u64, rvas: &RvaTable) -> Vec<(u32, u16)> {
    let mut dead: std::collections::BTreeMap<u32, u16> = std::collections::BTreeMap::new();
    for one in rides().iter().filter(|r| r.seat < 16) {
        if still_stands(base, rvas, one.ped, one.number) && is_ped_dead_safe(base, rvas, one.ped) {
            *dead.entry(one.car).or_default() |= 1 << one.seat;
        }
    }
    dead.into_iter().collect()
}

/// The host's side: who is hurt in its cars, by the number of each, and how many hundredths of their health are left.
fn who_is_hurt(base: u64, rvas: &RvaTable) -> Vec<(u32, u8)> {
    let left = |one: &Rides| {
        let there = still_stands(base, rvas, one.ped, one.number) && !is_ped_dead_safe(base, rvas, one.ped);
        let (is, most) = read_ped_health(base, rvas, one.ped).filter(|(_, most)| there && *most > 1.0)?;
        let left = (is / most * 100.0).round().clamp(1.0, 100.0) as u8;
        (left < 100).then_some((crate::coop::number_of(one.car, one.seat), left))
    };
    rides().iter().filter_map(left).collect()
}

// ---- A guest's side ----

/// The host's word that somebody has so many hundredths of their health left: whether that is one who sits in one of its cars
/// here. They have no more than that then.
fn hurts_a_rider(base: u64, rvas: &RvaTable, who: u32, left: u8) -> bool {
    let is_meant = |car: u32, seat: u8| crate::coop::number_of(car, seat) == who;
    let driver = drivers_here().iter().find(|d| is_meant(d.0, 0)).map(|d| d.2);
    let Some(ped) = driver.or_else(|| passengers().iter().find(|p| is_meant(p.0, p.2)).map(|p| p.3)) else { return false };
    let can_be = left != 0 && !is_ped_dead_safe(base, rvas, ped) && is_at_rest(base, rvas, ped);
    let Some((is, most)) = read_ped_health(base, rvas, ped).filter(|_| can_be) else { return true };
    let to = most * f32::from(left.min(100)) / 100.0;
    // (As with somebody on foot: not for a scratch.)
    if is - to >= 5.0 && apply_network_damage_to_ped(base, rvas, ped, is - to, false) {
        let mut all = COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner());
        all.iter_mut().filter(|d| d.1 == ped).for_each(|d| d.2 = d.2.min(to));
    }
    true
}

/// Somebody dead in one of the host's cars here, whose like at the host's lives, is given this long: what this player did to
/// them may be on its way.
const DEAD_ALONE_MS: u64 = 3_000;
/// Who is, with the title's number of each, and since when.
static DEAD_ALONE: Mutex<Vec<(u64, u32, u64)>> = Mutex::new(Vec::new());

/// How long this one has been dead here alone, by what `is` now.
fn dead_alone_for(ped: u64, number: u32, is: bool, now_ms: u64) -> u64 {
    let mut all = DEAD_ALONE.lock().unwrap_or_else(|e| e.into_inner());
    if !is {
        all.retain(|d| d.0 != ped);
        return 0;
    }
    if let Some(one) = all.iter().find(|d| (d.0, d.1) == (ped, number)) {
        return now_ms.saturating_sub(one.2);
    }
    all.retain(|d| d.0 != ped);
    all.push((ped, number, now_ms));
    0
}

/// Whether the host hears of harm to a passenger: one that says who is dead in its cars.
fn passengers_can_be_hurt() -> bool {
    crate::coop::leonida_dead_riders().is_some()
}

/// This one, in seat `seat` of the host's car `car`, can be hurt by this player's rounds, and what they took from them is
/// told from here on.
fn can_be_hurt(base: u64, rvas: &RvaTable, car: u32, seat: u8, ped: u64) {
    call_damage_proof(base, rvas, ped, false);
    let health = read_ped_health(base, rvas, ped).map_or(200.0, |(is, _)| is);
    let who = crate::coop::number_of(car, seat);
    let mut all = COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|d| d.0 != who && d.1 != ped);
    all.push((who, ped, health));
}

/// Those who sit in the host's cars here fare as those at the host's. Who is to be taken away, for somebody alive to take
/// their seat. (A host that does not say who is dead: nobody.)
fn share_the_fate_of_the_hosts(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], tick: u64, now_ms: u64) -> Vec<u64> {
    let Some(dead) = crate::coop::leonida_dead_riders() else { return Vec::new() };
    let looks = tick % SITS_LOOKED_AT == 0;
    if dead.is_empty() && !looks {
        return Vec::new();
    }
    let mut here: Vec<(u32, u8, u64)> = drivers_here().iter().map(|d| (d.0, 0, d.2)).collect();
    here.extend(passengers().iter().map(|p| (p.0, p.2, p.3)));
    here.retain(|one| trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, one.2));
    let mut gone = Vec::new();
    for (car, seat, ped) in here {
        let died = dead.get(&car).is_some_and(|seats| seats & 1 << seat.min(15) != 0);
        if !died && !looks {
            continue;
        }
        let is_dead = is_ped_dead_safe(base, rvas, ped);
        // (Nothing is asked of one the title is still making: at the next update.)
        if died && !is_dead && is_at_rest(base, rvas, ped) {
            // (What is told of their health ends here: it is the host's own word.)
            COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner()).retain(|d| d.1 != ped);
            call_damage_proof(base, rvas, ped, false);
            let _ = apply_network_damage_to_ped(base, rvas, ped, 500.0, true);
            continue;
        }
        if !died && !is_dead && seat != 0 {
            // (Seated before the host had said that it hears of it.)
            let known = COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|d| d.1 == ped);
            if !known {
                can_be_hurt(base, rvas, car, seat, ped);
            }
        }
        // (A wreck at the host's has whoever was in it when it blew up.)
        let wreck = || slots.iter().any(|s| s.is_veh && s.net_id == car && is_a_wreck_there(s));
        let alone = is_dead && !died && !wreck();
        if dead_alone_for(ped, entity_number(rvas, ped), alone, now_ms) >= DEAD_ALONE_MS {
            note_undone();
            gone.push(ped);
        }
    }
    if !gone.is_empty() {
        drivers_here().retain(|d| !gone.contains(&d.2));
        passengers().retain(|p| !gone.contains(&p.3));
        COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner()).retain(|d| !gone.contains(&d.1));
    }
    let mut all = DEAD_ALONE.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|d| !gone.contains(&d.0) && still_stands(base, rvas, d.0, d.1));
    gone
}

/// What this player did to who sits in the host's cars here is told, by `tell`: the number, how much, and whether they are
/// dead of it; false: it could not be, and is at the next look. The rest is undone, as for anybody in the street.
fn tell_harm_of_riders(base: u64, rvas: &RvaTable, now_ms: u64, mut tell: impl FnMut(u32, f32, bool) -> bool) {
    let mut all = COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner());
    all.retain_mut(|(who, ped, last)| {
        if *ped <= 0x10000 || !trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, *ped) {
            return false;
        }
        let dead = is_ped_dead_safe(base, rvas, *ped);
        let Some(is) = read_ped_health(base, rvas, *ped).map(|(is, _)| is).or(dead.then_some(0.0)) else { return true };
        let lost = *last - is;
        if !dead && lost < 1.0 {
            *last = is;
            return true;
        }
        if !driver_harm_is_theirs(rvas, *ped, now_ms) {
            if !dead {
                set_character_health(base, rvas, *ped, *last);
                note_undone();
            }
            return !dead;
        }
        let harm = (1.0..=5_000.0).contains(&lost).then_some(lost);
        let lethal = dead || is <= 0.5;
        if !tell(*who, harm.unwrap_or(last.clamp(1.0, 500.0)), lethal) {
            return true;
        }
        *last = is;
        !lethal
    });
}

#[cfg(test)]
mod leonida_riders_harm_tests {
    use super::fake_title::{self, BASE, Kind};
    use super::leonida_drivers_tests::{HERE, Street};
    use super::*;
    use crate::coop::{Rider, leonida_dead_riders_for_tests as died, leonida_riders_for_tests as say, number_of};

    fn rider(seat: u8) -> Rider {
        Rider { seat, model: 0xE0 + u64::from(seat), outfit: 0 }
    }

    fn dead(s: &Street, ped: u64) -> bool {
        is_ped_dead_safe(BASE, &s.t.table, ped)
    }

    /// The host shot a driver, and a passenger of another car: they die here in their seats, at the next update, and stay
    /// there. So does one whose car comes into reach after that.
    #[test]
    fn who_died_at_the_hosts_dies_here_in_their_seat() {
        let mut s = Street::new();
        let (car, taxi) = (s.car(40.0), s.car(50.0));
        say(1, vec![rider(0)]);
        say(2, vec![rider(0), rider(2)]);
        died(9, 1);
        s.updates(20);
        let [driver, drives, rides] = [(car, 0), (taxi, 0), (taxi, 2)].map(|(car, seat)| s.sits(car, seat).unwrap());
        assert!(![driver, drives, rides].iter().any(|ped| dead(&s, *ped)));
        died(1, 1);
        died(2, 1 << 2);
        s.updates(1);
        assert_eq!([driver, drives, rides].map(|ped| dead(&s, ped)), [true, false, true]);
        let asked = s.asked.len();
        s.updates(150);
        assert_eq!([(car, 0), (taxi, 0), (taxi, 2)].map(|(car, seat)| s.sits(car, seat)), [driver, drives, rides].map(Some));
        assert_eq!(s.asked.len(), asked, "nobody else for them");
        let late = s.car(60.0);
        say(3, vec![rider(0)]);
        died(3, 1);
        s.updates(12);
        assert!(s.sits(late, 0).is_some_and(|ped| dead(&s, ped)));
        // Somebody else drives it off.
        died(3, 0);
        s.updates(150);
        assert!(s.sits(late, 0).is_some_and(|ped| !dead(&s, ped)));
    }

    /// One who died here alone, in a crash that was none at the host's, is made again after three seconds; not in a wreck,
    /// nor with a host that does not say who is dead.
    #[test]
    fn who_is_dead_here_alone_is_made_again() {
        for (says, wreck, again) in [(true, false, true), (true, true, false), (false, false, false)] {
            let mut s = Street::new();
            let car = s.car(40.0);
            say(1, vec![rider(0)]);
            if says {
                died(9, 0);
            }
            s.updates(20);
            let was = s.sits(car, 0).unwrap();
            let number = fake_title::number(was);
            fake_title::set_health_to(was, 0.0);
            if wreck {
                s.slots[0].veh_flags |= crate::coop::WORLD_ENT_FLAG_VEH_WRECKED | crate::coop::WORLD_ENT_FLAG_VEH_ON_FIRE;
            }
            s.updates(80);
            assert!(s.sits(car, 0) == Some(was) && fake_title::number(was) == number, "what this player did may be on its way");
            s.updates(40);
            let now = s.sits(car, 0).unwrap();
            assert_eq!((fake_title::number(now) != number, dead(&s, now)), (again, !again), "{says} {wreck}");
        }
    }

    /// This player's rounds: what they took from the driver and from who sits beside is told, by the number of each, until
    /// it was; whatever else hurt them is undone.
    #[test]
    fn what_this_player_did_to_a_rider_is_told_and_the_rest_undone() {
        let mut s = Street::new();
        let (car, far) = (s.car(40.0), s.car(70.0));
        say(1, vec![rider(0), rider(1)]);
        say(2, vec![rider(0)]);
        died(9, 0);
        s.updates(20);
        let [driver, beside, other] = [(car, 0), (car, 1), (far, 0)].map(|(car, seat)| s.sits(car, seat).unwrap());
        assert!(fake_title::proofs(beside) == 0, "a passenger can be hurt");
        let at = fake_title::place(car);
        [driver, beside].iter().for_each(|ped| fake_title::set_place(*ped, at));
        fake_title::set_place(other, fake_title::place(far));
        *deeds() = Deeds::NONE;
        note_round(HERE, at, 5_000);
        fake_title::set_health_to(driver, 150.0);
        fake_title::set_health_to(beside, 0.0);
        fake_title::set_health_to(other, 90.0);
        let mut told = Vec::new();
        tell_harm_of_riders(BASE, &s.t.table, 5_100, |who, harm, lethal| {
            told.push((who, harm, lethal));
            false
        });
        let both = vec![(number_of(1, 0), 50.0, false), (number_of(1, 1), 200.0, true)];
        told.sort_by_key(|t| t.2);
        assert_eq!(told, both, "the session was busy");
        assert_eq!(fake_title::health(other), 200.0, "nobody shot at that one");
        for again in [both, vec![]] {
            told.clear();
            tell_harm_of_riders(BASE, &s.t.table, 5_200, |who, harm, lethal| {
                told.push((who, harm, lethal));
                true
            });
            told.sort_by_key(|t| t.2);
            assert_eq!(told, again);
        }
        *deeds() = Deeds::NONE;
    }

    /// With an older host nobody beside a driver can be hurt here: it would not hear of it.
    #[test]
    fn an_older_host_hears_of_drivers_alone() {
        let mut s = Street::new();
        let car = s.car(40.0);
        say(1, vec![rider(0), rider(1)]);
        s.updates(20);
        let [driver, beside] = [0, 1].map(|seat| s.sits(car, seat).unwrap());
        assert!(fake_title::proofs(driver) == 0 && fake_title::proofs(beside) != 0);
        let known = || COOP_WS_DRIVER_HP.lock().unwrap().iter().map(|d| d.0).collect::<Vec<_>>();
        assert_eq!(known(), [number_of(1, 0)]);
        // It says it after all.
        died(9, 0);
        s.updates(SITS_LOOKED_AT as usize);
        assert_eq!((fake_title::proofs(beside), known()), (0, vec![number_of(1, 0), number_of(1, 1)]));
    }

    /// Whom the host's player wounds is wounded here, and that is not told back as this player's doing. Nobody gets better by it.
    #[test]
    fn who_is_hurt_at_the_hosts_is_hurt_here() {
        let mut s = Street::new();
        let car = s.car(40.0);
        say(1, vec![rider(0), rider(1)]);
        died(9, 0);
        s.updates(20);
        let [driver, beside] = [0, 1].map(|seat| s.sits(car, seat).unwrap());
        let hurts = |who, left| hurts_a_rider(BASE, &s.t.table, who, left);
        assert_eq!([hurts(number_of(1, 0), 40), hurts(number_of(1, 1), 99), hurts(number_of(7, 0), 10)], [true, true, false]);
        assert_eq!([driver, beside].map(fake_title::health), [80.0, 200.0]);
        assert!(hurts(number_of(1, 0), 90) && fake_title::health(driver) == 80.0);
        *deeds() = Deeds::NONE;
        note_round(HERE, fake_title::place(driver), 5_000);
        tell_harm_of_riders(BASE, &s.t.table, 5_100, |who, harm, _| panic!("{who:x} {harm}"));
        *deeds() = Deeds::NONE;
    }

    /// The host's side: a guest means that driver, and that passenger, by the number it says, for as long as they are there;
    /// and who is dead is said by seat, a passenger too, who was taken for gone.
    #[test]
    fn the_host_knows_who_is_meant_and_says_who_is_dead() {
        let t = fake_title::title();
        let me = t.player(HERE);
        let car = t.make(Kind::Vehicle, [HERE[0] + 9.0, HERE[1], HERE[2]]);
        t.seats(car, 4);
        let [driver, beside] = [0, 1].map(|seat| {
            let ped = t.make(Kind::Ped, HERE);
            fake_title::set_model(ped, 0xE0);
            t.sit(ped, car, seat);
            ped
        });
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 0, driven: &[] };
        let look = || {
            let (said, rode) = who_rides(BASE, &t.table, HERE, &not, me);
            *rides() = rode;
            said.iter().map(|car| car.all.len()).sum::<usize>()
        };
        let number = fake_title::number(car);
        let meant = |seat| the_rider(BASE, &t.table, number_of(number, seat));
        assert_eq!((look(), [0, 1, 2].map(meant), who_is_dead(BASE, &t.table)), (2, [Some(driver), Some(beside), None], vec![]));
        fake_title::set_health_to(beside, 50.0);
        assert_eq!(who_is_hurt(BASE, &t.table), [(number_of(number, 1), 25)]);
        fake_title::set_health_to(beside, 0.0);
        assert_eq!((who_is_dead(BASE, &t.table), look(), who_is_hurt(BASE, &t.table)), (vec![(number, 0b10)], 2, vec![]));
        fake_title::set_health_to(driver, 0.0);
        assert_eq!(who_is_dead(BASE, &t.table), [(number, 0b11)]);
        // The driver got out: who sits beside is there still, until they get out too; and nobody looks into it after that.
        fake_title::is_out(driver);
        assert_eq!((look(), meant(0), meant(1)), (1, None, Some(beside)));
        fake_title::is_out(beside);
        assert_eq!((look(), look()), (0, 0));
        [driver, beside].iter().enumerate().for_each(|(seat, ped)| t.sit(*ped, car, seat));
        assert_eq!(look(), 2);
        // Another at the same address is not who was meant.
        fake_title::renumber(driver);
        assert_eq!((meant(0), who_is_dead(BASE, &t.table)), (None, vec![(number, 0b10)]));
        rides().clear();
    }
}
