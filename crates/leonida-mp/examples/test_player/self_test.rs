//! `--self-test`: each scenario against the simulated host, all at once, on this PC only.

use std::net::UdpSocket;
use std::time::Duration;

use leonida_invite::Secret;
use leonida_mp::{BagKind, Offer, OfferKind, PED_APPEARANCE_FLAG_STRIPPED, Reply, ThingKind, VEH_DMG_FLAG_REPAIRED, VEH_DMG_FLAG_WRECKED};

use crate::player::{
    CAR, FALLS_HIGH, HEIGHTS_STEP, HELICOPTER, JUMP_HIGH, PISTOL, PROTAGONISTS, Player, RADIUS_ON_FOOT, RADIUS_WITH_CAR,
    RADIUS_WITH_HELICOPTER,
};
use crate::sim_host::{DRIVES, Guest, HOST_CAR, HOSTS_DOOR, Plays, RACE_LENGTH, SILENCE, SimHost, clothes};
use crate::skid::AWAY;
use crate::visit::{DRIVEN_FOR, FAR, HIT, HITS};
use crate::{Config, Outfit, Scenario, run};

/// What must hold after a run: the players' view, then the host's.
type Check = fn(&[Player], &[Guest]) -> Result<(), String>;

struct Case {
    title: &'static str,
    scenario: Scenario,
    seconds: u64,
    players: usize,
    check: Check,
}

const SHORT_RIDE: &str = "passager, 2 places, trajet de 2 s";
const AS_THE_HOST: &str = "tenue hote";
const BARE: &str = "tenue nue";

const CASES: &[Case] = &[
    Case {
        title: "marche",
        scenario: Scenario::Walk,
        seconds: 12,
        players: 1,
        check: walk,
    },
    Case {
        title: "portes",
        scenario: Scenario::Doors,
        seconds: 18,
        players: 1,
        check: doors,
    },
    Case {
        title: "visee",
        scenario: Scenario::Aim,
        seconds: 6,
        players: 1,
        check: aim,
    },
    // The bottle, a second after the host is met and three more; then the grenade is in the hand.
    Case {
        title: "lance",
        scenario: Scenario::Throw,
        seconds: 8,
        players: 1,
        check: throws,
    },
    Case {
        title: "vehicule",
        scenario: Scenario::Drive,
        seconds: 12,
        players: 1,
        check: drive,
    },
    Case {
        title: "epave",
        scenario: Scenario::Wreck,
        seconds: 24,
        players: 1,
        check: wreck,
    },
    Case {
        title: "usure",
        scenario: Scenario::Wear,
        seconds: 20,
        players: 1,
        check: wear,
    },
    Case {
        title: "glisse",
        scenario: Scenario::Skid,
        seconds: 14,
        players: 1,
        check: skid,
    },
    // As far as the first stop.
    Case {
        title: "s-eloigne",
        scenario: Scenario::FarOff,
        seconds: 18,
        players: 1,
        check: far_off,
    },
    // Up and down again: the way to 260 m starts later than an automatic test may last.
    Case {
        title: "helico",
        scenario: Scenario::Fly,
        seconds: 12,
        players: 1,
        check: fly,
    },
    // One round, whole: it starts when the host is met, a second into the run.
    Case {
        title: "hauteur",
        scenario: Scenario::Heights,
        seconds: 19,
        players: 1,
        check: heights,
    },
    Case {
        title: "chute",
        scenario: Scenario::Falls,
        seconds: 30,
        players: 1,
        check: falls,
    },
    Case {
        title: "parachute",
        scenario: Scenario::Parachute,
        seconds: 32,
        players: 1,
        check: parachute,
    },
    Case {
        title: "course",
        scenario: Scenario::Race,
        seconds: 12,
        players: 1,
        check: race,
    },
    Case {
        title: "objets",
        scenario: Scenario::Things,
        seconds: 12,
        players: 1,
        check: things,
    },
    Case {
        title: "cadeau",
        scenario: Scenario::Gift,
        seconds: 9,
        players: 1,
        check: gift,
    },
    Case {
        title: "loin",
        scenario: Scenario::Far,
        seconds: 18,
        players: 1,
        check: far,
    },
    Case {
        title: "emprunt",
        scenario: Scenario::Borrow,
        seconds: 17,
        players: 2,
        check: borrow,
    },
    Case {
        title: "passager",
        scenario: Scenario::Ride,
        seconds: 14,
        players: 2,
        check: passenger,
    },
    Case {
        title: SHORT_RIDE,
        scenario: Scenario::Ride,
        seconds: 17,
        players: 2,
        check: short_ride,
    },
    Case {
        title: AS_THE_HOST,
        scenario: Scenario::Walk,
        seconds: 9,
        players: 1,
        check: as_the_host,
    },
    Case {
        title: BARE,
        scenario: Scenario::Walk,
        seconds: 9,
        players: 1,
        check: bare,
    },
    Case {
        title: "hostile-partage",
        scenario: Scenario::HostileShare,
        seconds: 5,
        players: 1,
        check: hostile_share,
    },
    Case {
        title: "chat",
        scenario: Scenario::Chat,
        seconds: 5,
        players: 1,
        check: chat,
    },
    Case {
        title: "muet",
        scenario: Scenario::Mute,
        seconds: 8,
        players: 1,
        check: mute,
    },
    Case {
        title: "coupure",
        scenario: Scenario::Vanish,
        seconds: 3,
        players: 1,
        check: vanish,
    },
    Case {
        title: "7 joueurs",
        scenario: Scenario::Walk,
        seconds: 5,
        players: 7,
        check: crowd,
    },
];

