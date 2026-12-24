// What the host's game is looked at for, on the title's own thread: included into `hook.rs`. Written for Leonida.
//
// What moves around the host is told to the guests at every picture of its game. All of it was read and sorted in one
// update of ten a second: eight hundred things at once, each with everything there is to know of it, up to six
// milliseconds. Now each picture has its small part of the work, and nothing but reading ([`Eye::look`]):
// - where each thing is, of all of them: one copy of a few bytes, and its speed if it stirred;
// - of a dozen, in turn, how it is besides: harm, lamps, who drives, health, what is in the hand;
// - of some sixty whether they are there still and who came, so that a round takes a few pictures.
// What comes of it ([`Glance`]) has no address of the title's that anybody would follow: who is told what is decided
// without the title (`leonida_far.rs`), on a thread of ours (`leonida_teller.rs`).

/// So many of a round are looked at at one picture, and a round is begun this long after the last of its kind.
const ROUND_AT_ONCE: usize = 60;
const ROUND_MS: u64 = 400;
/// Of so many it is read at one picture how they are, and of more while there are some of whom it is not known at all.
const STATES_READ: usize = 12;
const STATES_READ_FIRST: usize = 30;
/// One that stands has stirred when it is this far from where it stood, or turned by so much (the cosine of 1.8 degrees).
const STIRS_M: f32 = 0.02;
const STIRS_COS: f32 = 0.9995;
/// Slower than this, in metres a second, it stands.
const STANDS_MPS: f32 = 0.2;
/// One that has a speed and was at the same place for this long stands: the host's game is held, and its world with it.
const HELD_MS: u64 = 200;
/// Longer than this after the last picture the host's game hung: no way is worked out over it.
const HUNG_MS: u64 = 500;

/// What the title's thread knows of one thing.
#[derive(Clone, Copy, Debug)]
struct Watched {
    entity: u64,
    model: u64,
    sort: SeenSort,
    /// Where it was read last, with how it was turned.
    at: [f32; 3],
    turned: [[f32; 3]; 3],
    goes: [f32; 3],
    /// Where it was a tenth of a second ago at the least, and its speed by that way, for one that is not in the physics.
    from: [f32; 3],
    from_ms: u64,
    /// Since when it is where it is.
    there_ms: u64,
    way: [f32; 3],
    by_its_way: bool,
    /// When that was so last: the title drives it, with nobody at the wheel (0: never).
    drives_ms: u64,
    state: SeenState,
    /// 0: not read yet.
    state_ms: u64,
    /// The how manieth it was that came.
    came: u64,
    colours: [Option<[u8; 3]>; 2],
    colours_ms: u64,
}

/// Where one is at a picture.
#[derive(Clone, Copy, Debug)]
struct PlaceRead {
    number: u32,
    at: [f32; 3],
    turned: [[f32; 3]; 3],
    goes: [f32; 3],
    by_its_way: bool,
}

/// How one is besides, when it was read anew.
#[derive(Clone, Copy, Debug)]
struct StateRead {
    place: PlaceRead,
    entity: u64,
    model: u64,
    sort: SeenSort,
    state: SeenState,
    drives: bool,
    colours: [Option<[u8; 3]>; 2],
}

/// All that one picture of the host's game says.
#[derive(Debug, Default)]
struct Glance {
    now_ms: u64,
    /// The same on the session's clock: the time of its places.
    at_ms: u32,
    host: [f32; 3],
    /// Where everybody who plays is, the host too.
    players: Vec<[f32; 3]>,
    /// A round is done: these people (`true`), or these vehicles, are there and no others.
    there: Vec<(bool, Vec<u32>)>,
    states: Vec<StateRead>,
    /// What goes, and what has just come to stand.
    places: Vec<PlaceRead>,
    /// How long the title's thread took for it.
    looked_us: f32,
}

/// A round that is under way.
#[derive(Debug, Default)]
struct Round {
    people: bool,
    left: Vec<u64>,
    there: Vec<u32>,
}

#[derive(Debug, Default)]
struct Eye {
    kept: std::collections::BTreeMap<u32, Watched>,
    round: Option<Round>,
    /// When the last round of vehicles and of people began.
    rounds_ms: [u64; 2],
    came: u64,
}

static EYE: Mutex<Option<Eye>> = Mutex::new(None);

impl Eye {
    /// One picture's part of the work.
    fn look(&mut self, base: u64, rvas: &RvaTable, host: [f32; 3], not: &NotTold<'_>, now_ms: u64) -> Glance {
        let there = self.go_round(base, rvas, host, not, now_ms).into_iter().collect();
        let states = self.read_states(base, rvas, now_ms);
        Glance { now_ms, host, there, states, places: self.read_places(base, rvas, now_ms), ..Glance::default() }
    }

