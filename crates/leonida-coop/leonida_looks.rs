// What is seen of a player besides where they are (`leonida-mp`'s `looks.rs`): the engine's side of it, included into
// `coop.rs`. Written for Leonida.

use menyoo_mp_proto::looks::LooksPacket;

/// Said again after this, changed or not.
const LOOKS_EVERY_MS: u64 = 2_000;
/// A foot on the throttle moves all the time: it is said no more often than this.
const FOOT_EVERY_MS: u64 = 50;

/// What this PC's player shows, and what the others do, the last each said.
#[derive(Default)]
struct Looks {
    own: LooksPacket,
    said: LooksPacket,
    said_ms: u64,
    others: Vec<LooksPacket>,
}

static LOOKS: Mutex<Looks> = Mutex::new(Looks {
    own: LooksPacket {
        peer_id: 0,
        away: 0,
        seq: 0,
        lamps: 0,
        foot: 0,
    },
    said: LooksPacket {
        peer_id: 0,
        away: 0,
        seq: 0,
        lamps: 0,
        foot: 0,
    },
    said_ms: 0,
    others: Vec::new(),
});

fn looks() -> std::sync::MutexGuard<'static, Looks> {
    LOOKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The weapon this PC's player carries and does not hold (0: none), and the lamps of the vehicle they drive.
pub fn leonida_say_looks(away: u32, lamps: u8) {
    let mut looks = looks();
    (looks.own.away, looks.own.lamps) = (away, lamps);
}

/// The throttle this PC's player gives with the brake down, in eighths; 0 for none, or without the brake.
pub fn leonida_say_foot(eighths: u8) {
    looks().own.foot = eighths;
}

/// The same of player `peer_id`, from 0 to 1.
pub fn leonida_foot_of(peer_id: u32) -> f32 {
    let looks = looks();
    let foot = looks.others.iter().find(|l| l.peer_id == peer_id).map_or(0, |l| l.foot);
    f32::from(foot) / f32::from(menyoo_mp_proto::looks::FOOT_DOWN)
}

/// The vehicle whose harm this PC tells: the one its player drives, or left last and is still near; 0 for none.
pub fn leonida_tells_harm_of() -> u64 {
    let Ok(rt) = COOP_RUNTIME.try_lock() else { return 0 };
    rt.last_local_veh_damage.map_or(0, |(veh, _)| veh)
}

/// Harm is said again after this, for who came later, or whose game was loading when it was said.
const HARM_EVERY_MS: u64 = 5_000;
static HARM_SAID_MS: AtomicU64 = AtomicU64::new(0);

/// Whether harm that has not changed is to be said all the same.
fn harm_is_said_again(harm: VehDamageSnapshot, now_ms: u64) -> bool {
    harm.has_any_damage() && now_ms.saturating_sub(HARM_SAID_MS.load(Ordering::Relaxed)) >= HARM_EVERY_MS
}

/// The same of player `peer_id`.
pub fn leonida_looks_of(peer_id: u32) -> Option<(u32, u8)> {
    looks()
        .others
        .iter()
        .find(|l| l.peer_id == peer_id)
        .map(|l| (l.away, l.lamps))
}

/// Says it, when it is time. In a session with a door only: an older engine has no use for the packet.
fn say_looks(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() {
        return;
    }
    let mut looks = looks();
    looks
        .others
        .retain(|l| rt.peers.iter().any(|p| p.peer_id == l.peer_id));
    let (own, said) = (looks.own, looks.said);
    let changed = (own.away, own.lamps) != (said.away, said.lamps);
    let every_ms = if own.foot == said.foot { LOOKS_EVERY_MS } else { FOOT_EVERY_MS };
    if !changed && now_ms.saturating_sub(looks.said_ms) < every_ms {
        return;
    }
    let packet = LooksPacket {
        peer_id: rt.local_peer_id,
        seq: said.seq.wrapping_add(1),
        ..own
    };
    (looks.said, looks.said_ms) = (packet, now_ms);
    drop(looks);
    send_raw_to_all_locked(rt, &packet.encode());
}

/// A player said it; a direct host tells the others.
fn hear_looks(rt: &CoopRuntime, heard: LooksPacket, passes_on: bool) {
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) {
        return;
    }
    if passes_on {
        for other in rt.peers.iter().filter(|o| o.peer_id != heard.peer_id) {
            send_udp_locked(rt, &heard.encode(), other.addr);
        }
    }
    let mut looks = looks();
    match looks.others.iter_mut().find(|l| l.peer_id == heard.peer_id) {
        Some(last) if heard.seq.wrapping_sub(last.seq) >= 0x8000 => {}
        Some(last) => *last = heard,
        None => looks.others.push(heard),
    }
}