/// Runs every case and says how each went. True if all passed.
pub fn run_all() -> bool {
    println!("Auto-test avec un hôte simulé (sans le jeu), une vingtaine de secondes...");
    let results = std::thread::scope(|scope| {
        let mut running: Vec<_> = CASES
            .iter()
            .map(|case| (case.title, scope.spawn(move || run_case(case))))
            .collect();
        running.push(("hôte absent", scope.spawn(no_host)));
        running.push(("autre invitation", scope.spawn(|| turned_away(Secret::random()))));
        running.push(("sans invitation", scope.spawn(|| turned_away(None))));
        running
            .into_iter()
            .map(|(title, t)| {
                (
                    title,
                    t.join().unwrap_or_else(|_| Err("arrêt imprévu".into())),
                )
            })
            .collect::<Vec<_>>()
    });
    for (title, result) in &results {
        match result {
            Ok(seen) => println!("  ok     {title} : {seen}"),
            Err(why) => println!("  ÉCHEC  {title} : {why}"),
        }
    }
    let passed = results.iter().filter(|(_, r)| r.is_ok()).count();
    println!("{passed} réussis sur {}", results.len());
    passed == results.len()
}

fn run_case(case: &Case) -> Result<String, String> {
    run_case_late(case, Duration::ZERO)
}

