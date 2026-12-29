// What a guest sees of the host's world from where they stand: included into `hook.rs`. Written for Leonida.
//
// The host's game has some four hundred vehicles and three hundred people alive in a busy street, aircraft up to six
// kilometres away. The engine told a guest of the sixteen nearest and twelve people within 100 m of the middle between the
// two, and of nothing once the host was 140 m away or as high. Here each guest gets their own ([`Views`]): aircraft and
// boats from two kilometres on, cars that move from further than those that stand, people least far; the nearest of each
// first, as many as the constants below say and their game has room for. Each thing is said as often as it is near and
// moves, a parked car two or three times and then no more; all of them by number once a second (`leonida_sight.rs`).
//
// Nothing goes off a guest's list but what the host's game has no more, what a player took, and what is out of reach. There
// were fewer of them when it took the host too long: at each hitch of its game three hundred cars and people at once went
// before the guest's eyes, and were made again. What is far is said less often then ([`Views::weigh`]).

/// The most cars, people, and aircraft and boats of the host's for one guest. `LEONIDA_ONLINE_CARS`,
/// `LEONIDA_ONLINE_PEOPLE` and `LEONIDA_ONLINE_AIRCRAFT` say other numbers.
const CARS_MOST: usize = 120;
const PEOPLE_FOR_ONE: usize = 60;
const AIRCRAFT_MOST: usize = 24;
/// What all of it may take of one update of the host's game that does it, in microseconds, before what is far is said less
/// often; and how much less often at the most.
const PICTURE_TAKES_US: f32 = 1_000.0;
const SLOWEST: f32 = 3.0;
/// What a guest's game may take for the host's things, an update, before it says that it has less room: for an older host.
const TAKES_US: f32 = 1_500.0;
/// Nearer than this everything is said as often as ever, whatever it takes.
const NEVER_SLOWER_M: f32 = 150.0;
/// A car of the host's this near to where a player's own is, is that one.
const VERY_PLACE_M: f32 = 0.8;

/// Who is told of what is decided anew this often. What goes is told at every picture of the host's game, but not more often
/// than this; and how fast one goes that is not in the physics is worked out from its way over so long at the least.
const CHOOSE_MS: u64 = 220;
const PICTURE_LEAST_MS: u64 = 12;
const TELL_MS: u64 = 95;
/// One that went this lately counts as one that goes.
const WENT_MS: u64 = 2_000;
const NAME_MS: u64 = 1_000;
/// What a car or somebody is like besides where they are is read this often.
const STATE_MS: u64 = 500;
/// Somebody's state is said again after this.
const STATE_AGAIN_MS: u64 = 3_000;
/// One that stands is said again a few times ([`SAID_AGAIN_AFTER_MS`]), in case a word was lost, and after that every so long:
/// near the guest, and further off.
const STANDS_SAID_MS: [u64; 2] = [5_000, 20_000];
/// So many are said for the first time at one picture, the nearest first.
const FIRST_AT_ONCE: usize = 33;
/// How many cars' harm and lamps, and how many people's state, are said at one moment: a packet each, and the first goes
/// until it came. The rest waits for the next.
const HARM_AT_ONCE: usize = 2;
const STATES_AT_ONCE: usize = 3;
/// Nothing of the ground is seen from higher over it than this, in metres.
const HIGH_M: f32 = 500.0;
/// One that is on a guest's list already counts this much nearer.
const HAD_NEARER_M: f32 = 16.0;
/// And an aircraft this much: any of them comes before the boats, with which they share their places.
const AIRCRAFT_NEARER_M: f32 = 5_000.0;
/// One that comes before all others, whatever it is.
const FIRST_NEARER_M: f32 = 50_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeenSort {
    Aircraft,
    Boat,
    Car,
    Person,
}

/// From how near one comes onto a guest's list, and how far it goes off it again, in metres on the map.
/// `all`: for a guest that takes all there is (`leonida_all.rs`).
fn seen_from(sort: SeenSort, moves: bool, all: bool) -> (f32, f32) {
    match (sort, moves) {
        (SeenSort::Boat, false) | (SeenSort::Car, _) if all => (600.0, 640.0),
        (SeenSort::Person, _) if all => (320.0, 360.0),
        (SeenSort::Aircraft | SeenSort::Boat, true) => (2_000.0, 2_200.0),
        (SeenSort::Aircraft, false) => (700.0, 780.0),
        // (A marina has a hundred, and there is no room for them.)
        (SeenSort::Boat, false) => (120.0, 140.0),
        (SeenSort::Car, true) => (300.0, 340.0),
        (SeenSort::Car, false) => (170.0, 195.0),
        (SeenSort::Person, _) => (150.0, 172.0),
    }
}

/// How often what goes is said to a guest who is farther from it than [`NEVER_SLOWER_M`], when it is to be `slow` times less
/// often than ever: at every picture, or ten times a second at the least.
fn far_every_ms(slow: f32) -> u64 {
    ((slow - 1.0) * 50.0).clamp(0.0, 90.0) as u64
}

/// One of the host's world, as the host's game has it now.
#[derive(Clone, Copy, Debug)]
struct SeenThing {
    entity: u64,
    /// The title's number of it, which it goes by.
    number: u32,
    sort: SeenSort,
    at: [f32; 3],
    moves: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Most {
    cars: usize,
    people: usize,
    aircraft: usize,
}

impl Most {
    /// By default or as the switches say.
    fn asked() -> Self {
        static ASKED: OnceLock<Most> = OnceLock::new();
        *ASKED.get_or_init(|| {
            let said = |name: &str, most: usize| {
                let n = std::env::var(name).ok().and_then(|v| v.trim().parse::<usize>().ok());
                n.inspect(|n| tracing::info!("online: {name}={n}")).unwrap_or(most).min(140)
            };
            Most {
                cars: said("LEONIDA_ONLINE_CARS", CARS_MOST),
                people: said("LEONIDA_ONLINE_PEOPLE", PEOPLE_FOR_ONE),
                aircraft: said("LEONIDA_ONLINE_AIRCRAFT", AIRCRAFT_MOST).min(40),
            }
        })
    }

    /// The same for a guest that takes all.
    fn asked_of_all() -> Self {
        static ASKED: OnceLock<Most> = OnceLock::new();
        *ASKED.get_or_init(|| {
            let said = |name: &str, most: usize| {
                std::env::var(name).ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(most).min(most)
            };
            Most {
                cars: said("LEONIDA_ONLINE_CARS", VEHICLES_OF_ALL),
                people: said("LEONIDA_ONLINE_PEOPLE", PEOPLE_OF_ALL),
                aircraft: Self::asked().aircraft,
            }
        })
    }

    /// As much of it as there is `room` for.
    fn within(&self, room: usize) -> Self {
        let left = room.saturating_sub(self.aircraft) as f32 / (self.cars + self.people).max(1) as f32;
        let part = left.clamp(0.0, 1.0);
        let of = |n: usize| (n as f32 * part) as usize;
        Self { cars: of(self.cars), people: of(self.people), aircraft: self.aircraft.min(room) }
    }
}

fn on_the_map(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// What of `things` a guest at `eye` is to have, by their places in `things`: the nearest of each sort. `shares`: the
/// streets around them are the host's; otherwise only what flies or sails. `had`: what they have already. And how far around
/// them nothing was left out, by sort: what is nearer than that is all of it chosen.
fn chosen_for(
    things: &[SeenThing],
    eye: [f32; 3],
    shares: bool,
    had: impl Fn(&SeenThing) -> bool,
    first: impl Fn(&SeenThing) -> bool,
    most: Most,
) -> (Vec<usize>, [f32; 4]) {
    let mut sorts: [Vec<(f32, usize)>; 3] = Default::default();
    for (i, t) in things.iter().enumerate() {
        let far = matches!(t.sort, SeenSort::Aircraft | SeenSort::Boat);
        if !far && (!shares || (t.at[2] - eye[2]).abs() > HIGH_M) || far && !shares && !t.moves {
            continue;
        }
        let (away, had) = (on_the_map(t.at, eye), had(t));
        let (from, until) = seen_from(t.sort, t.moves, false);
        if away <= if had { until } else { from } {
            let which = match t.sort {
                SeenSort::Aircraft | SeenSort::Boat => 0,
                SeenSort::Car => 1,
                SeenSort::Person => 2,
            };
            let flies = if t.sort == SeenSort::Aircraft { AIRCRAFT_NEARER_M } else { 0.0 };
            let first = if first(t) { FIRST_NEARER_M } else { 0.0 };
            sorts[which].push((away - flies - first - if had { HAD_NEARER_M } else { 0.0 }, i));
        }
    }
    let (mut all, mut whole) = (Vec::new(), [f32::INFINITY; 4]);
    for (mut of, most) in sorts.into_iter().zip([most.aircraft, most.cars, most.people]) {
        of.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, i) in of.split_off(of.len().min(most)) {
            let until = &mut whole[things[i].sort as usize];
            *until = until.min(on_the_map(things[i].at, eye));
        }
        all.extend(of.into_iter().map(|(_, i)| i));
    }
    (all, whole)
}

/// What a thing is like besides where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SeenState {
    flags: u8,
    harm: crate::coop::VehDamageSnapshot,
    weapon: u32,
    outfit: u32,
    health: u8,
    dead: bool,
}

/// What is known of one thing, by what the pictures said of it (`leonida_eye.rs`).
#[derive(Clone, Copy, Debug)]
struct Known {
    entity: u64,
    model: u64,
    sort: SeenSort,
    state: SeenState,
    drives: bool,
    place: PlaceRead,
    /// When it was read that it goes, last (0: never).
    went_ms: u64,
}

impl Known {
    /// How it is said.
    fn word(&self) -> crate::coop::WorldSyncEntity {
        let ahead = self.place.turned[1];
        let drives = if self.drives { crate::coop::WORLD_ENT_FLAG_HAS_DRIVER } else { 0 };
        crate::coop::WorldSyncEntity {
            net_id: self.place.number,
            is_veh: self.sort != SeenSort::Person,
            model_hash: self.model,
            pos: self.place.at,
            heading_deg: (-ahead[0]).atan2(ahead[1]).to_degrees(),
            vel: self.place.goes,
            flags: self.state.flags | drives,
        }
    }
}

