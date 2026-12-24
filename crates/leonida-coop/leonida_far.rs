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
const TAKES_US: f32 = 1_500.0;
const ALL_TAKES_US: f32 = 2_500.0;
const SLOWEST: f32 = 3.0;
/// Nearer than this everything is said as often as ever, whatever it takes.
const NEVER_SLOWER_M: f32 = 150.0;
/// A car of the host's this near to where a player's own is, is that one.
const VERY_PLACE_M: f32 = 0.8;

/// The host looks who and what is around this often, vehicles and people in turn, and tells this often.
const LOOK_MS: u64 = 220;
const TELL_MS: u64 = 95;
const NAME_MS: u64 = 1_000;
/// What a car or somebody is like besides where they are is read this often.
const STATE_MS: u64 = 500;
/// Somebody's state is said again after this.
const STATE_AGAIN_MS: u64 = 3_000;
/// One that stands is said again this long after it was said first, in case a word was lost, and after that every so long:
/// near the guest, and further off.
const SAID_AGAIN_MS: [u64; 2] = [300, 1_200];
const STANDS_SAID_MS: [u64; 2] = [5_000, 20_000];
/// So many are said for the first time at one moment, the nearest first.
const FIRST_AT_ONCE: usize = 60;
/// How many cars' harm and lamps, and how many people's state, are said at one moment: a packet each, and the first goes
/// until it came. The rest waits for the next.
const HARM_AT_ONCE: usize = 6;
const STATES_AT_ONCE: usize = 10;
/// A car's colours are read this often, and said again after that.
const COLOURS_MS: u64 = 10_000;
/// Nothing of the ground is seen from higher over it than this, in metres.
const HIGH_M: f32 = 500.0;
/// One that is on a guest's list already counts this much nearer.
const HAD_NEARER_M: f32 = 16.0;
/// And an aircraft this much: any of them comes before the boats, with which they share their places.
const AIRCRAFT_NEARER_M: f32 = 5_000.0;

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

/// How often one is said that moves, by how far it is from the guest; `slow` times less often what is far.
fn said_every_ms(sort: SeenSort, away: f32, slow: f32) -> u64 {
    let every = match sort {
        SeenSort::Aircraft | SeenSort::Boat if away > 150.0 => 280,
        _ if away < 60.0 => TELL_MS,
        _ if away < 150.0 => 190,
        SeenSort::Person if away > 200.0 => 570,
        _ => 380,
    };
    if away < NEVER_SLOWER_M { every } else { (every as f32 * slow) as u64 }
}

