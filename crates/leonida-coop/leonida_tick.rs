// Leonida's part of the co-op engine's game-thread side: included into `hook.rs` so it can reach
// that module's private queues. Written for Leonida; it does what Menyoo DX12's
// `menyoo_main_tick_trampoline` does for co-op and nothing else (no trainer loops), and Leonida
// calls it from its own script-thread tick instead of patching the title's main-tick call.

/// Hands the co-op engine the title's image base and address table, once. Afterwards the engine
/// treats the main thread as attached: its commands queue and [`leonida_tick`] runs them.
pub fn leonida_attach(base: u64, rvas: RvaTable) {
    let mut guard = HOOK_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_some() {
        return;
    }
    *guard = Some(ActiveHook {
        callsite: 0,
        orig_rel32: 0,
        stub_mem: std::ptr::null_mut(),
        base,
        rvas: Arc::new(rvas),
    });
    crate::guard::set(true);
    HOOK_INSTALLED.store(true, Ordering::Release);
}

/// Whether [`leonida_tick`] has something to do: a session, one just left whose characters are
/// still to go, a character still to be made or taken away, or a queued command.
pub fn leonida_needs_tick() -> bool {
    HAS_QUEUED_CMDS.load(Ordering::Acquire)
        || crate::coop::is_active()
        || crate::coop::leonida_end_waits()
        || crate::coop::has_pending_despawns()
        || crate::creation::busy()
        || HAS_COOP_SPAWNED_VEHS.load(Ordering::Acquire)
        || share_waits()
        || settle_waits()
        || ANY_LENT.load(Ordering::Acquire)
        || CHARACTER_WAITS.load(Ordering::Acquire)
        || ANY_WAITS.load(Ordering::Acquire)
        || SHOWN_LATER.load(Ordering::Acquire)
        || ANY_DONE_LATER.load(Ordering::Acquire)
}

/// Whether the player said `value` for the switch `name`, once for the run.
fn switched(name: &str, value: &str) -> bool {
    let is = std::env::var(name).is_ok_and(|v| v.trim() == value);
    if is {
        tracing::info!("online: {name}={value}");
    }
    is
}

/// The next character the session's queue has the title make, for the application's drain (one per
/// update, the players' before the passers-by: `crate::creation`). The application makes it with the
/// title's own asynchronous creation and tells the queue how it went (`crate::creation::asked`,
/// `made`, `ended`, `requeue`, `refuse`). While it does not look, the engine makes them itself at the
/// end of its step.
pub fn leonida_creation_next() -> Option<crate::creation::Order> {
    let (base, rvas) = leonida_attached()?;
    look_for_room_for_people(base, &rvas);
    crate::creation::next_async(|order| coop_order_model_ready(base, &rvas, order))
}

/// The engine's own creation of the next character, where the application does not drain the queue.
fn step_direct_creation(base: u64, rvas: &RvaTable) {
    look_for_room_for_people(base, rvas);
    let Some(order) = crate::creation::next_direct(|order| coop_order_model_ready(base, rvas, order)) else {
        return;
    };
    note_made_at_once("the application asks the title for none");
    match create_coop_ped_direct(base, rvas, &order) {
        0 => crate::creation::refuse(order.key),
        ped => {
            note_made(rvas, ped);
            crate::creation::made_direct(order.key, ped);
        }
    }
}

#[cfg(test)]
mod leonida_direct_creation_tests {
    use super::fake_title::{self, BASE, Did, title};
    use super::*;
    use crate::creation::{Order, Poll, Rank};

    /// The engine's own creation of a character, where the application does not drain the queue: it is whole when the
    /// title goes on, with its looks and in the world, and nothing is done to it twice once the engine takes it.
    #[test]
    fn a_character_is_whole_before_the_title_goes_on() {
        let mut t = title();
        t.makes_characters();
        crate::creation::clear();
        let me = t.player([0.0; 3]);
        let order = Order { key: 0x5151, model: 0xBEEF, place: [5.0, 0.0, 1.05], heading: 0.0, rank: Rank::Player };
        assert_eq!(crate::creation::poll(order), Poll::Pending);
        let mut made = Vec::new();
        for _ in 0..4 {
            crate::creation::begin_update();
            step_direct_creation(BASE, &t.table);
            // (The title's own update comes here.)
            made.extend(t.did());
        }
        let [Did::Looks(ped), Did::Joins(joined)] = made[..] else { panic!("made in one go, once: {made:?}") };
        assert_eq!(ped, joined);
        // The engine takes it: it is the one, and is not put into the world again.
        let got = spawn_coop_peer_ped(BASE, &t.table, me, order.key, order.model, [5.0, 0.0, 1.0], 0.0, 9);
        assert_eq!(got, ped);
        let again: Vec<_> = t.did().into_iter().filter(|did| matches!(did, Did::Looks(_) | Did::Joins(_))).collect();
        assert!(again.is_empty(), "{again:?}");
        crate::creation::clear();
    }