/// The last a guest was told of one.
#[derive(Clone, Copy, Debug)]
struct ToldOf {
    entity: u64,
    sort: SeenSort,
    /// When it came to stand as it was said.
    stood_ms: u64,
    /// 0: they were not told yet.
    ms: u64,
    /// The last word did not go out: the session was held by another thread.
    unsaid: bool,
    /// How often it was said again that it stands so.
    times: u8,
    word: Option<crate::coop::WorldSyncEntity>,
    state: SeenState,
    /// When it was said last; when first as it is, and how often again.
    state_ms: u64,
    state_since_ms: u64,
    state_times: u8,
    lean: LeanTold,
    /// When its harm, or that it is whole, was said last; and that it is to be said again as it is (`leonida_back.rs`).
    harm_ms: u64,
    harm_again: bool,
}

/// One guest's list.
#[derive(Debug, Default)]
struct View {
    guest: u32,
    edge: Edge,
    shares: bool,
    /// What a change of that was like (`leonida_change.rs`).
    change: StreetChange,
    told: std::collections::BTreeMap<u32, ToldOf>,
    named_ms: u64,
    changed: bool,
    /// How far around them nothing of each sort was left out, at the least since they were told; `None`: not looked at yet.
    whole: Option<[f32; 4]>,
    /// For a guest that takes all: where what stands is the host's.
    stands: Option<([i32; 2], u16)>,
    /// How often they were back after their line was cut, and when they were told all again for it (`leonida_back.rs`).
    back: u32,
    back_ms: u64,
}

#[derive(Debug, Default)]
struct Views {
    of: Vec<View>,
    known: std::collections::BTreeMap<u32, Known>,
    choose_ms: u64,
    /// How many times less often than ever what is far is said, and what it is found by: how long a step took lately.
    slow: f32,
    took_us: f32,
    /// How long it took to decide and to send, a picture, lately.
    decided_us: f32,
    bytes: usize,
    second_ms: u64,
    line: Line,
    relay: RelayRoom,
    said_ms: u64,
}

/// A relay passes on so many packets of one player a second, 1,200 with Menyoo's, and drops all that come after them in
/// that second, whatever they are: with five guests behind it the host stood still for the last part of every second at all
/// of theirs, their hits and their list lost as well. So the streets have this many of them, and the players the rest; what
/// there is no room for at one picture is not said late but as it is at the next, to each in turn. (700 until the players'
/// places went 40 times a second at any distance: a fight behind a relay needs what is left.)
const RELAY_STREETS: f32 = 600.0;

#[derive(Debug, Default)]
struct RelayRoom {
    left: f32,
    ms: u64,
    /// Whose turn it is, by their place among the guests: who had to wait first.
    turn: usize,
}

impl RelayRoom {
    /// Has each of `guests` told at a picture, and those of `by_relay` while there is room; `tell` gives the bytes it was.
    fn each(&mut self, guests: &[crate::coop::FarGuest], by_relay: &[u32], now_ms: u64, mut tell: impl FnMut(&crate::coop::FarGuest) -> usize) {
        let passed = now_ms.saturating_sub(self.ms).min(100) as f32 / 1_000.0;
        (self.left, self.ms) = ((self.left + passed * RELAY_STREETS).min(RELAY_STREETS * 0.1), now_ms);
        let mut waits = None;
        for i in 0..guests.len() {
            let at = (self.turn + i) % guests.len();
            if !by_relay.contains(&guests[at].id) {
                tell(&guests[at]);
            } else if waits.is_none() && self.left > 0.0 {
                self.left -= tell(&guests[at]).div_ceil(1_000) as f32;
            } else {
                waits.get_or_insert(at);
            }
        }
        self.turn = waits.unwrap_or(self.turn);
    }
}

static VIEWS: Mutex<Option<Views>> = Mutex::new(None);

/// What of this game is not to be told: the players and what is theirs, by address and by place, and the cars a guest
/// drives.
struct NotTold<'a> {
    vehicles: &'a [u64],
    people: &'a [u64],
    places: &'a [([f32; 3], f32)],
    models: &'a [u64],
    own_model: u64,
    driven: &'a [u32],
}

/// Whoever and whatever is this near to somebody who plays comes first on every guest's list, and never goes off it as long
/// as the host's game has it.
const BESIDE_M: f32 = 25.0;

impl Views {
    /// All that went when the host's game showed the last picture, where it was, and none of it goes.
    fn come_to_a_stand(&self) -> Vec<PlaceRead> {
        let went = self.known.values().map(|k| k.place).filter(|place| place.goes != [0.0; 3]);
        went.map(|place| PlaceRead { goes: [0.0; 3], ..place }).collect()
    }

    /// What a picture of the host's game says.
    fn take(&mut self, picture: &Glance) {
        for read in &picture.states {
            let StateRead { place, entity, model, sort, state, drives } = *read;
            let went_ms = self.known.get(&place.number).filter(|k| k.entity == entity).map_or(0, |k| k.went_ms);
            self.known.insert(place.number, Known { entity, model, sort, state, drives, place, went_ms });
        }
        for place in &picture.places {
            if let Some(known) = self.known.get_mut(&place.number) {
                known.place = *place;
                if !near(place.goes, [0.0; 3], STANDS_MPS) {
                    known.went_ms = picture.now_ms;
                    known.drives |= place.by_its_way && known.sort != SeenSort::Person;
                }
            }
        }
        for (people, there) in &picture.there {
            let there: std::collections::BTreeSet<u32> = there.iter().copied().collect();
            self.known.retain(|n, k| (k.sort == SeenSort::Person) != *people || there.contains(n));
        }
    }

    /// Puts what a guest is to have onto their list, and what they are not off it.
    fn choose(&mut self, guest: &crate::coop::FarGuest, picture: &Glance) {
        let (host, now_ms) = (picture.host, picture.now_ms);
        // (One that waits at a light has moved, and will: it is seen from as far as before.)
        let moves = |k: &Known| {
            let went = k.went_ms != 0 && now_ms.saturating_sub(k.went_ms) < WENT_MS;
            went || k.drives || k.state.flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER != 0
        };
        let things: Vec<SeenThing> = self
            .known
            .iter()
            .map(|(number, k)| SeenThing { entity: k.entity, number: *number, sort: k.sort, at: k.place.at, moves: moves(k) })
            .collect();
        let pins = pinned_now();
        let first = |t: &SeenThing| pins.binary_search(&t.number).is_ok() || picture.players.iter().any(|p| near(*p, t.at, BESIDE_M));
        let most = Most::asked().within(guest.room);
        let i = self.of.iter().position(|v| v.guest == guest.id).unwrap_or_else(|| {
            self.of.push(View { guest: guest.id, ..View::default() });
            self.of.len() - 1
        });
        let view = &mut self.of[i];
        let (apart, high) = (on_the_map(host, guest.at), (host[2] - guest.at[2]).abs());
        let keeps = guest.all.is_some() && crate::coop::leonida_keeps_its_own(guest.id);
        let shares = view.edge.follow(apart, high, keeps, now_ms);
        view.changed |= shares != view.shares;
        view.shares = shares;
        let had = |t: &SeenThing| view.told.get(&t.number).is_some_and(|o| o.entity == t.entity);
        view.stands = guest.all.map(|_| if shares { stands_for(host, keeps) } else { ([0; 2], 0) });
        let (chosen, whole) = match (guest.all, view.stands) {
            (Some(room), Some(stands)) if shares => {
                let asked = Most::asked_of_all();
                let room = (room.0.min(asked.cars), room.1.min(asked.people));
                all_for(&things, guest.at, stands, had, first, room, asked.aircraft)
            }
            _ => chosen_for(&things, guest.at, shares, had, first, most),
        };
        view.whole = Some(view.whole.map_or(whole, |was| std::array::from_fn(|i| whole[i].min(was[i]))));
        let stays: std::collections::BTreeSet<u32> = chosen.iter().map(|i| things[*i].number).collect();
        let away = |at: [f32; 3]| on_the_map(at, guest.at);
        let goes = view.told.iter().filter(|(n, _)| !stays.contains(n)).filter_map(|(_, one)| one.word);
        let went: Vec<f32> = goes.map(|word| away(word.pos)).collect();
        let before = view.told.len();
        view.told.retain(|n, _| stays.contains(n));
        view.changed |= view.told.len() != before;
        let new = chosen.iter().map(|i| things[*i]).filter(|t| !view.told.contains_key(&t.number));
        let came: Vec<f32> = new.map(|t| away(t.at)).collect();
        view.note_the_change(&came, &went, apart, keeps, now_ms);
        for t in chosen.into_iter().map(|i| things[i]) {
            let new = ToldOf {
                entity: t.entity,
                sort: t.sort,
                stood_ms: 0,
                ms: 0,
                unsaid: false,
                times: 0,
                word: None,
                state: SeenState::default(),
                state_ms: 0,
                state_since_ms: 0,
                state_times: 0,
                lean: LeanTold::default(),
                harm_ms: 0,
                harm_again: false,
            };
            let one = view.told.entry(t.number).or_insert(new);
            // (The title gave the number to another meanwhile.)
            if one.entity != t.entity {
                *one = new;
            }
        }
    }

