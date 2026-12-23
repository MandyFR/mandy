use super::*;
use alloc::{vec, vec::Vec};

/// A door in one player's title: it stays where it is put, but for one with a spring.
#[derive(Clone, Copy, Debug)]
struct Real {
    key: u64,
    pos: [f32; 3],
    open: f32,
    free: bool,
    there: bool,
}

/// A player's PC, told of nothing but what comes to it.
struct Pc {
    me: Other,
    doors: Doors,
    title: Vec<Real>,
    /// What the title was told of its doors, and what this PC said.
    told: Vec<Move>,
    said: Vec<DoorsPacket>,
}

const DOOR: u64 = 0xD00F;
const AT: [f32; 3] = [100.0, 50.0, 3.0];

fn near(m: f32) -> [f32; 3] {
    [AT[0] + m, AT[1], AT[2]]
}

fn pc(peer_id: u32, pos: [f32; 3]) -> Pc {
    let door = Real {
        key: DOOR,
        pos: AT,
        open: 0.0,
        free: true,
        there: true,
    };
    Pc {
        me: Other { peer_id, pos },
        doors: Doors::new(),
        title: vec![door],
        told: Vec::new(),
        said: Vec::new(),
    }
}

/// The players, and what is on its way between them.
struct Friends {
    pcs: Vec<Pc>,
    now_ms: u64,
    way: Vec<(u64, usize, DoorsPacket)>,
    /// How many of the packets of a door that moves never come.
    lost: bool,
}

impl Friends {
    fn new(pcs: Vec<Pc>) -> Self {
        Self {
            pcs,
            now_ms: 10_000,
            way: Vec::new(),
            lost: false,
        }
    }

    fn open(&self, i: usize) -> f32 {
        self.pcs[i].title[0].open
    }

    /// `ms` of the game at 60 updates a second, the packets 45 ms on their way: `does` is what each title does of its own.
    fn run(&mut self, ms: u64, mut does: impl FnMut(usize, u64, &mut Pc)) {
        let from = self.now_ms;
        while self.now_ms < from + ms {
            self.now_ms += 16;
            let now = self.now_ms;
            let all: Vec<Other> = self.pcs.iter().map(|p| p.me).collect();
            for (i, pc) in self.pcs.iter_mut().enumerate() {
                let others: Vec<Other> = all
                    .iter()
                    .copied()
                    .filter(|o| o.peer_id != pc.me.peer_id)
                    .collect();
                does(i, now - from, pc);
                let here = |r: &&Real| r.free && r.there;
                if now / 16 % 4 == 0 {
                    let here: Vec<Here> = pc
                        .title
                        .iter()
                        .filter(here)
                        .map(|r| Here {
                            key: r.key,
                            pos: r.pos,
                            open: r.open,
                        })
                        .collect();
                    pc.doors.look(now, &here, pc.me, &others);
                }
                for (_, _, packet) in self.way.iter().filter(|p| p.0 <= now && p.1 == i) {
                    let packet = DoorsPacket::decode(&packet.encode()).expect("whole");
                    pc.doors.hear(now, &packet, pc.me, &others);
                }
                self.way.retain(|p| p.0 > now || p.1 != i);
                let mut told = Vec::new();
                pc.doors.moves(now, pc.me.pos, 2.0, |m| told.push(m));
                for m in told {
                    let door = pc
                        .title
                        .iter_mut()
                        .find(|r| r.key == m.key)
                        .expect("a door that is there");
                    assert!(door.free && door.there, "a locked door was moved");
                    door.open = m.open;
                    pc.told.push(m);
                }
                let mut said = Vec::new();
                pc.doors.say(now, pc.me.peer_id, |p| said.push(p));
                for p in said {
                    if p.still || !self.lost {
                        let to = (0..all.len()).filter(|to| *to != i);
                        self.way.extend(to.map(|to| (now + 45, to, p.clone())));
                    }
                    pc.said.push(p);
                }
            }
        }
    }

    /// A player comes in: each of the others says what is theirs to say.
    fn joins(&mut self, new: Pc) {
        let others: Vec<Other> = self.pcs.iter().map(|p| p.me).collect();
        let to = self.pcs.len();
        for (i, pc) in self.pcs.iter_mut().enumerate() {
            let now = self.now_ms;
            let left = pc.doors.left(pc.me.peer_id, i == 0, &others);
            self.way.extend(left.into_iter().map(|p| (now + 45, to, p)));
        }
        self.pcs.push(new);
    }
}

/// The first player opens the door in 0.8 s, as one who walks through it.
fn pushes(who: usize, from: f32, to: f32) -> impl FnMut(usize, u64, &mut Pc) {
    move |i, ms, pc| {
        if i == who && ms <= 800 {
            pc.title[0].open = from + (to - from) * ms as f32 / 800.0;
        }
    }
}

