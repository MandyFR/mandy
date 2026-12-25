// What a session with everything shared changes of this player's own game, and giving it back: included into `hook.rs`.
// Written for Leonida. Noted just before it changes ([`remember_own`]), given back when the session ends or the player
// turns « share everything » off ([`leonida_give_back`]): the stars, the radio, a stopped clock, snow, the effects and a
// scene of the host's. The time of day and the weather, which are the host's whether everything is shared or not, come back
// at its end, or when the host keeps theirs to themselves ([`own_world_again`]).

struct Taken {
    /// This player's own stars, and those they were given last.
    stars: Option<(u8, u8)>,
    radio: Option<u32>,
    clock_stopped: bool,
    snow: bool,
    scene: bool,
    /// How far this player's own time of day is ahead of the one shown, in minutes of a day.
    clock: Option<i32>,
    weather: Option<i32>,
}

static TAKEN: Mutex<Taken> = Mutex::new(Taken::NOTHING);

impl Taken {
    const NOTHING: Taken =
        Taken { stars: None, radio: None, clock_stopped: false, snow: false, scene: false, clock: None, weather: None };

    /// The time shown becomes the host's. This player's own goes on beside it as fast, whatever the host makes of theirs.
    fn note_clock(&mut self, shown: i32, given: i32) {
        self.clock = Some((self.clock.unwrap_or(0) + shown - given).rem_euclid(DAY));
    }

