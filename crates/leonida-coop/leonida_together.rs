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
}