    /// Has the title make the character of `key`, which nobody takes yet.
    fn made(t: &fake_title::Title, key: u64) -> u64 {
        let order = Order { key, model: 0xBEEF, place: [5.0, 0.0, 1.05], heading: 0.0, rank: Rank::Player };
        assert_eq!(crate::creation::poll(order), Poll::Pending);
        let mut did = Vec::new();
        for _ in 0..4 {
            crate::creation::begin_update();
            step_direct_creation(BASE, &t.table);
            did.extend(t.did());
        }
        let Some(Did::Joins(ped)) = did.pop() else { panic!("{did:?}") };
        ped
    }

    fn takes(t: &fake_title::Title, me: u64, key: u64) -> u64 {
        spawn_coop_peer_ped(BASE, &t.table, me, key, 0xBEEF, [5.0, 0.0, 1.0], 0.0, 9)
    }

    /// One that was made is taken an update later at the soonest: the title may be at it still, and it is kept until then.
    #[test]
    fn who_was_made_is_taken_once_they_are_all_there() {
        let mut t = title();
        t.makes_characters();
        crate::creation::clear();
        let me = t.player([0.0; 3]);
        let friend = made(&t, 0x5151);
        fake_title::has_state(friend, 0, 12);
        assert_eq!(takes(&t, me, 0x5151), 0);
        fake_title::has_state(friend, 12, 12);
        assert_eq!(takes(&t, me, 0x5151), friend);
        crate::creation::clear();
    }

    /// Or it went meanwhile, and a passer-by of this game's own has its address.
    #[test]
    fn nobody_is_taken_who_stands_in_the_place_of_who_was_made() {
        let mut t = title();
        t.makes_characters();
        crate::creation::clear();
        let me = t.player([0.0; 3]);
        let gone = made(&t, 0x5252);
        fake_title::renumber(gone);
        assert_eq!(takes(&t, me, 0x5252), 0);
        assert!(t.live(gone) && !t.did().contains(&Did::Deleted(gone)), "the passer-by is let be");
        assert!(crate::creation::queued(), "and another is made");
        crate::creation::clear();
    }
}

/// The base and table [`leonida_attach`] was given.
pub fn leonida_attached() -> Option<(u64, Arc<RvaTable>)> {
    HOOK_STATE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|h| (h.base, Arc::clone(&h.rvas))))
}