    /// The time to give back when `shown` is: none when it is their own already.
    fn own_clock(&self, shown: i32) -> Option<i32> {
        self.clock.filter(|ahead| *ahead != 0).map(|ahead| (shown + ahead).rem_euclid(DAY))
    }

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

/// The minutes of a day.
const DAY: i32 = 24 * 60;

/// The title's time of day in minutes.
fn time_of_day(base: u64, rvas: &RvaTable) -> Option<i32> {
    let at = base + (rvas.clock_datetime != 0).then_some(rvas.clock_datetime)?;
    let read = |off: u64| trainer::safe_read::<i32>((at + off) as usize);
    let (hour, minute) = (read(rvas.clock_hour)?, read(rvas.clock_minute)?);
    ((0..24).contains(&hour) && (0..60).contains(&minute)).then_some(hour * 60 + minute)
}

fn set_time_of_day(base: u64, rvas: &RvaTable, minutes: i32) {
    let (hour, minute) = (minutes.rem_euclid(DAY) / 60, minutes.rem_euclid(60));
    if rvas.fn_clock_set_time == 0 {
        let _ = trainer::direct_set_clock_time(base, rvas, hour, minute, 0);
        return;
    }
    // SAFETY: the title's own, as the engine calls it: hour, minute, second.
    let set: extern "system" fn(i32, i32, i32) =
        unsafe { std::mem::transmute((base + rvas.fn_clock_set_time) as usize) };
    set(hour, minute, 0);
}

/// The host's time of day, noting this player's own.
fn hold_coop_clock(base: u64, rvas: &RvaTable, hour: i32, minute: i32) {
    let given = hour.rem_euclid(24) * 60 + minute.rem_euclid(60);
    if let Some(shown) = time_of_day(base, rvas) {
        TAKEN.lock().unwrap_or_else(|e| e.into_inner()).note_clock(shown, given);
    }
    set_time_of_day(base, rvas, given);
}

/// The weather that comes, by the title's number of it.
fn weather_to_come(base: u64, rvas: &RvaTable) -> Option<i32> {
    let at = base + (rvas.weather_struct != 0).then_some(rvas.weather_struct + rvas.weather_next_type)?;
    trainer::safe_read::<i32>(at as usize).filter(|w| *w >= 0)
}

/// Another world was loaded (a save): its stars, time and weather are its own, and nothing of the one before is given
/// back to it.
fn forget_own_of_the_world_before() {
    let mut taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    let Taken { clock_stopped, snow, scene, .. } = *taken;
    *taken = Taken { clock_stopped, snow, scene, ..Taken::NOTHING };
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

/// The last the host said of the time and the weather while the title was loading.
struct SaidMeanwhile {
    clock: Option<(i32, i32)>,
    weather: Option<i32>,
    env: Option<crate::coop::WorldEnvSyncCmd>,
}

static SAID_MEANWHILE: Mutex<SaidMeanwhile> = Mutex::new(SaidMeanwhile::NOTHING);

impl SaidMeanwhile {
    const NOTHING: SaidMeanwhile = SaidMeanwhile { clock: None, weather: None, env: None };
}

/// The host's time and weather wait until the title has loaded. The world it makes has its own, noted as the host's take their
/// place; put on behind the loading screen, they did so before that world counted as another ([`note_a_world_loaded`]), whose
/// own were lost with those of the one before. The host says each of them once: the last word is kept.
fn hold_the_sky(base: u64, rvas: &RvaTable, actions: &mut crate::coop::CoopTickActions) {
    let mut said = SAID_MEANWHILE.lock().unwrap_or_else(|e| e.into_inner());
    said.clock = actions.sync_clock.take().or(said.clock);
    said.weather = actions.sync_weather.take().or(said.weather);
    said.env = actions.world_env_sync.take().or(said.env);
    if !is_world_transition_or_loading_live(base, rvas) {
        let now = std::mem::replace(&mut *said, SaidMeanwhile::NOTHING);
        (actions.sync_clock, actions.sync_weather, actions.world_env_sync) = (now.clock, now.weather, now.env);
    }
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

/// Gives this player's game back what the session changed of it. `over`: the session is, not only « share everything ».
fn leonida_give_back(base: u64, rvas: &RvaTable, over: bool) {
    if over {
        *SAID_MEANWHILE.lock().unwrap_or_else(|e| e.into_inner()) = SaidMeanwhile::NOTHING;
        forget_harm(base, rvas);
        forget_the_call();
        nothing_goes_through(base, rvas);
        nobody_waits_for_a_weapon();
        let_go_of_the_guests(base, rvas);
        let_go_of_their_clothes(base, rvas);
    }
    let taken = {
        let mut all = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
        // The character's own waits for the character, and the time of day for the title to have loaded
        // ([`give_back_to_character`]).
        let theirs = Taken { stars: all.stars, radio: all.radio, clock: all.clock, weather: all.weather, ..Taken::NOTHING };
        let waits = theirs.stars.is_some() || theirs.radio.is_some() || over && theirs.clock.is_some();
        CHARACTER_WAITS.store(waits, Ordering::Release);
        GIVES_CLOCK_BACK.store(over, Ordering::Release);
        std::mem::replace(&mut *all, theirs)
    };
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
    give_back_to_character(base, rvas);
}

/// The host's time and weather were everybody's, and this player's own are not back yet.
static WAS_WORLD: AtomicBool = AtomicBool::new(true);

/// At each update of a session: whether the host's time and weather are everybody's (`shared`). Once they are not, this
/// player's own are back; that was asked for once, and a title that was loading just then had the host's until the end.
fn step_own_world(base: u64, rvas: &RvaTable, shared: bool) {
    if shared {
        WAS_WORLD.store(true, Ordering::Release);
    } else if WAS_WORLD.load(Ordering::Acquire) && own_world_again(base, rvas) {
        WAS_WORLD.store(false, Ordering::Release);
    }
}

/// The time of day and the weather are this player's own again, the session going on. Not while the title loads: false.
fn own_world_again(base: u64, rvas: &RvaTable) -> bool {
    *SAID_MEANWHILE.lock().unwrap_or_else(|e| e.into_inner()) = SaidMeanwhile::NOTHING;
    if is_world_transition_or_loading_live(base, rvas) {
        return false;
    }
    release_coop_weather(base, rvas);
    let clock = TAKEN.lock().unwrap_or_else(|e| e.into_inner()).clock.take();
    let theirs = Taken { clock, ..Taken::NOTHING };
    if let Some(own) = time_of_day(base, rvas).and_then(|shown| theirs.own_clock(shown)) {
        set_time_of_day(base, rvas, own);
    }
    true
}

/// The character's own stars and radio are still to be given back: a session may end while the title loads, with no
/// character there. Lock-free.
static CHARACTER_WAITS: AtomicBool = AtomicBool::new(false);
/// With them the time of day, the session being over.
static GIVES_CLOCK_BACK: AtomicBool = AtomicBool::new(false);

fn give_back_to_character(base: u64, rvas: &RvaTable) {
    if !CHARACTER_WAITS.load(Ordering::Acquire) {
        return;
    }
    // (It may be a save that the title loads.)
    note_a_world_loaded(base, rvas);
    if is_world_transition_or_loading_live(base, rvas) {
        return;
    }
    let Some(ped) = read_local_ped(base, rvas) else { return };
    CHARACTER_WAITS.store(false, Ordering::Release);
    let theirs = {
        let mut all = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
        let clock = if GIVES_CLOCK_BACK.load(Ordering::Acquire) { all.clock.take() } else { None };
        Taken { stars: all.stars.take(), radio: all.radio.take(), clock, ..Taken::NOTHING }
    };
    if let Some(own) = time_of_day(base, rvas).and_then(|shown| theirs.own_clock(shown)) {
        set_time_of_day(base, rvas, own);
    }
    if let Some(own) = theirs.own_stars(read_live_wanted_level(base, rvas, ped).clamp(0, 6) as u8) {
        apply_set_wanted_level_6star(base, rvas, i32::from(own));
    }
    if let Some(station) = theirs.radio {
        let _ = apply_local_player_radio_station_hash(base, rvas, station);
    }
}

/// The engine failed in the middle of an update (a panic): nothing more of it runs, and what the session made of this game
/// goes all the same. One update's worth of it, each update until this says there is no more. A part that fails in its
/// turn is left out from then on, and the others go on.
pub fn leonida_clean_up() -> bool {
    let Some((base, rvas)) = leonida_attached() else { return false };
    IN_MAIN_TICK.with(|c| c.set(true));
    let _reentrancy_guard = MainTickReentrancyGuard;
    clean_up(base, &rvas, MAIN_TICKS_SEQ.fetch_add(1, Ordering::Relaxed) + 1)
}

/// The parts of [`clean_up`] that failed, one bit each; the last bit, whether it has begun.
static CLEANED: AtomicU8 = AtomicU8::new(0);
const CLEANING: u8 = 1 << 7;

fn clean_up(base: u64, rvas: &RvaTable, tick: u64) -> bool {
    let first = CLEANED.fetch_or(CLEANING, Ordering::AcqRel) & CLEANING == 0;
    if first {
        // Whatever the failed update held is taken as it is: the engine passes over a lock it finds like that.
        unpoison();
        crate::coop::leonida_unpoison();
    }
    let part = |bit: u8, work: &dyn Fn()| {
        let work_or_not = std::panic::AssertUnwindSafe(work);
        if CLEANED.load(Ordering::Acquire) & 1 << bit == 0 && std::panic::catch_unwind(work_or_not).is_err() {
            CLEANED.fetch_or(1 << bit, Ordering::AcqRel);
            tracing::error!("online: part {bit} of the cleaning failed too, and is left out");
        }
    };
    part(0, &crate::creation::begin_update);
    if first {
        part(1, &|| leonida_give_back(base, rvas, true));
    }
    part(1, &|| give_back_to_character(base, rvas));
    if first || crate::coop::has_pending_despawns() || HAS_COOP_SPAWNED_VEHS.load(Ordering::Acquire) {
        part(2, &|| step_after_session(base, rvas));
    }
    part(3, &|| step_share(base, rvas, tick));
    part(4, &|| step_settle(base, rvas, hook_monotonic_us()));
    part(5, &|| step_lent(base, rvas));
    if first {
        part(6, &|| {
            if crate::guard::left_black() {
                request_cam_fade_safe(base, rvas, 350, true, false);
            }
            crate::coop::leonida_over();
        });
    }
    let failed = CLEANED.load(Ordering::Acquire);
    let waits = [
        (0, crate::creation::busy()),
        (1, CHARACTER_WAITS.load(Ordering::Acquire)),
        (2, crate::coop::has_pending_despawns()),
        (3, share_waits()),
        (4, settle_waits()),
        (5, ANY_LENT.load(Ordering::Acquire)),
    ];
    waits.into_iter().any(|(bit, waits)| waits && failed & 1 << bit == 0)
}

/// Locks a failed update may have held, of what [`clean_up`] goes through.
fn unpoison() {
    macro_rules! locks {
        ($($lock:ident),* $(,)?) => { $($lock.clear_poison();)* };
    }
    locks!(
        ASKED, ASKED_AWAY, ASKINGS, BOARDING, BODY_SKEL_CACHED_KEY, CMD_QUEUE, COOP_ACTIVE_PEER_PROXIES, COOP_ADOPTED_VEHS, COOP_APPLIED_PED_BAGS,
        COOP_APPLIED_PED_BODY, COOP_APPLIED_VEH_BAGS, COOP_DEFERRED_GUNSHOTS, COOP_GUEST_ANIM_SCENE,
        COOP_GUEST_CLAIMED_WS_VEHS, COOP_GUEST_MISSION_BLIPS, COOP_GUEST_MISSION_OBJECTS,
        COOP_GUEST_OBJ_BLIP_RES, COOP_GUEST_OBJ_LAST_POS, COOP_GUEST_PINNED_INTERIOR_PROXIES,
        COOP_GUEST_POST_RETRY_SEAT, COOP_GUEST_SCRIPT_CAM_FALLBACK, COOP_GUEST_SEATED_OCC_PEDS,
        COOP_GUEST_SUPPRESSED_PARTNER_STATE, COOP_HOST_CLAIMED_WS_VEHS, COOP_HOST_FADE_TRACKER,
        COOP_HOST_FEED_SYNC, COOP_HOST_LAST_DOOR_STATES, COOP_HOST_LAST_WS_VEH_IDS, COOP_HOST_WS_PED_PREV_POS,
        COOP_LAST_LOCAL_VEH, COOP_LAST_PED_BAGS, COOP_LAST_PORTAL_POS, COOP_LOCAL_EXT_TIRE_CACHE,
        COOP_LOCAL_MELEE_STATE, COOP_LOCAL_MELEE_SWING_WINDOW, COOP_LOCAL_NATURAL_BOARD,
        COOP_LOCAL_PVP_FLAGS_BEFORE, COOP_LOCAL_SEAT_CACHE, COOP_LOCAL_STANCE_DEBOUNCE, COOP_PED_PINS,
        COOP_PEER_ACTION_STATE, COOP_PEER_APPLIED_RGB, COOP_PEER_BOARDING_SINCE, COOP_PEER_DEAD_STATE,
        COOP_PEER_DRIVEBY_TICK, COOP_PEER_FF_PROOF, COOP_PEER_JUMP_STATE, COOP_PEER_LAST_ADOPT_TICK,
        COOP_PEER_LAST_SEAT, COOP_PEER_LOCO_STATE, COOP_PEER_MELEE_CLEAR_TICK, COOP_PEER_METAPED_RETRIES,
        COOP_PEER_MOVING_AIM, COOP_PEER_PARKED_DOOR_MASK, COOP_PEER_PED_WAIT_SINCE, COOP_PEER_PORTAL_WARP_TICK,
        COOP_PEER_PREV_HP, COOP_PEER_RAGDOLL_KEEPALIVE, COOP_PEER_STANCE_RAG, COOP_PEER_VEH_DAMAGE,
        COOP_PEER_VEH_EXT_TIRES, COOP_PEER_VEH_FF_PROOF, COOP_PEER_VEH_FLAGS, COOP_PEER_VEH_WAIT_SINCE,
        COOP_PEER_WEP_GRANT_SENT, COOP_PEER_WEP_RETRY, COOP_PENDING_PED_APPEARANCE_RETRY,
        COOP_PENDING_SPOONER_PROPS, COOP_PREV_LOCAL_POS, COOP_PREV_STORY_META, COOP_PREV_VEH_YAW,
        COOP_RECENT_DEAD_CORPSES, COOP_REMOTE_DONOR_PINS, COOP_REMOTE_PLAYER_NATIVE_BLIPS,
        COOP_SEEN_EXPLOSION_PTRS, COOP_SPAWNED_VEHS, COOP_STORY_ENEMY_HP, COOP_VEH_BAG_ATTEMPTS,
        COOP_VEH_FAILED_PEERS, COOP_VEH_INFLIGHT_MAP, COOP_VEH_LAST_SNAP_TICK, COOP_VEH_PINS, COOP_VEH_VIS_INIT,
        COOP_WORLD_SYNC_ENTS, COOP_WS_DEFERRED_PIN_RELEASES, COOP_WS_DRIVER_HP, COOP_WS_DRIVER_PEDS,
        COOP_WS_HOSTILE_UNLOCKED, COOP_WS_HOST_NET_MAP, COOP_WS_JITTER_SLOTS, COOP_WS_NPC_LOCO_STATE,
        COPIES_TO_PAINT, DEAD_ALONE, GOT_OUT, RIDES, COOP_WS_PENDING_NPC_STATES, COOP_WS_SEATING, COOP_WS_VEH_SCAN_SCRATCH, COOP_WS_VEH_SIREN_STATE,
        CUSTOM_BODY_MORPHS, DECK_PAST, DECK_RIDERS, FRESH_CARS, FP_HEAD_ONLY_CACHED_KEY, GETTING_IN, GROUND, HEAD_GUARD_CACHED_KEY,
        HEIGHT_WATCH, HELD_UP, LEFT, LENT, MADE_HERE, OBJECTS, OBJECT_SAID, OUT_OF_SIGHT, OWN_BLASTS, OWN_PEOPLE, PENDING_NPC_EQUIPS, PENDING_WP_SETTLE,
        PROTAG_BODY_PROFILES, REFUSED_HOOKS, SCALE_EVER_OVERRIDDEN_HASHES, SEEN, LOOSE, SET_MISSION_FLAG_HOOK_STATE,
        SHIELDS, SHOTS_WAITING, SITTING, THEIRS, THROUGH, WORDS, SKIN_MTX_HOOK_STATE, SKY_TC_HOOK_STATE, SNOW_CACHED_GPU_BUFS, SNOW_ORIG_STATE,
        STORY_MISSION_LIFECYCLE_TRACKER, STORY_PARTNER_BRIDGE, TAKEN, TIMED_RAND_SCHEDULER,
        VANILLA_PROTAG_SCALE_BY_HASH
    );
}

#[cfg(test)]
mod leonida_give_back_tests {
    use super::fake_title::{BASE, Did, Kind, proofs, title};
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

    /// The host's time and weather for a while, and then this player's own, which went on meanwhile: whatever the host did
    /// to theirs, and whether the session ended well or the engine failed.
    #[test]
    fn a_player_gets_their_own_time_and_weather_back() {
        for failed in [false, true] {
            let t = title();
            t.player([100.0, 100.0, 20.0]);
            t.clock(23, 50);
            t.weather(3);
            hold_coop_clock(BASE, &t.table, 8, 0);
            hold_coop_weather(BASE, &t.table, 5, 0.0);
            assert_eq!((t.time(), t.weather_now()), ((8, 0), 5));
            // Twenty minutes later; the host makes it night; a quarter of an hour more.
            t.clock(8, 20);
            hold_coop_clock(BASE, &t.table, 22, 0);
            hold_coop_weather(BASE, &t.table, 1, 0.0);
            t.clock(22, 15);
            if failed {
                CLEANED.store(0, Ordering::SeqCst);
                clean_up(BASE, &t.table, 1);
                CLEANED.store(0, Ordering::SeqCst);
            } else {
                // (« Share everything » turned off is not the end.)
                leonida_give_back(BASE, &t.table, false);
                assert_eq!((t.time(), t.weather_now()), ((22, 15), 1));
                leonida_give_back(BASE, &t.table, true);
                step_after_session(BASE, &t.table);
            }
            assert_eq!((t.time(), t.weather_now()), ((0, 25), 3), "failed: {failed}");
            give_back_to_character(BASE, &t.table);
            assert_eq!(t.time(), (0, 25), "once");
        }
    }

    /// In a process of its own ([`the_session_before_is_given_back_whatever_comes_after`]): the engine has the tests' title there.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_the_session_before_is_given_back_whatever_comes_after() {
        let t = title();
        let me = t.player([100.0, 100.0, 20.0]);
        let host = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = host.local_addr().unwrap().to_string();
        leonida_attach(BASE, t.table.clone());
        // They leave and join again before an update of the title's comes by, or what they join next does not come about.
        for joins in [true, false] {
            t.clock(23, 50);
            t.weather(3);
            crate::coop::leonida_begin(None, false);
            crate::coop::join_lobby(&at, "Me").expect("join");
            leonida_tick();
            assert!(!crate::coop::leonida_end_waits(), "it goes on");
            hold_coop_clock(BASE, &t.table, 8, 0);
            hold_coop_weather(BASE, &t.table, 5, 0.0);
            crate::coop::leave_lobby_and_queue_despawns();
            assert!(crate::coop::leonida_end_waits() && leonida_needs_tick());
            crate::coop::leonida_begin(None, false);
            if joins {
                crate::coop::join_lobby(&at, "Me").expect("join");
            }
            assert_eq!((t.time(), t.weather_now()), ((8, 0), 5));
            assert!(crate::coop::leonida_end_waits() && leonida_needs_tick(), "joins again: {joins}");
            leonida_tick();
            assert_eq!((t.time(), t.weather_now()), ((23, 50), 3), "joins again: {joins}");
            assert!(!crate::coop::leonida_end_waits() && t.live(me));
            // Once: what the next one changes is its own.
            hold_coop_clock(BASE, &t.table, 12, 0);
            leonida_tick();
            assert_eq!(t.time(), (12, 0));
            crate::coop::leave_lobby_and_queue_despawns();
            for _ in 0..3 {
                leonida_tick();
            }
            assert_eq!(t.time(), if joins { (23, 50) } else { (12, 0) });
            let _ = std::mem::replace(&mut *TAKEN.lock().unwrap(), Taken::NOTHING);
        }
        // Of one that made nothing and is over there is that to give back alone: the update is asked for it.
        t.clock(23, 50);
        crate::coop::leonida_begin(None, false);
        crate::coop::join_lobby(&at, "Me").expect("join");
        leonida_tick();
        hold_coop_clock(BASE, &t.table, 8, 0);
        let _ = crate::coop::leave_lobby();
        assert!(leonida_needs_tick());
        leonida_tick();
        assert_eq!(t.time(), (23, 50));
    }

    #[test]
    fn the_session_before_is_given_back_whatever_comes_after() {
        alone_in_a_process("hook::leonida_give_back_tests::alone_the_session_before_is_given_back_whatever_comes_after");
    }

    /// Runs one ignored test in a process of its own, where it may give the engine the tests' title.
    pub(super) fn alone_in_a_process(test: &str) {
        let mut run = std::process::Command::new(std::env::current_exe().expect("this test"));
        let run = run.args(["--exact", "--ignored", test]).output().expect("run");
        let (said, why) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    /// The host keeps their time and weather to themselves from now on, and shares them again later.
    #[test]
    fn a_player_has_their_own_time_again_when_the_host_keeps_theirs() {
        let t = title();
        t.player([100.0, 100.0, 20.0]);
        t.clock(23, 50);
        t.weather(3);
        hold_coop_clock(BASE, &t.table, 8, 0);
        hold_coop_weather(BASE, &t.table, 5, 0.0);
        t.clock(8, 20);
        own_world_again(BASE, &t.table);
        assert_eq!((t.time(), t.weather_now()), ((0, 10), 3));
        own_world_again(BASE, &t.table);
        assert_eq!((t.time(), t.weather_now()), ((0, 10), 3), "once");
        hold_coop_clock(BASE, &t.table, 9, 0);
        hold_coop_weather(BASE, &t.table, 5, 0.0);
        leonida_give_back(BASE, &t.table, true);
        step_after_session(BASE, &t.table);
        assert_eq!((t.time(), t.weather_now()), ((0, 10), 3), "at the end as well");
    }

    /// They load a save in the host's world: its time and weather are given back at the end, though the host said theirs while
    /// it was loading, with the character there already.
    #[test]
    fn a_save_loaded_in_the_hosts_world_has_its_own_time_at_the_end() {
        let t = title();
        t.player([100.0, 100.0, 20.0]);
        *WORLD_SEEN.lock().unwrap() = (0, false);
        // (The host's word at an update, taken as the engine does.)
        let update = |clock: Option<(i32, i32)>, weather: Option<i32>| {
            note_a_world_loaded(BASE, &t.table);
            let mut a = crate::coop::CoopTickActions { sync_clock: clock, sync_weather: weather, ..Default::default() };
            hold_the_sky(BASE, &t.table, &mut a);
            a.sync_clock.into_iter().for_each(|(h, m)| hold_coop_clock(BASE, &t.table, h, m));
            a.sync_weather.into_iter().for_each(|w| hold_coop_weather(BASE, &t.table, w, 0.0));
        };
        t.clock(23, 50);
        update(Some((8, 0)), Some(5));
        assert_eq!((t.time(), t.weather_now()), ((8, 0), 5));
        t.loads(true);
        update(None, None);
        t.player([300.0, 100.0, 20.0]);
        t.clock(6, 30);
        update(Some((8, 1)), None);
        update(Some((8, 2)), Some(1));
        t.loads(false);
        update(None, None);
        assert_eq!((t.time(), t.weather_now()), ((8, 2), 1), "the last word is not lost");
        t.clock(8, 12);
        leonida_give_back(BASE, &t.table, true);
        assert_eq!(t.time(), (6, 40), "the save's, ten minutes later");
        release_coop_weather(BASE, &t.table);
        PENDING_COOP_SESSION_RESET_CLEANUP.store(false, Ordering::SeqCst);
    }

    /// The host keeps their time and weather to themselves while this player's title is loading.
    #[test]
    fn a_player_whose_title_loads_has_their_own_time_after_it() {
        let t = title();
        t.player([100.0, 100.0, 20.0]);
        WAS_WORLD.store(true, Ordering::SeqCst);
        (t.clock(23, 50), t.weather(3));
        hold_coop_clock(BASE, &t.table, 8, 0);
        hold_coop_weather(BASE, &t.table, 5, 0.0);
        let update = |shared| step_own_world(BASE, &t.table, shared);
        t.loads(true);
        (0..3).for_each(|_| update(false));
        assert_eq!((t.time(), t.weather_now()), ((8, 0), 5));
        t.loads(false);
        update(false);
        assert_eq!((t.time(), t.weather_now()), ((23, 50), 3));
        t.clock(12, 0);
        update(false);
        assert_eq!(t.time(), (12, 0), "once");
        update(true);
        hold_coop_clock(BASE, &t.table, 8, 0);
        update(false);
        assert_eq!(t.time(), (12, 0));
        WAS_WORLD.store(true, Ordering::SeqCst);
    }

    /// Left while a save loads: the time and the stars in it are its own.
    #[test]
    fn a_save_loaded_since_keeps_what_is_its_own() {
        let t = title();
        t.player([100.0, 100.0, 20.0]);
        *WORLD_SEEN.lock().unwrap() = (0, false);
        note_a_world_loaded(BASE, &t.table);
        t.clock(12, 0);
        hold_coop_clock(BASE, &t.table, 20, 0);
        TAKEN.lock().unwrap().stars = Some((3, 0));
        t.loads(true);
        note_a_world_loaded(BASE, &t.table);
        leonida_give_back(BASE, &t.table, true);
        t.player([300.0, 100.0, 20.0]);
        t.clock(6, 30);
        t.loads(false);
        t.did();
        give_back_to_character(BASE, &t.table);
        assert_eq!((t.time(), t.did()), ((6, 30), vec![]));
        PENDING_COOP_SESSION_RESET_CLEANUP.store(false, Ordering::SeqCst);
    }

    /// Left while the title loads: there is no character to give anything back to yet.
    #[test]
    fn what_is_the_characters_own_waits_for_the_character() {
        let t = title();
        t.stars(3);
        *TAKEN.lock().unwrap() = Taken { stars: Some((1, 3)), radio: Some(77), ..Taken::NOTHING };
        leonida_give_back(BASE, &t.table, true);
        assert!(leonida_needs_tick(), "asked again until they are there");
        give_back_to_character(BASE, &t.table);
        t.player([100.0, 100.0, 20.0]);
        assert_eq!(t.did(), []);
        give_back_to_character(BASE, &t.table);
        assert_eq!(t.did(), [Did::Stars(1), Did::Radio(77)]);
        give_back_to_character(BASE, &t.table);
        assert!(t.did().is_empty() && !CHARACTER_WAITS.load(Ordering::SeqCst), "once");
    }

    /// An update that fails with a friend's things here, moon gravity and slow motion: all of it goes, though the failed
    /// update held what the engine keeps them in.
    #[test]
    fn after_the_engine_failed_nothing_of_the_session_stays() {
        let t = title();
        let host = [100.0, 100.0, 20.0];
        let me = t.player(host);
        let [friend, car, own] = [Kind::Ped, Kind::Vehicle, Kind::Vehicle].map(|k| t.make(k, host));
        [friend, car].into_iter().for_each(|e| note_made(&t.table, e));
        crate::coop::queue_pending_despawns(vec![friend, car, own]);
        for (id, lasts_ms) in [(10, 60_000), (12, 60_000)] {
            TIMED_RAND_SCHEDULER.lock().unwrap().register_guest_chaos_temp_effect(id, lasts_ms, 1);
        }
        TIMED_RAND_WAS_ACTIVE.store(true, Ordering::SeqCst);
        t.stars(3);
        *TAKEN.lock().unwrap() = Taken { stars: Some((0, 3)), ..Taken::NOTHING };
        apply_teleport_safe_ex(BASE, &t.table, [900.0, 100.0, 30.0], false, true);
        crate::creation::poll(crate::creation::Order {
            key: 9,
            model: 1,
            place: host,
            heading: 0.0,
            rank: crate::creation::Rank::Passerby,
        });
        assert!(crate::creation::queued(), "the F4 menu waits its turn behind this");
        let failed = std::panic::catch_unwind(|| {
            let _held = (TIMED_RAND_SCHEDULER.lock(), COOP_WORLD_SYNC_ENTS.lock(), COOP_VEH_PINS.lock());
            std::panic::resume_unwind(Box::new("the engine failed"));
        });
        assert!(failed.is_err() && COOP_VEH_PINS.lock().is_err());
        t.did();
        CLEANED.store(0, Ordering::SeqCst);
        let from = Instant::now();
        let mut updates = 0;
        while clean_up(BASE, &t.table, updates) {
            updates += 1;
            assert!(from.elapsed() < Duration::from_secs(12), "it ends");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(CLEANED.load(Ordering::SeqCst), CLEANING, "no part failed");
        let did = t.did();
        for one in [Did::Deleted(friend), Did::Deleted(car), Did::Gravity(1.0), Did::Speed(1.0), Did::Stars(0), Did::Freed(me)] {
            assert!(did.contains(&one), "{one:?} in {did:?}");
        }
        assert!(t.live(own) && proofs(me) == 0 && !crate::creation::queued());
        assert!(COOP_VEH_PINS.lock().is_ok() && COOP_WORLD_SYNC_ENTS.lock().is_ok());
        CLEANED.store(0, Ordering::SeqCst);
    }
}