/// With a host that says nothing before that long.
fn run_case_late(case: &Case, late: Duration) -> Result<String, String> {
    let plays = match case.scenario {
        Scenario::Race => Plays::Race,
        Scenario::Far => Plays::Visits,
        Scenario::Borrow => Plays::Car,
        Scenario::Ride => Plays::Rides,
        Scenario::Doors => Plays::Door,
        _ => Plays::Nothing,
    };
    let secret = Secret::random();
    let kept = secret.clone().ok_or("Windows ne donne pas de nombres au hasard")?;
    let host = SimHost::start_late(plays, kept, late).map_err(|e| format!("hôte simulé : {e}"))?;
    let config = Config {
        to: host.addr,
        secret,
        name: "Testeur".to_owned(),
        seconds: case.seconds,
        players: case.players,
        scenario: case.scenario,
        object: (case.scenario == Scenario::Things).then_some(0x0B1E),
        blow: None,
        weapon: None,
        outfit: match case.title {
            AS_THE_HOST => Outfit::Host,
            BARE => Outfit::Bare,
            _ => Outfit::Own,
        },
        places: if case.title == SHORT_RIDE { 2 } else { 4 },
        ride: (case.title == SHORT_RIDE).then_some(Duration::from_secs(2)),
        line: Default::default(),
        record: None,
    };
    let players = run(&config, false).map_err(|e| format!("faux joueur : {e}"))?;
    let players_ports_closed = case.scenario == Scenario::Vanish;
    let summary: Vec<String> = players.iter().map(Player::verdict).collect();
    let guests = if players_ports_closed {
        // The players are gone for good, as after a crash, when the host notices.
        let met = players.iter().all(Player::met_host);
        drop(players);
        std::thread::sleep(SILENCE + Duration::from_millis(500));
        let guests = host.finish();
        ensure(met, "l'hôte n'a pas répondu")?;
        common(&guests, case)?;
        (case.check)(&[], &guests)?;
        guests
    } else {
        std::thread::sleep(Duration::from_millis(200));
        let guests = host.finish();
        ensure(players.iter().all(Player::met_host), &summary.join(" ; "))?;
        ensure(
            players.iter().all(Player::has_ping),
            "pas de réponse au ping",
        )?;
        common(&guests, case)?;
        (case.check)(&players, &guests)?;
        guests
    };
    let g = &guests[0];
    Ok(format!(
        "{} états à {:.0}/s, {:.1} à {:.1} m de l'hôte, {:.1} m/s au plus",
        g.states,
        g.rate(),
        g.near,
        g.far,
        g.top_speed
    ))
}

fn ensure(ok: bool, why: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why.to_owned()) }
}

/// True of every scenario.
fn common(guests: &[Guest], case: &Case) -> Result<(), String> {
    let players = case.players;
    // Only the round of heights goes up at once, and runs on for the second it is not heard.
    let step = match case.scenario {
        Scenario::Heights => HEIGHTS_STEP + 2.0,
        Scenario::Falls => FALLS_HIGH + 2.0,
        Scenario::Parachute => JUMP_HIGH + 2.0,
        // (From beside the host into their car.)
        Scenario::Borrow | Scenario::Doors => 15.0,
        _ => 2.0,
    };
    ensure(
        guests.len() == players,
        &format!("{} joueurs vus sur {players}", guests.len()),
    )?;
    for g in guests {
        ensure(g.hellos >= 1 && g.pings >= 1, "HELLO ou ping absent")?;
        ensure(
            (20.0..=32.0).contains(&g.rate()),
            &format!("{:.1} états par seconde", g.rate()),
        )?;
        ensure(g.lost == 0, &format!("{} états perdus", g.lost))?;
        ensure(
            g.models.iter().all(|m| PROTAGONISTS.contains(m)),
            "modèle de personnage inconnu",
        )?;
        ensure(
            g.biggest_step < step,
            &format!("saut de {:.1} m", g.biggest_step),
        )?;
    }
    Ok(())
}

fn stays_at(g: &Guest, radius: f32) -> Result<(), String> {
    ensure(
        g.near > radius - 0.5 && g.far < radius + 0.5,
        &format!(
            "de {:.1} à {:.1} m de l'hôte au lieu de {radius} m",
            g.near, g.far
        ),
    )
}

