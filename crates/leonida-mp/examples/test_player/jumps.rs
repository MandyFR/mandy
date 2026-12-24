//! `--heberge SECRET --sauts N`: a guest brought across the map to the host, again and again.
//!
//! The host stands 800 m from the guest in a full street of its own, calls them to it with the message of the menu's
//! "Bring everybody to me", stays beside them for a while, and leaves for the place it came from. While they are apart it
//! says what a real host does: the streets around the guest are their own. As soon as they are near, theirs are the host's,
//! all of it at once. Each jump and what came of it is said with its time, as the game's log has it.

use std::f32::consts::TAU;

use leonida_mp::*;

use crate::hosts::{ahead, on_circle};
use crate::player::{CAR, PROTAGONISTS};

/// How far the other place is, when none is given.
const AWAY_M: f32 = 800.0;
/// The guest is with the host when they are this near.
const THERE_M: f32 = 60.0;
/// A called guest has this long to come.
const COMES_S: f32 = 15.0;
/// A real host's streets are a guest's from the first distance on, and until the second (`streets_are_shared`).
const SHARED_M: [f32; 2] = [200.0, 235.0];

pub const CARS: u32 = 60;
pub const PEOPLE: u32 = 40;
/// The numbers of the first car and the first person of a street; each time it is another one.
const FIRST_CAR: u32 = 2_000;
const FIRST_PERSON: u32 = 4_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wanted {
    pub many: u32,
    /// The other place, besides the one where the guest is met.
    pub to: Option<[f32; 3]>,
    /// How long they are apart, and together, in seconds.
    pub apart_s: f32,
    pub together_s: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Apart,
    Called,
    Together,
}

/// What the host does now.
#[derive(Clone, Debug, PartialEq)]
pub enum Does {
    /// It is there from now on.
    Goes([f32; 3]),
    /// It calls the others to it.
    Calls,
    Says(String),
}

