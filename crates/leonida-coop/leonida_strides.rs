// When each of the host's people was sent on last at a guest's: included into `hook.rs`. Written for Leonida.
//
// Whoever walks is sent on by a task of the title's, and anew only when they have to be: each time it is, their stride begins
// from the start. When that was, and which way, was kept for 96 of them, and a new one put the oldest out. In a street with
// more people who walk, or ever did, each put another out at every update, and nobody was known at the next: all of them were
// sent on anew at each picture, some hundred tasks for the title to begin, and none of them ever got into their stride.
//
// There is room for all of them now, and each is found by their number.

/// More than the title has people.
const STRIDES_KEPT: usize = 1_000;

/// What is known of the one that goes by this number. (They are kept in the order of their numbers.)
fn stride_of(all: &mut [CoopPeerLocoEntry], net_id: u32) -> Option<&mut CoopPeerLocoEntry> {
    let i = all.binary_search_by_key(&net_id, |one| one.peer_id).ok()?;
    all.get_mut(i)
}

/// One who begins to walk.
fn keep_stride(all: &mut Vec<CoopPeerLocoEntry>, one: CoopPeerLocoEntry) {
    if all.len() >= STRIDES_KEPT {
        let longest_ago = all.iter().enumerate().min_by_key(|(_, one)| one.last_dispatch).map(|(i, _)| i);
        longest_ago.into_iter().for_each(|i| _ = all.remove(i));
    }
    let i = all.partition_point(|other| other.peer_id < one.peer_id);
    all.insert(i, one);
}

#[cfg(test)]
mod leonida_strides_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    static SENT_ON: AtomicU32 = AtomicU32::new(0);

    extern "system" fn sends_on(_: *const trainer::ScriptHandle, _: *const GoStraightRealParams) {
        SENT_ON.fetch_add(1, Ordering::SeqCst);
    }

    /// A street in which two hundred walk: each is sent on once, and not at every update.
    #[test]
    fn a_whole_street_walks_in_its_stride() {
        let mut t = title();
        t.can_walk();
        t.table.fn_task_go_straight_to_coord_real = sends_on as *const () as u64 - BASE;
        COOP_WS_NPC_LOCO_STATE.lock().unwrap().clear();
        SENT_ON.store(0, Ordering::SeqCst);
        let people: Vec<(u32, u64, [f32; 3])> = (0..200u32)
            .map(|i| {
                let at = [100.0 + i as f32, 100.0, 20.0];
                // (Their numbers come in any order.)
                (i.wrapping_mul(0x9E37_79B9) | 1, t.make(Kind::Ped, at), at)
            })
            .collect();
        let began = Instant::now();
        let mut updates = 0;
        for i in 0..30 {
            for (net_id, ped, at) in &people {
                let to = [at[0], at[1] + 0.04 * i as f32, at[2]];
                assert!(drive_world_sync_npc_locomotion(BASE, &t.table, *net_id, *ped, to, 0.0, [0.0, 1.4, 0.0], 1.4, 0.033));
            }
            updates += 1;
        }
        // (Each is sent on again after a third of a second at the soonest.)
        let most = 200 * (1 + began.elapsed().as_millis() as u32 / 250);
        let sent = SENT_ON.load(Ordering::SeqCst);
        assert!((200..=most).contains(&sent) && most < 200 * updates, "{sent} times in {updates} updates, {most} at the most");
        let mut all = COOP_WS_NPC_LOCO_STATE.lock().unwrap();
        assert!(all.len() == 200 && all.is_sorted_by_key(|one| one.peer_id));
        assert!(people.iter().all(|one| stride_of(&mut all, one.0).is_some()) && stride_of(&mut all, 2).is_none());
        // Room is made by whoever was sent on longest ago.
        let one = |peer_id: u32, all: &[CoopPeerLocoEntry]| CoopPeerLocoEntry { peer_id, last_dispatch: Instant::now(), ..all[0].clone() };
        let oldest = all.iter().min_by_key(|one| one.last_dispatch).unwrap().peer_id;
        for i in 0..=(STRIDES_KEPT - 200) as u32 {
            let new = one(2 * i + 2, &all);
            keep_stride(&mut all, new);
        }
        assert!(all.len() == STRIDES_KEPT && stride_of(&mut all, oldest).is_none() && all.is_sorted_by_key(|one| one.peer_id));
        all.clear();
        drop(all);
        fake_title::forget_orders();
    }
}
