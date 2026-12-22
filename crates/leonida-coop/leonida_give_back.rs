// What a session with everything shared changes of this player's own game, and giving it back: included into `hook.rs`.
// Written for Leonida. Noted just before it changes ([`remember_own`]), given back when the session ends or the player
// turns « share everything » off ([`leonida_give_back`]): the stars, the radio, a stopped clock, snow, the effects and a
// scene of the host's.

struct Taken {
    /// This player's own stars, and those they were given last.
    stars: Option<(u8, u8)>,
    radio: Option<u32>,
    clock_stopped: bool,
    snow: bool,
    scene: bool,
}

static TAKEN: Mutex<Taken> = Mutex::new(Taken::NOTHING);

impl Taken {
    const NOTHING: Taken = Taken { stars: None, radio: None, clock_stopped: false, snow: false, scene: false };

    /// `given` stars, to a player who has `now`: their own are those they had, unless they changed them since.
    fn note_stars(&mut self, now: u8, given: u8) {
        if now != given {
            let own = self.stars.filter(|s| s.1 == now).map_or(now, |s| s.0);
            self.stars = Some((own, given));
        }
    }

    /// The stars to give back to a player who has `now`: none when they are no longer those given.
    fn own_stars(&self, now: u8) -> Option<u8> {
        self.stars.filter(|s| s.1 == now && s.0 != now).map(|s| s.0)
    }
}

/// The host took this player next to them; told once, with the host's name.
static SUMMONED_BY: Mutex<Option<String>> = Mutex::new(None);

pub fn leonida_summoned_by() -> Option<String> {
    SUMMONED_BY.try_lock().ok().and_then(|mut by| by.take())
}

/// This player's stars, as the engine last read them.
pub(crate) fn leonida_stars() -> u8 {
    CACHED_COOP_WANTED.load(Ordering::Relaxed)
}

/// Notes what this step's `actions` are about to change.
fn remember_own(base: u64, rvas: &RvaTable, actions: &crate::coop::CoopTickActions) {
    if let Some((by, _)) = &actions.summon_pos {
        *SUMMONED_BY.lock().unwrap_or_else(|e| e.into_inner()) = Some(by.clone());
    }
    let mut taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(given) = actions.sync_wanted_level {
        taken.note_stars(leonida_stars(), given);
    }
    if actions.synced_radio_station.is_some() && taken.radio.is_none() {
        taken.radio = Some(read_local_player_radio_station_hash(base, rvas));
    }
    if let Some(env) = actions.world_env_sync {
        taken.clock_stopped |= env.clock_paused;
        taken.snow |= env.snow_active;
    }
    taken.scene |= matches!(actions.cutscene_cmd, Some(crate::coop::CoopCutsceneCmd::Start { .. }));
}

/// Gives this player's game back what the session changed of it.
fn leonida_give_back(base: u64, rvas: &RvaTable) {
    let taken = std::mem::replace(&mut *TAKEN.lock().unwrap_or_else(|e| e.into_inner()), Taken::NOTHING);
    if TIMED_RAND_WAS_ACTIVE.load(Ordering::Relaxed) {
        revert_all_guest_chaos_temp_effects(base, rvas);
    }
    if taken.clock_stopped {
        let _ = trainer::direct_set_clock_paused(base, rvas, false);
    }
    if taken.snow && SNOW_COVERAGE_ACTIVE.load(Ordering::Relaxed) {
        apply_snow_coverage(base, rvas, 0.0);
    }
    if taken.scene {
        step_guest_coop_cutscene_cmd(base, rvas, Some(crate::coop::CoopCutsceneCmd::Stop { scene_hash: 0 }));
        // (That is for a session that goes on: nobody is to be put beside a host who is gone.)
        COOP_GUEST_PENDING_POST_CUTSCENE_RESYNC.store(false, Ordering::Release);
    }
    let Some(ped) = read_local_ped(base, rvas) else { return };
    if let Some(own) = taken.own_stars(read_live_wanted_level(base, rvas, ped).clamp(0, 6) as u8) {
        apply_set_wanted_level_6star(base, rvas, i32::from(own));
    }
    if let Some(station) = taken.radio {
        let _ = apply_local_player_radio_station_hash(base, rvas, station);
    }
}

#[cfg(test)]
mod leonida_give_back_tests {
    use super::*;

    #[test]
    fn a_player_gets_their_own_stars_back_and_keeps_those_they_earned() {
        let mut t = Taken::NOTHING;
        assert_eq!(t.own_stars(0), None, "nothing was given");
        t.note_stars(0, 3);
        t.note_stars(3, 3);
        t.note_stars(3, 4);
        assert_eq!(t.own_stars(4), Some(0));
        assert_eq!(t.own_stars(5), None, "one more was their own doing");
        t.note_stars(5, 4);
        assert_eq!(t.own_stars(4), Some(5));
        // They lost them all, and are given two.
        t.note_stars(0, 2);
        assert_eq!(t.own_stars(2), Some(0));
    }
}