    /// Who, or what, is around the host: some of them, and all when a round is done.
    fn go_round(&mut self, base: u64, rvas: &RvaTable, host: [f32; 3], not: &NotTold<'_>, now_ms: u64) -> Option<(bool, Vec<u32>)> {
        if self.round.is_none() {
            let [vehicles, people] = self.rounds_ms.map(|ms| if ms == 0 { u64::MAX } else { now_ms.saturating_sub(ms) });
            if vehicles.max(people) < ROUND_MS {
                return None;
            }
            let people = people > vehicles;
            self.rounds_ms[usize::from(people)] = now_ms.max(1);
            let around = if people {
                trainer::find_nearby_entities_in_pool(base, rvas, rvas.ped_pool, host, 520.0, not.people, usize::MAX)
            } else {
                trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, host, 2_600.0, not.vehicles, usize::MAX)
            };
            // (The nearest first: they are taken from the end.)
            let left = around.into_iter().rev().map(|a| a.1).collect();
            self.round = Some(Round { people, left, there: Vec::new() });
        }
        let mut round = self.round.take()?;
        for _ in 0..ROUND_AT_ONCE {
            let Some(entity) = round.left.pop() else { break };
            round.there.extend(self.is_there(base, rvas, entity, round.people, not));
        }
        if !round.left.is_empty() {
            self.round = Some(round);
            return None;
        }
        let there: std::collections::BTreeSet<u32> = round.there.iter().copied().collect();
        self.kept.retain(|n, k| (k.sort == SeenSort::Person) != round.people || there.contains(n));
        Some((round.people, round.there))
    }

    /// The number of one that is to be told, if it is; it is kept from then on.
    fn is_there(&mut self, base: u64, rvas: &RvaTable, entity: u64, person: bool, not: &NotTold<'_>) -> Option<u32> {
        let number = Some(entity_number(rvas, entity)).filter(|n| *n != 0 && !made_here(rvas, entity))?;
        let (known, whole) = (self.kept.get(&number).filter(|k| k.entity == entity), if person {
            !is_ped_destroying_or_missing_ecs_comp(base, rvas, entity) && read_ped_vehicle_ptr(base, rvas, entity).is_none()
        } else {
            !not.driven.contains(&number) && standing(base, rvas, entity, number) == Standing::Whole
        });
        if !whole || known.is_none() && !person && goes_on_rails(rvas, entity) {
            return None;
        }
        let (right, ahead, up, at) = trainer::read_entity_basis_and_pos(entity, rvas)?;
        // (A player's own is told by them. Whatever stood within 2.6 m of a player was left out: each car that somebody
        // walked past, or that a player's own brushed, was gone at the guest's for as long.)
        if !person && not.places.iter().any(|place| near(place.0, at, VERY_PLACE_M)) {
            return None;
        }
        if known.is_some() {
            return Some(number);
        }
        let model = read_entity_model_hash64(entity);
        // (Nobody who looks like a player: a guest would not make them.)
        if model == 0 || person && (model == not.own_model || not.models.contains(&model)) {
            return None;
        }
        let sort = match read_vehicle_type(entity, rvas) {
            _ if person => SeenSort::Person,
            Some(1 | 5 | 6) => SeenSort::Aircraft,
            Some(9..=11) => SeenSort::Boat,
            _ => SeenSort::Car,
        };
        let new = Watched {
            entity,
            model,
            sort,
            at,
            turned: [right, ahead, up],
            goes: [0.0; 3],
            from: at,
            from_ms: 0,
            there_ms: 0,
            way: [0.0; 3],
            by_its_way: false,
            drives_ms: 0,
            state: SeenState::default(),
            state_ms: 0,
            came: self.came,
            colours: [None; 2],
            colours_ms: 0,
        };
        self.came += 1;
        self.kept.insert(number, new);
        Some(number)
    }

    /// How some of them are: first of whom it is not known, then of whom it was read longest ago.
    fn read_states(&mut self, base: u64, rvas: &RvaTable, now_ms: u64) -> Vec<StateRead> {
        let old = |k: &Watched| k.state_ms == 0 || now_ms.saturating_sub(k.state_ms) >= STATE_MS;
        let mut due: Vec<(u64, u64, u32)> = self.kept.iter().filter(|(_, k)| old(k)).map(|(n, k)| (k.state_ms, k.came, *n)).collect();
        let unread = due.iter().any(|d| d.0 == 0);
        let most = if unread { STATES_READ_FIRST } else { STATES_READ };
        if due.len() > most {
            due.select_nth_unstable(most);
            due.truncate(most);
        }
        let mut read = Vec::with_capacity(due.len());
        for (.., number) in due {
            let Some(k) = self.kept.get_mut(&number) else { continue };
            let person = k.sort == SeenSort::Person;
            // (Nor one the title is taking away by now, of which parts are gone already.)
            let whole = entity_number(rvas, k.entity) == number
                && if person {
                    trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, k.entity)
                        && !is_ped_destroying_or_missing_ecs_comp(base, rvas, k.entity)
                } else {
                    standing(base, rvas, k.entity, number) == Standing::Whole
                };
            if !whole {
                // (The round finds that it went.)
                k.state_ms = now_ms.max(1);
                continue;
            }
            k.state = if person { person_state(base, rvas, k.entity, number) } else { vehicle_state(base, rvas, k.entity) };
            k.state_ms = now_ms.max(1);
            if !person && colours_are_told() && (k.colours_ms == 0 || now_ms.saturating_sub(k.colours_ms) >= COLOURS_MS) {
                k.colours = colours_of(base, rvas, k.entity);
                k.colours_ms = now_ms.max(1);
            }
            let drives = k.drives_ms != 0 && now_ms.saturating_sub(k.drives_ms) < TITLE_DRIVES_MS;
            let Watched { entity, model, sort, state, colours, at, turned, goes, by_its_way, .. } = *k;
            let place = PlaceRead { number, at, turned, goes, by_its_way };
            read.push(StateRead { place, entity, model, sort, state, drives, colours });
        }
        read
    }

    /// Where all of them are, of those that go or have just come to stand.
    fn read_places(&mut self, base: u64, rvas: &RvaTable, now_ms: u64) -> Vec<PlaceRead> {
        let mut places = Vec::with_capacity(self.kept.len() / 4);
        for (number, k) in &mut self.kept {
            // (Of whom it was not read yet how they are, nothing is said.)
            if k.state_ms == 0 || entity_number(rvas, k.entity) != *number {
                continue;
            }
            let Some((right, ahead, up, at)) = trainer::read_entity_basis_and_pos(k.entity, rvas) else { continue };
            let went = !near(k.goes, [0.0; 3], STANDS_MPS);
            let same = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2] > STIRS_COS;
            let stirs = !near(k.at, at, STIRS_M) || !same(k.turned[1], ahead) || !same(k.turned[2], up);
            if at != k.at || k.there_ms == 0 {
                k.there_ms = now_ms.max(1);
            }
            if !went && !stirs {
                (k.from, k.from_ms) = (at, now_ms);
                continue;
            }
            // (The game hung: it goes on from here, by the way it had.)
            if k.from_ms != 0 && now_ms.saturating_sub(k.from_ms) >= HUNG_MS {
                (k.from, k.from_ms) = (at, now_ms);
            }
            let own = read_entity_velocity_direct(base, rvas, k.entity).unwrap_or([0.0; 3]);
            let passed_ms = now_ms.saturating_sub(k.from_ms);
            let held = now_ms.saturating_sub(k.there_ms) >= HELD_MS;
            // (Far off the title moves them now and then only: in between they have not come to a stand.)
            if k.from_ms == 0 || passed_ms >= TELL_MS && (at != k.from || held) {
                let passed = if k.from_ms == 0 { 0.0 } else { passed_ms as f32 / 1_000.0 };
                k.way = if k.sort == SeenSort::Person {
                    resolve_ws_ped_velocity_with_fd_fallback(own, Some(k.from), at, passed)
                } else {
                    goes_by_its_way(own, k.from, at, passed)
                };
                (k.from, k.from_ms) = (at, now_ms.max(1));
            }
            // (One that was in the physics and has no speed there any more has come to stand, if it is where it was.)
            let stopped = went && !k.by_its_way && !stirs;
            let goes = match near(own, [0.0; 3], STANDS_MPS) {
                _ if held => [0.0; 3],
                true if stopped => own,
                true => k.way,
                false => own,
            };
            k.by_its_way = !held && goes != own;
            if k.by_its_way && k.sort != SeenSort::Person {
                k.drives_ms = now_ms.max(1);
            }
            let stands = near(goes, [0.0; 3], STANDS_MPS);
            // (Where the title moves one that is not in its physics only now and then, a place that is not another is none.)
            let is_new = at != k.at || stands && went;
            (k.at, k.turned, k.goes) = (at, [right, ahead, up], if stands { [0.0; 3] } else { goes });
            if is_new || stirs {
                places.push(PlaceRead { number: *number, at, turned: k.turned, goes: k.goes, by_its_way: k.by_its_way });
            }
        }
        places
    }

    /// For a guest's word on one of them, by number.
    fn note_whom_the_host_has(&self) {
        let Ok(mut map) = COOP_WS_HOST_NET_MAP.try_lock() else { return };
        let map = map.get_or_insert_with(|| std::collections::HashMap::with_capacity(1_024));
        if map.len() > 2_500 {
            map.clear();
        }
        map.extend(self.kept.iter().map(|(n, k)| (*n, (k.sort != SeenSort::Person, k.entity, *n))));
    }
}

/// The people around the host as they were read last: address, number and place.
fn people_of_the_street() -> Vec<(u64, u32, [f32; 3])> {
    let eye = EYE.lock().unwrap_or_else(|e| e.into_inner());
    let kept = eye.iter().flat_map(|eye| &eye.kept).filter(|(_, k)| k.sort == SeenSort::Person);
    kept.map(|(number, k)| (k.entity, *number, k.at)).collect()
}

/// The two colours of a car of the host's.
fn colours_of(base: u64, rvas: &RvaTable, entity: u64) -> [Option<[u8; 3]>; 2] {
    [read_vehicle_primary_rgb_2tier(base, rvas, entity), read_vehicle_secondary_rgb_2tier(base, rvas, entity)]
}