/// One game-thread step of the co-op engine: runs the queued co-op commands, then the session's
/// per-frame work (other players' characters and vehicles, the world, missions). Cheap when no
/// session is on and nothing is queued.
pub fn leonida_tick() {
    IN_MAIN_TICK.with(|c| c.set(true));
    let _reentrancy_guard = MainTickReentrancyGuard;
    let tick = MAIN_TICKS_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    crate::creation::begin_update();
    trainer::note_safe_mem_tick(tick);
    if tick % 1800 == 0 {
        trainer::bump_safe_mem_epoch();
    }
    let has_coop = crate::coop::is_active()
        // Nothing may be left of a session but what it changed.
        || crate::coop::leonida_end_waits()
        || crate::coop::has_pending_despawns()
        || crate::coop::has_pending_auto_join()
        || crate::creation::busy()
        // One asked of the title before the session ended.
        || HAS_COOP_SPAWNED_VEHS.load(Ordering::Acquire)
        // What is to go and waits for the title (`leonida_way_out.rs`).
        || ANY_WAITS.load(Ordering::Acquire)
        // What is still out of sight after it (`leonida_rails.rs`).
        || SHOWN_LATER.load(Ordering::Acquire)
        // What was asked for a thing that was still being made (`leonida_whole.rs`).
        || ANY_DONE_LATER.load(Ordering::Acquire);
    let shares = share_waits();

    let mut batch: Vec<MainThreadCmd> = Vec::new();
    if HAS_QUEUED_CMDS.load(Ordering::Acquire)
        && let Ok(mut q) = CMD_QUEUE.try_lock()
    {
        while let Some(c) = q.pop_front() {
            if crate::guard::refuses(&c) {
                tracing::warn!("online: a command from outside refused");
                continue;
            }
            batch.retain(|prev| !cmd_is_same_coalesce_slot(prev, &c));
            batch.push(c);
        }
        HAS_QUEUED_CMDS.store(!q.is_empty(), Ordering::Release);
    }
    let given_back = !settle_waits() && !ANY_LENT.load(Ordering::Acquire) && !CHARACTER_WAITS.load(Ordering::Acquire);
    if batch.is_empty() && !has_coop && !shares && given_back {
        MAIN_TICKS.store(tick, Ordering::Release);
        return;
    }
    let Some((base, rvas)) = HOOK_STATE
        .try_lock()
        .ok()
        .and_then(|g| g.as_ref().map(|h| (h.base, Arc::clone(&h.rvas))))
    else {
        MAIN_TICKS.store(tick, Ordering::Release);
        return;
    };
    let began = a_step_begins();
    // Another session was begun before the end of the one before was seen to: first that, while there is nothing of the new one.
    if let Some(black) = crate::coop::leonida_end_owed() {
        now_in("online: what the session before left");
        leonida_give_back(base, &rvas, true);
        step_after_session(base, &rvas);
        if black {
            request_cam_fade_safe(base, &rvas, 350, true, false);
        }
    }
    now_in("online: what was asked");
    step_settle(base, &rvas, hook_monotonic_us());
    let was_in_story = crate::guard::story();
    if crate::coop::leonida_session_step() {
        leonida_forget_story(base, &rvas);
    }
    if RACE_ASKED.swap(false, Ordering::AcqRel) {
        let said = leonida_start_race(base, &rvas);
        *RACE_SAID.lock().unwrap_or_else(|e| e.into_inner()) = Some(said);
    }
    for cmd in batch {
        run_cmd_on_main_thread(base, &rvas, cmd);
        CMDS_EXECUTED.fetch_add(1, Ordering::Relaxed);
    }
    if has_coop {
        note_a_world_loaded(base, &rvas);
        ensure_update_entity_now_hook(base, &rvas);
        ensure_who_takes_hooks(base, &rvas);
        count_who_took(hook_monotonic_ms());
        note_the_group(base, &rvas);
        step_updates_left_out(tick);
        step_stops(base, &rvas, tick);
        take_who_waited(base, &rvas);
        show_who_is_left(base, &rvas);
        do_what_waited(base, &rvas);
        now_in("online: this player");
        cost_from(Part::Player);
        step_coop_main_tick(base, &rvas, tick);
        cost_from(Part::Rest);
        now_in("online: a character to make");
        {
            let _part = cost_of(Part::Makes);
            step_direct_creation(base, &rvas);
            step_outfits(base, &rvas);
        }
        step_in_hand(base, &rvas);
        say_what_became_of_the_player(base, &rvas);
        note_the_story(base, &rvas, tick);
        step_census(base, &rvas);
        try_parked(base, &rvas);
    }
    now_in("online: what the players made appear");
    cost_from(Part::Things);
    if has_coop || shares {
        step_share(base, &rvas, tick);
    }
    step_fresh(base, &rvas);
    if has_coop {
        step_together(base, &rvas, tick);
    }
    now_in("online: what is given back");
    step_lent(base, &rvas);
    give_back_to_character(base, &rvas);
    cost_from(Part::Rest);
    // « Share everything » was turned off: what came of it goes at once.
    let all = crate::guard::everything();
    if WAS_ALL.swap(all, Ordering::AcqRel) && !all {
        leonida_give_back(base, &rvas, false);
    }
    // The host keeps their time and weather to themselves from now on: this player's own are back.
    step_own_world(base, &rvas, crate::coop::effective_sync_world());
    // The engine's own step took the session away: nothing of its mode is left either.
    if crate::coop::leonida_just_ended() {
        leonida_give_back(base, &rvas, true);
        if was_in_story && crate::guard::left_black() {
            request_cam_fade_safe(base, &rvas, 350, true, false);
        }
        crate::coop::leonida_over();
    }
    if has_coop {
        step_costs(&began);
    }
    now_in("the runtime's work, after the session's");
    MAIN_TICKS.store(tick, Ordering::Release);
}