#[test]
fn a_door_that_one_opens_opens_for_the_other_at_the_same_moment_and_to_the_same_side() {
    for to in [0.9, -0.7] {
        let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(6.0))]);
        f.run(500, |_, _, _| {});
        let mut most = 0.0f32;
        let mut push = pushes(0, 0.0, to);
        let mut first = 0.0;
        f.run(1_500, |i, ms, pc| {
            push(i, ms, pc);
            if i == 0 {
                first = pc.title[0].open;
            } else if ms < 800 {
                most = most.max((first - pc.title[0].open).abs());
            }
        });
        assert!(most < 0.45, "{most} behind at most");
        assert!(
            (f.open(1) - f.open(0)).abs() < 0.01,
            "{} and {}",
            f.open(0),
            f.open(1)
        );
        assert!(
            f.pcs[1].told.last().is_some_and(|m| m.last),
            "it is the title's own again"
        );
        // What follows is not said back, and a door at rest says nothing more.
        assert!(f.pcs[1].said.is_empty());
        let n = f.pcs[0].said.len();
        assert!((8..=16).contains(&n), "{n} packets for 0.8 s of a door");
        f.run(10_000, |_, _, _| {});
        assert_eq!(f.pcs[0].said.len(), n);
        // The other one shuts it.
        f.pcs[0].me.pos = near(8.0);
        f.run(1_500, pushes(1, to, 0.0));
        assert!(f.open(0).abs() < 0.01 && f.open(1).abs() < 0.01);
    }
}

#[test]
fn where_it_came_to_rest_is_enough() {
    let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(6.0))]);
    f.run(500, |_, _, _| {});
    f.lost = true;
    f.run(3_000, pushes(0, 0.0, 0.9));
    assert!((f.open(1) - 0.9).abs() < 0.01);
}

#[test]
fn who_moved_a_door_and_is_heard_no_more_leaves_it_where_it_was() {
    let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(6.0))]);
    f.run(500, |_, _, _| {});
    f.run(400, pushes(0, 0.0, 0.9));
    f.way.clear();
    f.pcs.remove(0);
    f.run(4_000, |_, _, _| {});
    let pc = &f.pcs[0];
    assert!(pc.title[0].open > 0.1 && !pc.doors.leads() && pc.said.is_empty());
}

#[test]
fn a_locked_door_is_neither_moved_nor_said() {
    let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(6.0))]);
    f.pcs[1].title[0].free = false;
    f.run(500, |_, _, _| {});
    f.run(2_000, pushes(0, 0.0, 0.9));
    assert_eq!((f.open(1), f.pcs[1].told.len()), (0.0, 0));
    // The title moves one that is locked: nobody is told.
    f.run(2_000, pushes(1, 0.0, 0.5));
    assert!(f.pcs[1].said.is_empty() && (f.open(0) - 0.9).abs() < 0.01);
    f.pcs[1].title[0].open = 0.0;
    // Its own story opens the lock: it is as the last word says.
    f.pcs[1].title[0].free = true;
    f.run(1_500, |_, _, _| {});
    assert!((f.open(1) - 0.9).abs() < 0.01);
}

#[test]
fn who_comes_later_finds_the_doors_as_they_are() {
    let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(6.0))]);
    // One stood open before anybody else was there, and one is opened by somebody who leaves.
    let more = |key, open| Real {
        key,
        pos: near(20.0),
        open,
        free: true,
        there: true,
    };
    for pc in &mut f.pcs {
        pc.title.extend([more(2, 0.0), more(3, 0.0)]);
    }
    f.pcs[0].title[1].open = 0.6;
    f.run(1_000, |_, _, _| {});
    f.run(1_500, pushes(0, 0.0, 0.9));
    f.run(1_500, |i, ms, pc| {
        if i == 1 && ms < 800 {
            pc.title[2].open = -(ms as f32) / 800.0;
        }
    });
    f.pcs.remove(1);
    let mut late = pc(12, near(-5.0));
    late.title.extend([more(2, 0.0), more(3, 0.0)]);
    f.joins(late);
    f.run(1_500, |_, _, _| {});
    let is: Vec<f32> = f.pcs[1].title.iter().map(|r| r.open).collect();
    let as_said = [0.9, 0.6, -0.98];
    assert!(
        is.iter().zip(as_said).all(|(a, b)| (a - b).abs() < 0.03),
        "{is:?}"
    );
    assert!(f.pcs[1].said.is_empty(), "nothing of it is said back");
}

