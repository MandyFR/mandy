//! Doors that talk to each other with no network: what is said goes from one to another, and the
//! tests lose some of it, say it again or say something else.

use std::net::Ipv4Addr;

use super::*;

const HOST: u32 = 10;
const ANA: u32 = 20;
const BOB: u32 = 30;
const EVE: u32 = 66;
const CODE: &[u8] = b"K7M9P2";

fn secret() -> Secret {
    Secret::parse("4HTQ-XB7P").unwrap()
}

fn wrong() -> Secret {
    Secret::parse("4HTQ-XB7Q").unwrap()
}

/// Where the player `id` is.
fn addr(id: u32) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::new(198, 51, 100, id as u8), 7788))
}

struct Pc {
    id: u32,
    at: SocketAddr,
    door: Door,
}

/// What was said: by whom, to whom, how.
type Said = (u32, u32, Way, Vec<u8>);

struct Net {
    now_ms: u64,
    pcs: Vec<Pc>,
    said: Vec<Said>,
    /// What is lost on the way.
    lose: Box<dyn FnMut(&Said) -> bool>,
    /// Each hears the others as games of this version.
    version: Option<u8>,
}

impl Net {
    fn direct() -> Self {
        let door = Door::host(secret(), &[], HOST).unwrap();
        Self::of(Pc {
            id: HOST,
            at: addr(HOST),
            door,
        })
    }

    fn room() -> Self {
        let door = Door::host(secret(), CODE, HOST).unwrap();
        Self::of(Pc {
            id: HOST,
            at: addr(HOST),
            door,
        })
    }

    fn of(host: Pc) -> Self {
        Self {
            now_ms: 1_000_000,
            pcs: vec![host],
            said: vec![],
            lose: Box::new(|_| false),
            version: None,
        }
    }

    /// A guest of a direct session, who knows the host's address.
    fn calls(&mut self, id: u32, secret: Secret) {
        let host = Way::Straight(addr(HOST));
        let door = Door::guest(secret, &[], id, host, 0).unwrap();
        self.pcs.push(Pc {
            id,
            at: addr(id),
            door,
        });
    }

    /// Somebody comes into the room: the relay tells everybody.
    fn enters(&mut self, id: u32, secret: Secret) {
        let host = self
            .pcs
            .iter()
            .find(|p| p.door.hosts)
            .map_or(HOST, |p| p.id);
        let mut door = Door::guest(secret, CODE, id, Way::Relay(host), host).unwrap();
        for p in &mut self.pcs {
            p.door.introduced(id, Some(addr(id).ip()), self.now_ms);
            door.introduced(p.id, Some(p.at.ip()), self.now_ms);
        }
        self.pcs.push(Pc {
            id,
            at: addr(id),
            door,
        });
    }

    fn door(&mut self, id: u32) -> &mut Door {
        &mut self.pcs.iter_mut().find(|p| p.id == id).unwrap().door
    }

