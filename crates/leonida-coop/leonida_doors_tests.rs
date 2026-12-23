// The doors of the world between two and three engines (`leonida_duo_tests.rs`, in whose module this is): each with a title
// of its own that has the same doors, and a line that delays and loses. Written for Leonida.

use std::cell::{Cell, RefCell};

/// The front door of a house by which the players stand, a gate down the road, and a door of the story's.
const FRONT_DOOR: u64 = 0xF00D_0001;
const GATE: u64 = 0xF00D_0002;
const STORYS: u64 = 0xF00D_0003;

/// A door as one title has it.
#[derive(Clone, Copy, Debug)]
struct Stands {
    door: Here,
    free: bool,
}

/// The same doors for every player, all shut.
fn a_street() -> Vec<Stands> {
    let [x, y, z] = lane(0);
    let door = |key, away: f32| Stands {
        door: Here {
            key,
            pos: [x + away, y + 6.0, z],
            open: 0.0,
        },
        free: true,
    };
    vec![door(FRONT_DOOR, 2.0), door(GATE, 30.0), door(STORYS, 9.0)]
}

struct Street {
    titles: RefCell<Vec<Vec<Stands>>>,
    /// What each title was told of a door that was not free.
    wrong: Cell<usize>,
    told: Cell<usize>,
}

impl Street {
    fn new(players: usize) -> Self {
        Self {
            titles: RefCell::new(vec![a_street(); players]),
            wrong: Cell::new(0),
            told: Cell::new(0),
        }
    }

    fn open(&self, i: usize, door: usize) -> f32 {
        self.titles.borrow()[i][door].door.open
    }

    fn set(&self, i: usize, door: usize, change: impl FnOnce(&mut Stands)) {
        change(&mut self.titles.borrow_mut()[i][door]);
    }

    /// What the engine of player `i` is given.
    fn seen_by(&self, i: usize) -> Vec<Here> {
        let titles = self.titles.borrow();
        titles[i]
            .iter()
            .filter(|s| s.free)
            .map(|s| s.door)
            .collect()
    }

    /// And what it has the title do.
    fn does(&self, i: usize, moves: &[Move]) {
        for m in moves {
            self.told.set(self.told.get() + 1);
            self.set(
                i,
                a_street().iter().position(|s| s.door.key == m.key).unwrap(),
                |s| {
                    if s.free {
                        s.door.open = m.open;
                    } else {
                        self.wrong.set(self.wrong.get() + 1);
                    }
                },
            );
        }
    }

    /// `ms` of the session: `moves` is what the titles do of their own, by the time since the beginning of it.
    fn run(&self, s: &mut Session, ms: u64, moves: impl Fn(&Self, usize, u64)) {
        let from = s.t;
        s.run(
            ms,
            |i, t| {
                moves(self, i, t.saturating_sub(from));
                Some(Me {
                    doors: self.seen_by(i),
                    ..standing(i)
                })
            },
            |i, _, seen| self.does(i, &seen.doors),
        );
    }
}

/// Opens or shuts door `door` in the title of player `who`, in eight tenths of a second.
fn swings(who: usize, door: usize, from: f32, to: f32) -> impl Fn(&Street, usize, u64) {
    move |street, i, ms| {
        if i == who && ms <= 850 {
            let part = (ms as f32 / 800.0).min(1.0);
            street.set(i, door, |s| s.door.open = from + (to - from) * part);
        }
    }
}

fn nothing(_: &Street, _: usize, _: u64) {}

/// The second friend opens and shuts a door, a third sees it through the host: soon on an ordinary line, and to the same
/// opening on one that loses a packet of ten.
#[test]
fn a_door_is_one_door_for_three_friends() {
    for loss_pct in [FRIENDS.loss_pct, 10] {
        one_door_for_three(loss_pct);
    }
}