    /// What there is to tell this guest of a picture: everything that goes, what has come to stand or stands otherwise than
    /// it was said, and now and then what stands, in case a word was lost.
    fn news(&mut self, guest: &crate::coop::FarGuest, picture: &Glance) -> crate::coop::StreetNews {
        let now_ms = picture.now_ms;
        let mut news = crate::coop::StreetNews { read_ms: Some(picture.at_ms), ..Default::default() };
        let Some(i) = self.of.iter().position(|v| v.guest == guest.id) else { return news };
        self.of[i].tells_who_is_back(now_ms);
        let mut told = std::mem::take(&mut self.of[i].told);
        // (A whole street does not come at one picture; the nearest first.)
        let new = told.iter().filter(|(_, one)| one.word.is_none());
        let pins = pinned_now();
        let place = |number: &u32| match pins.binary_search(number) {
            Ok(_) => -1.0,
            Err(_) => self.known.get(number).map_or(f32::INFINITY, |k| on_the_map(k.place.at, guest.at)),
        };
        let mut new: Vec<(f32, u32)> = new.map(|(number, _)| (place(number), *number)).collect();
        new.sort_by(|a, b| a.0.total_cmp(&b.0));
        let waits: std::collections::BTreeSet<u32> = new.into_iter().skip(FIRST_AT_ONCE).map(|one| one.1).collect();
        let mut states = Vec::new();
        for (number, one) in told.iter_mut().filter(|(number, _)| !waits.contains(number)) {
            // (One that went is taken off the list by the next choice.)
            let Some(known) = self.known.get(number).filter(|k| k.entity == one.entity) else { continue };
            let (word, state) = (known.word(), known.state);
            let away = on_the_map(word.pos, guest.at);
            let (since, first, far) = (now_ms.saturating_sub(one.ms), one.word.is_none(), away > NEVER_SLOWER_M);
            let goes = !near(word.vel, [0.0; 3], STANDS_MPS);
            let says = match one.word.filter(|_| !one.unsaid) {
                None => true,
                Some(was) if goes => word.pos != was.pos && (!far || since >= far_every_ms(self.slow)),
                Some(was) => is_another_word(&was, &word) || match SAID_AGAIN_AFTER_MS.get(usize::from(one.times)) {
                    Some(after) => now_ms >= one.stood_ms + after,
                    None => since >= STANDS_SAID_MS[usize::from(far)],
                },
            };
            if says {
                // (One that did not go out is said for the first time now.)
                if first || one.unsaid || one.word.is_some_and(|was| is_another_word(&was, &word)) {
                    (one.stood_ms, one.times) = (now_ms, 0);
                } else {
                    one.times = one.times.saturating_add(1);
                }
                (one.word, one.ms, one.unsaid) = (Some(word), now_ms, false);
                if word.is_veh { news.cars.push(word) } else { news.people.push(word) }
                if word.is_veh && known.place.by_its_way {
                    news.by_their_way.push(*number);
                }
            }
            if word.is_veh {
                let lean = leans(one.sort, !near(word.vel, [0.0; 3], 1.0), one.lean.leant(), known.place.turned);
                news.turned.extend(one.lean.says(lean, now_ms).map(|lean| (*number, lean)));
            }
            if word.is_veh {
                let harm = state.harm.steady_state();
                let worth = harm.has_any_damage() || harm.doors_open_mask != 0 || harm.lights_state_mask & LAMPS_ON != 0;
                let is_new = harm != one.state.harm && (worth || !first);
                if (is_new || one.harm_again) && news.harm.len() < HARM_AT_ONCE {
                    let mut said = harm;
                    if (one.state.harm.has_any_damage() || one.harm_again) && !harm.has_any_damage() {
                        said.damage_flags |= crate::coop::VEH_DMG_FLAG_REPAIRED;
                    }
                    news.harm.push((*number, said));
                    (one.state.harm, one.harm_ms, one.harm_again) = (harm, now_ms.max(1), false);
                }
            } else {
                let is_new = one.state_ms == 0 || state != one.state;
                let again = || match SAID_AGAIN_AFTER_MS.get(usize::from(one.state_times)) {
                    Some(after) => now_ms >= one.state_since_ms + after,
                    None => now_ms.saturating_sub(one.state_ms) >= STATE_AGAIN_MS * if far { 4 } else { 1 },
                };
                if is_new || again() {
                    states.push((!is_new, one.state_ms, *number, state));
                }
            }
        }
        // (A packet each. What nobody was told yet goes first, and then who waits longest.)
        states.sort_unstable_by_key(|(again, said_ms, number, _)| (*again, *said_ms, *number));
        for (again, _, number, state) in states.into_iter().take(STATES_AT_ONCE) {
            let Some(one) = told.get_mut(&number) else { continue };
            (one.state, one.state_ms) = (state, now_ms.max(1));
            (one.state_since_ms, one.state_times) = if again { (one.state_since_ms, one.state_times.saturating_add(1)) } else { (now_ms, 0) };
            news.states.push(crate::coop::WorldNpcCombatStateCmd {
                net_ent_id: number,
                weapon_hash: state.weapon,
                health_pct: state.health,
                flags: if state.dead { crate::coop::WS_PED_FLAG_DEAD } else { 0 },
                outfit_hash: state.outfit,
            });
        }
        let view = &mut self.of[i];
        view.told = told;
        let since = now_ms.saturating_sub(view.named_ms);
        if view.named_ms == 0 || since >= NAME_MS || view.changed && since >= 300 {
            (view.named_ms, view.changed) = (now_ms.max(1), false);
            let of = |person: bool| -> Vec<u32> {
                view.told.iter().filter(|(_, t)| (t.sort == SeenSort::Person) == person).map(|(n, _)| *n).collect()
            };
            news.named = Some((of(false), of(true), view.shares));
            news.reach = view.whole.take().unwrap_or([0.0; 4]);
            news.stands = view.stands;
        }
        news
    }

    /// What is far is said less often when a step takes too long or the line loses, and as often as ever when it does not.
    fn weigh(&mut self, took_us: f32, now_ms: u64) {
        self.took_us = if self.took_us == 0.0 { took_us } else { self.took_us * 0.98 + took_us * 0.02 };
        let passed = now_ms.saturating_sub(self.second_ms);
        if passed < 1_000 {
            return;
        }
        let a_second = self.bytes as f32 * 1_000.0 / passed as f32;
        let (over, full) = (self.took_us / PICTURE_TAKES_US, self.line.is_full());
        // (Not by the first second, in which everything is said for the first time.)
        if self.second_ms != 0 && (over > 1.0 || full) {
            self.slow = (self.slow * 1.25).min(SLOWEST);
        } else if over < 0.8 {
            self.slow = (self.slow / 1.45).max(1.0);
        }
        crate::meter::sent(self.took_us, a_second, 1.0 / self.slow, self.of.iter().map(|v| v.told.len()).sum());
        (self.bytes, self.second_ms) = (0, now_ms);
    }

    /// What a picture of the host's game says is told to each guest.
    fn step(&mut self, picture: &Glance, guests: &[crate::coop::FarGuest]) {
        let began = Instant::now();
        self.take(picture);
        self.choose_in_time(picture, guests);
        let mut relay = std::mem::take(&mut self.relay);
        relay.each(guests, &crate::coop::leonida_by_relay(), picture.now_ms, |guest| {
            let news = self.news(guest, picture);
            let said = crate::coop::leonida_tell_streets(guest.id, &news);
            match said {
                Some(bytes) => self.bytes += bytes,
                None => self.was_not_said(guest.id, &news),
            }
            said.unwrap_or(0)
        });
        self.relay = relay;
        self.decided_us = self.decided_us * 0.98 + began.elapsed().as_micros() as f32 * 0.02;
    }

    fn choose_in_time(&mut self, picture: &Glance, guests: &[crate::coop::FarGuest]) {
        self.of.retain(|v| guests.iter().any(|g| g.id == v.guest));
        let new = guests.iter().any(|g| self.of.iter().all(|v| v.guest != g.id));
        if new || picture.now_ms.saturating_sub(self.choose_ms) >= CHOOSE_MS {
            self.choose_ms = picture.now_ms;
            guests.iter().for_each(|guest| self.choose(guest, picture));
        }
    }

    /// The session was in use: what was to be said is said the next time, the list too, and a car's harm is new again.
    fn was_not_said(&mut self, guest: u32, news: &crate::coop::StreetNews) {
        let Some(view) = self.of.iter_mut().find(|v| v.guest == guest) else { return };
        for word in news.cars.iter().chain(&news.people) {
            view.told.get_mut(&word.net_id).into_iter().for_each(|one| one.unsaid = true);
        }
        for state in &news.states {
            view.told.get_mut(&state.net_ent_id).into_iter().for_each(|one| one.state_ms = 0);
        }
        if news.named.is_some() {
            view.named_ms = 0;
        }
        // (Made nothing of, what was repaired was not said to be.)
        for (number, _) in &news.harm {
            view.told.get_mut(number).into_iter().for_each(|one| one.harm_again = true);
        }
    }
}

/// How a vehicle goes. The title drives those far from its player without their being in its physics, where they stand
/// still, and with nobody at the wheel yet: they go as fast as they came from where they were, `passed` seconds ago.
fn goes_by_its_way(goes: [f32; 3], was: [f32; 3], at: [f32; 3], passed: f32) -> [f32; 3] {
    if !near(goes, [0.0; 3], 0.2) || !(0.05..=1.5).contains(&passed) {
        return goes;
    }
    let by_way: [f32; 3] = std::array::from_fn(|i| (at[i] - was[i]) / passed);
    // (Slower it only settles; faster it was put elsewhere.)
    if near(by_way, [0.0; 3], 1.0) || !near(by_way, [0.0; 3], 90.0) { goes } else { by_way }
}

/// For so long after it went without being in the physics a car is taken to be driven, though it has nobody at the wheel.
const TITLE_DRIVES_MS: u64 = 30_000;

/// The lamps a car has on, of those told.
const LAMPS_ON: u8 =
    crate::coop::VEH_LIGHT_ON_HEADLIGHTS | crate::coop::VEH_LIGHT_ON_HIGHBEAMS | crate::coop::VEH_LIGHT_ON_BRAKES;

/// Whether what a guest was told of one is not how it is any more.
fn is_another_word(told: &crate::coop::WorldSyncEntity, is: &crate::coop::WorldSyncEntity) -> bool {
    let turned = menyoo_mp_proto::shortest_angle_delta_deg(told.heading_deg, is.heading_deg).abs();
    let moved = if is.is_veh { 0.12 } else { 0.08 };
    !near(told.pos, is.pos, moved) || turned > 2.5 || told.flags != is.flags || !near(told.vel, is.vel, 0.3)
}