    /// `ms` go by, an update every 16 ms.
    fn run(&mut self, ms: u64) {
        let until = self.now_ms + ms;
        while self.now_ms < until {
            // The slow derivation is done in real time.
            let from = std::time::Instant::now();
            while self.pcs.iter().any(|p| p.door.work.is_some()) && from.elapsed().as_secs() < 20 {
                for p in &mut self.pcs {
                    p.door.step(self.now_ms);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            self.now_ms += 16;
            for p in &mut self.pcs {
                p.door.step(self.now_ms);
            }
            self.carry();
        }
    }

    /// Everything said reaches who it is for.
    fn carry(&mut self) {
        let mut out = Vec::new();
        for p in &mut self.pcs {
            out.extend(
                p.door
                    .take_out()
                    .into_iter()
                    .map(|(way, b)| (p.id, p.at, way, b)),
            );
        }
        // In a room the relay says where each one is; the host of a direct session knows nobody.
        let room = self.pcs.iter().any(|p| !p.door.place.is_empty());
        for (from, at, way, mut bytes) in out {
            if let Some(version) = self.version {
                bytes[7] = version;
            }
            let known = room && at == addr(from);
            let there = |p: &&mut Pc| match way {
                Way::Straight(to) => p.at == to,
                Way::Relay(to) => p.id == to,
            };
            let Some(to) = self.pcs.iter_mut().find(there) else {
                continue;
            };
            let said = (from, to.id, way, bytes);
            if !(self.lose)(&said) {
                let from = match way {
                    Way::Straight(_) => Way::Straight(at),
                    Way::Relay(_) => Way::Relay(from),
                };
                to.door.hear(from, known, &said.3, self.now_ms);
            }
            self.said.push(said);
        }
    }

    /// `bytes` reach the host as if they came from there, and what it answers to that.
    fn host_hears(&mut self, from: Way, bytes: &[u8]) -> Vec<Packet> {
        let now = self.now_ms;
        let door = self.door(HOST);
        let before = door.take_out();
        door.hear(from, false, bytes, now);
        let answers = door.take_out();
        door.out = before;
        answers
            .iter()
            .filter_map(|(_, b)| Packet::decode(b))
            .collect()
    }
}

fn whats(bytes: &[u8]) -> u8 {
    bytes[8]
}

#[test]
fn a_guest_with_the_invitation_is_in_and_the_secret_is_never_said() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    assert!(net.door(ANA).is_in());
    assert_eq!(net.door(HOST).at(addr(ANA)), Some(ANA));
    assert_eq!(net.door(ANA).at(addr(HOST)), Some(HOST));
    let news = net.door(HOST).take_news();
    assert_eq!(
        news,
        [News::In {
            id: ANA,
            way: Way::Straight(addr(ANA)),
            new: true
        }]
    );
    let room = *net
        .door(ANA)
        .room
        .as_ref()
        .unwrap()
        .prove(1, 2, &[0; COOKIE], &[0; EPOCH])
        .first_chunk::<8>()
        .unwrap();
    assert_eq!(
        room,
        net.door(HOST)
            .room
            .as_ref()
            .unwrap()
            .prove(1, 2, &[0; COOKIE], &[0; EPOCH])[..8]
    );
    for (.., bytes) in &net.said {
        let plain = |s: &[u8]| bytes.to_ascii_uppercase().windows(s.len()).any(|w| w == s);
        assert!(!plain(b"4HTQ") && !plain(b"XB7P"));
    }
    // Five packets when nothing is lost, and the knock's question before the slow derivation.
    assert!(net.said.len() < 16, "{}", net.said.len());
}

#[test]
fn a_guest_with_another_secret_is_refused_and_stays_out() {
    let mut net = Net::direct();
    net.calls(EVE, wrong());
    net.run(2_000);
    assert!(!net.door(EVE).is_in() && net.door(HOST).at(addr(EVE)).is_none());
    assert_eq!(net.door(EVE).take_news()[0], News::Refused(Why::Wrong));
    assert!(net.door(HOST).take_news().is_empty() && net.door(HOST).members().count() == 0);
}

#[test]
fn a_game_of_another_version_is_told_so_and_is_not_in() {
    for room in [false, true] {
        let mut net = if room { Net::room() } else { Net::direct() };
        net.version = Some(9);
        if room {
            net.enters(ANA, secret());
        } else {
            net.calls(ANA, secret());
        }
        net.run(1_000);
        let news = net.door(ANA).take_news();
        assert_eq!(news.first(), Some(&News::Refused(Why::Version)), "{room}");
        assert!(!net.door(ANA).is_in() && net.door(HOST).members().count() == 0);
        assert!(net.door(HOST).take_news().is_empty());
        // The host said no more than it was sent.
        let most = |who| {
            let said = net.said.iter().filter(|s| s.0 == who);
            said.map(|s| s.3.len()).max().unwrap()
        };
        assert!(most(HOST) <= most(ANA));
    }
    // Nobody else ends it: they do not know what this player said.
    let mut guest = Door::guest(secret(), &[], ANA, Way::Straight(addr(HOST)), 0).unwrap();
    guest.step(1_000);
    for version in [4, 9] {
        let say = Say::Refuse {
            echo: [0; ECHO],
            why: Why::Version.number(),
        };
        let mut forged = Packet {
            from: HOST,
            to: ANA,
            say,
        }
        .encode();
        forged[7] = version;
        guest.hear(Way::Straight(addr(HOST)), false, &forged, 1_016);
        guest.hear(Way::Straight(addr(HOST)), false, &forged[..16], 1_016);
        assert!(guest.take_news().is_empty());
    }
}

/// They answer the question, from their own address, as anybody can: it was all it took.
#[test]
fn a_stranger_who_answers_the_question_is_not_in() {
    let mut net = Net::direct();
    let way = Way::Straight(addr(EVE));
    let now = net.now_ms;
    net.door(HOST).stranger(way, EVE, now);
    let (_, ask) = net.door(HOST).take_out().remove(0);
    let Some(Packet {
        say: Say::Ask { cookie, .. },
        ..
    }) = Packet::decode(&ask)
    else {
        panic!("not a question");
    };
    let say = |say| {
        Packet {
            from: EVE,
            to: HOST,
            say,
        }
        .encode()
    };
    for proof in [[0; PROOF], cookie] {
        assert!(
            net.host_hears(
                way,
                &say(Say::Here {
                    cookie,
                    proof,
                    epoch: [0; EPOCH]
                })
            )
            .is_empty()
        );
    }
    // An exchange of their own, with a proof of nothing.
    let half = Half::new().unwrap();
    let share = half.share;
    let answer = net.host_hears(way, &say(Say::Open { cookie, share }));
    assert!(matches!(
        answer[..],
        [Packet {
            say: Say::Reply { .. },
            ..
        }]
    ));
    let proof = say(Say::Proof {
        echo: echo(&share),
        proof: [7; PROOF],
        epoch: [0; EPOCH],
    });
    let refusal = net.host_hears(way, &proof);
    assert!(matches!(
        refusal[..],
        [Packet {
            say: Say::Refuse { why: 2, .. },
            ..
        }]
    ));
    // One look at one proof: the exchange is over.
    assert!(net.host_hears(way, &proof).is_empty());
    assert!(net.door(HOST).members().count() == 0 && net.door(HOST).take_news().is_empty());
}

#[test]
fn what_was_said_once_is_worth_nothing_said_again_or_elsewhere() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    let caught: Vec<Vec<u8>> = net
        .said
        .iter()
        .filter(|s| s.1 == HOST)
        .map(|s| s.3.clone())
        .collect();
    assert!(
        caught.iter().any(|b| whats(b) == 4),
        "a proof is among them"
    );
    net.pcs.truncate(1);
    // From another address, at once; and from hers too, once she is gone.
    for (way, later) in [
        (Way::Straight(addr(EVE)), 0),
        (Way::Straight(SocketAddr::new(addr(ANA).ip(), 1)), 0),
        (Way::Straight(addr(ANA)), 11_000),
        (Way::Straight(addr(ANA)), 60_000),
    ] {
        net.now_ms += later;
        net.door(HOST).gone(ANA);
        net.run(32);
        net.door(HOST).take_news();
        for bytes in caught.iter().chain(&caught) {
            net.host_hears(way, bytes);
        }
        assert_eq!(
            net.door(HOST).members().count(),
            0,
            "{way:?} after {later} ms"
        );
        assert!(net.door(HOST).take_news().is_empty());
    }
}

/// Every packet of the exchange is lost once, then half of them all: she is in all the same.
#[test]
fn what_is_lost_is_said_again() {
    let mut lost = std::collections::BTreeSet::new();
    let mut net = Net::direct();
    net.lose = Box::new(move |s| lost.insert((s.0, whats(&s.3))));
    net.calls(ANA, secret());
    net.run(6_000);
    assert!(net.door(ANA).is_in() && net.door(HOST).at(addr(ANA)).is_some());
    let mut n = 1u32;
    let mut net = Net::direct();
    net.lose = Box::new(move |_| {
        n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        n >> 31 == 0
    });
    net.calls(ANA, secret());
    net.run(12_000);
    assert!(net.door(ANA).is_in() && net.door(HOST).at(addr(ANA)).is_some());
}

/// A room: each one to each other one, and a stranger with the short code to nobody.
#[test]
fn in_a_room_everybody_shows_it_to_everybody() {
    let mut net = Net::room();
    net.enters(EVE, wrong());
    net.enters(ANA, secret());
    net.enters(BOB, secret());
    net.run(4_000);
    let sorted = |door: &mut Door| {
        let mut all: Vec<u32> = door.by_relay().collect();
        all.sort_unstable();
        all
    };
    assert_eq!(sorted(net.door(HOST)), [ANA, BOB]);
    assert_eq!(sorted(net.door(ANA)), [HOST, BOB]);
    assert_eq!(sorted(net.door(BOB)), [HOST, ANA]);
    assert!(sorted(net.door(EVE)).is_empty() && !net.door(EVE).is_in());
    // Only the host was given anything to look at: a stranger in the room gets no proof to try
    // secrets on.
    assert!(net.said.iter().all(|s| whats(&s.3) != 4 || s.1 == HOST));
    // The host sends her away after a while, and only her.
    let (now, late) = (net.now_ms, net.now_ms + OVERDUE_MS);
    assert!(net.door(HOST).overdue(now).is_empty());
    assert_eq!(net.door(HOST).overdue(late), [EVE]);
    assert!(net.door(HOST).overdue(late).is_empty() && net.door(ANA).overdue(late).is_empty());
}