fn one_door_for_three(loss_pct: u64) {
    let street = Street::new(3);
    let mut s = Session::new(2, 31);
    s.net = Net {
        loss_pct,
        ..FRIENDS
    };
    s.frames(&[60.0, 30.0, 45.0]);
    street.run(&mut s, 1_000, nothing);
    for (from, to) in [(0.0, 0.95), (0.95, 0.0), (0.0, -0.8)] {
        // How it stood with who opens it, by the time: how long after that it stands so with the others.
        let (was, late) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let swing = swings(1, 0, from, to);
        street.run(&mut s, 2_000, |street, i, ms| {
            swing(street, i, ms);
            let open = street.open(i, 0);
            if i == 1 {
                was.borrow_mut().push((ms, open));
            } else if (100..800).contains(&ms) {
                let way = to - from;
                let then = was
                    .borrow()
                    .iter()
                    .find(|(_, o)| (o - open) * way.signum() >= 0.0)
                    .map_or(ms, |w| w.0);
                late.borrow_mut().push(ms.saturating_sub(then));
            }
        });
        let ends = [0, 1, 2].map(|i| street.open(i, 0));
        assert!(
            ends.iter().all(|open| (open - to).abs() < 0.02),
            "{ends:?}, not {to}"
        );
        let mut late = late.into_inner();
        late.sort_unstable();
        let (half, most) = (late[late.len() / 2], late[late.len() - 1]);
        println!("{loss_pct}% lost: the door is {half} ms behind as a rule, {most} at most");
        let (usual, worst) = if loss_pct > 5 { (600, 800) } else { (350, 600) };
        assert!(half <= usual && most <= worst, "{loss_pct}% lost: {half} and {most} ms");
    }
    // At rest nobody says anything of it.
    let told = street.told.get();
    street.run(&mut s, 5_000, nothing);
    assert_eq!((street.told.get(), street.wrong.get()), (told, 0));
}

/// A door the host's title has locked: it stays so there, and is one door for the two others.
#[test]
fn a_door_locked_with_one_stays_locked_there() {
    let street = Street::new(3);
    street.set(0, 2, |s| s.free = false);
    let mut s = Session::new(2, 33);
    s.net = FRIENDS;
    street.run(&mut s, 1_000, nothing);
    street.run(&mut s, 2_000, swings(1, 2, 0.0, 0.9));
    let ends = [0, 1, 2].map(|i| street.open(i, 2));
    assert_eq!((ends[0], street.wrong.get()), (0.0, 0));
    assert!((ends[2] - 0.9).abs() < 0.02, "{ends:?}");
    // The host's story opens it there: then it stands as with the others.
    street.set(0, 2, |s| s.free = true);
    street.run(&mut s, 1_500, nothing);
    assert!((street.open(0, 2) - 0.9).abs() < 0.02);
}

/// One comes when two doors stand open already, one of them opened by a friend who left since.
#[test]
fn who_joins_later_finds_the_doors_as_they_are() {
    let street = Street::new(3);
    let mut s = Session::new(1, 35);
    s.net = FRIENDS;
    street.run(&mut s, 1_000, nothing);
    street.run(&mut s, 1_500, swings(0, 0, 0.0, 0.9));
    street.run(&mut s, 1_500, swings(1, 1, 0.0, -0.7));
    // The second is heard no more, for longer than anybody is waited for.
    s.cut = Some(1);
    street.run(&mut s, 45_000, nothing);
    s.engines.remove(1);
    s.cut = None;
    street.titles.borrow_mut().remove(1);
    s.joins(this_program());
    // (The engine of number 1 again: another player on the same PC.)
    s.meet(
        |i, _| {
            Some(Me {
                doors: street.seen_by(i),
                ..standing(i)
            })
        },
        |i, _, seen| street.does(i, &seen.doors),
    );
    street.run(&mut s, 2_000, nothing);
    let ends = [0, 1].map(|i| [street.open(i, 0), street.open(i, 1)]);
    for [front, gate] in ends {
        assert!(
            (front - 0.9).abs() < 0.02 && (gate + 0.7).abs() < 0.02,
            "{ends:?}"
        );
    }
}