/// Where this player's story stands, for the others' word on theirs (`leonida_story_at_net.rs`): the number the title
/// names its saves by (`+0x289e1e0`, which reads one of its statistics and changes nothing). `LEONIDA_ONLINE_STORY_AT=0`:
/// it is not looked at, and so neither said nor compared.
fn note_the_story(base: u64, rvas: &RvaTable, tick: u64) {
    static OFF: OnceLock<bool> = OnceLock::new();
    const EVERY: u64 = 128;
    if !tick.is_multiple_of(EVERY)
        || rvas.fn_get_active_mission_hash == 0
        || *OFF.get_or_init(|| switched("LEONIDA_ONLINE_STORY_AT", "0"))
    {
        return;
    }
    // SAFETY: the title's own function of this build, no arguments, on the title's thread, as the engine calls it.
    let mission = unsafe {
        std::mem::transmute::<usize, extern "system" fn() -> u32>((base + rvas.fn_get_active_mission_hash) as usize)
    }();
    crate::coop::leonida_story_is_at(mission);
}

/// Everything was shared at the last step.
static WAS_ALL: AtomicBool = AtomicBool::new(true);
/// The host's story ended and the session goes on: its marks and things go now.
fn leonida_forget_story(base: u64, rvas: &RvaTable) {
    let ped = read_local_ped(base, rvas).unwrap_or(0);
    clear_guest_mission_blips(base, rvas);
    clear_guest_mission_feeds(base, rvas, false);
    clear_guest_interior_pins(base, rvas);
    clear_guest_mission_objects(base, rvas);
    clear_guest_seated_mission_occupants(base, rvas, ped);
    COOP_GUEST_LAST_MISSION_RETRY_SEQ.store(0, Ordering::Relaxed);
    COOP_GUEST_HOST_FADED_OUT.store(false, Ordering::Relaxed);
    if crate::guard::left_black() {
        request_cam_fade_safe(base, rvas, 350, true, false);
    }
}

/// How a race this player asked for went ([`leonida_ask_race`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaceSaid {
    Started,
    /// There is no point placed on the map, or it is where the player stands.
    NoPoint,
    /// Not the host, or no character to start from.
    Not,
}

static RACE_ASKED: AtomicBool = AtomicBool::new(false);
static RACE_SAID: Mutex<Option<RaceSaid>> = Mutex::new(None);
/// [`leonida_race_point`].
static RACE_POINT: Mutex<Option<[f32; 2]>> = Mutex::new(None);

/// Where the next race ends, in place of the point placed on the map: for a test that has no mouse
/// to place one. Kept here alone: this build's address table has no way to place one on the map.
pub fn leonida_race_point(to: [f32; 2]) {
    *RACE_POINT.lock().unwrap_or_else(|e| e.into_inner()) = Some(to);
}

/// Asks for a race to the point placed on the map; the title's next update starts it, and
/// [`leonida_race_said`] says how that went.
pub fn leonida_ask_race() {
    RACE_ASKED.store(true, Ordering::Release);
}

pub fn leonida_race_said() -> Option<RaceSaid> {
    RACE_SAID.try_lock().ok().and_then(|mut said| said.take())
}

/// The least way to the finish, in metres: a player within 18 of it has arrived.
const RACE_LEAST_M: f32 = 50.0;

/// Nobody is moved: each starts from where they are.
fn leonida_start_race(base: u64, rvas: &RvaTable) -> RaceSaid {
    let from = read_local_ped(base, rvas)
        .map(|ped| read_current_vehicle(base, rvas).unwrap_or(ped))
        .and_then(|at| trainer::read_entity_basis_and_pos(at, rvas));
    let Some((_, _, _, from)) = from else { return RaceSaid::Not };
    let given = RACE_POINT.lock().unwrap_or_else(|e| e.into_inner()).take();
    let to = given
        .map(|[x, y]| [x, y, 0.0])
        .or_else(|| trainer::leonida_placed_point(base, rvas))
        .filter(|to| (to[0] - from[0]).hypot(to[1] - from[1]) >= RACE_LEAST_M);
    match to {
        Some(to) if crate::coop::start_street_race(from, to) => RaceSaid::Started,
        Some(_) => RaceSaid::Not,
        None => RaceSaid::NoPoint,
    }
}
