// The host's people do not fall out of the street here: included into `hook.rs`, after `leonida_deeds.rs`. Written for Leonida.
//
// Where each of them is the host says, and one that is off their place is put back; but not one whose body is loose, for who gets
// up is not to be disturbed. Whoever falls has a loose body, though: off a pier, or where this game has no ground yet, one fell
// until they lay seventeen metres under the street, dead of it. Nothing at the host's had happened to them.
//
// So one that is this much lower than the host has them, and is so by nobody's doing, is made anew where they are. They are out of
// sight by then, under the ground or the pier.

const FELL_M: f32 = 3.0;
/// And has been for so long: the host's word of one who fell there as well is on its way.
const FELL_FOR_MS: u64 = 300;

/// `LEONIDA_ONLINE_FELL=0`: whoever falls here falls.
fn who_fell_is_brought_back() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_FELL")
}

/// Whether somebody of the host's fell here alone, out of the street they are in at the host's: they are made anew there.
fn fell_out_of_the_street(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, now_ms: u64) -> bool {
    if slot.is_veh || !who_fell_is_brought_back() || read_ped_vehicle_ptr(base, rvas, slot.ent_ptr).is_some() {
        return false;
    }
    let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(slot.ent_ptr, rvas) else { return false };
    let is_low = slot.target_pos[2] - at[2] > FELL_M;
    // (Whom the host has lying, or this player or another knocked over: that is told.)
    let is_known = || {
        who_lies().iter().any(|f| f.net_id == slot.net_id) || was_struck(slot.ent_ptr, now_ms) || deeds().did(at, 2.0, now_ms).is_some()
    };
    let fell = is_low && !is_known();
    otherwise_for(entity_number(rvas, slot.ent_ptr), Otherwise::Fell, fell, now_ms) >= FELL_FOR_MS
}

#[cfg(test)]
mod leonida_fell_tests {
    use super::fake_title::{self, BASE, Kind, health, set_health_to, title};
    use super::*;

    const HERE: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    /// The whole update of the engine at a guest's, with one of the host's people 20 m from the player. How often this guest told
    /// the host of harm since the test began.
    struct Guest {
        t: fake_title::Title,
        one: u64,
        tick: u64,
        told: u32,
    }

    impl Guest {
        fn new() -> Self {
            let mut t = title();
            t.has_bodies();
            crate::coop::leonida_a_guests_session_for_tests(true);
            *deeds() = Deeds::NONE;
            who_lies().clear();
            OTHERWISE.lock().unwrap().clear();
            HURT_BY_THEM.lock().unwrap().clear();
            // (Another test's character had the address of this one's, with another number.)
            KEPT.lock().unwrap_or_else(|e| e.into_inner()).clear();
            t.player(HERE);
            let at = [HERE[0] + 20.0, HERE[1], HERE[2]];
            let one = t.make(Kind::Ped, at);
            fake_title::set_model(one, 14);
            let mut slot = leonida_streets_tests::slot(7, at);
            (slot.ent_ptr, slot.is_veh, slot.spawned_at_tick, slot.last_hp) = (one, false, 1, 200.0);
            *COOP_WORLD_SYNC_ENTS.lock().unwrap() = vec![slot];
            COOP_DIAG_WORLD_SYNC_ENTS.store(1, Ordering::SeqCst);
            let told = crate::coop::leonida_told_harm_for_tests();
            Self { t, one, tick: 100, told }
        }

        fn updates(&mut self, times: u64) {
            for _ in 0..times {
                self.tick += 1;
                COOP_WORLD_SYNC_ENTS.lock().unwrap().iter_mut().for_each(|s| s.last_rx_instant = Instant::now());
                step_coop_main_tick(BASE, &self.t.table, self.tick);
            }
        }