#[test]
fn the_new_host_lets_in_with_the_same_invitation() {
    let mut net = Net::room();
    net.enters(ANA, secret());
    net.enters(BOB, secret());
    net.run(3_000);
    net.pcs.remove(0);
    for id in [ANA, BOB] {
        net.door(id).gone(HOST);
        net.door(id).host_is(ANA);
    }
    net.said.clear();
    net.run(1_500);
    assert!(
        net.door(ANA).knows(BOB) && net.door(BOB).knows(ANA),
        "who was in still is"
    );
    assert!(net.door(ANA).is_in() && net.door(BOB).is_in());
    assert!(
        net.said.iter().all(|s| matches!(whats(&s.3), 1 | 7)),
        "the key they have still does, no new exchange"
    );
    assert_eq!(net.door(ANA).secret(), &secret());
    let carol = 40;
    net.enters(carol, secret());
    net.enters(EVE, wrong());
    net.run(3_000);
    assert!(net.door(carol).knows(ANA) && net.door(carol).knows(BOB));
    assert!(net.door(BOB).knows(carol) && !net.door(ANA).knows(EVE) && !net.door(BOB).knows(EVE));
    assert_eq!(net.door(EVE).take_news()[0], News::Refused(Why::Wrong));
    // A stranger whom the relay makes the host opens nothing: those who were in stay together.
    net.pcs.remove(0);
    for id in [BOB, carol, EVE] {
        net.door(id).gone(ANA);
        net.door(id).host_is(EVE);
    }
    net.run(3_000);
    assert!(net.door(BOB).knows(carol) && !net.door(BOB).knows(EVE) && !net.door(carol).knows(EVE));
}

/// Left alone in the room before anybody let them in: it is theirs, and a friend finds them.
#[test]
fn who_is_made_the_host_before_they_were_in_opens_the_room_anew() {
    let mut net = Net::room();
    net.lose = Box::new(|_| true);
    net.enters(ANA, secret());
    net.run(500);
    net.pcs.remove(0);
    net.lose = Box::new(|_| false);
    net.door(ANA).gone(HOST);
    net.door(ANA).host_is(ANA);
    net.run(100);
    net.enters(BOB, secret());
    net.run(2_000);
    assert!(net.door(ANA).knows(BOB) && net.door(BOB).knows(ANA));
}

#[test]
fn after_a_cut_a_player_shows_it_again_without_a_new_exchange() {
    let mut net = Net::room();
    net.enters(ANA, secret());
    net.enters(BOB, secret());
    net.run(3_000);
    net.said.clear();
    // Her line is cut: she and the others forget each other. Then it is back, and nobody has to
    // speak first.
    let now = net.now_ms;
    for id in [HOST, BOB] {
        net.door(id).silent(ANA, now);
        net.door(ANA).silent(id, now);
        assert!(!net.door(id).knows(ANA) && !net.door(ANA).knows(id));
    }
    net.lose = Box::new(|s| s.0 == ANA || s.1 == ANA);
    net.run(5_000);
    assert!(net.door(HOST).knows(BOB) && !net.door(HOST).knows(ANA));
    net.lose = Box::new(|_| false);
    net.run(1_100);
    assert!(net.door(HOST).knows(ANA) && net.door(BOB).knows(ANA));
    assert!(net.door(ANA).knows(HOST) && net.door(ANA).knows(BOB));
    assert!(
        net.said.iter().all(|s| matches!(whats(&s.3), 1 | 7)),
        "a question and its answer"
    );
    // Her number taken by somebody else once she left: the relay says who came in. What she had
    // answered is of no use to them.
    let here = net
        .said
        .iter()
        .rfind(|s| s.0 == ANA && s.1 == HOST && whats(&s.3) == 7);
    let here = here.expect("her answer").3.clone();
    net.door(HOST).gone(ANA);
    net.pcs.retain(|p| p.id != ANA);
    net.enters(ANA, wrong());
    net.run(30_000);
    net.host_hears(Way::Relay(ANA), &here);
    assert!(!net.door(HOST).knows(ANA) && !net.door(BOB).knows(ANA));
}

/// The same with the host of a direct session: she asks at its address, it asks her in turn.
#[test]
fn after_a_cut_a_guest_and_a_direct_host_find_each_other_again() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    let now = net.now_ms;
    net.door(HOST).silent(ANA, now);
    net.door(ANA).silent(HOST, now);
    assert!(net.door(HOST).at(addr(ANA)).is_none() && net.door(ANA).at(addr(HOST)).is_none());
    net.said.clear();
    net.run(2_500);
    assert_eq!(net.door(HOST).at(addr(ANA)), Some(ANA));
    assert_eq!(net.door(ANA).at(addr(HOST)), Some(HOST));
    assert!(net.said.iter().all(|s| matches!(whats(&s.3), 1 | 7)));
    // Goodbye is for good, but for what was on its way.
    let now = net.now_ms;
    net.door(HOST).leaves(ANA, now);
    assert_eq!(net.door(HOST).at(addr(ANA)), Some(ANA));
    net.pcs.truncate(1);
    net.run(GOODBYE_MS + 50);
    assert_eq!(net.door(HOST).members().count(), 0);
    net.run(3_000);
    assert!(net.door(HOST).strangers.is_empty());
}