fn vehicle_state(base: u64, rvas: &RvaTable, veh: u64) -> SeenState {
    use crate::coop::{
        VEH_DMG_FLAG_ON_FIRE, VEH_DMG_FLAG_WRECKED, WORLD_ENT_FLAG_COP_DRIVER, WORLD_ENT_FLAG_HAS_DRIVER,
        WORLD_ENT_FLAG_VEH_ON_FIRE, WORLD_ENT_FLAG_VEH_TIRES_BURST, WORLD_ENT_FLAG_VEH_WRECKED,
    };
    let harm = read_veh_damage_snapshot(base, rvas, veh, true);
    let driver = read_veh_driver_ped_safe(base, rvas, veh);
    let siren = siren_is_on(base, rvas, veh);
    let flags = [
        (driver.is_some(), WORLD_ENT_FLAG_HAS_DRIVER),
        (driver.is_some_and(|d| is_law_or_emergency_driver(base, rvas, veh, d)), WORLD_ENT_FLAG_COP_DRIVER),
        (siren, WS_VEH_FLAG_SIREN_ON | WS_VEH_FLAG_SIREN_ACTIVE_AUDIO | WORLD_ENT_FLAG_COP_DRIVER),
        (harm.tire_burst_mask != 0, WORLD_ENT_FLAG_VEH_TIRES_BURST),
        (harm.damage_flags & VEH_DMG_FLAG_WRECKED != 0, WORLD_ENT_FLAG_VEH_WRECKED),
        (harm.damage_flags & VEH_DMG_FLAG_ON_FIRE != 0, WORLD_ENT_FLAG_VEH_ON_FIRE),
    ];
    let flags = flags.into_iter().filter(|f| f.0).fold(0, |all, f| all | f.1);
    SeenState { flags, harm, ..SeenState::default() }
}

fn person_state(base: u64, rvas: &RvaTable, ped: u64, number: u32) -> SeenState {
    let dead = is_ped_dead_safe(base, rvas, ped);
    let health = match read_ped_health(base, rvas, ped) {
        _ if dead => 0,
        Some((is, most)) if most > 1.0 => ((is / most).clamp(0.01, 1.0) * 100.0).round() as u8,
        _ => 100,
    };
    SeenState {
        dead,
        health,
        weapon: weapon_in_use(base, rvas, number),
        outfit: read_active_ped_outfit_state(base, rvas, number).1,
        ..SeenState::default()
    }
}

/// The weapon a character has in use, by the title's key; 0 if none.
fn weapon_in_use(base: u64, rvas: &RvaTable, number: u32) -> u32 {
    if rvas.fn_get_ped_weapon_mgr == 0 || rvas.fn_get_current_weapon == 0 || rvas.item_info_hash == 0 {
        return 0;
    }
    // SAFETY: the title's own look-ups, as the engine makes them for its list of people.
    let (weapons_of, in_use): (extern "system" fn(u32) -> u64, extern "system" fn(u64, u32) -> u64) = unsafe {
        (
            std::mem::transmute((base + rvas.fn_get_ped_weapon_mgr) as usize),
            std::mem::transmute((base + rvas.fn_get_current_weapon) as usize),
        )
    };
    let weapons = weapons_of(number);
    if weapons <= 0x10000 {
        return 0;
    }
    let one = Some(in_use(weapons + rvas.wep_mgr_active_slot, 0)).filter(|one| *one > 0x10000);
    let what = one.and_then(|one| trainer::safe_read::<u64>((one + 0x28) as usize)).filter(|what| *what > 0x10000);
    what.and_then(|what| trainer::safe_read::<u32>((what + rvas.item_info_hash) as usize)).unwrap_or(0)
}

/// Once an update, for a host.
fn step_far_streets(base: u64, rvas: &RvaTable, host: [f32; 3], not: &NotTold<'_>) {
    let now_ms = hook_monotonic_ms();
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    if now_ms.saturating_sub(LAST_MS.load(Ordering::Relaxed)) < PICTURE_LEAST_MS {
        return;
    }
    let Some(guests) = crate::coop::leonida_far_guests() else { return };
    LAST_MS.store(now_ms, Ordering::Relaxed);
    let mut eye = EYE.lock().unwrap_or_else(|e| e.into_inner());
    if guests.is_empty() {
        if eye.take().is_some() {
            hand_to_the_teller(Glance::default(), guests);
        }
        return;
    }
    let eye = eye.get_or_insert_with(Eye::default);
    let began = Instant::now();
    let mut picture = eye.look(base, rvas, host, not, now_ms);
    let own_speed = picture.places.iter().filter(|p| !p.by_its_way).map(|p| (p.number, p.at, p.goes));
    picture.at_ms = crate::coop::leonida_moment_of_streets(own_speed);
    picture.players = guests.iter().map(|g| g.at).chain([host]).chain(crate::coop::leonida_players_places()).collect();
    if !picture.there.is_empty() {
        eye.note_whom_the_host_has();
    }
    picture.looked_us = began.elapsed().as_nanos() as f32 / 1_000.0;
    step_shocks_of_the_host(|| eye.in_the_physics(host), now_ms);
    if tells_on_its_own() { hand_to_the_teller(picture, guests) } else { tell_at_once(&picture, &guests) }
}

// ---- A guest's side ----

/// How many of a host's things this game has room for, told to the host now and then
/// ([`crate::coop::leonida_say_streets`]). A host says a number too, for a guest to know that it sends lists.
fn say_room_for_streets(base: u64, rvas: &RvaTable, tick: u64) {
    if tick % 60 != 0 {
        return;
    }
    if !crate::coop::leonida_far_is_on() {
        crate::coop::leonida_say_streets(0);
        return;
    }
    if leonida_all_is_told() {
        let Ok(slots) = COOP_WORLD_SYNC_ENTS.try_lock() else { return };
        let here = [true, false].map(|cars| slots.iter().filter(|s| s.is_veh == cars && s.ent_ptr > 0x10000).count());
        if let Some((_, _, _, me)) = read_local_ped(base, rvas).and_then(|me| trainer::read_entity_basis_and_pos(me, rvas)) {
            say_what_is_shown(base, rvas, &slots, me);
        }
        drop(slots);
        // (Not by how long it takes here: the host left out by that what stood before the guest.)
        let (vehicles, people) = room_for_all(base, rvas, here);
        // (With little room it is said as ever: an older host would take the other word for a lot.)
        if vehicles + people >= CARS_MOST + PEOPLE_FOR_ONE + AIRCRAFT_MOST {
            crate::coop::leonida_say_room_for_all(vehicles, people);
        } else {
            crate::coop::leonida_say_streets((vehicles + people).max(24) as u16);
        }
        return;
    }
    let here = COOP_DIAG_WORLD_SYNC_ENTS.load(Ordering::Relaxed);
    // Each keeps a script's handle for as long as it is here: a quarter of the title's room for those. And the title has
    // its own vehicles and people to make.
    let handles = handles_taken(base, rvas).map_or(400, |(_, room)| room / 4);
    let left = |pool: u64| {
        let (taken, room) = census_room(base, rvas, pool);
        if room == 0 { 600 } else { room.saturating_sub(taken + 80) + here }
    };
    let room = handles.min(left(rvas.vehicle_pool)).min(left(rvas.ped_pool)).clamp(24, 600);
    let part = BROUGHT.lock().unwrap_or_else(|e| e.into_inner()).part_that_fits();
    crate::coop::leonida_say_streets(((room as f32 * part) as u16).max(24));
}

/// How long it takes a guest's game to make the host's things and bring them along, an update.
struct Brought {
    took_us: f32,
    /// The part of the room there is that is said, by that.
    part: f32,
}

static BROUGHT: Mutex<Brought> = Mutex::new(Brought { took_us: 0.0, part: 1.0 });

impl Brought {
    fn note(&mut self, took_us: f32) {
        self.took_us = self.took_us * 0.98 + took_us * 0.02;
    }

    fn part_that_fits(&mut self) -> f32 {
        let over = self.took_us / TAKES_US;
        if over > 1.0 {
            self.part = (self.part * 0.85).max(0.1);
        } else if over < 0.7 {
            self.part = (self.part + 0.03).min(1.0);
        }
        self.part
    }
}

/// The update has done with the host's cars and people here, which it began with at `began`.
fn streets_took(began: Instant) {
    if !crate::coop::leonida_named_by_the_host() {
        return;
    }
    let mut brought = BROUGHT.lock().unwrap_or_else(|e| e.into_inner());
    brought.note(began.elapsed().as_micros() as f32);
    crate::meter::brought(brought.took_us, brought.part);
}

/// How many of the host's cars and people a guest keeps: as many as the host names, or as the engine has it.
fn kept_of_the_hosts(cars: usize, people: usize) -> (usize, usize) {
    if crate::coop::leonida_named_by_the_host() { (cars.max(VEHICLES_OF_ALL + 20), people.max(PEOPLE_OF_ALL + 20)) } else { (cars, people) }
}

/// The host's last list: what is on it stays, said again or not, and what is not goes.
fn keep_what_is_named(slots: &mut [CoopWorldSyncSlot], now: Instant) {
    let Some((vehicles, people)) = crate::coop::leonida_take_named() else { return };
    let [vehicles, people] = [vehicles, people].map(|of| of.into_iter().collect::<std::collections::HashSet<u32>>());
    keep_harm_of(&vehicles, hook_monotonic_ms());
    let shares = crate::coop::leonida_streets_are_the_hosts();
    for slot in slots.iter_mut().filter(|s| !s.is_mission) {
        let named = if slot.is_veh { &vehicles } else { &people }.contains(&slot.net_id);
        if stays_though_unnamed(slot.net_id, named, hook_monotonic_ms()) || named {
            // (Until two lists more were lost.)
            slot.last_rx_instant = now + Duration::from_secs(2);
        } else if shares {
            slot.last_rx_instant = now.checked_sub(Duration::from_secs(20)).unwrap_or(now);
        } else {
            // The streets are the guest's own again: it goes within the next seconds, not all of them at one update.
            let sooner = Duration::from_millis(u64::from(slot.net_id % 8) * 280);
            slot.last_rx_instant = slot.last_rx_instant.min(now).checked_sub(sooner).unwrap_or(now);
        }
    }
}

/// How much nearer things look than to the bare eye, as a part: 1.0 without a scope.
static ZOOM: AtomicU32 = AtomicU32::new(0x3F80_0000);

/// Once an update.
fn follow_the_zoom(base: u64, rvas: &RvaTable) {
    let fov = Some(rvas.cam_fov_deg).filter(|rva| *rva != 0).and_then(|rva| trainer::safe_read::<f32>((base + rva) as usize));
    let zoom = fov.filter(|fov| (1.0..=180.0).contains(fov)).map_or(1.0, |fov| (fov / 45.0).min(1.0));
    ZOOM.store(zoom.to_bits(), Ordering::Relaxed);
}