#[test]
fn a_door_that_is_not_there_yet_is_as_it_was_said_once_it_is() {
    let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(200.0))]);
    f.pcs[1].title[0].there = false;
    f.run(500, |_, _, _| {});
    f.run(2_000, pushes(0, 0.0, 0.9));
    f.pcs[1].title[0].there = true;
    f.run(1_500, |_, _, _| {});
    assert!((f.open(1) - 0.9).abs() < 0.01);
    // Out of sight and made anew by the title, shut: open again.
    f.pcs[0].title[0].there = false;
    f.run(500, |_, _, _| {});
    (f.pcs[0].title[0].there, f.pcs[0].title[0].open) = (true, 0.0);
    f.run(1_500, |_, _, _| {});
    assert!((f.open(0) - 0.9).abs() < 0.01 && (f.open(1) - 0.9).abs() < 0.01);
}

#[test]
fn no_door_closes_on_the_player_who_stands_in_it() {
    let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(6.0))]);
    f.run(500, |_, _, _| {});
    f.run(1_500, pushes(0, 0.0, 0.9));
    f.pcs[1].me.pos = near(0.5);
    f.run(1_500, pushes(0, 0.9, 0.0));
    assert!(
        f.open(0).abs() < 0.01 && f.open(1) > 0.88,
        "it waits: {}",
        f.open(1)
    );
    f.pcs[1].me.pos = near(3.0);
    f.run(1_000, |_, _, _| {});
    assert!(f.open(1).abs() < 0.01, "they are through: {}", f.open(1));
}

/// One that closes by itself does so in each game: not while a friend holds it open, and then for all.
#[test]
fn a_door_with_a_spring_is_as_it_is_with_who_stands_in_it() {
    let mut f = Friends::new(vec![pc(5, near(0.5)), pc(9, near(9.0))]);
    f.run(500, |_, _, _| {});
    f.run(1_500, pushes(0, 0.0, 0.9));
    // The first player stands in it; the other's title lets it fall shut.
    let falls = |ms: u64, pc: &mut Pc| {
        if ms % 48 < 16 {
            pc.title[0].open = (pc.title[0].open - 0.03).max(0.0);
        }
    };
    let mut least = 1.0f32;
    f.run(4_000, |i, ms, pc| {
        if i == 1 {
            falls(ms, pc);
            least = least.min(pc.title[0].open);
        }
    });
    assert!(
        f.pcs[1].said.is_empty() && (f.open(0) - 0.9).abs() < 0.01,
        "{}",
        f.open(0)
    );
    assert!(least > 0.3, "{least}: no friend stands in a shut door");
    f.pcs[0].me.pos = near(9.0);
    f.run(4_000, |_, ms, pc| falls(ms, pc));
    assert!(
        f.open(0) < 0.05 && f.open(1) < 0.05,
        "{} {}",
        f.open(0),
        f.open(1)
    );
}

#[test]
fn two_at_one_door_end_with_the_same_door() {
    for (a, b) in [
        (near(0.8), near(-0.8)),
        (near(3.5), near(0.5)),
        (near(0.5), near(3.5)),
    ] {
        let mut f = Friends::new(vec![pc(5, a), pc(9, b)]);
        f.run(500, |_, _, _| {});
        let (mut one, mut other) = (pushes(0, 0.0, 0.9), pushes(1, 0.0, -0.6));
        f.run(800, |i, ms, pc| {
            one(i, ms, pc);
            // (Whoever is led no longer pushes against it.)
            if !pc.doors.leads() {
                other(i, ms, pc);
            }
        });
        f.run(3_500, |_, _, _| {});
        assert!(
            (f.open(0) - f.open(1)).abs() < 0.02,
            "{a:?} {b:?}: {} and {}",
            f.open(0),
            f.open(1)
        );
        let said: usize = f.pcs.iter().map(|p| p.said.len()).sum();
        assert!(said < 30, "{said}: they do not go on");
    }
}

/// Somebody stands in a door that wants to shut: it trembles against them, and is said to be where it is and no more.
#[test]
fn a_door_held_open_by_somebody_is_not_said_for_ever() {
    let mut f = Friends::new(vec![pc(5, near(0.3)), pc(9, near(6.0))]);
    f.run(500, |_, _, _| {});
    f.run(60_000, |i, ms, pc| {
        if i == 0 {
            // From open to them in half a second; then between 4 and 6 %, a little more now and then.
            let trembling = 0.05 + 0.01 * ((ms / 70) % 3) as f32 - 0.01;
            let more = if (ms / 5_000) % 4 == 3 { 0.04 } else { 0.0 };
            pc.title[0].open = (1.0 - ms as f32 / 500.0).max(trembling + more);
        }
    });
    let said = f.pcs[0].said.len();
    assert!((1..40).contains(&said), "{said} packets in a minute");
    assert!((f.open(1) - 0.05).abs() < 0.09, "{}", f.open(1));
    // They go on, and it shuts: that is said.
    f.run(1_000, |i, _, pc| {
        if i == 0 {
            pc.title[0].open = 0.0;
        }
    });
    f.run(2_000, |_, _, _| {});
    assert!(f.open(1).abs() < 0.02, "{}", f.open(1));
}