#[test]
fn a_new_port_is_shown_from_before_it_is_believed() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    let new = SocketAddr::new(addr(ANA).ip(), 40_001);
    net.pcs[1].at = new;
    assert_eq!(net.door(HOST).at(new), None);
    // Somebody else says to be her, from the port beside: asked, and that is all.
    let beside = SocketAddr::new(addr(ANA).ip(), 40_002);
    let now = net.now_ms;
    net.door(HOST).stranger(Way::Straight(beside), ANA, now);
    net.run(100);
    assert_eq!(net.door(HOST).at(beside), None);
    let now = net.now_ms;
    net.door(HOST).stranger(Way::Straight(new), ANA, now);
    net.run(50);
    assert_eq!(net.door(HOST).at(new), Some(ANA));
    let news = net.door(HOST).take_news();
    assert_eq!(
        news.last(),
        Some(&News::In {
            id: ANA,
            way: Way::Straight(new),
            new: false
        })
    );
    // What she answered with, sent again from the port beside, or from hers once she is gone and
    // the port may be somebody else's.
    let here = net.said.iter().rfind(|s| s.0 == ANA && whats(&s.3) == 7);
    let here = here.expect("her answer").3.clone();
    net.host_hears(Way::Straight(beside), &here);
    assert_eq!(net.door(HOST).at(beside), None, "from beside");
    let now = net.now_ms;
    net.door(HOST).silent(ANA, now);
    net.host_hears(Way::Straight(new), &here);
    assert_eq!(
        net.door(HOST).at(new),
        Some(ANA),
        "she herself, the question just asked"
    );
    net.door(HOST).silent(ANA, now);
    net.now_ms += 30_000;
    net.host_hears(Way::Straight(new), &here);
    assert_eq!(net.door(HOST).at(new), None, "later");
    let now = net.now_ms;
    net.door(HOST).stranger(Way::Straight(new), ANA, now);
    net.run(50);
    assert_eq!(net.door(HOST).at(new), Some(ANA));
    // The host's own port may change too.
    let moved = SocketAddr::new(addr(HOST).ip(), 9_000);
    net.pcs[0].at = moved;
    let now = net.now_ms;
    net.door(ANA).stranger(Way::Straight(moved), HOST, now);
    net.run(50);
    assert_eq!(net.door(ANA).at(moved), Some(HOST));
}

/// A question from where that player is not known to be is not answered: what is shown there could
/// be carried to who asked.
#[test]
fn a_player_answers_only_where_who_asks_is_known_to_be() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    let ask = net.door(HOST).question(ANA, addr(ANA), 0).unwrap();
    let now = net.now_ms;
    let ana = net.door(ANA);
    ana.take_out();
    ana.hear(Way::Straight(addr(EVE)), false, &ask, now);
    assert!(ana.take_out().is_empty());
    ana.hear(Way::Straight(addr(HOST)), false, &ask, now);
    assert_eq!(ana.take_out().len(), 1);
}

/// Somebody at an address of their own passes on what each of two players sends there, to the
/// other: neither takes that address for a friend's, whoever they were told is there.
#[test]
fn who_passes_questions_and_answers_on_is_taken_for_nobody() {
    for room in [false, true] {
        let mut net = if room { Net::room() } else { Net::direct() };
        if room {
            net.enters(ANA, secret());
        } else {
            net.calls(ANA, secret());
        }
        net.run(3_000);
        assert!(net.door(ANA).is_in());
        // Beside the host: at its public address, on its network, on its very PC.
        let eve = SocketAddr::new(addr(HOST).ip(), 4_444);
        let mut passed = 0;
        for _ in 0..200 {
            let now = net.now_ms;
            net.door(HOST).stranger(Way::Straight(eve), ANA, now);
            net.door(ANA).stranger(Way::Straight(eve), HOST, now);
            for (from, to) in [(HOST, ANA), (ANA, HOST)] {
                let said = net.door(from).take_out();
                for (way, bytes) in said {
                    if way == Way::Straight(eve) {
                        passed += 1;
                        net.door(to).hear(way, false, &bytes, now);
                    }
                }
            }
            assert_eq!(net.door(HOST).at(eve), None);
            assert_eq!(net.door(ANA).at(eve), None);
            net.run(50);
        }
        assert!(passed > 20, "{passed} packets");
    }
}

/// The host of a room answers nobody who comes straight to it: the relay says who is who.
#[test]
fn to_a_room_one_comes_by_its_relay() {
    let mut net = Net::room();
    net.enters(ANA, secret());
    net.run(3_000);
    let knock = net.door(ANA).knocks(HOST);
    for from in [ANA, EVE] {
        assert!(net.host_hears(Way::Straight(addr(from)), &knock).is_empty());
    }
    assert_eq!(net.host_hears(Way::Relay(ANA), &knock).len(), 1);
}

/// The number of a player who is there stays theirs, and so does their address, even for who has
/// their key.
#[test]
fn nobody_takes_the_number_or_the_address_of_a_player_who_is_there() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.calls(BOB, secret());
    net.run(3_000);
    let (hers, his) = (Way::Straight(addr(ANA)), Way::Straight(addr(BOB)));
    let speaks = |net: &mut Net, id: u32| {
        let sealed = net.door(id).seals(HOST, b"MYCP\x03\x02 here").unwrap();
        let now = net.now_ms;
        let way = Way::Straight(addr(id));
        net.door(HOST).opens(way, &sealed, now).expect("heard");
    };
    // He says to be her, with her key: from an address of his own, and from hers.
    let shows = |net: &mut Net, as_id: u32, way: Way| {
        let now = net.now_ms;
        let cookie = net.door(HOST).cookies.make(&way.bytes(), as_id, now);
        let epoch = net.door(if as_id == ANA { ANA } else { BOB }).epoch;
        let key = net.door(as_id).key_with(HOST).unwrap();
        let proof = key.prove(as_id, HOST, &cookie, &epoch);
        let say = Say::Here {
            cookie,
            proof,
            epoch,
        };
        let here = Packet {
            from: as_id,
            to: HOST,
            say,
        };
        net.host_hears(way, &here.encode());
    };
    let beside = SocketAddr::new(addr(BOB).ip(), 9_999);
    for _ in 0..20 {
        speaks(&mut net, ANA);
        speaks(&mut net, BOB);
        shows(&mut net, ANA, his);
        shows(&mut net, ANA, Way::Straight(beside));
        shows(&mut net, BOB, hers);
        net.run(200);
        assert_eq!(net.door(HOST).at(addr(BOB)), Some(BOB));
        assert_eq!(net.door(HOST).at(addr(ANA)), Some(ANA));
        assert_eq!(net.door(HOST).at(beside), None);
    }
    // The same with the secret itself, in an exchange of his: her number is taken.
    let liar = SocketAddr::new(addr(BOB).ip(), 9_998);
    let host = Way::Straight(addr(HOST));
    net.pcs.push(Pc {
        id: ANA,
        at: liar,
        door: Door::guest(secret(), &[], ANA, host, 0).unwrap(),
    });
    for _ in 0..20 {
        speaks(&mut net, ANA);
        net.run(200);
        assert_eq!(net.door(HOST).at(liar), None);
    }
    net.pcs.pop();
    // Once she is silent the new address is hers: a router gives another port at any time.
    net.run(THERE_MS);
    shows(&mut net, ANA, Way::Straight(beside));
    assert_eq!(net.door(HOST).at(beside), Some(ANA));
}

