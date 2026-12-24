// The doors of the world between the players of a session: the way to the others and from them, included into `coop.rs`.
// Which door is whose to say is `leonida-mp`'s (`doors/keep.rs`), and what the title is asked and told of them is in
// `leonida_doors_title.rs`. Written for Leonida.
//
// In free roam alone: a story has the host's doors, by the engine's own `DoorSync`.

use menyoo_mp_proto::doors::keep::{Doors, Here, Move, Other};
use menyoo_mp_proto::doors::{DoorsPacket, PKT_DOORS};

/// The doors of the session on.
struct SharedDoors {
    doors: Doors,
    /// This player, as of the last look at the doors.
    at: [f32; 3],
    /// The others and where they are, as of the last update.
    others: Vec<Other>,
    /// Those who were told how the doors are.
    met: Vec<u32>,
}

impl SharedDoors {
    const NONE: Self = Self {
        doors: Doors::new(),
        at: [0.0; 3],
        others: Vec::new(),
        met: Vec::new(),
    };
}

static WORLD_DOORS: Mutex<SharedDoors> = Mutex::new(SharedDoors::NONE);

fn shared_doors() -> std::sync::MutexGuard<'static, SharedDoors> {
    WORLD_DOORS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_DOORS=0`: each player's doors are their own, as before.
fn doors_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LEONIDA_ONLINE_DOORS")
            .map_or(true, |v| !matches!(v.trim(), "0" | "off"));
        if !on {
            tracing::info!("online: each player's doors are their own (LEONIDA_ONLINE_DOORS=0)");
        }
        on
    })
}

/// Whether the doors are shared now. Lock-free. A host alone in their session looks at them too: who comes later finds
/// them as they are.
pub fn leonida_doors_on() -> bool {
    is_active() && guard::mode() == guard::Mode::Free && doors_wanted()
}

/// The free doors around this PC's player, `at`, as the title has them now.
pub fn leonida_doors_seen(here: &[Here], at: [f32; 3]) {
    let me = Other {
        peer_id: local_peer_id(),
        pos: at,
    };
    let shared = &mut *shared_doors();
    shared.at = at;
    shared.doors.look(coop_now_ms(), here, me, &shared.others);
}

/// What the title is to do with them in this update, this player being `at`; `reach_m`: how near to a door they are in it.
pub fn leonida_doors_moves(at: [f32; 3], reach_m: f32, to: impl FnMut(Move)) {
    let mut shared = shared_doors();
    if shared.doors.leads() {
        shared.doors.moves(coop_now_ms(), at, reach_m, to);
    }
}

/// For the tests of the title's side: a friend said it; nothing at all, and the doors are forgotten.
#[cfg(test)]
pub(crate) fn leonida_door_said(seq: u16, doors: &[(u64, f32)], still: bool) {
    let mut shared = shared_doors();
    if doors.is_empty() {
        *shared = SharedDoors::NONE;
        return;
    }
    let doors = doors
        .iter()
        .map(|&(key, open)| menyoo_mp_proto::doors::DoorSaid { key, open });
    let said = DoorsPacket {
        peer_id: 7,
        seq,
        still,
        doors: doors.collect(),
    };
    let me = Other {
        peer_id: 1,
        pos: shared.at,
    };
    shared.doors.hear(coop_now_ms(), &said, me, &[]);
}

/// This player's share of an update: what is to be said of the doors, and to who just came how they are.
fn say_doors(rt: &CoopRuntime, now_ms: u64) {
    let mut guard = shared_doors();
    let shared = &mut *guard;
    if rt.door.is_none() || !leonida_doors_on() {
        if !shared.doors.is_empty() {
            *shared = SharedDoors::NONE;
        }
        return;
    }
    shared.others.clear();
    shared
        .others
        .extend(rt.peers.iter().filter(|p| p.has_valid_pose).map(|p| Other {
            peer_id: p.peer_id,
            pos: if p.in_vehicle {
                p.interp_veh_pos
            } else {
                p.interp_pos
            },
        }));
    shared
        .met
        .retain(|id| rt.peers.iter().any(|p| p.peer_id == *id));
    if every_one_is_known(rt) {
        let host = rt.mode == COOP_MODE_HOST;
        // (Whose place is not known is not gone.)
        let all: Vec<Other> = rt
            .peers
            .iter()
            .map(|p| Other {
                peer_id: p.peer_id,
                pos: [0.0; 3],
            })
            .collect();
        for p in &rt.peers {
            if !shared.met.contains(&p.peer_id) {
                shared.met.push(p.peer_id);
                for packet in shared.doors.left(rt.local_peer_id, host, &all) {
                    say_surely_to(rt, Some(p.peer_id), &packet.encode());
                }
            }
        }
    }
    let mut packets = Vec::new();
    shared
        .doors
        .say(now_ms, rt.local_peer_id, |packet| packets.push(packet));
    drop(guard);
    for packet in packets {
        // (One that rests goes the sure way: `must_arrive`.)
        send_raw_to_all_locked(rt, &packet.encode());
    }
}

/// A player said it; a direct host tells the others.
fn hear_doors(rt: &CoopRuntime, heard: &DoorsPacket, passes_on: bool, now_ms: u64) {
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) {
        return;
    }
    if passes_on {
        for other in rt.peers.iter().filter(|o| o.peer_id != heard.peer_id) {
            send_udp_locked(rt, &heard.encode(), other.addr);
        }
    }
    if leonida_doors_on() {
        let shared = &mut *shared_doors();
        let me = Other {
            peer_id: rt.local_peer_id,
            pos: shared.at,
        };
        shared.doors.hear(now_ms, heard, me, &shared.others);
    }
}