/// How often one that stands is looked at for a change; one that goes off is found by [`Views::look`] sooner. (Three
/// hundred parked cars were read ten times a second: that took the host longer than all the rest.)
fn looked_every_ms(away: f32) -> u64 {
    match away {
        ..60.0 => 190,
        ..150.0 => 475,
        ..300.0 => 950,
        _ => 1_900,
    }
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
            sorts[which].push((away - flies - if had { HAD_NEARER_M } else { 0.0 }, i));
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

/// What the host's side keeps of one thing.
#[derive(Clone, Copy, Debug)]
struct SeenBefore {
    entity: u64,
    model: u64,
    state: SeenState,
    state_ms: u64,
    at: [f32; 3],
    at_ms: u64,
    looked_at: [f32; 3],
    /// Its speed was worked out from its way ([`goes_by_its_way`]).
    by_its_way: bool,
    /// When that was so last: the title drives it, with nobody at the wheel (0: never).
    drives_ms: u64,
    colours: [Option<[u8; 3]>; 2],
    colours_ms: u64,
}

/// The last a guest was told of one.
#[derive(Clone, Copy, Debug)]
struct ToldOf {
    entity: u64,
    sort: SeenSort,
    first_ms: u64,
    /// 0: they were not told yet.
    ms: u64,
    looked_ms: u64,
    /// The last word did not go out: the session was held by another thread.
    unsaid: bool,
    times: u8,
    word: Option<crate::coop::WorldSyncEntity>,
    state: SeenState,
    state_ms: u64,
    colours_ms: u64,
    lean: LeanTold,
}

/// One guest's list.
#[derive(Debug, Default)]
struct View {
    guest: u32,
    shares: bool,
    told: std::collections::BTreeMap<u32, ToldOf>,
    named_ms: u64,
    changed: bool,
    /// How far around them nothing of each sort was left out, at the least since they were told; `None`: not looked at yet.
    whole: Option<[f32; 4]>,
    /// For a guest that takes all: where what stands is the host's.
    stands: Option<([i32; 2], u16)>,
}

#[derive(Debug, Default)]
struct Views {
    of: Vec<View>,
    known: std::collections::BTreeMap<u32, SeenBefore>,
    vehicles: Vec<SeenThing>,
    people: Vec<SeenThing>,
    look_ms: u64,
    people_next: bool,
    tell_ms: u64,
    /// How many times less often than ever what is far is said, and what it is found by: how long a step took lately.
    slow: f32,
    took_us: f32,
    bytes: usize,
    second_ms: u64,
    line: Line,
    said_ms: u64,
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

impl Views {
    /// Who, or what, is around the host.
    fn look(&mut self, base: u64, rvas: &RvaTable, host: [f32; 3], not: &NotTold<'_>) {
        let people = self.people_next;
        self.people_next = !people;
        let around = if people {
            trainer::find_nearby_entities_in_pool(base, rvas, rvas.ped_pool, host, 520.0, not.people, usize::MAX)
        } else {
            trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, host, 2_600.0, not.vehicles, usize::MAX)
        };
        let mut things = Vec::with_capacity(around.len());
        for entity in around.into_iter().map(|a| a.1) {
            let number = entity_number(rvas, entity);
            if number == 0 || made_here(rvas, entity) {
                continue;
            }
            let sort = if people {
                if is_ped_destroying_or_missing_ecs_comp(base, rvas, entity)
                    || read_ped_vehicle_ptr(base, rvas, entity).is_some()
                {
                    continue;
                }
                SeenSort::Person
            } else {
                if not.driven.contains(&number)
                    || goes_on_rails(rvas, entity)
                    || standing(base, rvas, entity, number) != Standing::Whole
                {
                    continue;
                }
                match read_vehicle_type(entity, rvas) {
                    Some(1 | 5 | 6) => SeenSort::Aircraft,
                    Some(9..=11) => SeenSort::Boat,
                    _ => SeenSort::Car,
                }
            };
            let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(entity, rvas) else { continue };
            // (A player's own is told by them. Whatever stood within 2.6 m of a player was left out: each car that somebody
            // walked past, or that a player's own brushed, was gone at the guest's for as long.)
            if !people && not.places.iter().any(|place| near(place.0, at, VERY_PLACE_M)) {
                continue;
            }
            let mut moves = false;
            match self.known.get_mut(&number) {
                Some(k) if k.entity == entity => {
                    moves = !near(k.looked_at, at, 0.25);
                    k.looked_at = at;
                }
                _ => {
                    let model = read_entity_model_hash64(entity);
                    let state = SeenState::default();
                    let new = SeenBefore {
                        entity,
                        model,
                        state,
                        state_ms: 0,
                        at,
                        at_ms: 0,
                        looked_at: at,
                        by_its_way: false,
                        drives_ms: 0,
                        colours: [None; 2],
                        colours_ms: 0,
                    };
                    self.known.insert(number, new);
                }
            }
            // (One that waits at a light has moved, and will: it is seen from as far as before.)
            let moves = moves || !people && self.is_driven(base, rvas, entity, number);
            things.push(SeenThing { entity, number, sort, at, moves });
        }
        if people { self.people = things } else { self.vehicles = things }
        let there: std::collections::BTreeSet<u32> = self.vehicles.iter().chain(&self.people).map(|t| t.number).collect();
        self.known.retain(|n, _| there.contains(n));
    }

    fn is_driven(&self, base: u64, rvas: &RvaTable, entity: u64, number: u32) -> bool {
        match self.known.get(&number).filter(|k| k.state_ms != 0) {
            Some(k) => k.state.flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER != 0 || k.drives_ms != 0,
            None => read_veh_driver_ped_safe(base, rvas, entity).is_some(),
        }
    }

    /// Puts what a guest is to have onto their list, and what they are not off it.
    fn choose(&mut self, guest: &crate::coop::FarGuest, host: [f32; 3], now_ms: u64, not: &NotTold<'_>) {
        let model_of = |t: &SeenThing| self.known.get(&t.number).map_or(0, |k| k.model);
        let a_players = |model: u64| model == not.own_model || not.models.contains(&model);
        let things: Vec<SeenThing> = self
            .vehicles
            .iter()
            .chain(&self.people)
            .filter(|t| {
                // (Nobody who looks like a player: the engine never tells of one, and a guest would not make them.)
                let model = model_of(t);
                model != 0 && (t.sort != SeenSort::Person || !a_players(model))
            })
            .copied()
            .collect();
        let most = Most::asked().within(guest.room);
        let i = self.of.iter().position(|v| v.guest == guest.id).unwrap_or_else(|| {
            self.of.push(View { guest: guest.id, ..View::default() });
            self.of.len() - 1
        });
        let view = &mut self.of[i];
        let shares = crate::coop::streets_are_shared(host, guest.at, view.shares);
        view.changed |= shares != view.shares;
        view.shares = shares;
        let had = |t: &SeenThing| view.told.get(&t.number).is_some_and(|o| o.entity == t.entity);
        view.stands = guest.all.map(|_| if shares { stands_within(host, guest.at) } else { ([0; 2], 0) });
        let (chosen, whole) = match (guest.all, view.stands) {
            (Some(room), Some(stands)) if shares => {
                let asked = Most::asked_of_all();
                let room = (room.0.min(asked.cars), room.1.min(asked.people));
                all_for(&things, guest.at, stands, had, room, asked.aircraft)
            }
            _ => chosen_for(&things, guest.at, shares, had, most),
        };
        view.whole = Some(view.whole.map_or(whole, |was| std::array::from_fn(|i| whole[i].min(was[i]))));
        let stays: std::collections::BTreeSet<u32> = chosen.iter().map(|i| things[*i].number).collect();
        let before = view.told.len();
        view.told.retain(|n, _| stays.contains(n));
        view.changed |= view.told.len() != before;
        for t in chosen.into_iter().map(|i| things[i]) {
            view.told.entry(t.number).or_insert(ToldOf {
                entity: t.entity,
                sort: t.sort,
                first_ms: now_ms,
                ms: 0,
                looked_ms: 0,
                unsaid: false,
                times: 0,
                word: None,
                state: SeenState::default(),
                state_ms: 0,
                colours_ms: 0,
                lean: LeanTold::default(),
            });
        }
    }

    /// How one is now, read once for all guests. `None`: it is not that one any more.
    fn word_of(
        &mut self,
        base: u64,
        rvas: &RvaTable,
        number: u32,
        told: &ToldOf,
        now_ms: u64,
    ) -> Option<(crate::coop::WorldSyncEntity, SeenState, Option<[f32; 2]>)> {
        let is_veh = told.sort != SeenSort::Person;
        let pool = if is_veh { rvas.vehicle_pool } else { rvas.ped_pool };
        let known = self.known.get_mut(&number).filter(|k| k.entity == told.entity)?;
        // (Nor one the title is taking away by now, of which parts are gone already.)
        let whole = entity_number(rvas, told.entity) == number
            && trainer::is_entity_live_in_pool(base, rvas, pool, told.entity)
            && if is_veh {
                standing(base, rvas, told.entity, number) == Standing::Whole
            } else {
                !is_ped_destroying_or_missing_ecs_comp(base, rvas, told.entity)
            };
        if !whole {
            return None;
        }
        let (right, ahead, up, at) = trainer::read_entity_basis_and_pos(told.entity, rvas)?;
        if known.state_ms == 0 || now_ms.saturating_sub(known.state_ms) >= STATE_MS {
            known.state =
                if is_veh { vehicle_state(base, rvas, told.entity) } else { person_state(base, rvas, told.entity, number) };
            known.state_ms = now_ms.max(1);
        }
        let own = read_entity_velocity_direct(base, rvas, told.entity).unwrap_or([0.0; 3]);
        let mut goes = own;
        let passed_ms = now_ms.saturating_sub(known.at_ms);
        if known.at_ms != 0 {
            let passed = passed_ms as f32 / 1_000.0;
            goes = if is_veh {
                goes_by_its_way(goes, known.at, at, passed)
            } else {
                resolve_ws_ped_velocity_with_fd_fallback(goes, Some(known.at), at, passed)
            };
        }
        known.by_its_way = goes != own;
        if known.by_its_way && is_veh {
            known.drives_ms = now_ms.max(1);
        }
        // (A light that is red for as long as this.)
        let drives = known.drives_ms != 0 && now_ms.saturating_sub(known.drives_ms) < TITLE_DRIVES_MS;
        let drives = if drives { crate::coop::WORLD_ENT_FLAG_HAS_DRIVER } else { 0 };
        if known.at_ms == 0 || passed_ms >= TELL_MS {
            (known.at, known.at_ms) = (at, now_ms.max(1));
        }
        let word = crate::coop::WorldSyncEntity {
            net_id: number,
            is_veh,
            model_hash: known.model,
            pos: at,
            heading_deg: (-ahead[0]).atan2(ahead[1]).to_degrees(),
            vel: goes,
            flags: known.state.flags | drives,
        };
        let lean = leans(told.sort, !near(goes, [0.0; 3], 1.0), told.lean.leant(), [right, ahead, up]);
        (known.model != 0).then_some((word, known.state, lean))
    }

    fn colours_of(&mut self, base: u64, rvas: &RvaTable, number: u32, entity: u64, now_ms: u64) -> [Option<[u8; 3]>; 2] {
        let Some(known) = self.known.get_mut(&number).filter(|k| k.entity == entity) else { return [None; 2] };
        if known.colours_ms == 0 || now_ms.saturating_sub(known.colours_ms) >= COLOURS_MS {
            known.colours =
                [read_vehicle_primary_rgb_2tier(base, rvas, entity), read_vehicle_secondary_rgb_2tier(base, rvas, entity)];
            known.colours_ms = now_ms.max(1);
        }
        known.colours
    }

    /// What there is to tell this guest now.
    fn news(
        &mut self,
        base: u64,
        rvas: &RvaTable,
        guest: &crate::coop::FarGuest,
        now_ms: u64,
    ) -> crate::coop::StreetNews {
        let mut news = crate::coop::StreetNews::default();
        let Some(i) = self.of.iter().position(|v| v.guest == guest.id) else { return news };
        let mut told = std::mem::take(&mut self.of[i].told);
        // (A whole street at once would be one long update of the host's.)
        let new = told.iter().filter(|(_, one)| one.word.is_none());
        let place = |number: &u32| self.known.get(number).map_or(f32::INFINITY, |k| on_the_map(k.looked_at, guest.at));
        let mut new: Vec<(f32, u32)> = new.map(|(number, _)| (place(number), *number)).collect();
        new.sort_by(|a, b| a.0.total_cmp(&b.0));
        let waits: std::collections::BTreeSet<u32> = new.into_iter().skip(FIRST_AT_ONCE).map(|one| one.1).collect();
        told.retain(|number, one| {
            let since = now_ms.saturating_sub(one.ms);
            if waits.contains(number) {
                return true;
            }
            if let Some(was) = one.word.filter(|_| !one.unsaid) {
                let away = on_the_map(was.pos, guest.at);
                let stood = near(was.vel, [0.0; 3], 0.3);
                let goes_off = stood && self.known.get(number).is_some_and(|k| !near(k.looked_at, was.pos, 0.25));
                // (Not all of a street at the same update.)
                let every = looked_every_ms(away);
                // (Until it was said as often as it is at first, for the case that a word was lost.)
                let every = if usize::from(one.times) < SAID_AGAIN_MS.len() { every.min(SAID_AGAIN_MS[0]) } else { every };
                let every = if stood { every + u64::from(number % 8) * every / 16 } else { said_every_ms(one.sort, away, self.slow) };
                if !goes_off && now_ms.saturating_sub(if stood { one.looked_ms } else { one.ms }) < every {
                    return true;
                }
            }
            one.looked_ms = now_ms;
            let Some((word, state, lean)) = self.word_of(base, rvas, *number, one, now_ms) else { return false };
            let far = on_the_map(word.pos, guest.at) > 150.0;
            let first = one.word.is_none();
            let again = || match SAID_AGAIN_MS.get(usize::from(one.times)) {
                Some(after) => now_ms >= one.first_ms + after,
                None => since >= STANDS_SAID_MS[usize::from(far)],
            };
            if one.word.is_none_or(|was| is_another_word(&was, &word)) || one.unsaid || again() {
                one.unsaid = false;
                one.times = if first { 0 } else { one.times.saturating_add(1) };
                (one.word, one.ms) = (Some(word), now_ms);
                if word.is_veh { news.cars.push(word) } else { news.people.push(word) }
                if word.is_veh && self.known.get(number).is_some_and(|k| k.by_its_way) {
                    news.by_their_way.push(*number);
                }
            }
            if let Some(lean) = one.lean.says(lean, now_ms) {
                news.turned.push((*number, lean));
            }
            if word.is_veh && colours_are_told() && (one.times < 3 || now_ms.saturating_sub(one.colours_ms) >= COLOURS_MS) {
                one.colours_ms = now_ms;
                let colours = self.colours_of(base, rvas, *number, one.entity, now_ms);
                if colours != [None; 2] {
                    news.colours.push(crate::coop::CarColours { net_id: *number, colours });
                }
            }
            if word.is_veh {
                let harm = state.harm.steady_state();
                let worth = harm.has_any_damage() || harm.doors_open_mask != 0 || harm.lights_state_mask & LAMPS_ON != 0;
                if harm != one.state.harm && (worth || !first) && news.harm.len() < HARM_AT_ONCE {
                    let mut said = harm;
                    if one.state.harm.has_any_damage() && !harm.has_any_damage() {
                        said.damage_flags |= crate::coop::VEH_DMG_FLAG_REPAIRED;
                    }
                    news.harm.push((*number, said));
                    one.state.harm = harm;
                }
            } else if (one.state_ms == 0 || state != one.state || now_ms.saturating_sub(one.state_ms) >= STATE_AGAIN_MS * if far { 4 } else { 1 })
                && news.states.len() < STATES_AT_ONCE
            {
                (one.state, one.state_ms) = (state, now_ms.max(1));
                news.states.push(crate::coop::WorldNpcCombatStateCmd {
                    net_ent_id: *number,
                    weapon_hash: state.weapon,
                    health_pct: state.health,
                    flags: if state.dead { crate::coop::WS_PED_FLAG_DEAD } else { 0 },
                    outfit_hash: state.outfit,
                });
            }
            true
        });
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
        self.took_us = if self.took_us == 0.0 { took_us } else { self.took_us * 0.9 + took_us * 0.1 };
        let passed = now_ms.saturating_sub(self.second_ms);
        if passed < 1_000 {
            return;
        }
        let a_second = self.bytes as f32 * 1_000.0 / passed as f32;
        let may_take_us = if self.of.iter().any(|v| v.stands.is_some()) { ALL_TAKES_US } else { TAKES_US };
        let (over, loses) = (self.took_us / may_take_us, self.line.loses());
        // (Not by the first second, in which everything is said for the first time.)
        if self.second_ms != 0 && (over > 1.0 || loses) {
            self.slow = (self.slow * 1.25).min(SLOWEST);
        } else if over < 0.8 {
            self.slow = (self.slow / 1.1).max(1.0);
        }
        crate::meter::sent(self.took_us, a_second, 1.0 / self.slow, self.of.iter().map(|v| v.told.len()).sum());
        (self.bytes, self.second_ms) = (0, now_ms);
    }

    fn step(
        &mut self,
        base: u64,
        rvas: &RvaTable,
        host: [f32; 3],
        not: &NotTold<'_>,
        guests: &[crate::coop::FarGuest],
        now_ms: u64,
    ) {
        self.of.retain(|v| guests.iter().any(|g| g.id == v.guest));
        if now_ms.saturating_sub(self.look_ms) >= LOOK_MS {
            self.look_ms = now_ms;
            self.look(base, rvas, host, not);
            for guest in guests {
                self.choose(guest, host, now_ms, not);
            }
        }
        for guest in guests {
            let news = self.news(base, rvas, guest, now_ms);
            if let Some(bytes) = crate::coop::leonida_tell_streets(guest.id, &news) {
                self.bytes += bytes;
                continue;
            }
            self.was_not_said(guest.id, &news);
        }
        // What was named, for a guest's word on it.
        if let Ok(mut map) = COOP_WS_HOST_NET_MAP.try_lock() {
            let map = map.get_or_insert_with(|| std::collections::HashMap::with_capacity(512));
            if map.len() > 1_500 {
                map.clear();
            }
            for (number, told) in self.of.iter().flat_map(|v| &v.told) {
                map.insert(*number, (told.sort != SeenSort::Person, told.entity, *number));
            }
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
        for (number, _) in &news.harm {
            view.told.get_mut(number).into_iter().for_each(|one| one.state.harm = Default::default());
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
    let marks = trainer::safe_read::<u32>((veh + rvas.veh_siren_flags) as usize).unwrap_or(0);
    let siren = rvas.veh_siren_flags != 0 && marks & 1 != 0;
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

/// `LEONIDA_ONLINE_COLOURS=1`, on the host's PC: its cars have their colours at the guests' too.
fn colours_are_told() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switched("LEONIDA_ONLINE_COLOURS", "1"))
}

/// Once an update, for a host.
fn step_far_streets(base: u64, rvas: &RvaTable, host: [f32; 3], not: &NotTold<'_>) {
    let now_ms = hook_monotonic_ms();
    let mut views = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    if views.as_ref().is_some_and(|v| now_ms.saturating_sub(v.tell_ms) < TELL_MS) {
        return;
    }
    let Some(guests) = crate::coop::leonida_far_guests() else { return };
    if guests.is_empty() {
        *views = None;
        return;
    }
    let views = views.get_or_insert_with(|| Views { slow: 1.0, ..Views::default() });
    views.tell_ms = now_ms;
    let began = Instant::now();
    views.step(base, rvas, host, not, &guests, now_ms);
    if let Some(line) = crate::coop::leonida_line() {
        views.line.now = line;
    }
    views.weigh(began.elapsed().as_micros() as f32, now_ms);
    say_what_is_told(views, &guests, now_ms);
    step_shocks_of_the_host(|| views.in_the_physics(host), now_ms);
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
    let shares = crate::coop::leonida_streets_are_the_hosts();
    for slot in slots.iter_mut().filter(|s| !s.is_mission) {
        let named = if slot.is_veh { &vehicles } else { &people }.contains(&slot.net_id);
        if named {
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

/// The host's cars here that have their colours: address, the title's number, and the two.
static PAINTED: Mutex<Vec<(u64, u32, [Option<[u8; 3]>; 2])>> = Mutex::new(Vec::new());
/// Farther than this no colour is put on, and no more than so many cars are painted at one look.
const PAINTED_WITHIN_M: f32 = 140.0;
const PAINTED_AT_ONCE: usize = 2;

/// Now and then: the host's cars here get the colours the host said, once each, as another player's do.
fn paint_the_hosts_cars(rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) {
    let mut painted = PAINTED.lock().unwrap_or_else(|e| e.into_inner());
    painted.retain(|p| slots.iter().any(|s| s.is_veh && s.ent_ptr == p.0) && entity_number(rvas, p.0) == p.1);
    let mut now = 0;
    for slot in slots.iter().filter(|s| s.is_veh && s.ent_ptr > 0x10000 && near(s.target_pos, player, PAINTED_WITHIN_M)) {
        let Some(colours) = crate::coop::leonida_colours_of(slot.net_id).filter(|c| *c != [None; 2]) else { continue };
        let this = (slot.ent_ptr, entity_number(rvas, slot.ent_ptr), colours);
        if painted.contains(&this) {
            continue;
        }
        painted.retain(|p| p.0 != this.0);
        painted.push(this);
        let flag = |at: usize, flag: u8| if colours[at].is_some() { flag } else { 0 };
        let look = Thing {
            colours: colours.map(Option::unwrap_or_default),
            flags: flag(0, menyoo_mp_proto::THING_COLOUR) | flag(1, menyoo_mp_proto::THING_COLOUR_2),
            ..Thing::default()
        };
        paint_later(this.0, this.1, &look);
        now += 1;
        if now >= PAINTED_AT_ONCE {
            break;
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
fn rests_now(slot: &CoopWorldSyncSlot, player: [f32; 3], tick: u64) -> bool {
    if !crate::coop::leonida_named_by_the_host()
        || slot.is_mission
        || tick.saturating_sub(slot.spawned_at_tick) <= 30
    {
        return false;
    }
    // (Through a scope what is far is near.)
    let away = on_the_map(slot.target_pos, player) * f32::from_bits(ZOOM.load(Ordering::Relaxed));
    let moves = !near(slot.last_vel, [0.0; 3], 0.3);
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

#[cfg(test)]
mod leonida_far_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HOST: [f32; 3] = [1_000.0, 1_000.0, 20.0];
    const MOST: Most = Most { cars: CARS_MOST, people: PEOPLE_FOR_ONE, aircraft: AIRCRAFT_MOST };

    fn from_host(x: f32, z: f32) -> [f32; 3] {
        [HOST[0] + x, HOST[1], HOST[2] + z]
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
            let (chosen, _) = chosen_for(&things, eye, shares, |t| had.contains(&t.number), MOST);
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
            let (chosen, _) = chosen_for(&things, HOST, true, |t| had.contains(&t.number), MOST);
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
        let (chosen, whole) = chosen_for(&things, HOST, true, |_| false, MOST);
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
            let (chosen, whole) = chosen_for(&things, HOST, true, had, most);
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
        for s in 21..=100 {
            views.weigh(4_000.0, s * 1_000);
        }
        assert_eq!(views.slow, SLOWEST, "it takes too long");
        let every = |away, slow| said_every_ms(SeenSort::Car, away, slow);
        assert!(every(140.0, SLOWEST) == every(140.0, 1.0) && every(200.0, SLOWEST) == 3 * every(200.0, 1.0));
        for s in 101..=200 {
            views.weigh(300.0, s * 1_000);
        }
        assert_eq!(views.slow, 1.0);
        // Three of thirty places lost, each second.
        for s in 201..=210u64 {
            views.line.now = LineNow { rtt_ms: Some(30), came: s * 30, lost: s * 3 };
            views.weigh(300.0, s * 1_000);
        }
        assert!(views.slow > 2.0);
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
        let mut views = Views { slow: 1.0, ..Views::default() };
        let (mut bytes, mut took, mut steps, mut longest, mut most) = (0usize, 0.0f32, 0, 0.0f32, 0);
        for ms in (1_000..31_000).step_by(100) {
            let s = 0.1;
            for (i, one) in cars.iter().chain(&walk).enumerate() {
                let speed = if i < cars.len() { 11.0 } else { 1.3 };
                let turn = i as f32;
                let (goes, is) = ([speed * turn.cos(), speed * turn.sin(), 0.0], fake_title::place(*one));
                let back = if (ms / 5_000) % 2 == 0 { 1.0 } else { -1.0 };
                fake_title::set_place(*one, std::array::from_fn(|k| is[k] + goes[k] * s * back));
                fake_title::set_speed_of(*one, goes.map(|v| v * back));
            }
            let began = Instant::now();
            if ms % 200 == 0 {
                views.look(BASE, &t.table, HOST, &not);
                all.iter().for_each(|g| views.choose(g, HOST, ms, &not));
            }
            for guest in &all {
                most = most.max(views.of.iter().map(|v| v.told.len()).max().unwrap_or(0));
                let news = views.news(BASE, &t.table, guest, ms);
                let packets = menyoo_mp_proto::streets::encode(9, &news.cars, &news.people, 5);
                // (Sealing and the head of a datagram; a person's state, a car's harm.)
                let of = |p: &Vec<u8>| p.len() + 23 + 28;
                let there = !news.cars.is_empty() || !news.people.is_empty();
                bytes += if there { packets.iter().map(of).sum::<usize>() } else { 0 };
                bytes += news.turned.len() * 8 + if news.turned.is_empty() && news.named.is_none() { 0 } else { 18 + 51 };
                bytes += news.named.map_or(0, |(a, b, _)| 18 + 4 * (a.len() + b.len()) + 51);
                bytes += news.states.len() * (30 + 51) + news.harm.len() * (40 + 51);
            }
            let ms = began.elapsed().as_micros() as f32 / 1_000.0;
            (took, steps, longest) = (took + ms, steps + 1, longest.max(ms));
        }
        (bytes as f32 / 30.0 / 1_000.0, took / steps as f32, longest, most)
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
        let mut views = Views { slow: 1.0, ..Views::default() };
        let mut told: Vec<(u64, u32, [f32; 2])> = Vec::new();
        for ms in (1_000..9_000).step_by(100) {
            fake_title::turn_to(car, 0.0, 0.0, if (3_000..6_000).contains(&ms) { 180.0 } else { 0.0 });
            if ms % 200 == 0 {
                views.look(BASE, &t.table, HOST, &not);
                views.choose(&guest, HOST, ms, &not);
            }
            told.extend(views.news(BASE, &t.table, &guest, ms).turned.into_iter().map(|(n, lean)| (ms, n, lean)));
        }
        let of = |one: u64| told.iter().filter(|t| t.1 == fake_title::number(one)).copied().collect::<Vec<_>>();
        let (planes, cars) = (of(plane), of(car));
        assert!((7..=12).contains(&planes.len()), "once a second as long as it is the same: {planes:?}");
        assert!(planes.iter().all(|t| (t.2[0] - 4.0).abs() < 0.1 && (t.2[1] + 30.0).abs() < 0.1), "{planes:?}");
        type Told = Vec<(u64, u32, [f32; 2])>;
        let (over, flat): (Told, Told) = cars.iter().copied().partition(|t| t.2[1].abs() > 179.0);
        assert!((3_000..3_400).contains(&over[0].0) && (3..=4).contains(&over.len()), "{cars:?}");
        assert!((6_000..6_400).contains(&flat[0].0) && flat.len() == 3 && flat.iter().all(|t| t.2 == [0.0; 2]), "{cars:?}");
        assert!(of(parked).is_empty());
    }

    /// The colours the host said are put on once, on each car they are of.
    #[test]
    fn the_hosts_cars_get_their_colours_once() {
        let t = title();
        PAINTED.lock().unwrap().clear();
        COPIES_TO_PAINT.lock().unwrap().clear();
        let (red, blue) = (Some([200, 0, 0]), Some([0, 0, 200]));
        let cars: Vec<u64> = (0..3).map(|i| t.make(Kind::Vehicle, from_host(10.0 * i as f32, 0.0))).collect();
        let mut slots: Vec<_> = (0..3).map(|i| leonida_streets_tests::slot(i + 1, HOST)).collect();
        slots.iter_mut().zip(&cars).for_each(|(s, car)| s.ent_ptr = *car);
        (1..=3).for_each(|id| crate::coop::leonida_colours_for_tests(id, [red, None]));
        let waiting = || COPIES_TO_PAINT.lock().unwrap().iter().map(|w| (w.entity, w.colours)).collect::<Vec<_>>();
        paint_the_hosts_cars(&t.table, &slots, HOST);
        assert_eq!(waiting(), [(cars[0], [red, None]), (cars[1], [red, None])], "two at a time");
        (0..5).for_each(|_| paint_the_hosts_cars(&t.table, &slots, HOST));
        assert_eq!(waiting().len(), 3);
        // The host has it painted: it is put on anew.
        crate::coop::leonida_colours_for_tests(2, [blue, None]);
        paint_the_hosts_cars(&t.table, &slots, HOST);
        assert_eq!(waiting().last(), Some(&(cars[1], [blue, None])));
        COPIES_TO_PAINT.lock().unwrap().clear();
        crate::coop::leonida_forget_named_for_tests();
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

    /// A street of the host's by the tests' title, for one guest: what is said of it in a minute.
    #[test]
    fn a_parked_car_is_said_three_times_and_then_rarely() {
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
        let mut views = Views { slow: 1.0, ..Views::default() };
        let (mut said, mut lists) = (std::collections::BTreeMap::<u32, u32>::new(), 0);
        for ms in (1_000..61_000).step_by(100) {
            let on = ((ms - 1_000) as f32 / 1_000.0 * 10.0) % 60.0;
            fake_title::set_place(goes, from_host(20.0 + on, 0.0));
            fake_title::set_speed_of(goes, [10.0, 0.0, 0.0]);
            if ms % 200 == 0 {
                views.look(BASE, &t.table, HOST, &not);
                views.choose(&guest, HOST, ms, &not);
            }
            let news = views.news(BASE, &t.table, &guest, ms);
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
        assert!((10..=16).contains(&times(parked)) && (10..=16).contains(&times(somebody)), "{said:?}");
        assert!((58..=64).contains(&lists), "{lists}");
        // It goes: the next list has it no more.
        fake_title::remove(parked);
        for ms in (61_000..63_000).step_by(100) {
            views.look(BASE, &t.table, HOST, &not);
            views.choose(&guest, HOST, ms, &not);
            if let Some((cars, ..)) = views.news(BASE, &t.table, &guest, ms).named {
                assert_eq!(cars, [fake_title::number(goes)]);
                return;
            }
        }
        panic!("no list");
    }
}