/// All the players have the session's key, and one may be at home with another, where the relay
/// takes him for either. He is not taken for the host all the same, nor for a guest by the host.
#[test]
fn no_player_is_taken_for_the_host_nor_for_another_by_it() {
    let mut net = Net::room();
    net.enters(ANA, secret());
    net.enters(BOB, secret());
    net.run(3_000);
    let far = Way::Straight(SocketAddr::new(addr(BOB).ip(), 9_999));
    let says = |net: &mut Net, as_id: u32, to: u32| {
        let now = net.now_ms;
        let sealed = net.door(as_id).seals(to, b"MYCP\x03\x02 here").unwrap();
        let heard = net.door(to).opens(Way::Relay(as_id), &sealed, now);
        heard.expect("the player themselves");
    };
    // Everything a member can work out: a proof and a packet with the session's key.
    let lies = |net: &mut Net, as_id: u32, to: u32| {
        let (now, epoch) = (net.now_ms, net.door(as_id).epoch);
        for way in [far, Way::Relay(as_id)] {
            let cookie = net.door(to).cookies.make(&way.bytes(), as_id, now);
            let room = net.door(BOB).room.as_ref().unwrap();
            let proof = room.prove(as_id, to, &cookie, &epoch);
            let mut sealed = crate::wire::to_seal(1 << 40, b"MYCP\x03\x02 lies");
            let voice = room.of(as_id, &epoch).unwrap();
            assert!(voice.seal(1 << 40, to, &mut sealed, SEALED_HEAD));
            let say = Say::Here {
                cookie,
                proof,
                epoch,
            };
            let here = Packet {
                from: as_id,
                to,
                say,
            };
            net.door(to).hear(way, true, &here.encode(), now);
            assert_eq!(net.door(to).opens(way, &sealed, now), None);
            assert_eq!(net.door(to).whose(&sealed, true), None);
        }
    };
    for (as_id, to) in [(HOST, ANA), (ANA, HOST)] {
        // Just heard, by the relay; and for long not.
        says(&mut net, as_id, to);
        lies(&mut net, as_id, to);
        net.run(2 * THERE_MS);
        lies(&mut net, as_id, to);
        assert!(net.door(to).members.iter().all(|m| m.at.is_empty()));
        // The relay says that somebody with that number just came in.
        let now = net.now_ms;
        net.door(to).introduced(as_id, Some(addr(BOB).ip()), now);
        lies(&mut net, as_id, to);
        assert!(!net.door(to).knows(as_id), "{as_id}, by another");
        // It was the player themselves.
        net.run(1_100);
        assert!(net.door(to).knows(as_id));
        says(&mut net, as_id, to);
    }
    // Nor with the secret, in an exchange of his own in her name.
    let now = net.now_ms;
    net.door(HOST).introduced(ANA, Some(addr(BOB).ip()), now);
    let ana = net.pcs.iter().position(|p| p.id == ANA).unwrap();
    let hers = net.pcs.remove(ana);
    net.pcs.push(Pc {
        id: ANA,
        at: addr(BOB),
        door: Door::guest(secret(), CODE, ANA, Way::Relay(HOST), HOST).unwrap(),
    });
    net.run(4_000);
    assert!(!net.door(HOST).knows(ANA) && !net.door(ANA).is_in());
    net.pcs.pop();
    net.pcs.push(hers);
    net.run(6_000);
    says(&mut net, ANA, HOST);
}

/// However many come and go in one session, who stays is still heard.
#[test]
fn who_stays_is_heard_after_many_came_and_went() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    for id in 100..200 {
        let host = net.door(HOST);
        host.shares(id, RoomKey::random().unwrap());
        host.admit(id, Way::Straight(addr(id)), [0; EPOCH]);
        host.gone(id);
        assert!(host.pairs.len() <= EARS && host.ears.borrow().len() <= EARS);
    }
    let now = net.now_ms;
    let state = b"MYCP\x03\x02 here";
    let sealed = net.door(ANA).seals(HOST, state).unwrap();
    let hers = Way::Straight(addr(ANA));
    assert!(net.door(HOST).opens(hers, &sealed, now).is_some());
    let sealed = net.door(HOST).seals(ANA, state).unwrap();
    let host = Way::Straight(addr(HOST));
    assert!(net.door(ANA).opens(host, &sealed, now).is_some());
}

/// Who is not in yet when the host leaves gives nothing to the next one the relay names: it may
/// be anybody with the short code, and a proof is something to try secrets on.
#[test]
fn who_is_not_in_yet_proves_nothing_to_another_host() {
    let mut net = Net::room();
    net.lose = Box::new(|_| true);
    net.enters(EVE, wrong());
    net.enters(ANA, secret());
    net.run(500);
    net.pcs.remove(0);
    net.lose = Box::new(|_| false);
    net.said.clear();
    for id in [EVE, ANA] {
        net.door(id).gone(HOST);
        net.door(id).host_is(EVE);
    }
    net.run(2_000);
    assert!(net.door(EVE).hosts);
    assert_eq!(net.door(ANA).take_news(), [News::Refused(Why::Over)]);
    let to_her = net.said.iter().filter(|s| s.0 == ANA && s.1 == EVE);
    assert_eq!(to_her.count(), 0);
}