pub struct Jumps {
    with: Wanted,
    /// Where the guest was met, and the other place.
    places: [[f32; 3]; 2],
    /// Which one the host is at.
    at: usize,
    /// The ways the other place may be, those not tried yet; none when it was given, or once the guest got there.
    ways: Vec<[f32; 2]>,
    step: Step,
    since: f32,
    pub called: u32,
    pub came: u32,
    pub over: bool,
    shares: bool,
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Jumps {
    /// The guest is at `met` first; `t` is now, in seconds.
    pub fn new(with: Wanted, met: [f32; 3], t: f32) -> Self {
        let ways = if with.to.is_some() { Vec::new() } else { vec![[-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]] };
        let other = with.to.unwrap_or([met[0], met[1] + AWAY_M, met[2]]);
        Self { with, places: [met, other], at: 1, ways, step: Step::Apart, since: t, called: 0, came: 0, over: false, shares: false }
    }

    pub fn place(&self) -> [f32; 3] {
        self.places[self.at]
    }

    /// Which street it is: another each time the host goes.
    pub fn street(&self) -> u32 {
        self.called
    }

    /// Whether the streets around the guest are the host's.
    pub fn shares(&mut self, guest: Option<[f32; 3]>) -> bool {
        let near_m = SHARED_M[usize::from(self.shares)];
        self.shares = guest.is_some_and(|g| flat(g, self.place()) <= near_m);
        self.shares
    }

    /// `guest`: where they say they are, `None` when nothing came of them for a while.
    pub fn step(&mut self, t: f32, guest: Option<[f32; 3]>) -> Vec<Does> {
        let (Some(guest), false) = (guest, self.over) else { return Vec::new() };
        let (for_s, apart_m) = (t - self.since, flat(guest, self.place()));
        match self.step {
            Step::Apart if for_s >= self.with.apart_s => {
                (self.step, self.since, self.called) = (Step::Called, t, self.called + 1);
                let what = format!("saut {}/{} : l'hôte appelle l'invité, à {apart_m:.0} m", self.called, self.with.many);
                vec![Does::Says(what), Does::Calls]
            }
            Step::Called if apart_m <= THERE_M => {
                (self.step, self.since, self.came) = (Step::Together, t, self.came + 1);
                // (Another way needs no trying any more; and the ground there is where the guest stands.)
                self.ways.clear();
                self.places[self.at][2] = guest[2];
                let what = format!("saut {} : l'invité est arrivé après {for_s:.1} s, à {apart_m:.0} m de l'hôte", self.called);
                vec![Does::Says(what)]
            }
            Step::Called if for_s >= COMES_S => {
                let mut does = vec![Does::Says(format!("saut {} : l'invité n'est PAS venu en {COMES_S:.0} s, il est à {apart_m:.0} m", self.called))];
                (self.step, self.since) = (Step::Apart, t);
                if let (1, Some(way)) = (self.at, self.ways.pop()) {
                    let met = self.places[0];
                    self.places[1] = [met[0] + AWAY_M * way[0], met[1] + AWAY_M * way[1], met[2]];
                    does.push(Does::Says("de l'eau ou un toit là-bas, sans doute : l'hôte essaie un autre côté (--vers X,Y,Z le fixe)".to_owned()));
                    does.push(Does::Goes(self.place()));
                }
                does.extend(self.ends());
                does
            }
            Step::Together if for_s >= self.with.together_s => {
                let ends = self.ends();
                if !ends.is_empty() {
                    return ends;
                }
                (self.step, self.since, self.at) = (Step::Apart, t, 1 - self.at);
                let what = format!("l'hôte s'en va, à {:.0} m de l'invité", flat(guest, self.place()));
                vec![Does::Says(what), Does::Goes(self.place())]
            }
            _ => Vec::new(),
        }
    }

    fn ends(&mut self) -> Vec<Does> {
        self.over = self.called >= self.with.many;
        if self.over { vec![Does::Says(self.verdict())] } else { Vec::new() }
    }

    pub fn verdict(&self) -> String {
        format!("SAUTS : {} faits sur {}, l'invité est arrivé {} fois", self.called, self.with.many, self.came)
    }
}

/// The street around the host, `t` seconds after the start: cars with somebody at the wheel in five rings, people on foot
/// in four nearer ones. `which`: another street has other numbers. `people`: their model.
pub fn street(middle: [f32; 3], t: f32, which: u32, people: Option<u64>) -> Vec<WorldSyncEntity> {
    let ring = |i: u32, rings: u32, all: u32| (i % rings, (i / rings) as f32 * TAU / (all / rings) as f32);
    let cars = (0..CARS).map(|i| {
        let (of, turn) = ring(i, 5, CARS);
        let (away, speed) = (30.0 + 12.0 * of as f32, 5.0 + of as f32);
        let (pos, heading_deg) = on_circle([middle[0], middle[1], middle[2] - 0.35], away, speed * t + turn * away);
        WorldSyncEntity {
            net_id: FIRST_CAR + which % 8 * 200 + i,
            is_veh: true,
            model_hash: CAR,
            pos,
            heading_deg,
            vel: ahead(heading_deg, speed),
            flags: WORLD_ENT_FLAG_HAS_DRIVER,
        }
    });
    let walkers = (0..PEOPLE).map(|i| {
        let (of, turn) = ring(i, 4, PEOPLE);
        let away = 14.0 + 3.5 * of as f32;
        let (pos, heading_deg) = on_circle(middle, away, 1.3 * t + turn * away);
        WorldSyncEntity {
            net_id: FIRST_PERSON + which % 8 * 200 + i,
            model_hash: people.unwrap_or(PROTAGONISTS[i as usize % 2]),
            pos,
            heading_deg,
            vel: ahead(heading_deg, 1.3),
            ..Default::default()
        }
    });
    cars.chain(walkers).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::{Hosting, run};
    use crate::line::Quality;
    use leonida_invite::{Door, Secret, Way};
    use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
    use std::time::{Duration, Instant};

    const MET: [f32; 3] = [-1_300.0, 800.0, 4.0];

    fn wanted(many: u32) -> Wanted {
        Wanted { many, to: None, apart_s: 20.0, together_s: 25.0 }
    }

    /// Plays `j` until it is over, with a guest who comes when `may` says so. What it said, and how long it took.
    fn plays(mut j: Jumps, may: impl Fn([f32; 3]) -> bool) -> (Vec<String>, f32) {
        let (mut guest, mut host, mut said, mut t) = (MET, j.place(), Vec::new(), 0.0);
        while !j.over && t < 10_000.0 {
            t += 0.1;
            for does in j.step(t, Some(guest)) {
                match does {
                    Does::Goes(to) => host = to,
                    Does::Calls if may(host) => guest = [host[0] + 4.0, host[1] + 4.0, host[2] + 1.0],
                    Does::Calls => {}
                    Does::Says(what) => said.push(what),
                }
            }
            let apart = flat(guest, host);
            assert!(j.shares(Some(guest)) == (apart < 200.0) && (apart < 30.0 || apart > 700.0), "{apart} m");
        }
        (said, t)
    }

    #[test]
    fn the_guest_is_called_from_one_place_to_the_other_so_many_times() {
        let (said, t) = plays(Jumps::new(wanted(4), MET, 0.0), |_| true);
        assert_eq!(said.iter().filter(|s| s.contains("appelle")).count(), 4);
        assert_eq!(said.last().unwrap(), "SAUTS : 4 faits sur 4, l'invité est arrivé 4 fois");
        assert!((4.0 * 45.0 - 1.0..4.0 * 45.0 + 3.0).contains(&t), "{t} s");
    }

    #[test]
    fn where_a_guest_cannot_come_another_way_is_tried() {
        // Water in the north and in the east.
        let (said, _) = plays(Jumps::new(wanted(6), MET, 0.0), |to| to[1] < MET[1] + 100.0 && to[0] < MET[0] + 100.0);
        assert_eq!(said.last().unwrap(), "SAUTS : 6 faits sur 6, l'invité est arrivé 4 fois", "{said:#?}");
        // A place that was given is not left for another.
        let to = Some([-500.0, 800.0, 4.0]);
        let (said, _) = plays(Jumps::new(Wanted { to, ..wanted(2) }, MET, 0.0), |to| to[0] < -1_000.0);
        assert!(said.last().unwrap().ends_with("arrivé 0 fois"), "{said:#?}");
    }

    #[test]
    fn nothing_goes_on_while_the_guest_says_nothing() {
        let mut j = Jumps::new(wanted(4), MET, 0.0);
        assert!((0..100).all(|t| j.step(t as f32, None).is_empty()) && !j.shares(None));
        assert_eq!(j.called, 0);
    }

    #[test]
    fn the_street_is_full_and_goes_on_and_another_has_other_numbers() {
        let (now, then) = (street(MET, 5.0, 1, None), street(MET, 5.1, 1, None));
        assert_eq!((now.iter().filter(|e| e.is_veh).count(), now.len()), (60, 100));
        for (i, (a, b)) in now.iter().zip(&then).enumerate() {
            let went = vec3_scale(vec3_sub(b.pos, a.pos), 10.0);
            assert!(a.net_id == b.net_id && vec3_dist(went, a.vel) < 0.3, "{went:?} m/s, {:?} said", a.vel);
            let near = now[..i].iter().map(|o| vec3_dist(o.pos, a.pos)).fold(f32::MAX, f32::min);
            assert!(near > if a.is_veh { 9.0 } else { 2.0 }, "{near} m between two");
        }
        assert!(street(MET, 5.0, 2, None).iter().all(|e| now.iter().all(|o| o.net_id != e.net_id)));
    }

    /// The host itself, and a bare guest that does as the game: goes where it is called.
    #[test]
    fn a_game_is_called_and_gets_the_street_only_when_it_is_there() {
        let secret = Secret::random().unwrap();
        let port = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        let hosting = Hosting {
            port,
            secret: secret.clone(),
            seconds: 1,
            frames: 28,
            line: Quality::default(),
            people: None,
            aircraft: 7,
            parked: 0,
            burns: false,
            brawls: false,
            carries: false,
            street: None,
            leaves: None,
            freezes: false,
            tape: None,
            jumps: Some(Wanted { many: 3, to: None, apart_s: 1.5, together_s: 2.5 }),
        };
        let host = std::thread::spawn(move || run(&hosting).unwrap());
        let to = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sock.set_nonblocking(true).unwrap();
        let mut door = Door::guest(secret, &[], 7, Way::Straight(to), 0).unwrap();
        let (began, mut buf, mut at) = (Instant::now(), [0; 2048], MET);
        // How far each call took them; the lists: (shared, how many), and what came of the streets while apart.
        let (mut went, mut lists, mut seen, mut astray) = (Vec::new(), Vec::new(), std::collections::BTreeSet::new(), 0);
        let mut is = [0.0; 3];
        while !host.is_finished() && began.elapsed() < Duration::from_secs(40) {
            let ms = began.elapsed().as_millis() as u64 + 1;
            while let Ok((n, _)) = sock.recv_from(&mut buf) {
                if leonida_invite::is_ours(&buf[..n]) {
                    door.hear(Way::Straight(to), false, &buf[..n], ms);
                } else if let Some(p) = door.opens(Way::Straight(to), &buf[..n], ms) {
                    match MycpPacket::decode(&p) {
                        Some(MycpPacket::State(s)) if s.flags & FLAG_IS_HOST != 0 => is = s.pos,
                        Some(MycpPacket::Event(CoopEvent { kind: CoopEventKind::SummonAll { pos }, .. })) => {
                            went.push(flat(pos, at));
                            at = [pos[0] + 4.0, pos[1] + 4.0, pos[2]];
                        }
                        Some(MycpPacket::Named(n)) => {
                            let all = (n.shares, n.vehicles.len(), n.people.len());
                            if lists.last() != Some(&all) {
                                lists.push(all);
                            }
                        }
                        Some(MycpPacket::WorldSync(w)) if flat(is, at) > 300.0 => astray += w.entities.len(),
                        Some(MycpPacket::WorldSync(w)) => seen.extend(w.entities.iter().map(|e| e.net_id)),
                        _ => {}
                    }
                }
            }
            door.step(ms);
            for (_, bytes) in door.take_out() {
                sock.send_to(&bytes, to).unwrap();
            }
            if let Some(id) = door.at(to) {
                let state = CoopStatePacket { peer_id: 7, pos: at, ..Default::default() };
                sock.send_to(&door.seals(id, &state.encode()).unwrap(), to).unwrap();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(host.join().unwrap(), "the guest came each time and is still there");
        assert!(went.len() == 3 && went.iter().all(|m| (700.0..900.0).contains(m)), "{went:?} m");
        let whole = (true, CARS as usize, PEOPLE as usize);
        assert!(lists.contains(&whole) && lists.contains(&(false, 0, 0)), "{lists:?}");
        assert!(lists.iter().all(|l| [whole, (false, 0, 0)].contains(l)), "{lists:?}");
        // (One packet may cross with the guest's own way.)
        assert!(seen.len() >= 200 && astray <= 100, "{} things of three streets, {astray} while apart", seen.len());
    }
}