/// Whether one of the host's can be left to itself at this update: far away, it is brought to its place less often.
fn rests_now(slot: &CoopWorldSyncSlot, player: [f32; 3], tick: u64, now_ms: u64) -> bool {
    if !crate::coop::leonida_named_by_the_host()
        || slot.is_mission
        || tick.saturating_sub(slot.spawned_at_tick) <= 30
    {
        return false;
    }
    // (Through a scope what is far is near.)
    let away = on_the_map(slot.target_pos, player) * f32::from_bits(ZOOM.load(Ordering::Relaxed));
    // (Or it only just stopped: `leonida_stands.rs`.)
    let moves = comes_to_stand(slot, !near(slot.last_vel, [0.0; 3], RESTS_BELOW_MPS), now_ms);
    // (Those that stand far off by turns, at updates at which health is looked at.)
    if !moves && away >= 120.0 {
        return tick % 48 != u64::from(slot.net_id % 4) * 12;
    }
    let every = match (moves, away) {
        (true, ..70.0) => 1,
        (true, ..160.0) => 2,
        (true, _) => 3,
        (false, ..40.0) => 4,
        (false, _) => 12,
    };
    // (All at one update: health is looked at every four and every six, and one that rests then is never looked at.)
    tick % every != 0
}

/// Farther than this an aircraft of the host's is put where it is, as its way goes up or down, and not flown there.
const AIRCRAFT_PUT_M: f32 = 80.0;

/// An aircraft of the host's, now at `at`, that goes `goes` and is turned as `lean` has it, or as its way goes with a host
/// that does not say it: whether it was put there.
fn put_aircraft(
    base: u64,
    rvas: &RvaTable,
    veh: u64,
    player: [f32; 3],
    (at, heading, goes): ([f32; 3], f32, [f32; 3]),
    lean: Option<[f32; 2]>,
) -> bool {
    let flies = matches!(read_vehicle_type(veh, rvas), Some(1 | 5 | 6)) && goes[0].hypot(goes[1]) > 8.0;
    if !flies || near(at, player, AIRCRAFT_PUT_M) {
        return false;
    }
    let climbs = || goes[2].atan2(goes[0].hypot(goes[1])).to_degrees().clamp(-25.0, 25.0);
    let [pitch, roll] = lean.unwrap_or_else(|| [climbs(), 0.0]);
    let (right, ahead, up) = build_basis_from_yaw_pitch_roll(heading, pitch, roll);
    let _ = write_entity_matrix_3d_safe(base, rvas, veh, right, ahead, up, at);
    commit_entity_phys_sync(base, rvas, veh);
    set_entity_velocity_native(base, rvas, veh, goes);
    true
}

/// How far around the guest their own go while the streets are the host's, by sort: never further than the host told them of
/// everything there is, or there would be nobody's. It comes nearer at once, and goes out again only when it held for
/// [`REACH_HOLDS_MS`], and slowly: the list changes at every step, and cars would come and go with it.
#[derive(Clone, Copy, Debug)]
struct OwnReach {
    is: [f32; 4],
    held_ms: [u64; 4],
    at_ms: u64,
}

static OWN_REACH: Mutex<Option<OwnReach>> = Mutex::new(None);
const REACH_HOLDS_MS: u64 = 4_000;
/// How fast it goes out, in metres a second, and as a part of itself.
const REACH_WIDENS: (f32, f32) = (4.0, 0.05);

const SORTS: [SeenSort; 4] = [SeenSort::Aircraft, SeenSort::Boat, SeenSort::Car, SeenSort::Person];

impl OwnReach {
    fn follow(was: Option<Self>, said: [f32; 4], now_ms: u64) -> Self {
        let all = crate::coop::leonida_told_all().is_some();
        let said: [f32; 4] = std::array::from_fn(|i| said[i].min(seen_from(SORTS[i], true, all).1));
        let Some(mut now) = was else { return Self { is: said, held_ms: [now_ms; 4], at_ms: now_ms } };
        let passed = (now_ms.saturating_sub(now.at_ms) as f32 / 1_000.0).min(1.0);
        now.at_ms = now_ms;
        for i in 0..4 {
            if said[i] <= now.is[i] {
                (now.is[i], now.held_ms[i]) = (said[i], now_ms);
            } else if now_ms.saturating_sub(now.held_ms[i]) >= REACH_HOLDS_MS {
                now.is[i] = (now.is[i] + REACH_WIDENS.0.max(REACH_WIDENS.1 * now.is[i]) * passed).min(said[i]);
            }
        }
        now
    }
}

/// At each look at the guest's own.
fn follow_the_reach() {
    let Some(said) = crate::coop::leonida_told_until() else { return };
    let mut reach = OWN_REACH.lock().unwrap_or_else(|e| e.into_inner());
    *reach = Some(OwnReach::follow(*reach, said, hook_monotonic_ms()));
}

/// How far around the guest one of their own of that sort goes, by the host's list.
fn own_reach(sort: SeenSort, moves: bool) -> f32 {
    let reach = OWN_REACH.lock().unwrap_or_else(|e| e.into_inner());
    let all = crate::coop::leonida_told_all().is_some();
    seen_from(sort, moves, all).1.min(reach.map_or(0.0, |r| r.is[sort as usize]))
}

/// How far around the guest a vehicle of their own, now at `at`, goes while the streets are the host's.
fn own_goes_from(base: u64, rvas: &RvaTable, veh: u64, at: [f32; 3]) -> f32 {
    if !crate::coop::leonida_named_by_the_host() {
        return OWN_STREETS_M;
    }
    let sort = match read_vehicle_type(veh, rvas) {
        Some(1 | 5 | 6) => SeenSort::Aircraft,
        Some(9..=11) => SeenSort::Boat,
        _ => SeenSort::Car,
    };
    let driven = read_veh_driver_ped_safe(base, rvas, veh).is_some();
    // (What stands where the host's game has nothing any more is the guest's own.)
    if let Some((centre, stands)) = crate::coop::leonida_told_all().filter(|_| !driven && sort != SeenSort::Aircraft)
        && on_the_map(at, [centre[0], centre[1], 0.0]) > stands
    {
        return 0.0;
    }
    // (Nor does what goes where the host's game has nothing that goes, or what the guest looks at: `leonida_edge.rs`.)
    if driven && sort != SeenSort::Aircraft && own_goes_on(at, false) {
        return 0.0;
    }
    own_reach(sort, driven)
}

/// When the streets around the guest became the host's; 0: they are the guest's own.
static SHARED_SINCE_MS: AtomicU64 = AtomicU64::new(0);
/// For so long after that one of the guest's own that is this near in front of them stays, so that it does not go before
/// their eyes: most have left the picture by then.
const STAYS_IN_VIEW_MS: u64 = 3_000;
const IN_FRONT_M: f32 = 70.0;

/// Where the camera is and which way it looks, while what it shows is spared.
fn spared_view(base: u64, rvas: &RvaTable) -> Option<([f32; 3], [f32; 3])> {
    let now_ms = hook_monotonic_ms().max(1);
    let since = match SHARED_SINCE_MS.load(Ordering::Relaxed) {
        0 => {
            SHARED_SINCE_MS.store(now_ms, Ordering::Relaxed);
            now_ms
        }
        since => since,
    };
    if now_ms.saturating_sub(since) >= STAYS_IN_VIEW_MS || !crate::coop::leonida_named_by_the_host() {
        return None;
    }
    trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead))
}

fn is_in_front(view: Option<([f32; 3], [f32; 3])>, at: [f32; 3]) -> bool {
    view.is_some_and(|(eye, ahead)| {
        let way: [f32; 3] = std::array::from_fn(|i| at[i] - eye[i]);
        let away = dist3m(way, [0.0; 3]);
        away < IN_FRONT_M && (0..3).map(|i| way[i] * ahead[i]).sum::<f32>() > 0.6 * away
    })
}

/// The host's whole side in the tests' title: a picture is looked at, and what each guest is told of it.
#[cfg(test)]
struct HostSide {
    eye: Eye,
    views: Views,
}

#[cfg(test)]
impl HostSide {
    fn new() -> Self {
        Self { eye: Eye::default(), views: Views { slow: 1.0, ..Views::default() } }
    }

    fn look(&mut self, table: &RvaTable, host: [f32; 3], not: &NotTold<'_>, guests: &[crate::coop::FarGuest], ms: u64) -> Glance {
        let mut picture = self.eye.look(fake_title::BASE, table, host, not, ms);
        picture.at_ms = ms as u32;
        picture.players = guests.iter().map(|g| g.at).chain([host]).collect();
        picture
    }

    fn picture(
        &mut self,
        table: &RvaTable,
        host: [f32; 3],
        not: &NotTold<'_>,
        guests: &[crate::coop::FarGuest],
        ms: u64,
    ) -> Vec<crate::coop::StreetNews> {
        let picture = self.look(table, host, not, guests, ms);
        self.views.take(&picture);
        self.views.choose_in_time(&picture, guests);
        guests.iter().map(|guest| self.views.news(guest, &picture)).collect()
    }
}