/// What the players say to each other: read by the one it is for, once, and by nobody else.
#[test]
fn what_is_said_in_a_session_is_sealed_for_the_one_it_is_for() {
    let mut net = Net::room();
    net.enters(EVE, wrong());
    net.enters(ANA, secret());
    net.enters(BOB, secret());
    net.run(4_000);
    let now = net.now_ms;
    let state = b"MYCP\x03\x02Zorglub at 210, 300".to_vec();
    let other = b"MYRL\x01\x07 a ping".to_vec();
    for plain in [&state, &other] {
        let sealed = net.door(ANA).seals(BOB, plain).expect("he is in");
        assert!(is_sealed(&sealed) && !crate::is_ours(&sealed));
        assert!(
            !sealed
                .windows(4)
                .any(|w| plain[5..].windows(4).any(|p| p == w))
        );
        let hers = Way::Relay(ANA);
        assert_eq!(
            net.door(BOB).opens(hers, &sealed, now).as_ref(),
            Some(plain)
        );
        assert_eq!(net.door(BOB).opens(hers, &sealed, now), None, "once");
        // For somebody else, or by somebody else.
        let sealed = net.door(ANA).seals(BOB, plain).unwrap();
        assert_eq!(net.door(HOST).opens(hers, &sealed, now), None);
        assert_eq!(net.door(BOB).opens(Way::Relay(HOST), &sealed, now), None);
        assert_eq!(net.door(BOB).opens(Way::Relay(EVE), &sealed, now), None);
        assert_eq!(
            net.door(BOB).opens(Way::Straight(addr(ANA)), &sealed, now),
            None
        );
        for at in 0..sealed.len() {
            let mut torn = sealed.clone();
            torn[at] ^= 0x10;
            assert_eq!(net.door(BOB).opens(hers, &torn, now), None, "byte {at}");
        }
        // (None of that counted as the packet's coming.)
        assert!(net.door(BOB).opens(hers, &sealed, now).is_some());
        // As it is, it is no packet of a player any more.
        assert_eq!(net.door(BOB).opens(hers, plain, now), None);
        assert_eq!(
            sealed.len(),
            plain.len() + if plain == &state { crate::SEALING } else { 28 }
        );
    }
    // Nothing is sealed for who is not in, and who is not in seals nothing.
    assert_eq!(net.door(ANA).seals(EVE, &state), None);
    assert_eq!(net.door(EVE).seals(HOST, &state), None);

    // Late, lost, the wrong way round, and by both ways: each once.
    let straight = Way::Straight(addr(ANA));
    net.door(BOB).stranger(straight, ANA, now);
    net.run(100);
    assert_eq!(net.door(BOB).at(addr(ANA)), Some(ANA));
    let all: Vec<Vec<u8>> = (0..300)
        .map(|n: u16| {
            net.door(ANA)
                .seals(BOB, &[&state[..], &n.to_le_bytes()].concat())
                .unwrap()
        })
        .collect();
    let mut taken = 0;
    for n in (0..300).rev().step_by(3).chain((0..300).step_by(2)) {
        for way in [straight, Way::Relay(ANA)] {
            taken += usize::from(net.door(BOB).opens(way, &all[n], now).is_some());
        }
    }
    assert_eq!(taken, 100 + 150 - 50);
}

/// After a cut, from a new port, and with another host: the same keys, and nothing of before is
/// taken for new.
#[test]
fn what_was_sealed_before_a_cut_a_new_port_or_a_new_host_does_not_come_twice() {
    let mut net = Net::room();
    net.enters(ANA, secret());
    net.enters(BOB, secret());
    net.run(3_000);
    let hers = Way::Relay(ANA);
    let mut old = Vec::new();
    let mut speaks = |net: &mut Net, way: Way| {
        let now = net.now_ms;
        let sealed = net.door(ANA).seals(BOB, b"MYCP\x03\x02 one").unwrap();
        assert!(net.door(BOB).opens(way, &sealed, now).is_some());
        old.push(sealed);
        for sealed in &old {
            assert_eq!(net.door(BOB).opens(way, sealed, now), None);
            assert_eq!(net.door(BOB).whose(sealed, true), None);
        }
    };
    speaks(&mut net, hers);
    // Cut and back.
    let now = net.now_ms;
    net.door(BOB).silent(ANA, now);
    net.door(ANA).silent(BOB, now);
    assert_eq!(net.door(ANA).seals(BOB, b"MYCP\x03\x02 two"), None);
    net.run(2_500);
    speaks(&mut net, hers);
    // Straight, from a port nobody knows: whose it is is seen, and they are asked.
    let port = SocketAddr::new(addr(ANA).ip(), 40_001);
    let sealed = net.door(ANA).seals(BOB, b"MYCP\x03\x02 six").unwrap();
    assert_eq!(net.door(BOB).whose(&sealed, true), Some(ANA));
    assert_eq!(net.door(HOST).whose(&sealed, true), None, "for him alone");
    net.pcs.iter_mut().find(|p| p.id == ANA).unwrap().at = port;
    let now = net.now_ms;
    net.door(BOB).stranger(Way::Straight(port), ANA, now);
    net.run(100);
    speaks(&mut net, Way::Straight(port));
    // Another host.
    net.pcs.remove(0);
    for id in [ANA, BOB] {
        net.door(id).gone(HOST);
        net.door(id).host_is(BOB);
    }
    net.run(100);
    speaks(&mut net, hers);
    // She leaves and comes in anew: another voice, with the count at its beginning.
    net.pcs.retain(|p| p.id != ANA);
    net.door(BOB).gone(ANA);
    net.enters(ANA, secret());
    net.run(3_000);
    speaks(&mut net, hers);
}

/// A question that says another session is there, with the host's address forged on it.
#[test]
fn a_forged_question_from_the_hosts_address_ends_nothing() {
    let forged = |n: u8| {
        let say = Say::Ask {
            cookie: [n; COOKIE],
            salt: [n; SALT],
            back: [n; BACK],
        };
        Packet {
            from: HOST,
            to: ANA,
            say,
        }
        .encode()
    };
    let host = Way::Straight(addr(HOST));
    let mut net = Net::direct();
    net.calls(ANA, secret());
    // Before she is in: she works out nothing for it, and gets in as fast.
    for n in 0..40 {
        let now = net.now_ms;
        net.door(ANA).hear(host, false, &forged(n), now);
        net.run(16);
    }
    net.run(1_000);
    assert!(net.door(ANA).is_in() && net.door(ANA).works == 1);
    net.door(ANA).take_news();
    // And once she is: she asks the host, who says what it is.
    net.said.clear();
    for n in 0..100 {
        let now = net.now_ms;
        net.door(ANA).hear(host, false, &forged(n), now);
        net.run(16);
    }
    assert!(net.door(ANA).is_in() && net.door(ANA).take_news().is_empty());
    let knocks = net.said.iter().filter(|s| s.0 == ANA && whats(&s.3) == 2);
    assert!((1..=7).contains(&knocks.count()));
}

