// Which of the host's cars are a player's own, as they come: the session's side of `leonida_beside.rs`, included into
// `coop.rs`. Written for Leonida.

/// The vehicles the players drive or have parked, by their model: where each is, as said and as drawn. `own`: this player's.
fn models_of_players(rt: &CoopRuntime, own: Option<([f32; 3], u64)>, now_ms: u64) -> Vec<([f32; 3], u64)> {
    let mut all: Vec<_> = own.into_iter().collect();
    for p in &rt.peers {
        if p.in_vehicle {
            all.extend([p.interp_veh_pos, p.last_veh_pos, p.effective_visual_pos(now_ms)].map(|at| (at, p.veh_model)));
        }
        if p.parked_veh_ptr > 0x10000 {
            all.push((p.parked_veh_pos, p.parked_veh_model));
        }
    }
    all.retain(|v| v.1 != 0 && is_valid_world_pos(v.0));
    all
}

/// Whether the host's car `one` is a vehicle of a player's: in the very place of it, or beside where it is and the same car,
/// which is how one looks that its player drives by now and a word of a moment ago has a metre or two behind.
fn is_a_vehicle_of_players(one: &WorldSyncEntity, places: &[[f32; 3]], models: &[([f32; 3], u64)]) -> bool {
    should_exclude_world_sync_vehicle(one.pos, places, crate::hook::leonida_very_place_m())
        || models.iter().any(|v| v.1 == one.model_hash && dist3(v.0, one.pos) <= WORLD_SYNC_CLIENT_CLEARANCE_M)
}
