// What the F4 menu's « Together » page asks for, done at the title's update: going to a player, calling the others, the
// effects for everyone. Included into `hook.rs`. Written for Leonida; the teleport and the effects are the engine's.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TogetherAsk {
    /// This player beside the player with this number.
    GoTo(u32),
    /// The others beside this player: a host's come, unless they share nothing; others are asked.
    Bring,
    /// One of `crate::guard::EFFECTS`, here and at the others'; only a host's.
    Effect(u8),
    EffectsOff,
}

/// How that went, when there is something to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TogetherSaid {
    /// That player is not in the world now.
    NotThere,
    /// An effect too soon after another: the others would not take it.
    TooSoon,
    /// The others are asked.
    Asked,
}

static TOGETHER_ASKED: Mutex<Vec<TogetherAsk>> = Mutex::new(Vec::new());
static TOGETHER_SAID: Mutex<Option<TogetherSaid>> = Mutex::new(None);
/// When the last effect for everyone was asked for.
static LAST_EFFECT: Mutex<Option<Instant>> = Mutex::new(None);
/// A little more than the others' games ask for between two (`crate::guard`).
const EFFECT_EVERY: Duration = Duration::from_millis(2_500);

/// Asks for it: done at the title's next update of a session.
pub fn leonida_ask_together(what: TogetherAsk) {
    let mut asked = TOGETHER_ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if asked.len() < 8 {
        asked.push(what);
    }
}

pub fn leonida_together_said() -> Option<TogetherSaid> {
    TOGETHER_SAID.try_lock().ok().and_then(|mut said| said.take())
}

/// The weapon in this player's hand in a session, 0 for none: read on the title's thread a moment ago ([`step_share`]).
static WEAPON_IN_HAND: AtomicU32 = AtomicU32::new(0);

pub fn leonida_weapon_in_hand() -> u32 {
    WEAPON_IN_HAND.load(Ordering::Relaxed)
}

fn weapon_in_hand(base: u64, rvas: &RvaTable, ped: u64) -> u32 {
    if ped <= 0x10000 || rvas.fn_get_selected_ped_weapon == 0 {
        return 0;
    }
    // SAFETY: the title's own read of the weapon a character has chosen, as the engine calls it each update.
    let selected: extern "system" fn(u64) -> u32 =
        unsafe { std::mem::transmute((base + rvas.fn_get_selected_ped_weapon) as usize) };
    let hash = selected(ped);
    if hash == rvas.weapon_unarmed_human { 0 } else { hash }
}

/// Where a player is put who goes to somebody at `at`: beside them, on the ground under them if they are high over it, at
/// the surface if they are deep in the sea; `None` where nobody can be put. `ground`: the title's map of how high the land
/// and what stands on it is there, which it has of the whole world.
fn beside(at: [f32; 3], ground: Option<f32>) -> Option<[f32; 3]> {
    const HIGH_M: f32 = 18.0;
    const OVER_GROUND_M: f32 = 1.3;
    let [x, y, z] = at;
    if !at.iter().all(|v| v.is_finite()) || x.hypot(y) <= 10.0 || x.abs().max(y.abs()) > 16_000.0 || !(-300.0..=2_500.0).contains(&z) {
        return None;
    }
    let z = match ground.filter(|g| g.is_finite()) {
        // (A room under the ground is far below it, and dry.)
        Some(ground) if ground <= 0.5 && z < 0.0 => 0.3,
        Some(ground) if z - ground > HIGH_M => ground.max(0.0) + OVER_GROUND_M,
        _ => z,
    };
    Some([x, y, z])
}

/// [`beside`], by the title's map.
fn down_beside(base: u64, rvas: &RvaTable, at: [f32; 3]) -> Option<[f32; 3]> {
    let [x, y, _] = at;
    let ground = trainer::query_world_height_at_xy(base, rvas, x, y)
        .or_else(|| trainer::query_world_min_height_at_xy(base, rvas, x, y));
    beside(at, ground)
}

/// Somebody has this player come to them: the host for everybody, or as this player joins (`joins`).
struct Called {
    by: String,
    to: [f32; 3],
    joins: bool,
    heard_ms: u64,
}

static CALLED: Mutex<Option<Called>> = Mutex::new(None);
/// So long it is waited for the title to have loaded, and for a scene to be over.
const CALLED_FOR_MS: u64 = 60_000;