/// The game reads 128 packets of each of its two sockets in an update: each may be answered, the
/// last as the first, and there are no more answers than that.
#[test]
fn every_packet_of_an_update_may_be_answered() {
    let mut net = Net::direct();
    let knock = |from: u32| {
        let say = Say::Open {
            cookie: [0; COOKIE],
            share: [1; SHARE],
        };
        Packet { from, to: 0, say }.encode()
    };
    for _ in 0..3 {
        net.run(16);
        for n in 1..256u32 {
            let at = SocketAddr::from((Ipv4Addr::from(0x0A00_0000 + n), 1));
            assert_eq!(net.host_hears(Way::Straight(at), &knock(EVE)).len(), 1);
        }
        let hers = Way::Straight(addr(ANA));
        assert_eq!(net.host_hears(hers, &knock(ANA)).len(), 1, "the last read");
        assert!(net.host_hears(hers, &knock(ANA)).is_empty());
    }
}

/// Ten thousand strangers a second knock at the host's port, each from an address of their own.
#[test]
fn a_crowd_at_the_port_keeps_no_friend_out() {
    let mut net = Net::direct();
    let knock = {
        let say = Say::Open {
            cookie: [0; COOKIE],
            share: [1; SHARE],
        };
        Packet {
            from: EVE,
            to: 0,
            say,
        }
        .encode()
    };
    let mut n = 0u32;
    let mut crowd = |net: &mut Net| {
        let now = net.now_ms;
        for _ in 0..160 {
            n += 1;
            let at = SocketAddr::from((Ipv4Addr::from(0x0A00_0000 + n), 1));
            net.door(HOST).hear(Way::Straight(at), false, &knock, now);
            net.door(HOST).stranger(Way::Straight(at), EVE + n, now);
        }
    };
    for _ in 0..50 {
        crowd(&mut net);
        net.run(16);
    }
    net.calls(ANA, secret());
    let from = net.now_ms;
    while !net.door(ANA).is_in() {
        crowd(&mut net);
        net.run(16);
        assert!(net.now_ms - from < 1_500, "she is still outside");
    }
    // Cut and back, in the crowd.
    let now = net.now_ms;
    net.door(HOST).silent(ANA, now);
    net.door(ANA).silent(HOST, now);
    let from = net.now_ms;
    while net.door(HOST).at(addr(ANA)).is_none() || net.door(ANA).at(addr(HOST)).is_none() {
        crowd(&mut net);
        net.run(16);
        assert!(net.now_ms - from < 3_500, "she is not back");
    }
    assert!(net.door(HOST).strangers.len() <= STRANGERS);
}

#[test]
fn an_invitation_is_for_one_session() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    // The host leaves and opens another session, at the same address.
    let again = Secret::parse("7777-7777").unwrap();
    let next = HOST + 1;
    (net.pcs[0].id, net.pcs[0].door) = (next, Door::host(again, &[], next).unwrap());
    let now = net.now_ms;
    net.door(next).stranger(Way::Straight(addr(ANA)), ANA, now);
    net.run(100);
    assert_eq!(
        net.door(ANA).take_news().last(),
        Some(&News::Refused(Why::Over))
    );
    assert_eq!(net.door(next).at(addr(ANA)), None);
    net.pcs.truncate(1);
    net.calls(ANA, secret());
    net.run(2_000);
    assert_eq!(net.door(ANA).take_news()[0], News::Refused(Why::Wrong));
}

#[test]
fn a_friend_comes_in_while_somebody_tries_secrets() {
    let mut net = Net::direct();
    // They begin an exchange at every update from eight ports, with and without a proof of it.
    let ports: Vec<Way> = (1..=8)
        .map(|p| Way::Straight((addr(EVE).ip(), p).into()))
        .collect();
    let attack = |net: &mut Net, n: u32| {
        let (mut open, mut wrong) = (0, 0);
        for (i, way) in ports.iter().enumerate() {
            let knock = Say::Open {
                cookie: [0; COOKIE],
                share: [0; SHARE],
            };
            let say = |say| {
                Packet {
                    from: EVE,
                    to: 0,
                    say,
                }
                .encode()
            };
            let Some(Packet {
                say: Say::Ask { cookie, .. },
                ..
            }) = net.host_hears(*way, &say(knock)).pop()
            else {
                continue;
            };
            let share = Half::new().unwrap().share;
            let answers = net.host_hears(*way, &say(Say::Open { cookie, share }));
            if matches!(
                answers[..],
                [Packet {
                    say: Say::Reply { .. },
                    ..
                }]
            ) {
                open += 1;
                if (n as usize + i).is_multiple_of(2) {
                    let proof = Say::Proof {
                        echo: echo(&share),
                        proof: [1; PROOF],
                        epoch: [0; EPOCH],
                    };
                    wrong += net.host_hears(*way, &say(proof)).len();
                }
            }
        }
        (open, wrong)
    };
    let (mut open, mut wrong) = (0, 0);
    let mut in_after = None;
    for n in 0..1_800 {
        let (a, b) = attack(&mut net, n);
        (open, wrong) = (open + a, wrong + b);
        if n == 600 {
            net.calls(ANA, secret());
        }
        net.run(16);
        if n >= 600 && in_after.is_none() && net.door(ANA).is_in() {
            in_after = Some((n - 600) * 16);
        }
    }
    let in_after = in_after.expect("she is in");
    assert!(in_after < 1_000, "after {in_after} ms");
    assert!(open < 30, "{open} exchanges for them in 29 s");
    assert!(wrong < 30 && net.door(HOST).members().collect::<Vec<_>>() == [ANA]);
    // Who is in is not counted: she shows herself again from a new port at once.
    let new = SocketAddr::new(addr(ANA).ip(), 40_001);
    net.pcs[1].at = new;
    let now = net.now_ms;
    net.door(HOST).stranger(Way::Straight(new), ANA, now);
    net.run(50);
    assert_eq!(net.door(HOST).at(new), Some(ANA));
}

