// Whose the wheel of a vehicle is, between friends: included into `coop.rs`. Written for Leonida.
//
// The engine gives a vehicle to whoever claimed it last, which is how one is stolen. Here nobody is thrown out: who sits
// at a wheel keeps it against a claim made after theirs, and says so; who claimed it finds the vehicle another's and gives
// up the seat (`give_up_the_wheel`, `leonida_boarding.rs`). Of two claims made at the same moment the engine's own rule
// says the one, on both PCs. A vehicle with nobody at its wheel is anybody's, as before.

/// `LEONIDA_ONLINE_WHEEL=0`: the key and the claims do as they did, and a friend's vehicle can be taken from them.
pub fn leonida_wheels_are_kept() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LEONIDA_ONLINE_WHEEL").map_or(true, |v| v.trim() != "0");
        if !on {
            tracing::info!("online: a friend's vehicle can be taken from them (LEONIDA_ONLINE_WHEEL=0)");
        }
        on
    })
}

// A vehicle of the session is known here by where the title has it. The title takes a vehicle away and puts another
// there: whoever got into that one claimed the vehicle of a friend far away, who said it was theirs, and was sent out of
// their own seat again and again. So the note goes with the vehicle, and has its number, which no other gets.

/// Where the title has an entity's number; 0 until it is told.
static NUMBER_AT: AtomicU64 = AtomicU64::new(0);
/// The vehicles taken away while the session was held elsewhere: forgotten at the next look.
static GONE: Mutex<Vec<u64>> = Mutex::new(Vec::new());

pub fn leonida_numbers_are_at(offset: u64) {
    NUMBER_AT.store(offset, Ordering::Relaxed);
}

/// The number of the vehicle at `veh`; 0 when there is none, or it cannot be read.
fn number_of_vehicle(veh: u64) -> u32 {
    let at = NUMBER_AT.load(Ordering::Relaxed);
    if at == 0 || veh <= 0x10000 {
        return 0;
    }
    crate::trainer::safe_read::<u32>((veh + at) as usize).unwrap_or(0)
}

impl VehOwnershipRecord {
    fn is_here(&mut self, veh: u64) {
        (self.local_veh_ptr, self.local_veh_number) = (veh, number_of_vehicle(veh));
    }

    /// It is the vehicle at `veh`, and not one that was there before.
    fn is_at(&self, veh: u64) -> bool {
        self.local_veh_ptr == veh && self.local_veh_number == number_of_vehicle(veh)
    }
}

/// What is noted as at `veh` and is not what is there now, nor at all there any more.
fn forget_who_was_at(rt: &mut CoopRuntime, veh: u64) {
    let mut gone = GONE.lock().unwrap_or_else(|e| e.into_inner());
    for r in &mut rt.veh_ownership {
        if gone.contains(&r.local_veh_ptr) || (r.local_veh_ptr == veh && !r.is_at(veh)) {
            (r.local_veh_ptr, r.local_veh_number) = (0, 0);
        }
    }
    gone.clear();
}

/// The title was asked to take these away, or has: whatever is there next is something else.
pub fn leonida_vehicles_are_gone(all: &[u64]) {
    if !is_active() {
        return;
    }
    GONE.lock().unwrap_or_else(|e| e.into_inner()).extend(all.iter().filter(|veh| **veh > 0x10000));
    if let Ok(mut rt) = COOP_RUNTIME.try_lock() {
        forget_who_was_at(&mut rt, 0);
    }
}

/// Whether `p` drives, by their own word, and lives.
fn is_at_a_wheel(p: &RemotePeer) -> bool {
    p.in_vehicle && p.seat_idx <= 0 && p.ride_host_peer_id == 0 && (p.action_flags & ACT_DEAD) == 0
}

/// Which other player is at the wheel of `veh`, on their way to it included. `None` when that cannot be asked now.
pub fn leonida_wheel_of(veh: u64) -> Option<Option<u32>> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let mut drivers = rt
        .peers
        .iter()
        .filter(|p| p.spawned_veh_ptr == veh && is_at_a_wheel(p));
    Some(drivers.next().map(|p| p.peer_id))
}

/// Another player has the wheel of `veh`, at which this one sits: theirs is the vehicle by the last claim; and where both
/// have one, not knowing yet that it is one vehicle, the higher number's, as with two claims made at once.
pub fn leonida_wheel_is_anothers(veh: u64) -> Option<u32> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let me = rt.local_peer_id;
    let claimed = |id: u32| {
        let its = move |r: &&VehOwnershipRecord| {
            r.owner_peer_id == id && !r.released && r.is_at(veh)
        };
        rt.veh_ownership.iter().filter(its)
    };
    let mine = claimed(me).next().is_some();
    // (A claim they never took back is none on what they drive now.)
    let has = |p: &RemotePeer| {
        claimed(p.peer_id).any(|r| p.veh_net_id == r.veh_net_id || p.spawned_veh_ptr == veh)
    };
    let mut drivers = rt
        .peers
        .iter()
        .filter(|p| rt.door.is_some() && is_at_a_wheel(p) && has(p));
    drivers.find(|p| !mine || me < p.peer_id).map(|p| p.peer_id)
}

/// Answers said no more often than this: a claim is made again after a second.
const KEPT_AGAIN_MS: u64 = 200;
static KEPT_MS: AtomicU64 = AtomicU64::new(0);

/// Whether this player, at the wheel of the vehicle that `owner` claims, keeps it: the claim came after theirs. It is said
/// to all, above the claim.
fn keeps_the_wheel(
    rt: &mut CoopRuntime,
    local: &LocalCoopFrame,
    (veh_net_id, owner, epoch): (u64, u32, u32),
    now_ms: u64,
) -> bool {
    let at_it = local.in_vehicle
        && local.seat_idx <= 0
        && local.ride_host_peer_id == 0
        && (local.action_flags & ACT_DEAD) == 0;
    let me = rt.local_peer_id;
    let Some((veh, _, _)) = rt
        .local_claimed_veh
        .filter(|(_, id, mine)| *id == veh_net_id && epoch > *mine)
    else {
        return false;
    };
    if rt.door.is_none() || !at_it || owner == me || !leonida_wheels_are_kept() {
        return false;
    }
    if now_ms.saturating_sub(KEPT_MS.load(Ordering::Relaxed)) < KEPT_AGAIN_MS {
        return true;
    }
    KEPT_MS.store(now_ms, Ordering::Relaxed);
    let mine = epoch.saturating_add(1);
    rt.local_claimed_veh = Some((veh, veh_net_id, mine));
    let mut seat_mask = 1;
    if let Some(rec) = rt
        .veh_ownership
        .iter_mut()
        .find(|r| r.veh_net_id == veh_net_id)
    {
        (rec.epoch, rec.owner_peer_id, rec.released, rec.updated_ms) = (mine, me, false, now_ms);
        seat_mask = rec.seat_mask;
    }
    let said = CoopEvent {
        peer_id: me,
        kind: CoopEventKind::VehOwnership {
            veh_net_id,
            owner_peer_id: me,
            epoch: mine,
            seat_mask,
            flags: 0,
        },
    };
    send_raw_to_all_locked(rt, &said.encode());
    true
}