/// Whoever is called while the title loads, the screen is black or a scene plays goes there once it is over: moved at once
/// they were not, or fell through a world that was not there yet, and the call is made only once. The last one counts.
fn hold_the_call(base: u64, rvas: &RvaTable, actions: &mut crate::coop::CoopTickActions, now_ms: u64) {
    let mut called = CALLED.lock().unwrap_or_else(|e| e.into_inner());
    for (call, joins) in [(actions.auto_teleport_pos.take(), true), (actions.summon_pos.take(), false)] {
        if let Some((by, to)) = call {
            *called = Some(Called { by, to, joins, heard_ms: now_ms });
        }
    }
    let Some(call) = called.take() else { return };
    let ready = !actions.cutscene_paused
        && read_local_ped(base, rvas).is_some()
        && !is_world_transition_or_loading_live(base, rvas)
        && !is_any_cutscene_active_live(base, rvas);
    if ready && call.joins {
        // (Beside the host as they are now: they may be far from there after a minute.)
        let host = actions.peers.iter().find(|p| call.heard_ms != now_ms && p.is_host && p.has_valid_pose);
        let host = host.map(|p| if p.in_vehicle { p.interp_veh_pos } else { p.interp_pos });
        actions.auto_teleport_pos = Some((call.by, host.map_or(call.to, |[x, y, z]| [x + 2.5, y, z + 0.3])));
    } else if ready {
        actions.summon_pos = Some((call.by, call.to));
    } else if now_ms.saturating_sub(call.heard_ms) < CALLED_FOR_MS {
        *called = Some(call);
    } else {
        tracing::info!("online: this player was called and could not be moved for {CALLED_FOR_MS} ms: they stay where they are");
    }
}

