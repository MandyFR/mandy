// A guest whose line was cut is told all of the host's street again: included into `hook.rs`, after `leonida_far.rs`. Written
// for Leonida. (Who that is: `leonida_cut.rs`.)
//
// What goes is said at every picture anyway. What stands goes as what is new does, the nearest first and thirty-three at a
// picture: a full street in less than a second. Harm is what the host remembers of having said, and when: a car that burns, or
// has a door open, is said so again, and one that was repaired meanwhile, or whose door was shut, is said to be whole.

/// They are not told all again sooner than this: a line that loses half of everything, second after second, is not to have
/// that besides.
const ALL_AGAIN_MS: u64 = 3_000;
/// What harm was said within this, and is not there any more, may not be known to be mended: longer than a silent guest is
/// kept.
const HARM_LATELY_MS: u64 = 30_000;

impl View {
    /// If they are back since this was asked last.
    fn tells_who_is_back(&mut self, now_ms: u64) {
        let back = crate::coop::leonida_times_back(self.guest);
        if back == self.back || now_ms.saturating_sub(self.back_ms) < ALL_AGAIN_MS {
            return;
        }
        (self.back, self.back_ms) = (back, now_ms);
        let stands = |word: &crate::coop::WorldSyncEntity| near(word.vel, [0.0; 3], STANDS_MPS);
        let mut again = [0; 3];
        for one in self.told.values_mut().filter(|one| one.word.is_some()) {
            if one.word.as_ref().is_some_and(stands) {
                (one.word, one.times) = (None, 0);
                again[0] += 1;
            }
            // (What a car looks like and what somebody wears a guest asks for by itself, until it has it.)
            one.state_ms = 0;
            again[1] += u32::from(one.lean.is_said_again());
            let harm = &one.state.harm;
            let is_harmed = harm.has_any_damage() || harm.doors_open_mask != 0 || harm.lights_state_mask & LAMPS_ON != 0;
            one.harm_again = one.harm_ms != 0 && (is_harmed || now_ms.saturating_sub(one.harm_ms) < HARM_LATELY_MS);
            again[2] += u32::from(one.harm_again);
        }
        self.named_ms = 0;
        if !self.told.is_empty() {
            let [stand, leant, harmed] = again;
            tracing::info!("online: a guest is back on the line and is told of the street again: {stand} that stand, {leant} that leant, {harmed} that were harmed");
        }
    }
}

impl LeanTold {
    /// Whatever was said of it is said again at once. Whether there is anything to say: it was never said of most.
    fn is_said_again(&mut self) -> bool {
        if self.ms == 0 {
            return false;
        }
        self.flat_left = if self.leant() { FLAT_TIMES } else { FLAT_TIMES - 1 };
        self.ms = 0;
        true
    }
}

#[cfg(test)]
mod leonida_back_tests {
    use super::fake_title::{self, Kind, title};
    use super::*;
    use crate::coop::{StreetNews, VEH_DMG_FLAG_ON_FIRE, VEH_DMG_FLAG_REPAIRED, VehDamageSnapshot};

    const HOST: [f32; 3] = [1_000.0, 1_000.0, 20.0];
    const GUEST: u32 = 0x51A1_BAC0;

    fn from_host(x: f32) -> [f32; 3] {
        [HOST[0] + x, HOST[1], HOST[2]]
    }

    fn burns() -> VehDamageSnapshot {
        VehDamageSnapshot { damage_flags: VEH_DMG_FLAG_ON_FIRE, ..VehDamageSnapshot::default() }
    }

    /// What a guest has by what came to them: where each stands, its harm, how it leans.
    #[derive(Default)]
    struct Has {
        at: std::collections::BTreeMap<u32, f32>,
        harm: std::collections::BTreeMap<u32, bool>,
        lean: std::collections::BTreeMap<u32, [f32; 2]>,
    }

    impl Has {
        fn hears(&mut self, news: &StreetNews) {
            self.at.extend(news.cars.iter().map(|c| (c.net_id, c.pos[0] - HOST[0])));
            for (number, harm) in &news.harm {
                // (Without the word for it nothing is mended there: an engine that is off is told as well.)
                let whole = harm.damage_flags & VEH_DMG_FLAG_REPAIRED != 0;
                if harm.has_any_damage() || whole {
                    self.harm.insert(*number, !whole);
                }
            }
            self.lean.extend(news.turned.iter().copied());
        }
    }

