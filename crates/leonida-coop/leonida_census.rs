// What the title keeps alive around this player, in one line of the log every half a minute of a session: included into
// `hook.rs`. Written for Leonida.
//
// What a guest can be shown of the host's world is what the host's game has at that moment, and a guest's game has room for
// so many more. Neither is known but from the title's own tables while it runs. The line also says how long it takes to
// read all of it. Nothing is changed. Only when asked for (`LEONIDA_ONLINE_CENSUS=1`): downtown it takes a few milliseconds.

const CENSUS_EVERY_MS: u64 = 30_000;
/// Where one ring around the player ends and the next begins, in metres; the last has no end.
const CENSUS_RINGS_M: [f32; 5] = [50.0, 100.0, 150.0, 300.0, 600.0];
/// Within this much of where the camera looks (its cosine: 45 degrees to each side), something counts as in view.
const CENSUS_IN_VIEW: f32 = 0.707;

/// Those of one sort, by how far they are.
#[derive(Debug, Default)]
struct Sort {
    name: &'static str,
    away_m: Vec<f32>,
}

impl Sort {
    fn new(name: &'static str) -> Self {
        Self { name, away_m: Vec::new() }
    }

    fn says(&self) -> String {
        let mut rings = [0; CENSUS_RINGS_M.len() + 1];
        for away in &self.away_m {
            rings[CENSUS_RINGS_M.iter().position(|end| away <= end).unwrap_or(CENSUS_RINGS_M.len())] += 1;
        }
        let most = self.away_m.iter().copied().fold(0.0, f32::max);
        format!("{} {} ({}; {most:.0} m at most)", self.away_m.len(), self.name, rings.map(|n: usize| n.to_string()).join("/"))
    }
}

/// How many a pool of the title has, and how many it can have.
fn census_room(base: u64, rvas: &RvaTable, pool_rva: u64) -> (u32, u32) {
    if pool_rva == 0 {
        return (0, 0);
    }
    let pool = trainer::safe_read::<u64>((base + pool_rva) as usize).filter(|pool| *pool > 0x10000);
    let word = |off: u64| pool.and_then(|pool| trainer::safe_read::<u32>((pool + off) as usize)).unwrap_or(0);
    (word(rvas.pool_active_count), word(rvas.pool_max_count))
}