#[cfg(test)]
mod leonida_far_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HOST: [f32; 3] = [1_000.0, 1_000.0, 20.0];
    const MOST: Most = Most { cars: CARS_MOST, people: PEOPLE_FOR_ONE, aircraft: AIRCRAFT_MOST };

    fn from_host(x: f32, z: f32) -> [f32; 3] {
        [HOST[0] + x, HOST[1], HOST[2] + z]
    }

    /// What somebody wears, holds and has left goes in a packet each, and was said once, and again after three seconds or
    /// twelve: one that was lost had them stand there in other clothes for as long.
    #[test]
    fn how_somebody_is_is_said_a_few_times_over_and_who_is_new_first() {
        let t = title();
        t.player(HOST);
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 600, all: None };
        let mut side = HostSide::new();
        let mut said = |from_ms: u64, to_ms: u64| -> Vec<(u64, u32)> {
            let mut said = Vec::new();
            for ms in (from_ms..to_ms).step_by(33) {
                let picture = side.look(&t.table, HOST, &not, &[guest], ms);
                side.views.take(&picture);
                side.views.choose_in_time(&picture, &[guest]);
                said.extend(side.views.news(&guest, &picture).states.iter().map(|s| (ms, s.net_ent_id)));
            }
            said
        };
        let make = |x: f32| {
            let ped = t.make(Kind::Ped, from_host(x, 0.0));
            fake_title::set_model(ped, 13);
            fake_title::number(ped)
        };
        let first = make(10.0);
        let times: Vec<u64> = said(1_000, 9_100).into_iter().map(|one| one.0).collect();
        let since: Vec<u64> = times.iter().map(|ms| ms - times[0]).collect();
        let due = [0].iter().chain(&SAID_AGAIN_AFTER_MS);
        assert!(since.len() == 8 && since.iter().zip(due).all(|(is, due)| (*due..due + 34).contains(is)), "{since:?}");
        assert!((STATE_AGAIN_MS..STATE_AGAIN_MS + 34).contains(&(since[7] - since[6])), "{since:?}");
        // Thirty come at once: each is told of before anybody is told again.
        let all: Vec<u32> = (0..30).map(|i| make(12.0 + i as f32)).collect();
        let news = said(9_100, 9_700);
        let mut told: Vec<u32> = news.iter().map(|one| one.1).filter(|id| *id != first).take(30).collect();
        told.sort_unstable();
        let mut those = all.clone();
        those.sort_unstable();
        assert_eq!(told, those);
    }

    fn thing(number: u32, sort: SeenSort, at: [f32; 3], moves: bool) -> SeenThing {
        SeenThing { entity: 0x10_0000 + u64::from(number), number, sort, at, moves }
    }

    #[test]
    fn a_plane_is_seen_from_far_and_a_passer_by_is_not() {
        let things = [
            thing(1, SeenSort::Aircraft, from_host(1_500.0, 80.0), true),
            thing(2, SeenSort::Aircraft, from_host(1_500.0, 0.0), false),
            thing(3, SeenSort::Car, from_host(280.0, 0.0), true),
            thing(4, SeenSort::Car, from_host(280.0, 0.0), false),
            thing(5, SeenSort::Car, from_host(150.0, 0.0), false),
            thing(6, SeenSort::Person, from_host(110.0, 0.0), true),
            thing(7, SeenSort::Person, from_host(200.0, 0.0), true),
        ];
        let seen = |eye, shares, had: &[u32]| {
            let (chosen, _) = chosen_for(&things, eye, shares, |t| had.contains(&t.number), |_| false, MOST);
            let mut all: Vec<u32> = chosen.into_iter().map(|i| things[i].number).collect();
            all.sort_unstable();
            all
        };
        assert_eq!(seen(HOST, true, &[]), [1, 3, 5, 6]);
        // From three hundred metres over the same street: distances are the map's.
        assert_eq!(seen(from_host(0.0, 300.0), true, &[]), [1, 3, 5, 6]);
        // Streets of their own: only what flies.
        assert_eq!(seen(HOST, false, &[]), [1]);
        // At the edge one that is there stays.
        assert_eq!(seen(from_host(-35.0, 0.0), true, &[3]), [1, 3, 6]);
        assert_eq!(seen(from_host(-35.0, 0.0), true, &[]), [1, 6]);
    }

    #[test]
    fn the_nearest_come_first_and_the_edge_does_not_change_at_every_step() {
        let street = |step: usize| -> Vec<SeenThing> {
            let at = |i: usize| from_host(1.0 + i as f32 + ((i + step) % 3) as f32 * 3.0, 0.0);
            (0..200).map(|i| thing(i as u32 + 1, SeenSort::Car, at(i), true)).collect()
        };
        let mut had: Vec<u32> = Vec::new();
        let mut changes = 0;
        for step in 0..30 {
            let things = street(step);
            let (chosen, _) = chosen_for(&things, HOST, true, |t| had.contains(&t.number), |_| false, MOST);
            let now: Vec<u32> = chosen.into_iter().map(|i| things[i].number).collect();
            assert_eq!(now.len(), CARS_MOST);
            assert!(now.iter().all(|n| *n < 150), "{now:?}");
            changes += usize::from(step > 0) * now.iter().filter(|n| !had.contains(n)).count();
            had = now;
        }
        assert_eq!(changes, 0);
    }

    /// A marina as the real game has them, with more boats at rest than there are places.
    #[test]
    fn beside_a_marina_the_aircraft_are_told() {
        let mut things: Vec<SeenThing> =
            (0..110).map(|i| thing(i + 1, SeenSort::Boat, from_host(20.0 + 6.0 * i as f32, 0.0), false)).collect();
        things.push(thing(500, SeenSort::Aircraft, from_host(800.0, 60.0), true));
        things.push(thing(501, SeenSort::Aircraft, from_host(1_900.0, 400.0), true));
        let (chosen, whole) = chosen_for(&things, HOST, true, |_| false, |_| false, MOST);
        let told: Vec<u32> = chosen.iter().map(|i| things[*i].number).collect();
        assert!(told.contains(&500) && told.contains(&501), "{told:?}");
        assert_eq!(whole[0], f32::INFINITY, "of aircraft all");
        // All the boats at the quay that are near enough to be told of have a place.
        assert_eq!((told.len(), whole[1]), (2 + 17, f32::INFINITY));
    }

    /// The rule: wherever a guest's own go, all that the host has there was told.
    #[test]
    fn nothing_of_the_guests_goes_where_something_of_the_hosts_was_left_out() {
        let mut dice = 77u64;
        let mut roll = move |most: f32| {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 40) as f32 / (1u64 << 24) as f32 * most
        };
        for round in 0..60 {
            let things: Vec<SeenThing> = (0..700)
                .map(|i| {
                    let (away, turn) = (roll(if i % 9 == 0 { 2_400.0 } else { 260.0 }), roll(std::f32::consts::TAU));
                    let at = [HOST[0] + away * turn.cos(), HOST[1] + away * turn.sin(), HOST[2]];
                    thing(i + 1, SORTS[(i % 4) as usize], at, roll(1.0) < 0.3)
                })
                .collect();
            let most = MOST.within([600, 114, 60][round % 3]);
            let had = |t: &SeenThing| t.number % 3 == 0;
            let (chosen, whole) = chosen_for(&things, HOST, true, had, |_| false, most);
            let goes = OwnReach::follow(None, whole, 1);
            for (i, t) in things.iter().enumerate().filter(|(i, _)| !chosen.contains(i)) {
                let (away, sort) = (on_the_map(t.at, HOST), t.sort as usize);
                // (What is told only from nearer on was not left out for want of room.)
                let in_reach = away < goes.is[sort] && away <= seen_from(t.sort, t.moves, false).0;
                assert!(!in_reach, "{round}: {t:?}, {i}, at {away} m, own go within {:?}", goes.is);
            }
            assert!(round % 3 == 0 || goes.is[2] < 170.0 && goes.is[3] < 150.0, "fewer were told: {:?}", goes.is);
        }
    }

    #[test]
    fn how_far_their_own_go_comes_in_at_once_and_goes_out_late_and_slowly() {
        let said = |cars: f32| [f32::INFINITY, f32::INFINITY, cars, f32::INFINITY];
        let mut reach = OwnReach::follow(None, said(180.0), 1_000);
        assert_eq!(reach.is, [2_200.0, 2_200.0, 180.0, 172.0]);
        reach = OwnReach::follow(Some(reach), said(130.0), 1_250);
        assert_eq!(reach.is[2], 130.0);
        // A list that goes to and fro: it stays where it was the nearest.
        for i in 0..40u64 {
            reach = OwnReach::follow(Some(reach), said(if i % 4 == 0 { 130.0 } else { 160.0 }), 1_500 + i * 1_000);
            assert_eq!(reach.is[2], 130.0);
        }
        let (mut last, from) = (reach.is[2], 40_500);
        for i in 1..=60u64 {
            reach = OwnReach::follow(Some(reach), said(160.0), from + i * 250);
            assert!(reach.is[2] - last <= 2.1, "by steps: {last} to {}", reach.is[2]);
            // (It was at 130 for the last time three seconds before.)
            assert!(i >= 4 || reach.is[2] == 130.0, "{i}");
            last = reach.is[2];
        }
        assert_eq!(last, 160.0);
    }

    #[test]
    fn a_car_the_title_drives_without_its_physics_goes_all_the_same() {
        let (was, at) = ([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]);
        assert_eq!(goes_by_its_way([0.0; 3], was, at, 0.4), [10.0, 0.0, 0.0]);
        assert_eq!(goes_by_its_way([9.0, 0.0, 0.0], was, at, 0.4), [9.0, 0.0, 0.0], "its own speed where it has one");
        assert_eq!(goes_by_its_way([0.0; 3], was, [0.1, 0.0, 0.0], 0.4), [0.0; 3], "it settles");
        assert_eq!(goes_by_its_way([0.0; 3], was, [80.0, 0.0, 0.0], 0.4), [0.0; 3], "it was put elsewhere");
    }

    #[test]
    fn only_what_is_near_and_before_the_camera_is_spared() {
        let view = Some((HOST, [0.0, 1.0, 0.0]));
        let at = |x: f32, y: f32| [HOST[0] + x, HOST[1] + y, HOST[2]];
        assert!(is_in_front(view, at(5.0, 40.0)));
        assert!(![at(0.0, -20.0), at(40.0, 5.0), at(0.0, 90.0)].into_iter().any(|p| is_in_front(view, p)));
        assert!(!is_in_front(None, at(0.0, 10.0)));
    }

    #[test]
    fn a_smaller_room_leaves_fewer_and_too_much_work_nobody_but_seldomer() {
        assert_eq!(MOST.within(114), Most { cars: 60, people: 30, aircraft: 24 });
        assert_eq!(MOST.within(1_000), MOST);
        let mut views = Views { slow: 1.0, ..Views::default() };
        // (However much is said: the line carries it.)
        for s in 1..=20 {
            views.bytes = 900_000;
            views.weigh(300.0, s * 1_000);
        }
        assert_eq!(views.slow, 1.0);
        // (A picture each 20 ms.)
        let pictures = |views: &mut Views, us: f32, from_s: u64, to_s: u64| {
            (from_s * 50..to_s * 50).for_each(|i| views.weigh(us, i * 20));
        };
        pictures(&mut views, 2_500.0, 21, 60);
        assert_eq!(views.slow, SLOWEST, "it takes too long");
        assert!(far_every_ms(1.0) == 0 && far_every_ms(SLOWEST) == 90, "ten times a second at the least");
        pictures(&mut views, 300.0, 60, 66);
        assert_eq!(views.slow, 1.0, "three seconds after it does no more");
        // Three of thirty places lost, each second.
        for s in 201..=210u64 {
            views.line.now = LineNow { rtt_ms: Some(30), came: s * 30, lost: s * 3, guests_say: None };
            views.weigh(300.0, s * 1_000);
        }
        assert!(views.slow > 2.0);
        // It is as ever again; and then what the host sends waits in its own line: nothing is lost, and all is late.
        views.line.now = LineNow { rtt_ms: Some(30), ..views.line.now };
        pictures(&mut views, 300.0, 211, 300);
        assert_eq!(views.slow, 1.0);
        views.line.now.rtt_ms = Some(140);
        pictures(&mut views, 300.0, 300, 310);
        assert!(views.slow > 2.0, "{}", views.slow);
        // The guests say themselves that all of it comes: that counts, and not what is seen of the other way; and the other
        // way about.
        views.line.now.guests_say = Some(false);
        pictures(&mut views, 300.0, 310, 330);
        assert_eq!(views.slow, 1.0);
        views.line.now = LineNow { rtt_ms: Some(30), guests_say: Some(true), ..views.line.now };
        pictures(&mut views, 300.0, 330, 340);
        assert!(views.slow > 2.0, "{}", views.slow);
    }

    /// Seven guests behind a relay that takes 1,200 packets a second, 420 of them the host's own places: none is told more
    /// than there is room for, and all of them as often. Who is reached straight is told at every picture.
    #[test]
    fn the_streets_leave_the_players_their_room_at_a_relay() {
        for (behind, every_ms, bytes) in [(7u32, 33u64, 8_300), (7, 16, 8_300), (3, 16, 8_300), (1, 16, 8_300), (7, 33, 90_000)] {
            let guests: Vec<_> = (0..8).map(|id| crate::coop::FarGuest { id, at: HOST, room: 900, all: None }).collect();
            let by_relay: Vec<u32> = (0..behind).collect();
            let (mut relay, mut told) = (RelayRoom::default(), [0usize; 8]);
            for i in 0..10_000 / every_ms {
                relay.each(&guests, &by_relay, 5_000 + i * every_ms, |guest| {
                    told[guest.id as usize] += 1;
                    bytes
                });
            }
            let pictures = (10_000 / every_ms) as usize;
            assert!(told[behind as usize..].iter().all(|n| *n == pictures), "{told:?}");
            let through = &told[..behind as usize];
            let (packets, least, most) = (through.iter().sum::<usize>() * (bytes / 1_000 + 1) / 10, through.iter().min(), through.iter().max());
            assert!(packets <= 780, "{packets} a second: {told:?}");
            assert!(most.unwrap() - least.unwrap() <= 1, "each in turn: {told:?}");
            assert!(behind > 1 || through[0] == pictures, "one is told of every picture: {told:?}");
        }
    }

    #[test]
    fn a_guest_whose_game_labours_says_it_has_less_room() {
        let mut brought = Brought { took_us: 0.0, part: 1.0 };
        for _ in 0..40 {
            (0..60).for_each(|_| brought.note(4_000.0));
            brought.part_that_fits();
        }
        assert_eq!(brought.part, 0.1);
        for _ in 0..60 {
            (0..60).for_each(|_| brought.note(300.0));
            brought.part_that_fits();
        }
        assert_eq!(brought.part, 1.0);
    }

    /// The busy street that was counted in the real game, and what a guest in the middle of it is told in a minute.
    fn a_busy_street(guests: usize, all: Option<(usize, usize)>) -> (f32, f32, f32, usize) {
        let t = title();
        t.player(HOST);
        let mut dice = 0x5EEDu64;
        let mut roll = move || {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 40) as f32 / (1u64 << 24) as f32
        };
        const RINGS: [(f32, f32); 6] = [(3.0, 50.0), (50.0, 100.0), (100.0, 150.0), (150.0, 300.0), (300.0, 600.0), (600.0, 2_000.0)];
        let mut place = |counts: [usize; 6]| -> Vec<[f32; 3]> {
            let of = |(ring, n): ((f32, f32), usize)| (0..n).map(move |_| ring);
            let rings: Vec<_> = RINGS.into_iter().zip(counts).flat_map(of).collect();
            rings.into_iter().map(|(from, to)| {
                let (away, turn) = (from + (to - from) * roll(), std::f32::consts::TAU * roll());
                [HOST[0] + away * turn.cos(), HOST[1] + away * turn.sin(), HOST[2]]
            }).collect()
        };
        let make = |kind, places: Vec<[f32; 3]>, model| -> Vec<u64> {
            places.into_iter().map(|p| {
                let one = t.make(kind, p);
                fake_title::set_model(one, model);
                one
            }).collect()
        };
        let cars = make(Kind::Vehicle, place([3, 16, 25, 78, 3, 1]), 11);
        make(Kind::Vehicle, place([1, 31, 125, 178, 51, 0]), 12);
        // (Two of three stand or sit.)
        let walk = make(Kind::Ped, place([10, 25, 50, 8, 0, 0]), 13);
        make(Kind::Ped, place([19, 49, 102, 14, 0, 2]), 14);
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let all: Vec<_> = (0..guests).map(|i| crate::coop::FarGuest { id: 9 + i as u32, at: from_host(15.0 * i as f32, 0.0), room: 600, all }).collect();
        let mut side = HostSide::new();
        let mut parts: [Vec<f32>; 4] = Default::default();
        let (mut bytes, mut took, mut steps, mut longest, mut most) = (0usize, 0.0f32, 0, 0.0f32, 0);
        let us = |since: Instant| since.elapsed().as_nanos() as f32 / 1_000.0;
        // (Thirty pictures a second.)
        for ms in (1_000..31_000u64).step_by(33) {
            let s = 0.033;
            for (i, one) in cars.iter().chain(&walk).enumerate() {
                let speed = if i < cars.len() { 11.0 } else { 1.3 };
                let turn = i as f32;
                let (goes, is) = ([speed * turn.cos(), speed * turn.sin(), 0.0], fake_title::place(*one));
                let back = if (ms / 5_000) % 2 == 0 { 1.0 } else { -1.0 };
                fake_title::set_place(*one, std::array::from_fn(|k| is[k] + goes[k] * s * back));
                fake_title::set_speed_of(*one, goes.map(|v| v * back));
            }
            let looks = Instant::now();
            let picture = side.look(&t.table, HOST, &not, &all, ms);
            let looked = us(looks);
            let chooses = Instant::now();
            side.views.take(&picture);
            side.views.choose_in_time(&picture, &all);
            let (chose, mut says_us, mut packs_us) = (us(chooses), 0.0, 0.0);
            most = most.max(side.views.of.iter().map(|v| v.told.len()).max().unwrap_or(0));
            for guest in &all {
                let says = Instant::now();
                let news = side.views.news(guest, &picture);
                says_us += us(says);
                let packs = Instant::now();
                let packets = menyoo_mp_proto::streets::encode(9, &news.cars, &news.people, 5);
                packs_us += us(packs);
                // (Sealing and the head of a datagram; a person's state, a car's harm.)
                let of = |p: &Vec<u8>| p.len() + 23 + 28;
                let there = !news.cars.is_empty() || !news.people.is_empty();
                bytes += if there { packets.iter().map(of).sum::<usize>() } else { 0 };
                bytes += news.turned.len() * 8 + if news.turned.is_empty() && news.named.is_none() { 0 } else { 18 + 51 };
                bytes += news.named.map_or(0, |(a, b, _)| 18 + 4 * (a.len() + b.len()) + 51);
                bytes += news.states.len() * (30 + 51) + news.harm.len() * (40 + 51);
            }
            for (part, us) in parts.iter_mut().zip([looked, chose, says_us, packs_us]) {
                part.push(us);
            }
            let ms = (looked + chose + says_us + packs_us) / 1_000.0;
            (took, steps, longest) = (took + ms, steps + 1, longest.max(ms));
        }
        for (name, all) in ["looks (the title's thread)", "takes and chooses", "says", "packs"].into_iter().zip(&mut parts) {
            all.sort_by(f32::total_cmp);
            let (sum, most) = (all.iter().sum::<f32>(), all.last().copied().unwrap_or(0.0));
            let (middle, high) = (all[all.len() / 2], all[all.len() * 99 / 100]);
            println!("  {name}: {middle:.0} us in the middle, {high:.0} at one in a hundred, {most:.0} at most, {:.0} us a second", sum / 30.0);
        }
        (bytes as f32 / 30.0 / 1_000.0, took / steps as f32, longest, most)
    }

    /// A full street of the host's, 250 vehicles and 150 people, for a while: what goes at a guest's for want of a word,
    /// though it is there at the host's. The guest is `apart` from the host and walks to and fro; the title takes away what
    /// drives out of its reach and puts another in. How many a minute the title took away, and how many the guest lost besides,
    /// with how far off each was; how far off those were that the title took; and of how many the guest was told.
    fn goes_without_a_word(apart: f32) -> (f32, f32, Vec<f32>, Vec<f32>, usize) {
        let t = title();
        t.player(HOST);
        let mut dice = 0x5EEDu64;
        let mut roll = move || {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 40) as f32 / (1u64 << 24) as f32
        };
        // (As far around the host as its title has them; whoever drives keeps to a block's streets.)
        const REACH: f32 = 320.0;
        let mut put = |kind, model, far: f32, speed: f32| {
            let (away, turn) = (far * roll().sqrt(), std::f32::consts::TAU * roll());
            let one = t.make(kind, [HOST[0] + away * turn.cos(), HOST[1] + away * turn.sin(), HOST[2]]);
            fake_title::set_model(one, model);
            let way = (roll() * 4.0) as u32 as f32 * std::f32::consts::FRAC_PI_2;
            (one, [speed * way.cos(), speed * way.sin(), 0.0], kind, model, speed)
        };
        let mut goes: Vec<_> = (0..100).map(|_| put(Kind::Vehicle, 11, REACH, 12.0)).collect();
        goes.extend((0..60).map(|_| put(Kind::Ped, 13, 120.0, 1.3)));
        (0..150).for_each(|_| _ = put(Kind::Vehicle, 12, REACH, 0.0));
        (0..90).for_each(|_| _ = put(Kind::Ped, 14, 120.0, 0.0));
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let mut side = HostSide::new();
        let (mut had, mut lost, mut taken) = (std::collections::BTreeMap::<u32, (u64, [f32; 3])>::new(), Vec::new(), 0);
        let (mut gone, mut most) = (Vec::new(), 0);
        const MINUTES: f32 = 0.4;
        for ms in (1_000..1_000 + (60_000.0 * MINUTES) as u64).step_by(33) {
            for one in &mut goes {
                let is = fake_title::place(one.0);
                let next: [f32; 3] = std::array::from_fn(|k| is[k] + one.1[k] * 0.033);
                if on_the_map(next, HOST) > REACH {
                    fake_title::remove(one.0);
                    taken += 1;
                    *one = put(one.2, one.3, REACH - 5.0, one.4);
                    continue;
                }
                fake_title::set_place(one.0, next);
                fake_title::set_speed_of(one.0, one.1);
            }
            let walks = 20.0 * (ms as f32 / 9_000.0).sin();
            let at = from_host(apart, walks);
            let guest = crate::coop::FarGuest { id: 9, at, room: 600, all: Some((VEHICLES_OF_ALL, PEOPLE_OF_ALL)) };
            let _ = side.picture(&t.table, HOST, &not, &[guest], ms);
            let told: std::collections::BTreeMap<u32, (u64, [f32; 3])> = side.views.of[0].told.iter().filter_map(|(n, o)| Some((*n, (o.entity, o.word?.pos)))).collect();
            for (number, (entity, was)) in had.iter().filter(|(number, _)| !told.contains_key(number)) {
                let there = t.live(*entity) && fake_title::number(*entity) == *number;
                if there { &mut lost } else { &mut gone }.push(on_the_map(*was, at));
            }
            most = most.max(told.len());
            had = told;
        }
        (taken as f32 / MINUTES, lost.len() as f32 / MINUTES, lost, gone, most)
    }

    /// (Counted for a minute: beside the host nothing goes besides, 200 m from them three do, all beyond 350 m. What the title
    /// itself took away was within 200 m of that guest 45 times: that is `leonida_seen_by.rs`.)
    #[test]
    fn nothing_goes_for_want_of_a_word_that_is_there_at_the_hosts() {
        for apart in [50.0, 200.0, 800.0] {
            let (taken, lost, mut away, gone, most) = goes_without_a_word(apart);
            away.sort_by(f32::total_cmp);
            let within = |m: f32| gone.iter().filter(|a| **a < m).count();
            let said = format!(
                "{apart:4.0} m from the host, told of {most}: {taken:.0} a minute taken by the host's title, {} of them within 200 m of the guest, {} within \
                 300; {lost:.1} lost besides, at {:?} m",
                within(200.0), within(300.0), away.first()
            );
            println!("{said}");
            assert!(lost < 12.0 && away.first().is_none_or(|m| *m > 300.0) && (most > 300 || apart > 300.0), "{said}");
        }
    }

    #[test]
    #[ignore = "prints what the host's streets cost"]
    fn far_the_table() {
        for all in [None, Some((VEHICLES_OF_ALL, PEOPLE_OF_ALL))] {
            for guests in 1..=3 {
                let (kb, ms, longest, things) = a_busy_street(guests, all);
                println!("{guests} guests, all: {}: {things} things each, {kb:.1} kB a second, {ms:.2} ms each time, {longest:.2} at most", all.is_some());
            }
        }
    }

    /// A plane that banks and a car that comes to lie on its roof: how they are turned is told, and that of the parked car
    /// beside them never.
    #[test]
    fn what_is_not_flat_is_told_with_its_lean() {
        let mut t = title();
        t.table.model_info_veh_type = 0x100;
        t.player(HOST);
        let [plane, car, parked] = [40.0, 20.0, 30.0].map(|x| t.make(Kind::Vehicle, from_host(x, 0.0)));
        for (one, model) in [(plane, 11), (car, 12), (parked, 13)] {
            fake_title::set_model(one, model);
        }
        let kind = trainer::safe_read::<u64>((plane + 0x20) as usize).unwrap();
        assert!(trainer::safe_write::<u8>((kind + 0x100) as usize, 1));
        fake_title::turn_to(plane, 90.0, 4.0, -30.0);
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 600, all: None };
        let mut side = HostSide::new();
        let mut told: Vec<(u64, u32, [f32; 2])> = Vec::new();
        for ms in (1_000..9_000).step_by(100) {
            fake_title::turn_to(car, 0.0, 0.0, if (3_000..6_000).contains(&ms) { 180.0 } else { 0.0 });
            let news = side.picture(&t.table, HOST, &not, &[guest], ms).remove(0);
            told.extend(news.turned.into_iter().map(|(n, lean)| (ms, n, lean)));
        }
        let of = |one: u64| told.iter().filter(|t| t.1 == fake_title::number(one)).copied().collect::<Vec<_>>();
        let (planes, cars) = (of(plane), of(car));
        assert!((24..=34).contains(&planes.len()), "four times a second as long as it is the same: {planes:?}");
        assert!(planes.iter().all(|t| (t.2[0] - 4.0).abs() < 0.1 && (t.2[1] + 30.0).abs() < 0.1), "{planes:?}");
        type Told = Vec<(u64, u32, [f32; 2])>;
        let (over, flat): (Told, Told) = cars.iter().copied().partition(|t| t.2[1].abs() > 179.0);
        assert!((3_000..3_400).contains(&over[0].0) && (9..=13).contains(&over.len()), "{cars:?}");
        assert!((6_000..6_400).contains(&flat[0].0) && flat.len() + 1 == usize::from(FLAT_TIMES) && flat.iter().all(|t| t.2 == [0.0; 2]), "{cars:?}");
        assert!(of(parked).is_empty());
    }

    /// What is on the host's list stays without another word, what is not goes, and nothing goes at once when the streets
    /// become the guest's own.
    #[test]
    fn a_guest_keeps_what_the_host_names() {
        let _t = title();
        let now = Instant::now();
        let mut slots = [leonida_streets_tests::slot(1, HOST), leonida_streets_tests::slot(2, HOST)];
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[1], &[]);
        keep_what_is_named(&mut slots, now);
        let age = |s: &CoopWorldSyncSlot| now.saturating_duration_since(s.last_rx_instant).as_secs_f32();
        assert!(should_keep_world_sync_slot(age(&slots[0])) && !should_keep_world_sync_slot(age(&slots[1])));
        // (The same list is not looked at twice.)
        slots[1].last_rx_instant = now;
        keep_what_is_named(&mut slots, now);
        assert!(should_keep_world_sync_slot(age(&slots[1])));
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_named_for_tests(&[], &[]);
        slots[0].last_rx_instant = now;
        keep_what_is_named(&mut slots, now);
        assert!(should_keep_world_sync_slot(age(&slots[0])));
        crate::coop::leonida_forget_named_for_tests();
    }

    /// The host dies and is put back in the world: the passers-by the eye still knows lose their parts one after the other
    /// while they are read. (The tests' title ends as the real one did, if it is asked to make one a part.)
    #[test]
    fn a_passer_by_whose_parts_are_gone_is_read_without_the_title_making_one() {
        let t = title();
        let me = t.player(HOST);
        let people: Vec<u64> = (1..=6).map(|i| t.make(Kind::Ped, from_host(5.0 * i as f32, 0.0))).collect();
        people.iter().for_each(|one| fake_title::set_model(*one, 13));
        let not = NotTold { vehicles: &[], people: &[me], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 600, all: None };
        let mut side = HostSide::new();
        let mut look = |ms: u64| {
            for (i, one) in people.iter().enumerate() {
                fake_title::set_place(*one, from_host(5.0 * (i + 1) as f32 + (ms % 1_000) as f32 / 500.0, 0.0));
            }
            side.look(&t.table, HOST, &not, &[guest], ms).places.len()
        };
        let read = (1_000..4_000).step_by(100).map(&mut look).max();
        assert_eq!(read, Some(people.len()));
        people.iter().for_each(|one| fake_title::take_parts(*one));
        (4_000..4_300).step_by(100).for_each(|ms| _ = look(ms));
        // Nor is anything else asked that has the title make one: who they are with, to seat them, to take them out.
        let car = t.make(Kind::Vehicle, from_host(3.0, 0.0));
        for one in &people {
            assert_eq!(read_ped_vehicle_ptr(BASE, &t.table, *one), None);
            assert!(!warp_any_ped_into_vehicle(BASE, &t.table, *one, car, 0));
            detach_ped_from_vehicle(BASE, &t.table, *one);
        }
    }

    /// A street of the host's by the tests' title, for one guest: what is said of it in a minute.
    #[test]
    fn a_parked_car_is_said_a_few_times_and_then_rarely() {
        let t = title();
        t.player(HOST);
        let parked = t.make(Kind::Vehicle, from_host(30.0, 0.0));
        let goes = t.make(Kind::Vehicle, from_host(20.0, 0.0));
        let somebody = t.make(Kind::Ped, from_host(15.0, 0.0));
        for (one, model) in [(parked, 11), (goes, 12), (somebody, 13)] {
            fake_title::set_model(one, model);
        }
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 600, all: None };
        let mut side = HostSide::new();
        let (mut said, mut lists) = (std::collections::BTreeMap::<u32, u32>::new(), 0);
        for ms in (1_000..61_000).step_by(100) {
            let on = ((ms - 1_000) as f32 / 1_000.0 * 10.0) % 60.0;
            fake_title::set_place(goes, from_host(20.0 + on, 0.0));
            fake_title::set_speed_of(goes, [10.0, 0.0, 0.0]);
            let news = side.picture(&t.table, HOST, &not, &[guest], ms).remove(0);
            for e in news.cars.iter().chain(&news.people) {
                *said.entry(e.net_id).or_default() += 1;
            }
            if let Some((cars, people, shares)) = news.named {
                lists += 1;
                assert!(shares && (ms < 2_500 || (cars.len(), people.len()) == (2, 1)), "{ms}: {cars:?} {people:?}");
            }
        }
        let times = |one: u64| said[&fake_title::number(one)];
        assert!(times(goes) > 400, "{said:?}");
        assert!((14..=20).contains(&times(parked)) && (14..=20).contains(&times(somebody)), "{said:?}");
        assert!((58..=64).contains(&lists), "{lists}");
        // It goes: a list soon after has it no more.
        fake_title::remove(parked);
        for ms in (61_000..63_000).step_by(100) {
            let news = side.picture(&t.table, HOST, &not, &[guest], ms).remove(0);
            if news.named.is_some_and(|(cars, ..)| cars == [fake_title::number(goes)]) {
                assert!(ms < 62_500, "{ms}");
                return;
            }
        }
        panic!("no list");
    }
}