    /// Fifteen seconds in which nothing comes: a car stops, one is moved while it stands, one takes fire, one is repaired and
    /// one that lay on its roof is put on its wheels. A second after the line is back all of it is as it is at the host's.
    #[test]
    fn what_was_missed_while_the_line_was_cut_is_said_again() {
        let mut t = title();
        t.table.model_info_veh_type = 0x100;
        t.player(HOST);
        let cars = [10.0, 20.0, 30.0, 40.0, 50.0].map(|x| t.make(Kind::Vehicle, from_host(x)));
        (0..5).for_each(|i| fake_title::set_model(cars[i], 11 + i as u64));
        let [stops, moved, takes_fire, repaired, on_its_roof] = cars.map(fake_title::number);
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: GUEST, at: HOST, room: 600, all: None };
        let (mut side, mut has) = (HostSide::new(), Has::default());
        let mut lost = 0;
        for ms in (1_000u64..26_000).step_by(100) {
            let cut = (5_000..20_000).contains(&ms);
            let goes = ms < 8_000;
            fake_title::set_place(cars[0], from_host(10.0 + 0.004 * ms.min(8_000) as f32));
            fake_title::set_speed_of(cars[0], [if goes { 4.0 } else { 0.0 }, 0.0, 0.0]);
            // (What stands is said now and then besides: both at a time after which that is not in the second that counts.)
            fake_title::set_place(cars[1], from_host(if goes { 20.0 } else { 26.0 }));
            fake_title::turn_to(cars[4], 0.0, 0.0, if ms < 10_000 { 180.0 } else { 0.0 });
            if ms == 20_000 {
                crate::coop::leonida_back_for_tests(GUEST);
            }
            let picture = side.look(&t.table, HOST, &not, &[guest], ms);
            side.views.take(&picture);
            for (number, harmed) in [(takes_fire, ms >= 11_000), (repaired, ms < 12_000)] {
                if let Some(known) = side.views.known.get_mut(&number) {
                    known.state.harm = if harmed { burns() } else { VehDamageSnapshot::default() };
                }
            }
            side.views.choose_in_time(&picture, &[guest]);
            let news = side.views.news(&guest, &picture);
            if cut { lost += news.cars.len() + news.harm.len() + news.turned.len() } else { has.hears(&news) }
            if ms == 4_900 {
                assert_eq!((has.harm.get(&takes_fire), has.harm.get(&repaired)), (None, Some(&true)));
                assert!(has.lean[&on_its_roof][1].abs() > 179.0);
            }
            if ms == 21_000 {
                assert!(lost > 30, "{lost} words of it were lost");
                let as_at_the_hosts = [
                    ("it stands where it stopped", (has.at[&stops] - 42.0).abs() < 0.2),
                    ("it is where it was put", (has.at[&moved] - 26.0).abs() < 0.2),
                    ("it burns", has.harm.get(&takes_fire) == Some(&true)),
                    ("it is repaired", has.harm.get(&repaired) == Some(&false)),
                    ("it is on its wheels", has.lean.get(&on_its_roof) == Some(&[0.0; 2])),
                ];
                let not: Vec<_> = as_at_the_hosts.iter().filter(|a| !a.1).map(|a| a.0).collect();
                assert!(not.is_empty(), "not so at the guest's: {not:?}");
            }
        }
    }

    /// A full street is said again within a second, the nearest first.
    #[test]
    fn a_full_street_is_said_again_in_a_second() {
        let t = title();
        t.player(HOST);
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: GUEST + 1, at: HOST, room: 600, all: None };
        for i in 0..50 {
            fake_title::set_model(t.make(Kind::Vehicle, from_host(8.0 + 3.0 * i as f32)), 11);
        }
        let mut side = HostSide::new();
        let mut said = Vec::new();
        for ms in (1_000u64..7_000).step_by(33) {
            if (4_000..4_033).contains(&ms) {
                crate::coop::leonida_back_for_tests(guest.id);
            }
            let news = side.picture(&t.table, HOST, &not, &[guest], ms).remove(0);
            if (4_000..5_000).contains(&ms) {
                said.push(news.cars.iter().map(|c| c.pos[0] - HOST[0]).collect::<Vec<_>>());
            }
        }
        let first = said.iter().position(|s| !s.is_empty()).unwrap();
        assert!(said[first].iter().all(|x| *x < 8.0 + 3.0 * 34.0), "the nearest first: {:?}", said[first]);
        let all: usize = said.iter().map(Vec::len).sum();
        assert!((50..=160).contains(&all), "{all} words of fifty that stand");
    }
}