        /// Updates as a game has them, until that is so, or a second and a half have passed.
        fn for_a_while(&mut self, until: impl Fn(&Self) -> bool) {
            let began = Instant::now();
            while !until(self) && began.elapsed() < Duration::from_millis(1_500) {
                self.updates(1);
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn told(&self) -> u32 {
            crate::coop::leonida_told_harm_for_tests() - self.told
        }

        /// They have so much left now, and some updates find it.
        fn has_left(&mut self, health: f32) {
            set_health_to(self.one, health);
            self.updates(4);
        }

        /// Whether the host was told that they died of it: they lie here then, and nothing is asked of them any more.
        fn is_told_dead(&self) -> bool {
            COOP_WORLD_SYNC_ENTS.lock().unwrap().iter().any(|s| s.net_id == 7 && s.last_dead && s.ent_ptr == self.one)
        }

        /// Who stands for them now, and whether the first is on their way out.
        fn stands(&self) -> u64 {
            COOP_WORLD_SYNC_ENTS.lock().unwrap().iter().find(|s| s.net_id == 7).map_or(0, |s| s.ent_ptr)
        }
    }

    impl Drop for Guest {
        fn drop(&mut self) {
            COOP_WORLD_SYNC_ENTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
            COOP_DIAG_WORLD_SYNC_ENTS.store(0, Ordering::SeqCst);
            who_lies().clear();
            crate::coop::leonida_a_guests_session_for_tests(false);
        }
    }

    /// Somebody of the host's lost most of their health here, by a fall. The title takes it that they are given it back, or it
    /// does not: the host hears of neither. What this player's round took from them it does hear.
    #[test]
    fn the_host_hears_of_what_this_player_did_and_of_nothing_else() {
        for takes_it in [true, false] {
            let mut g = Guest::new();
            fake_title::takes_health_back(takes_it);
            set_health_to(g.one, 20.0);
            g.updates(12);
            assert_eq!(g.told(), 0, "nobody did it; the title gives health back: {takes_it}");
            assert_eq!((g.stands(), health(g.one)), (g.one, if takes_it { 200.0 } else { 20.0 }));
            // One the title does not mend is not left to die here: another stands for them.
            g.for_a_while(|g| g.stands() != g.one);
            assert_eq!((g.stands() != g.one, g.told()), (!takes_it, 0));
        }
        let mut g = Guest::new();
        g.updates(4);
        note_round(HERE, [HERE[0] + 20.0, HERE[1], HERE[2]], hook_monotonic_ms());
        set_health_to(g.one, 120.0);
        g.updates(4);
        assert_eq!((g.told(), health(g.one)), (1, 120.0), "a round of theirs");
    }

    /// This player's round leaves them next to nothing, which the title does not give back; they go down, bleed, and die of it
    /// seconds later. All of that is this player's doing: they are not made anew on their feet before who shot them.
    #[test]
    fn who_dies_later_of_what_this_player_did_is_theirs_too() {
        let mut g = Guest::new();
        fake_title::takes_health_back(false);
        note_round(HERE, [HERE[0] + 20.0, HERE[1], HERE[2]], hook_monotonic_ms());
        g.has_left(20.0);
        assert_eq!(g.told(), 1);
        std::thread::sleep(Duration::from_millis(700));
        g.has_left(15.0);
        assert_eq!((g.told(), g.stands()), (2, g.one), "they bleed");
        g.for_a_while(|g| g.stands() != g.one);
        assert_eq!(g.stands(), g.one, "nor are they made anew for being hurt that long");
        g.has_left(0.0);
        assert_eq!((g.told(), g.is_told_dead()), (3, true));
    }

    /// Run over, and down on the street again ten metres on, half a second later.
    #[test]
    fn who_is_run_over_and_comes_down_later_is_theirs_too() {
        let mut g = Guest::new();
        fake_title::takes_health_back(false);
        let at = fake_title::place(g.one);
        note_what_they_do(None, Some((g.one, [at[0] - 2.0, at[1], at[2]], [15.0, 0.0, 0.0])), hook_monotonic_ms());
        g.has_left(150.0);
        assert_eq!(g.told(), 1);
        fake_title::set_body(g.one, 6);
        fake_title::set_place(g.one, [at[0] + 14.0, at[1], at[2]]);
        std::thread::sleep(Duration::from_millis(500));
        g.has_left(40.0);
        assert_eq!(g.told(), 2);
        // What a fall under the street takes from them after that is not.
        fake_title::set_place(g.one, [at[0] + 14.0, at[1], at[2] - 9.0]);
        g.has_left(5.0);
        assert_eq!(g.told(), 2);
    }

    /// Hurt here, and the host has them lying as well: by its next word they would be put down again, over and over.
    #[test]
    fn who_lies_at_the_hosts_too_is_not_made_anew_for_being_hurt() {
        let mut g = Guest::new();
        fake_title::takes_health_back(false);
        let number = fake_title::number(g.one);
        who_lies().push(Fallen { net_id: 7, ped: g.one, number, word_ms: hook_monotonic_ms(), loose_ms: None, up_ms: None, dead: false });
        g.has_left(20.0);
        g.for_a_while(|g| g.stands() != g.one);
        assert_eq!((g.stands(), g.told()), (g.one, 0));
    }

    /// Somebody who sits in a car of the host's mission is hurt here by nobody's doing, dies of it, and is hit by this player.
    #[test]
    fn of_who_sits_in_a_missions_car_the_host_hears_no_more() {
        let g = Guest::new();
        let sits = || COOP_GUEST_SEATED_OCC_PEDS.lock().unwrap()[0].ped_ptr;
        let looks = || apply_guest_seated_mission_occupants(BASE, &g.t.table, None, 0, 0, 0, 1);
        *COOP_GUEST_SEATED_OCC_PEDS.lock().unwrap() = vec![GuestSeatedOccSlot {
            ped_net_id: 9,
            veh_net_id: 8,
            seat_idx: 0,
            model_hash: 14,
            ped_ptr: g.one,
            last_hp: 200.0,
            last_dead: false,
            last_weapon: 0,
            last_seen_tick: 1,
        }];
        set_health_to(g.one, 60.0);
        looks();
        assert_eq!((g.told(), health(g.one), sits()), (0, 200.0, g.one));
        note_round(HERE, [HERE[0] + 20.0, HERE[1], HERE[2]], hook_monotonic_ms());
        set_health_to(g.one, 60.0);
        looks();
        assert_eq!((g.told(), health(g.one)), (1, 60.0), "a round of theirs");
        // They die of it seconds later.
        *deeds() = Deeds::NONE;
        set_health_to(g.one, 0.0);
        looks();
        assert_eq!((g.told(), sits(), COOP_GUEST_SEATED_OCC_PEDS.lock().unwrap()[0].last_dead), (2, g.one, true));
        // Another dies by nobody's doing: whoever did it may be told of yet, so it takes as long as in any other car.
        let other = g.t.make(Kind::Ped, HERE);
        {
            let mut all = COOP_GUEST_SEATED_OCC_PEDS.lock().unwrap();
            (all[0].ped_ptr, all[0].last_hp, all[0].last_dead) = (other, 200.0, false);
        }
        set_health_to(other, 0.0);
        let began = Instant::now();
        while sits() == other && began.elapsed() < Duration::from_secs(5) {
            looks();
            std::thread::sleep(Duration::from_millis(20));
        }
        let took = began.elapsed().as_millis() as u64;
        assert_eq!((g.told(), sits()), (2, 0), "another is to sit there");
        assert!((DEAD_ALONE_MS..DEAD_ALONE_MS + 1_000).contains(&took), "{took}");
        COOP_GUEST_SEATED_OCC_PEDS.lock().unwrap().clear();
    }

    /// One of the host's people falls off a pier here, their body loose: they are made anew where the host has them, and not left
    /// to lie under it. One who fell at the host's as well, and one a step lower than there, are let be.
    #[test]
    fn who_falls_here_alone_does_not_stay_under_the_street() {
        let falls_to = |low: f32, lies: bool| {
            let mut g = Guest::new();
            let at = fake_title::place(g.one);
            fake_title::set_body(g.one, 6);
            fake_title::set_place(g.one, [at[0] + 15.0, at[1], at[2] - low]);
            if lies {
                let number = fake_title::number(g.one);
                who_lies().push(Fallen { net_id: 7, ped: g.one, number, word_ms: hook_monotonic_ms(), loose_ms: None, up_ms: None, dead: false });
            }
            g.for_a_while(|g| g.stands() != g.one);
            let lies_low = g.stands() == g.one && at[2] - fake_title::place(g.one)[2] > 1.0;
            (g.stands() != g.one, lies_low, g.told())
        };
        assert_eq!(falls_to(17.0, false), (true, false, 0));
        assert_eq!(falls_to(17.0, true), (false, true, 0), "the host has them lying");
        assert_eq!(falls_to(1.5, false), (false, true, 0));
    }
}