/// The line, for a player at `me`.
fn census(base: u64, rvas: &RvaTable, me: [f32; 3]) -> String {
    let all = |pool: u64| trainer::find_nearby_entities_in_pool(base, rvas, pool, me, 100_000.0, &[], usize::MAX);
    let moves = |entity: u64, mps: f32| read_entity_velocity_direct(base, rvas, entity).is_some_and(|v| dist3m(v, [0.0; 3]) > mps);
    let camera = trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead));
    let in_view = |entity: u64| {
        let Some(((eye, ahead), (_, _, _, at))) = camera.zip(trainer::read_entity_basis_and_pos(entity, rvas)) else {
            return false;
        };
        let way: [f32; 3] = std::array::from_fn(|i| at[i] - eye[i]);
        (0..3).map(|i| way[i] * ahead[i]).sum::<f32>() >= CENSUS_IN_VIEW * dist3m(way, [0.0; 3])
    };
    let [mut seen_cars, mut seen_people] = ["vehicles where the camera looks", "people where it looks"].map(Sort::new);
    let began = Instant::now();
    let [mut driven, mut parked, mut flying, mut boats, mut rails, mut missions] =
        ["cars and bikes driven or moving", "parked", "aircraft", "boats", "on rails", "of a mission"].map(Sort::new);
    let cars = all(rvas.vehicle_pool);
    let looked = began.elapsed();
    let began = Instant::now();
    let mut read = 0;
    for &(away, veh) in &cars {
        // (The title is taking it away, or only its place is left.)
        if standing(base, rvas, veh, entity_number(rvas, veh)) != Standing::Whole {
            continue;
        }
        read += 1;
        let has_driver = read_veh_driver_ped_safe(base, rvas, veh).is_some();
        let sort = match read_vehicle_type(veh, rvas) {
            _ if is_mission_entity(base, rvas, veh) => &mut missions,
            Some(1 | 5 | 6) => &mut flying,
            Some(9..=11) => &mut boats,
            _ if goes_on_rails(rvas, veh) => &mut rails,
            _ if has_driver || moves(veh, 0.5) => &mut driven,
            _ => &mut parked,
        };
        sort.away_m.push(away);
        if in_view(veh) {
            seen_cars.away_m.push(away);
        }
    }
    let cars_read = began.elapsed();
    let began = Instant::now();
    let [mut walk, mut stand, mut ride, mut dead, mut animals] =
        ["people who walk", "who stand or sit", "in vehicles", "dead", "animals"].map(Sort::new);
    for (away, ped) in all(rvas.ped_pool) {
        if is_ped_destroying_or_missing_ecs_comp(base, rvas, ped) {
            continue;
        }
        if in_view(ped) && read_ped_vehicle_ptr(base, rvas, ped).is_none() {
            seen_people.away_m.push(away);
        }
        let animal = || {
            crate::names::lookup_ped(read_entity_model_hash64(ped))
                .is_some_and(|e| crate::names::classify_ped_entry(&e, false) == crate::names::PedSkinGroup::Animal)
        };
        let sort = if is_ped_dead_safe(base, rvas, ped) {
            &mut dead
        } else if read_ped_vehicle_ptr(base, rvas, ped).is_some() {
            &mut ride
        } else if animal() {
            &mut animals
        } else if moves(ped, 0.3) {
            &mut walk
        } else {
            &mut stand
        };
        sort.away_m.push(away);
    }
    let people_read = began.elapsed();
    let began = Instant::now();
    let [mut things, mut bodies, mut moving] = ["objects", "of them with a body", "that move"].map(Sort::new);
    for (away, thing) in all(rvas.object_pool) {
        things.away_m.push(away);
        let body = trainer::safe_read::<u64>((thing + rvas.entity_ph_inst) as usize).unwrap_or(0);
        if rvas.entity_ph_inst != 0 && body != 0 {
            bodies.away_m.push(away);
            if moves(thing, 0.2) {
                moving.away_m.push(away);
            }
        }
    }
    // (What the title gives an entity a script holds may be the narrowest of its rooms: each copy may take one.)
    let rooms = [
        ("vehicles", rvas.vehicle_pool),
        ("people", rvas.ped_pool),
        ("objects", rvas.object_pool),
        ("held by scripts", rvas.g_script_entity_ext_pool),
        ("script handles", rvas.leonida_rva("script_handles")),
    ]
    .map(|(name, pool)| {
        let (has, most) = census_room(base, rvas, pool);
        format!("{has} of {most} {name}")
    });
    let sorts = [
        &driven, &parked, &flying, &boats, &rails, &missions, &seen_cars, &walk, &stand, &ride, &dead, &animals, &seen_people,
        &things, &bodies, &moving,
    ];
    format!(
        "{} (0-50/50-100/100-150/150-300/300-600 m/beyond); the title's room: {}, {}, {} kept from harm; read in {} us, {read} vehicles in {} us, the \
         people in {} us, the objects in {} us",
        sorts.map(Sort::says).join(", "),
        rooms.join(", "),
        all_places(base, rvas),
        how_many_are_kept(base, rvas),
        looked.as_micros(),
        cars_read.as_micros(),
        people_read.as_micros(),
        began.elapsed().as_micros(),
    )
}

fn dist3m(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// Says it when it is time.
fn step_census(base: u64, rvas: &RvaTable) {
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| switched("LEONIDA_ONLINE_CENSUS", "1")) {
        return;
    }
    let now_ms = hook_monotonic_ms();
    if !crate::coop::is_active() || now_ms.saturating_sub(LAST_MS.load(Ordering::Relaxed)) < CENSUS_EVERY_MS {
        return;
    }
    let Some(me) = read_local_ped(base, rvas) else { return };
    let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(me, rvas) else { return };
    LAST_MS.store(now_ms, Ordering::Relaxed);
    let side = if crate::coop::is_world_sync_authority() { "the host's" } else { "a guest's" };
    tracing::info!(target: "leonida_coop::meter", "online, what is alive around ({side} game): {}", census(base, rvas, at));
}

#[cfg(test)]
mod leonida_census_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;

    #[test]
    fn everything_around_is_counted_by_how_far_it_is() {
        let t = title();
        let me = t.player([0.0, 100.0, 20.0]);
        let car = |m: f32| t.make(Kind::Vehicle, [m, 100.0, 20.0]);
        let (first, ..) = (car(10.0), car(120.0), car(900.0));
        t.sit(t.make(Kind::Ped, [10.0, 100.0, 20.0]), first, 0);
        t.make(Kind::Ped, [60.0, 100.0, 20.0]);
        t.make(Kind::Object, [70.0, 100.0, 20.0]);
        let line = census(BASE, &t.table, trainer::read_entity_basis_and_pos(me, &t.table).unwrap().3);
        for part in [
            "1 cars and bikes driven or moving (1/0/0/0/0/0; 10 m at most)",
            "2 parked (0/0/1/0/0/1; 900 m at most)",
            "2 who stand or sit (1/1/0/0/0/0; 60 m at most)",
            "1 in vehicles (1/0/0/0/0/0; 10 m at most)",
            "1 objects (0/1/0/0/0/0; 70 m at most)",
            " of 700 vehicles, ",
        ] {
            assert!(line.contains(part), "{part:?} is not in {line:?}");
        }
        assert!(t.did().is_empty(), "nothing is asked of the title");
    }
}