/// `LEONIDA_ONLINE_DOORS=0` on one PC: its doors are its own, and the others' go on.
#[test]
fn turned_off_a_players_doors_are_their_own() {
    let street = Street::new(3);
    let mut s = Session::of(2, 37, |i| {
        let mut program = this_program();
        if i == 0 {
            program.env("LEONIDA_ONLINE_DOORS", "0");
        }
        program
    });
    s.net = FRIENDS;
    street.run(&mut s, 1_000, nothing);
    street.run(&mut s, 2_000, swings(1, 0, 0.0, 0.9));
    street.run(&mut s, 2_000, swings(0, 1, 0.0, 0.9));
    assert_eq!(
        (street.open(0, 0), street.open(1, 1), street.open(2, 1)),
        (0.0, 0.0, 0.0)
    );
    assert!(
        (street.open(2, 0) - 0.9).abs() < 0.02,
        "through that host all the same"
    );
}

/// The engine of an earlier version among these, once as a guest and once as the host: `MANDY_DUO_OLD` is its test
/// program, built from that version's sources. The doors do nothing to it, and what is done to it still comes once.
#[test]
#[ignore = "needs the test program of an earlier version"]
fn an_earlier_version_goes_on_beside_doors_it_knows_nothing_of() {
    let Some(old) = std::env::var_os("MANDY_DUO_OLD") else {
        println!("SKIP: MANDY_DUO_OLD is not set");
        return;
    };
    for older in [0, 1] {
        let street = Street::new(3);
        let mut s = Session::of(2, 39, |i| {
            if i == older {
                Command::new(&old)
            } else {
                this_program()
            }
        });
        s.net = Net {
            loss_pct: 5,
            ..FRIENDS
        };
        let (news, from) = ([1 - older, 2], s.t);
        let old_id = s.engines[older].id;
        let hits = RefCell::new(Vec::new());
        let fires = Cell::new(0usize);
        let (mut said, mut unseen) = (0u32, 0u32);
        s.run(
            30_000,
            |i, t| {
                let ms = t - from;
                // A door swings for as long as it goes on, and one hit a second goes to who has the earlier version.
                if i == news[0] {
                    let open = if ms < 28_000 {
                        (ms as f32 / 400.0).sin()
                    } else {
                        0.6
                    };
                    street.set(i, 0, |s| s.door.open = open);
                }
                let mut me = Me {
                    doors: street.seen_by(i),
                    ..standing(i)
                };
                // And a fire of theirs burns, of which it knows nothing either.
                if i == news[0] && ms > 1_000 {
                    me.fires.push((1, standing(i).pos));
                }
                if i == news[1] && ms / 1_000 > u64::from(said) && said < 25 {
                    said += 1;
                    me.hits.push((old_id, said as f32));
                }
                Some(me)
            },
            |i, t, seen| {
                fires.set(fires.get() + usize::from(i == news[1] && !seen.fires.is_empty()));
                if i == older {
                    assert!(seen.doors.is_empty());
                    hits.borrow_mut()
                        .extend(seen.hits.iter().map(|h| h.2 as u32));
                } else {
                    street.does(i, &seen.doors);
                }
                unseen += u32::from(seen.peers.len() != 2 && t > from + 2_000);
            },
        );
        assert_eq!(unseen, 0, "all three see each other all the time");
        // (A host passes on what it can read, so none comes through an earlier one.)
        assert!(older == 0 || fires.get() > 100, "{} looks", fires.get());
        let mut hits = hits.into_inner();
        hits.sort_unstable();
        assert_eq!(hits, (1..=25).collect::<Vec<_>>(), "each once");
        assert_eq!(street.open(older, 0), 0.0);
        let last = street.open(news[1], 0);
        assert!(
            (last - 0.6).abs() < 0.02,
            "the older one as player {older}: {last}"
        );
    }
}