/// A friend with the invitation comes from the same public address (one home, one PC) as somebody
/// with another one, who goes on trying: they get in with the next try there is, and do not lose
/// one after the other to them, each twice as far off as the last.
#[test]
fn a_friend_is_not_kept_out_by_who_tries_beside_them() {
    let salt = [7; SALT];
    let strong = |s: Secret| Some((salt, s.strengthen(&salt, &[])));
    let (good, bad) = (strong(secret()), strong(wrong()));
    let home = |id: u32| SocketAddr::new(addr(ANA).ip(), 40_000 + id as u16);
    // (How long they had tried, and how long there is to wait then at most.)
    for (tried_ms, most_ms) in [(1_500, 3_000), (20_000, 17_500)] {
        let waits = |phase: u64| {
            let mut net = Net::direct();
            net.door(HOST).strong = good.clone();
            let comes = |net: &mut Net, id, secret, strong: &Option<([u8; SALT], Strong)>| {
                net.calls(id, secret);
                let pc = net.pcs.last_mut().unwrap();
                (pc.at, pc.door.strong) = (home(id), strong.clone());
            };
            comes(&mut net, EVE, wrong(), &bad);
            net.run(tried_ms + phase * 16);
            comes(&mut net, ANA, secret(), &good);
            let from = net.now_ms;
            while !net.door(ANA).is_in() && net.now_ms - from < 300_000 {
                net.run(16);
            }
            assert!(
                net.door(EVE)
                    .take_news()
                    .contains(&News::Refused(Why::Wrong))
            );
            assert!(net.door(HOST).members().eq([ANA]) && !net.door(EVE).is_in());
            net.now_ms - from
        };
        let all: Vec<u64> = (0..64).step_by(6).map(waits).collect();
        assert!(
            all.iter().all(|ms| *ms <= most_ms),
            "after {tried_ms} ms: {all:?}"
        );
    }
}

#[test]
fn a_full_session_says_so_and_who_was_in_comes_back() {
    let mut net = Net::direct();
    net.door(HOST).lets_in(1);
    net.calls(ANA, secret());
    net.run(2_000);
    net.calls(BOB, secret());
    net.run(2_000);
    assert_eq!(net.door(BOB).take_news()[0], News::Refused(Why::Full));
    assert_eq!(net.door(HOST).at(addr(BOB)), None);
    let new = SocketAddr::new(addr(ANA).ip(), 40_001);
    net.pcs[1].at = new;
    let now = net.now_ms;
    net.door(HOST).stranger(Way::Straight(new), ANA, now);
    net.run(50);
    assert_eq!(net.door(HOST).at(new), Some(ANA));
}

/// An older engine speaks at once and answers no question: the host is told to say it in words, a
/// few times. One that answers is not.
#[test]
fn an_older_player_is_told_in_words() {
    let mut net = Net::direct();
    let old = Way::Straight(addr(EVE));
    let mut told = 0;
    for _ in 0..600 {
        let now = net.now_ms;
        net.door(HOST).stranger(old, EVE, now);
        net.run(33);
        let news = net.door(HOST).take_news();
        told += news
            .iter()
            .filter(|n| **n == News::Old { id: EVE, way: old })
            .count();
        assert!(news.len() <= 1);
    }
    assert!((4..=6).contains(&told), "{told} times in 20 s");
    // Three packets from an address, which may be somebody else's: no more than that is sent back.
    let mut net = Net::direct();
    let (mut asked, mut told) = (0, 0);
    for n in 0..600 {
        let now = net.now_ms;
        if n % 20 == 0 && n < 60 {
            net.door(HOST).stranger(old, EVE, now);
        }
        net.door(HOST).step(now);
        asked += net.door(HOST).take_out().len();
        told += net.door(HOST).take_news().len();
        net.now_ms += 33;
    }
    assert_eq!((asked, told), (3, 1));
    let mut net = Net::room();
    net.enters(ANA, wrong());
    for _ in 0..100 {
        let now = net.now_ms;
        net.door(HOST).stranger(Way::Relay(ANA), ANA, now);
        net.run(33);
    }
    assert!(net.door(HOST).take_news().is_empty());
}

/// Whatever comes, nothing breaks, nothing grows and nobody is in.
#[test]
fn hostile_packets_change_nothing() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.run(2_000);
    let caught: Vec<Vec<u8>> = net.said.iter().map(|s| s.3.clone()).collect();
    net.pcs.truncate(1);
    net.door(HOST).gone(ANA);
    net.now_ms += 60_000;
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for n in 0..40_000u32 {
        let mut bytes = caught[random() as usize % caught.len()].clone();
        for _ in 0..random() % 4 {
            let at = random() as usize % bytes.len();
            bytes[at] = random() as u8;
        }
        bytes.truncate(random() as usize % (4 * bytes.len()));
        let from = SocketAddr::from((Ipv4Addr::from(random() as u32), random() as u16));
        let way = if n % 3 == 0 {
            Way::Relay(random() as u32 % 90)
        } else {
            Way::Straight(from)
        };
        let now = net.now_ms + u64::from(n);
        let door = net.door(HOST);
        door.stranger(way, random() as u32, now);
        door.hear(way, n % 2 == 0, &bytes, now);
        if n % 5 == 0 && bytes.len() > 5 {
            bytes[5] = 0xA9 + (n % 2) as u8;
        }
        assert!(door.opens(way, &bytes, now).is_none() && door.whose(&bytes, n % 2 == 0).is_none());
        if n % 50 == 0 {
            door.step(now);
            door.take_out();
        }
        assert!(door.trials.len() <= TRIALS && door.strangers.len() <= STRANGERS);
    }
    assert_eq!(net.door(HOST).members().count(), 0);
}

/// A packet with somebody else's address on it must not have more sent there than it is long.
#[test]
fn who_is_not_in_gets_no_more_bytes_than_they_sent() {
    let mut net = Net::direct();
    net.calls(ANA, secret());
    net.calls(EVE, wrong());
    net.run(2_000);
    let caught: Vec<Vec<u8>> = net.said.iter().map(|s| s.3.clone()).collect();
    net.pcs.truncate(1);
    net.door(HOST).gone(ANA);
    let mut seed = 0x0DDB_1A5E_5BAD_5EEDu64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut answered = 0;
    for n in 0..40_000u64 {
        let mut bytes = caught[random() as usize % caught.len()].clone();
        for _ in 0..random() % 3 {
            // The first bytes say what it is.
            let at = random() as usize % bytes.len().min(if n % 2 == 0 { 18 } else { 400 });
            bytes[at] = random() as u8;
        }
        if n % 4 == 0 {
            bytes.truncate(random() as usize % (bytes.len() + 1));
        }
        let from = SocketAddr::from((Ipv4Addr::from(random() as u32), 4_000));
        let now = net.now_ms + 60_000 + 20 * n;
        let door = net.door(HOST);
        door.step(now);
        assert!(
            door.take_out().is_empty(),
            "nobody is spoken to who does not speak"
        );
        door.hear(Way::Straight(from), false, &bytes, now);
        let said: usize = door.take_out().iter().map(|(_, b)| b.len()).sum();
        assert!(said <= bytes.len(), "{said} for {}", bytes.len());
        answered += usize::from(said > 0);
    }
    assert!(answered > 2_000, "only {answered} were answered at all");
}
