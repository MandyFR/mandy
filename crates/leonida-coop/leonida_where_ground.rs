// How far from its player a title has ground: included into `hook.rs`, after `leonida_seen_by.rs`. Written for Leonida.
//
// A host's title keeps the things a guest sees (`leonida_seen_by.rs`), and one it keeps where it has no ground falls. How far
// from its player that is nobody has read in its code. So a host with a guest asks it: the ground is looked for under a few of
// the vehicles it has itself, ring by ring around its player, and every ten seconds the log says of how many it was there.

/// Rings of so many metres, and how many of them.
const GROUND_RING_M: f32 = 50.0;
const GROUND_RINGS: usize = 14;
/// Of each so many are asked for at a look, and one ring at each.
const ASKED_IN_A_RING: usize = 3;
/// From over its middle to under its wheels.
const ASKED_FROM_M: f32 = 0.5;
const ASKED_DOWN_M: f32 = 6.0;

/// Of each ring how many were asked for, and of how many the ground was there.
#[derive(Debug, Default)]
struct GroundSeen {
    ring: usize,
    of: [(u32, u32); GROUND_RINGS],
    said_ms: u64,
}

impl GroundSeen {
    /// One ring more, of `all` the title's own vehicles by their number and place.
    fn look(&mut self, base: u64, rvas: &RvaTable, host: [f32; 3], all: &[(u64, u32, [f32; 3])]) {
        let from = self.ring as f32 * GROUND_RING_M;
        let ring = from..from + GROUND_RING_M;
        // (What flies has no ground under it anywhere, nor has a boat.)
        let there = all
            .iter()
            .filter(|(_, _, at)| ring.contains(&on_the_map(*at, host)))
            .filter(|(veh, ..)| vehicle_supports_road_mods(read_vehicle_type(*veh, rvas)))
            .filter(|(veh, number, _)| vehicle_is_all_there(base, rvas, *veh, *number));
        for (veh, _, at) in there.take(ASKED_IN_A_RING) {
            let over = [at[0], at[1], at[2] + ASKED_FROM_M];
            let is = worldprobe_raycast_ground(base, rvas, *veh, over, [0.0, 0.0, -1.0], ASKED_DOWN_M).is_some();
            self.of[self.ring].0 += 1;
            self.of[self.ring].1 += u32::from(is);
        }
        self.ring = (self.ring + 1) % GROUND_RINGS;
    }

    fn says(&mut self, now_ms: u64) -> Option<String> {
        if self.said_ms == 0 {
            self.said_ms = now_ms.max(1);
        }
        if now_ms.saturating_sub(self.said_ms) < 10_000 {
            return None;
        }
        self.said_ms = now_ms;
        let of = std::mem::take(&mut self.of);
        let rings: Vec<String> = of
            .iter()
            .enumerate()
            .filter(|(_, (asked, _))| *asked > 0)
            .map(|(i, (asked, is))| format!("{is} of {asked} at {:.0}-{:.0} m", i as f32 * GROUND_RING_M, (i + 1) as f32 * GROUND_RING_M))
            .collect();
        (!rings.is_empty())
            .then(|| format!("online: the ground is there under this game's own vehicles, by how far from its player they are: {}", rings.join(", ")))
    }
}

/// As a host with a guest, at each look for what the guests see.
fn look_for_ground(base: u64, rvas: &RvaTable, host: [f32; 3], now_ms: u64) {
    static SEEN: Mutex<Option<GroundSeen>> = Mutex::new(None);
    if !who_takes_is_asked() || rvas.fn_worldprobe_raycast_sync == 0 {
        return;
    }
    let all: Vec<(u64, u32, [f32; 3])> = {
        let map = COOP_WS_HOST_NET_MAP.lock().unwrap_or_else(|e| e.into_inner());
        let vehicles = map.iter().flat_map(|map| map.values()).filter(|one| one.0 && entity_number(rvas, one.1) == one.2);
        vehicles.filter_map(|one| Some((one.1, one.2, trainer::read_entity_basis_and_pos(one.1, rvas)?.3))).collect()
    };
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_default();
    seen.look(base, rvas, host, &all);
    if let Some(said) = seen.says(now_ms) {
        tracing::info!(target: "leonida_coop::meter", "{said}");
    }
}

#[cfg(test)]
mod leonida_where_ground_tests {
    use super::fake_title::{self, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    #[test]
    fn the_log_says_how_far_the_ground_goes() {
        let mut t = title();
        // (Of the kind 0 as all of them: a car.)
        t.table.model_info_veh_type = 0x1F0;
        t.player(HERE);
        t.ground(Some(HERE[2] - 0.6));
        t.ground_within(Some((HERE, 320.0)));
        let car = |i: usize| {
            let at = [HERE[0] + 5.0 + 10.0 * i as f32, HERE[1], HERE[2]];
            let car = t.make(Kind::Vehicle, at);
            fake_title::set_model(car, 11);
            (car, fake_title::number(car), at)
        };
        let all: Vec<_> = (0..60).map(car).collect();
        let mut seen = GroundSeen::default();
        assert_eq!(seen.says(1_000), None);
        for _ in 0..GROUND_RINGS {
            seen.look(fake_title::BASE, &t.table, HERE, &all);
        }
        let said = seen.says(11_000).unwrap();
        for part in ["3 of 3 at 0-50 m", "3 of 3 at 250-300 m", "2 of 3 at 300-350 m", "0 of 3 at 350-400 m", "0 of 3 at 550-600 m"] {
            assert!(said.contains(part), "{part:?} is not in {said:?}");
        }
        assert!(!said.contains("600-650"), "nothing is there: {said}");
        assert_eq!(seen.says(21_000), None, "nothing was asked since");
    }
}