/// Nobody calls any more: the session is over.
fn forget_the_call() {
    *CALLED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Does what was asked, in a session and in the world.
fn step_together(base: u64, rvas: &RvaTable, tick: u64) {
    let Ok(mut asked) = TOGETHER_ASKED.try_lock() else { return };
    if asked.is_empty() {
        return;
    }
    let asked = std::mem::take(&mut *asked);
    let ready = crate::coop::is_active()
        && crate::guard::mode() != crate::guard::Mode::Door
        && !is_world_transition_or_loading_live(base, rvas)
        && !is_any_cutscene_active_live(base, rvas);
    let Some(ped) = read_local_ped(base, rvas).filter(|_| ready) else { return };
    let mut say = |what| *TOGETHER_SAID.lock().unwrap_or_else(|e| e.into_inner()) = Some(what);
    for what in asked {
        match what {
            TogetherAsk::GoTo(id) => {
                let there = crate::coop::leonida_share_players().unwrap_or_default().into_iter().find(|p| p.id == id);
                match there.and_then(|p| p.at).and_then(|at| down_beside(base, rvas, at)) {
                    Some([x, y, z]) => apply_teleport_safe_ex(base, rvas, [x + 1.5, y + 1.5, z + 0.3], false, true),
                    None => say(TogetherSaid::NotThere),
                }
            }
            TogetherAsk::Bring => {
                let Some((_, _, _, me)) = trainer::read_entity_basis_and_pos(ped, rvas) else { continue };
                if !crate::coop::is_world_sync_authority() || !crate::coop::send_summon_all(me) {
                    let come = menyoo_mp_proto::Offer { kind: menyoo_mp_proto::OfferKind::Come, item: 0, amount: 0 };
                    for p in crate::coop::leonida_share_players().unwrap_or_default() {
                        crate::gifts::give(p.id, come);
                    }
                    say(TogetherSaid::Asked);
                }
            }
            TogetherAsk::Effect(id) if crate::guard::EFFECTS.contains(&id) => {
                let mut last = LAST_EFFECT.lock().unwrap_or_else(|e| e.into_inner());
                if last.is_some_and(|at| at.elapsed() < EFFECT_EVERY) {
                    say(TogetherSaid::TooSoon);
                    continue;
                }
                let lasts_ms = TIMED_RANDOMIZER_EFFECTS[usize::from(id)].1.saturating_mul(1_000);
                if !crate::coop::broadcast_chaos_event(id, tick as u32, lasts_ms, 0) {
                    continue;
                }
                *last = Some(Instant::now());
                let before = match TIMED_RAND_SCHEDULER.try_lock() {
                    Ok(mut s) => s.register_guest_chaos_temp_effect(id, lasts_ms, hook_monotonic_ms()),
                    Err(_) => continue,
                };
                before.into_iter().for_each(|other| revert_timed_randomizer_effect(base, rvas, other));
                if lasts_ms > 0 {
                    TIMED_RAND_WAS_ACTIVE.store(true, Ordering::Relaxed);
                }
                execute_timed_randomizer_effect(base, rvas, id, tick);
            }
            TogetherAsk::Effect(_) => {}
            TogetherAsk::EffectsOff => {
                let _ = crate::coop::stop_chaos_together();
                revert_all_guest_chaos_temp_effects(base, rvas);
            }
        }
    }
}

#[cfg(test)]
mod leonida_together_tests {
    use super::fake_title::{BASE, Did, title};
    use super::*;

    #[test]
    fn nobody_is_put_in_the_sky_or_under_the_sea() {
        let at = |z, ground| beside([500.0, 600.0, z], ground).map(|p| p[2]);
        assert_eq!(at(31.0, Some(30.0)), Some(31.0), "beside them");
        assert_eq!(at(40.0, Some(30.0)), Some(40.0), "on a balcony");
        assert_eq!(at(330.0, Some(30.0)), Some(31.3), "they fly");
        assert_eq!(at(200.0, Some(-20.0)), Some(1.3), "over the sea");
        assert_eq!(at(-40.0, Some(-60.0)), Some(0.3), "they dive");
        assert_eq!(at(-40.0, Some(12.0)), Some(-40.0), "a room under the ground");
        assert_eq!(at(31.0, None), Some(31.0));
        assert!(at(f32::NAN, Some(1.0)).is_none() && at(9_000.0, Some(1.0)).is_none());
        assert!(beside([1.0, 2.0, 30.0], Some(30.0)).is_none(), "nowhere yet");
    }

    #[test]
    fn who_is_called_behind_a_loading_screen_goes_once_it_is_gone() {
        let t = title();
        t.player([100.0, 100.0, 20.0]);
        forget_the_call();
        // An update: whether the host calls, and where this player is to go.
        let update = |to: Option<f32>, now_ms| {
            let summon_pos = to.map(|x| ("Host".to_owned(), [x, 200.0, 20.0]));
            let mut a = crate::coop::CoopTickActions { summon_pos, ..Default::default() };
            hold_the_call(BASE, &t.table, &mut a, now_ms);
            a.summon_pos.map(|(_, to)| to[0])
        };
        assert_eq!(update(Some(300.0), 1_000), Some(300.0), "at once, in the world");
        assert_eq!(update(None, 1_016), None, "once");
        t.loads(true);
        assert_eq!([update(Some(400.0), 2_000), update(Some(500.0), 3_000), update(None, 62_999)], [None; 3]);
        t.loads(false);
        assert_eq!([update(None, 62_999), update(None, 63_015)], [Some(500.0), None], "the last one, once");
        // Nobody waits for ever, and nothing is left of a session that is over.
        t.loads(true);
        assert_eq!([update(Some(600.0), 70_000), update(None, 130_000)], [None; 2]);
        t.loads(false);
        assert_eq!(update(None, 130_016), None);
        t.loads(true);
        update(Some(700.0), 140_000);
        leonida_give_back(BASE, &t.table, true);
        t.loads(false);
        assert_eq!(update(None, 141_000), None);
        // As they join, too.
        t.loads(true);
        let joins = Some(("Host".to_owned(), [800.0, 200.0, 20.0]));
        let mut a = crate::coop::CoopTickActions { auto_teleport_pos: joins.clone(), ..Default::default() };
        hold_the_call(BASE, &t.table, &mut a, 150_000);
        assert_eq!(a.auto_teleport_pos, None);
        t.loads(false);
        hold_the_call(BASE, &t.table, &mut a, 151_000);
        assert_eq!((a.auto_teleport_pos, a.summon_pos), (joins, None));
    }

    /// In a process of its own ([`the_sessions_update_has_who_is_called_wait`]): the engine has the tests' title there.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_the_sessions_update_has_who_is_called_wait() {
        let t = title();
        let me = t.player([100.0, 100.0, 20.0]);
        let host = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        leonida_attach(BASE, t.table.clone());
        crate::coop::leonida_begin(None, false);
        crate::coop::join_lobby(&host.local_addr().unwrap().to_string(), "Me").expect("join");
        t.loads(true);
        (t.clock(6, 30), t.did());
        let given = crate::coop::CoopTickActions {
            auto_teleport_pos: Some(("Host".to_owned(), [900.0, 900.0, 20.0])),
            sync_clock: Some((12, 0)),
            ..Default::default()
        };
        crate::coop::leonida_test_gives(Some(given));
        (0..3).for_each(|_| leonida_tick());
        let moves = |did: Vec<Did>| did.iter().filter(|d| matches!(d, Did::Moved(who, to) if *who == me && to[0] > 800.0)).count();
        assert_eq!((moves(t.did()), t.time()), (0, (6, 30)), "behind the loading screen nothing is done");
        t.loads(false);
        leonida_tick();
        assert_eq!((moves(t.did()) > 0, t.time()), (true, (12, 0)));
        crate::coop::leave_lobby_and_queue_despawns();
    }

    #[test]
    fn the_sessions_update_has_who_is_called_wait() {
        let test = "hook::leonida_together_tests::alone_the_sessions_update_has_who_is_called_wait";
        super::leonida_give_back_tests::alone_in_a_process(test);
    }
}