/// A door that does not come where it is told to: told three times, and then left; nothing of it is said back.
#[test]
fn a_door_that_is_stuck_is_told_three_times() {
    let mut f = Friends::new(vec![pc(5, near(0.8)), pc(9, near(6.0))]);
    f.run(500, |_, _, _| {});
    let mut push = pushes(0, 0.0, 0.9);
    f.run(8_000, |i, ms, pc| {
        push(i, ms, pc);
        if i == 1 {
            pc.title[0].open = 0.0;
        }
    });
    let pc = &f.pcs[1];
    assert_eq!(pc.told.iter().filter(|m| m.last).count(), 3);
    assert!(!pc.doors.leads() && pc.said.is_empty());
}

#[test]
fn an_older_word_undoes_nothing() {
    let mut d = Doors::new();
    let (me, other) = (
        Other {
            peer_id: 9,
            pos: near(6.0),
        },
        Other {
            peer_id: 5,
            pos: near(0.8),
        },
    );
    let here = |open| {
        [Here {
            key: DOOR,
            pos: AT,
            open,
        }]
    };
    let word = |seq, open| DoorsPacket {
        peer_id: 5,
        seq,
        still: true,
        doors: vec![DoorSaid { key: DOOR, open }],
    };
    d.look(1_000, &here(0.0), me, &[other]);
    d.hear(1_000, &word(65_535, 0.4), me, &[other]);
    d.hear(1_010, &word(2, 1.0), me, &[other]);
    d.hear(1_020, &word(1, 0.0), me, &[other]);
    let mut last = None;
    for ms in 1_020..3_000 {
        d.moves(ms, me.pos, 2.0, |m| last = Some(m));
    }
    assert_eq!(
        last,
        Some(Move {
            key: DOOR,
            open: 1.0,
            to: 1.0,
            last: true
        })
    );
}

/// Whatever comes, what is kept has an end, and one player's words do not push out the others'.
#[test]
fn a_flood_of_words_fills_nothing() {
    let mut d = Doors::new();
    let (me, them) = (
        Other {
            peer_id: 9,
            pos: AT,
        },
        [5, 6].map(|peer_id| Other { peer_id, pos: AT }),
    );
    let one = DoorsPacket {
        peer_id: 6,
        seq: 1,
        still: true,
        doors: vec![DoorSaid {
            key: DOOR,
            open: 0.5,
        }],
    };
    d.hear(1, &one, me, &them);
    for n in 0..2_000u64 {
        let doors = (0..MOST as u64)
            .map(|i| DoorSaid {
                key: 1 + n * 100 + i,
                open: 1.0,
            })
            .collect();
        d.hear(
            2 + n,
            &DoorsPacket {
                peer_id: 5,
                seq: n as u16,
                still: false,
                doors,
            },
            me,
            &them,
        );
    }
    assert!(d.words.len() <= KEPT_OF_ONE + 1 && d.word(DOOR).is_some());
    let here: Vec<Here> = (1..=200)
        .map(|key| Here {
            key,
            pos: AT,
            open: 0.0,
        })
        .collect();
    d.look(3_000, &here, me, &them);
    assert_eq!(d.doors.len(), WATCHED);
    let strange = [f32::NAN, f32::INFINITY].map(|open| Here {
        key: 500,
        pos: AT,
        open,
    });
    d.look(3_100, &strange, me, &them);
    d.moves(3_200, me.pos, 2.0, |m| assert!(m.open.is_finite()));
}

/// What the watch costs: the most doors there are, looked at as often as in the game.
#[test]
fn sixty_four_doors_cost_next_to_nothing() {
    extern crate std;
    let mut d = Doors::new();
    let me = Other {
        peer_id: 9,
        pos: AT,
    };
    let them: Vec<Other> = (0..7)
        .map(|i| Other {
            peer_id: 20 + i,
            pos: near(i as f32),
        })
        .collect();
    let mut here: Vec<Here> = (1..=WATCHED as u64)
        .map(|key| Here {
            key,
            pos: near(key as f32),
            open: 0.0,
        })
        .collect();
    let from = std::time::Instant::now();
    let updates = 6_000u64;
    for n in 0..updates {
        let now = 1_000 + n * 16;
        if n % 4 == 0 {
            here[3].open = (n % 200) as f32 / 200.0;
            d.look(now, &here, me, &them);
        }
        d.moves(now, me.pos, 2.0, |_| {});
        d.say(now, 9, |_| {});
    }
    let each = from.elapsed().as_nanos() as u64 / updates;
    std::println!("{each} ns an update");
    assert!(each < 200_000, "{each} ns an update");
}