fn walk(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    stays_at(g, RADIUS_ON_FOOT)?;
    ensure(
        g.walking > 100 && g.running > 50,
        "il doit marcher puis courir",
    )?;
    ensure(
        g.models == [PROTAGONISTS[1]],
        "il doit prendre l'autre protagoniste que l'hôte",
    )?;
    ensure(
        g.driving == 0 && g.shots == 0 && g.chats.is_empty() && g.outfits.is_empty(),
        "il ne doit que marcher",
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

/// Never with empty hands, though the host threw nothing: the bottle, held long before the throw, and the grenade after it.
fn throws(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(g.weapons == [0x517A_B3F0, 0xC24E_18BF], &format!("en main : {:x?}", g.weapons))?;
    ensure(g.empty_handed == 0, &format!("{} états sans rien en main", g.empty_handed))?;
    let whole = (30..=70).contains(&g.aiming) && (4..=15).contains(&g.trigger);
    ensure(whole, &format!("{} états qui visent, {} où le bras part", g.aiming, g.trigger))
}

fn aim(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    stays_at(g, RADIUS_ON_FOOT)?;
    ensure(
        g.aiming == g.states && g.trigger > 0,
        "il doit viser et presser la détente",
    )?;
    ensure(g.weapons == [PISTOL], "arme inattendue")?;
    ensure(
        (3..=4).contains(&g.shots),
        &format!("{} tirs en l'air", g.shots),
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

fn drive(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    stays_at(&guests[0], RADIUS_WITH_CAR)?;
    drives_between_walks(&guests[0])
}

fn drives_between_walks(g: &Guest) -> Result<(), String> {
    ensure(
        g.driving > 100 && g.walking > 100,
        "il doit conduire, à pied avant et après",
    )?;
    ensure(g.cars == [CAR], "véhicule inattendu")?;
    ensure(g.said_bye, "départ non annoncé")
}

fn wreck(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    drives_between_walks(g)?;
    // A wreck stands where it burned out, and the host strolls on: half a metre a second, for six seconds.
    let strolls = 0.5 * 6.0 + 0.5;
    ensure(
        (g.near - RADIUS_WITH_CAR).abs() < strolls && (g.far - RADIUS_WITH_CAR).abs() < strolls && g.far - g.near > 1.0,
        &format!("de {:.1} à {:.1} m de l'hôte", g.near, g.far),
    )?;
    // It blows up, is whole again, and both are said more than once.
    let mut said = guests[0].harms.clone();
    let times = said.len();
    said.dedup();
    ensure(said == [VEH_DMG_FLAG_WRECKED, VEH_DMG_FLAG_REPAIRED] && times >= 6, &format!("dit {times} fois : {said:?}"))
}

fn wear(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    drive(players, guests)?;
    let g = &guests[0];
    let falls = g.engines.windows(2).all(|w| w[1] <= w[0]);
    let least = g.engines.last().copied().unwrap_or(200);
    ensure(g.engines.len() > 30 && falls && least < 130, &format!("moteur dit {} fois, {least} sur 200 à la fin", g.engines.len()))
}

fn skid(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(g.driving > 200 && g.states > g.driving + 60, "il doit conduire, à pied avant")?;
    ensure(g.near < AWAY + 1.0 && g.far < 60.0, &format!("de {:.0} à {:.0} m de l'hôte", g.near, g.far))?;
    ensure(g.cars == [CAR] && g.said_bye, "véhicule inattendu, ou départ non annoncé")
}

fn far_off(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(g.driving > 200 && g.states > g.driving + 60, "il doit conduire, à pied avant")?;
    ensure(g.near < 14.0 && (190.0..205.0).contains(&g.far), &format!("de {:.0} à {:.0} m de l'hôte", g.near, g.far))?;
    ensure(g.cars == [CAR] && g.said_bye, "véhicule inattendu, ou départ non annoncé")
}

fn doors(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(g.boot_open > 100 && g.boot_open == g.driving, "il doit conduire coffre ouvert")?;
    ensure(g.doors.iter().all(|d| d.0 == HOSTS_DOOR), "une autre porte que celle de l'hôte")?;
    let mut rests: Vec<f32> = g.doors.iter().filter(|d| d.2).map(|d| d.1).collect();
    rests.dedup();
    ensure(rests.first() == Some(&0.0) && rests.len() >= 2, &format!("elle s'est arrêtée à {rests:?}"))?;
    let on_its_way = g.doors.iter().filter(|d| !d.2 && (0.1..0.75).contains(&d.1)).count();
    ensure(on_its_way >= 3, "elle doit bouger peu à peu")?;
    ensure(players[0].doors.heard >= 1, &players[0].doors.says())?;
    ensure(g.said_bye, "départ non annoncé")
}

fn far(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(g.far > FAR - 10.0 && g.near < 10.0, &format!("de {:.0} à {:.0} m de l'hôte", g.near, g.far))?;
    let said = players[0].visit.says();
    let least = 100.0 - f32::from(HITS) * HIT;
    ensure(players[0].visit.hurt() && said.contains(&format!("{least} %")), &said)?;
    ensure(g.said_bye, "départ non annoncé")
}

fn borrow(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    // The one who takes the car is gone before the other.
    let (g, witness) = (&guests[0], &guests[1]);
    ensure(players[0].borrowed.took() && !players[1].is_out(), players[0].borrowed.says())?;
    ensure(g.cars == [HOST_CAR] && witness.cars.is_empty(), "ce n'est pas la voiture de l'hôte")?;
    let states = DRIVEN_FOR.as_secs() as u32 * 25;
    ensure(g.driving > states && g.said_bye, &format!("conduite {} états, départ {}", g.driving, g.said_bye))?;
    ensure(players[1].share.host_cars == Some((1, 1)), &players[1].share.says_cars())
}

/// In the host's car, beside it, or 4 m away; never anything a game would not say.
fn rides_well(g: &Guest) -> Result<(), String> {
    ensure(g.odd_rides == 0 && g.driving == 0, &format!("{} états de passager faux", g.odd_rides))?;
    // The host's place is as old as the way of a packet.
    ensure(g.ride_off < 1.5, &format!("véhicule à {:.1} m de celui de l'hôte", g.ride_off))?;
    ensure(g.near < 1.2 && g.far < 6.0, &format!("de {:.1} à {:.1} m de l'hôte", g.near, g.far))?;
    ensure(g.said_bye, "départ non annoncé")
}

fn passenger(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    for (g, p) in guests.iter().zip(players) {
        rides_well(g)?;
        ensure((p.ride.keys, p.ride.seated, p.ride.outs) == (1, 1, 1), &p.ride.says())?;
        // It went along: slower than the car it would have been left behind.
        ensure(g.top_speed >= DRIVES / 2.0 - 0.5, &format!("{:.1} m/s au plus", g.top_speed))?;
    }
    // From the key on, until the host gets out; each in a place of its own.
    let mut seats: Vec<_> = guests.iter().map(|g| g.seats.clone()).collect();
    seats.sort();
    ensure(seats == [vec![-1, 1, -1], vec![-1, 2, -1]], &format!("places dites : {seats:?}"))
}

fn short_ride(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    // Out after 2 s, once the car has stopped, and in again: the host is at the wheel anew.
    let (rider, walker) = (&players[0].ride, &players[1].ride);
    ensure((rider.keys, rider.seated, rider.outs) == (2, 1, 1), &rider.says())?;
    ensure(walker.keys == 0, &walker.says())?;
    let mut seats: Vec<_> = guests.iter().map(|g| g.seats.clone()).collect();
    seats.sort();
    ensure(seats == [vec![-1], vec![-1, 1, -1, 1]], &format!("places dites : {seats:?}"))?;
    rides_well(guests.iter().find(|g| g.seats.len() > 1).ok_or("personne n'est monté")?)
}

/// What the player said it wears, without what it only said again, and how often it said it.
fn worn(g: &Guest) -> Result<Vec<&BagKind>, String> {
    let new: Vec<_> = g.outfits.iter().filter(|o| !o.1).collect();
    ensure(new.windows(2).all(|w| w[1].0 == w[0].0 + 1), "numéros de tenue faux")?;
    // Twice more after each change, and every 3.5 s.
    let again = g.outfits.len() - new.len();
    ensure((2 * new.len()..=2 * new.len() + 2).contains(&again), &format!("tenue redite {again} fois"))?;
    ensure(g.models == [PROTAGONISTS[0]], "il doit être le personnage de l'hôte")?;
    Ok(new.into_iter().map(|o| &o.2).collect())
}

fn as_the_host(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    ensure(worn(&guests[0])? == [&clothes(false), &clothes(true)], "ce n'est pas la tenue de l'hôte")?;
    ensure(players[0].wears.pieces() == Some(7), &players[0].wears.says())
}

fn bare(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let said = worn(&guests[0])?;
    // The host's change of clothes changes nothing here.
    let [BagKind::PedAppearance { items, appearance_flags, .. }] = said.as_slice() else {
        return Err(format!("{} tenues dites", said.len()));
    };
    ensure(items.is_empty() && *appearance_flags == PED_APPEARANCE_FLAG_STRIPPED, "il reste des vêtements")
}

fn fly(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    stays_at(g, RADIUS_WITH_HELICOPTER)?;
    ensure(
        g.driving > 100 && g.walking > 100,
        "il doit voler, à pied avant et après",
    )?;
    ensure(g.cars == [HELICOPTER], "appareil inattendu")?;
    ensure(g.high > 10.0, &format!("monté à {:.1} m seulement", g.high))?;
    ensure(g.said_bye, "départ non annoncé")
}

fn race(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(
        g.walking > 60 && g.driving > 60 && g.cars == [CAR],
        "il doit marcher puis courir en voiture",
    )?;
    ensure(g.race.len() > 10, &format!("{} nouvelles de la course", g.race.len()))?;
    let nearer = g.race.windows(2).all(|w| w[1].0 <= w[0].0 + 0.1);
    ensure(nearer, "il doit s'approcher de l'arrivée")?;
    ensure(g.race[0].0 > RACE_LENGTH - 10.0, "il part trop près de l'arrivée")?;
    let Some(done) = g.race.iter().find(|r| r.1) else {
        return Err("il n'est pas arrivé".to_owned());
    };
    ensure(done.0 <= 18.0 && done.2 > 1_000, "arrivée fausse")?;
    let kept = g.race.iter().skip_while(|r| !r.1).all(|r| r.1 && r.2 == done.2);
    ensure(kept, "son temps doit rester le même")?;
    ensure(g.said_bye, "départ non annoncé")
}

fn heights(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    stays_at(g, RADIUS_WITH_CAR)?;
    ensure(g.running > 90, "il doit courir sur la pente")?;
    ensure(
        (25..=50).contains(&g.jumping),
        &format!("{} états en saut", g.jumping),
    )?;
    ensure(
        (70..=110).contains(&g.driving),
        &format!("{} états en voiture", g.driving),
    )?;
    ensure(
        g.biggest_step >= HEIGHTS_STEP && (g.high - HEIGHTS_STEP).abs() < 0.1,
        &format!("monté à {:.1} m", g.high),
    )?;
    ensure(
        (0.9..=1.3).contains(&g.longest_wait),
        &format!("silence de {:.1} s", g.longest_wait),
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

fn falls(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(
        (g.high - FALLS_HIGH).abs() < 0.1,
        &format!("monté à {:.1} m", g.high),
    )?;
    // At 5 m/s and more: of 6 m the last 0.6 s, of 15 m the last 1.2, of 40 m the last 2.3.
    ensure(
        (110..=150).contains(&g.falling),
        &format!("{} états en chute", g.falling),
    )?;
    ensure(
        (75..=100).contains(&g.tumbling) && (35..=55).contains(&g.climbing),
        &format!("{} états à terre, {} en escalade", g.tumbling, g.climbing),
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

fn parachute(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(
        (g.high - JUMP_HIGH).abs() < 0.1,
        &format!("monté à {:.1} m", g.high),
    )?;
    ensure(
        g.air == [1, 2, 3, 1, 2, 3, 0],
        &format!("en l'air : {:?}", g.air),
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

fn things(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    let of = |kind| g.things.iter().filter(|t| t.0 == kind).map(|t| t.1).collect::<Vec<_>>();
    ensure(
        of(ThingKind::Vehicle) == [1, 0] && of(ThingKind::Object) == [1, 0],
        &format!("voiture et objet : {:?}", g.things),
    )?;
    ensure(
        g.things.first().is_some_and(|t| t.0 == ThingKind::Vehicle),
        "la voiture devait venir en premier",
    )?;
    ensure(
        (12..=40).contains(&g.shared),
        &format!("{} paquets de partage", g.shared),
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

fn gift(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    let weapon = Offer { kind: OfferKind::Weapon, item: PISTOL, amount: 60 };
    ensure(g.offers.first() == Some(&weapon), "l'arme n'est pas proposée")?;
    ensure(
        g.offers.iter().filter(|o| o.kind == OfferKind::Money).count() == 2,
        &format!("cadeaux : {:?}", g.offers),
    )?;
    ensure(
        players[0].share.answers == [Reply::Yes, Reply::No],
        "l'arme devait être prise et l'argent refusé",
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

/// The simulated host only has to stay up; what the game's own host makes of it is tested there
/// (`leonida-coop`, `guard.rs`).
fn hostile_share(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(g.shared > 500, &format!("{} paquets de partage lus", g.shared))?;
    ensure(
        !g.offers.is_empty() && !g.things.is_empty(),
        "il ne partage rien",
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

fn chat(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(
        g.chats == ["Bonjour, ici Testeur : message de test."],
        "message absent ou répété",
    )?;
    ensure(g.said_bye, "départ non annoncé")
}

fn mute(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(g.states < 40, "il devait se taire après une seconde")?;
    ensure(g.timed_out && !g.said_bye, "l'hôte devait l'oublier")
}

fn vanish(_: &[Player], guests: &[Guest]) -> Result<(), String> {
    let g = &guests[0];
    ensure(
        g.timed_out && !g.said_bye,
        "l'hôte devait l'oublier, sans départ annoncé",
    )
}

fn crowd(players: &[Player], guests: &[Guest]) -> Result<(), String> {
    let mut names: Vec<&str> = guests.iter().map(|g| g.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    ensure(names.len() == players.len(), "deux joueurs ont le même nom")?;
    ensure(guests.iter().all(|g| g.said_bye), "départ non annoncé")?;
    ensure(
        guests.iter().all(|g| stays_at(g, RADIUS_ON_FOOT).is_ok()),
        "un joueur s'éloigne",
    )?;
    // They leave one after the other: the first to go saw the six others.
    ensure(
        players[0].others_seen() == players.len() - 1,
        "les joueurs ne se voient pas tous",
    )
}

fn host_with(secret: &Option<Secret>, plays: Plays) -> Result<SimHost, String> {
    let secret = secret.clone().ok_or("Windows ne donne pas de nombres au hasard")?;
    SimHost::start(plays, secret).map_err(|e| format!("hôte simulé : {e}"))
}

/// With another session's invitation, or none as an older game: the host lets nobody in, and the
/// player says why.
fn turned_away(secret: Option<Secret>) -> Result<String, String> {
    let host = host_with(&Secret::random(), Plays::Nothing)?;
    let config = Config {
        to: host.addr,
        secret,
        name: "Testeur".to_owned(),
        seconds: 4,
        players: 1,
        scenario: Scenario::Walk,
        object: None,
        blow: None,
        weapon: None,
        outfit: Outfit::Own,
        places: 4,
        ride: None,
        line: Default::default(),
        record: None,
    };
    let players = run(&config, false).map_err(|e| format!("faux joueur : {e}"))?;
    ensure(host.finish().is_empty(), "l'hôte l'a laissé entrer")?;
    ensure(players[0].is_out() && !players[0].met_host(), "le refus n'est pas dit")?;
    Ok(players[0].verdict())
}

/// With nobody on the port, the player must say so and not claim a success.
fn no_host() -> Result<String, String> {
    let to = UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map_err(|e| format!("port libre : {e}"))?;
    let config = Config {
        to,
        secret: Secret::random(),
        name: "Testeur".to_owned(),
        seconds: 2,
        players: 1,
        scenario: Scenario::Walk,
        object: None,
        blow: None,
        weapon: None,
        outfit: Outfit::Own,
        places: 4,
        ride: None,
        line: Default::default(),
        record: None,
    };
    let players = run(&config, false).map_err(|e| format!("faux joueur : {e}"))?;
    ensure(!players[0].met_host(), "succès annoncé sans hôte")?;
    Ok(players[0].verdict())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host that is met three seconds late, as on a PC with too much to do, has the whole of each scenario all the same: its
    /// end was cut off.
    #[test]
    fn a_host_that_is_met_late_sees_the_end_too() {
        let whole = ["objets", "chat", "hauteur"].map(|title| CASES.iter().find(|c| c.title == title).unwrap());
        let went = std::thread::scope(|on| {
            whole.map(|case| on.spawn(move || run_case_late(case, Duration::from_secs(3)))).map(|t| t.join().unwrap())
        });
        assert!(went.iter().all(Result::is_ok), "{went:?}");
    }
}
