// What is seen of a player besides where they are (`leonida-mp`'s `looks.rs`): the engine's side of it, included into
// `coop.rs`. Written for Leonida.

use menyoo_mp_proto::looks::LooksPacket;

/// Said again after this, changed or not.
const LOOKS_EVERY_MS: u64 = 2_000;
/// A foot on the throttle moves all the time: it is said no more often than this.
const FOOT_EVERY_MS: u64 = 50;
/// A parachute that opens is said so many times more, so far apart: two seconds late it would be all but down.
const AIR_AGAIN: u8 = 3;
const AIR_AGAIN_MS: u64 = 80;

/// What this PC's player shows, and what the others do, the last each said.
#[derive(Default)]
struct Looks {
    own: LooksPacket,
    said: LooksPacket,
    said_ms: u64,
    /// How many times more the parachute is to be said.
    again: u8,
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
    again: 0,
    others: Vec::new(),
});

fn looks() -> std::sync::MutexGuard<'static, Looks> {
    LOOKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The weapon this PC's player carries and does not hold (0: none), the lamps of the vehicle they drive, and how they are
/// in the air.
pub fn leonida_say_looks(away: u32, lamps: u8, air: u8) {
    let mut looks = looks();
    let foot = looks.own.foot;
    looks.own = LooksPacket { away, lamps, foot, ..looks.own }.in_the_air(air);
}

/// How player `peer_id`, who is on foot, is in the air (`menyoo_mp_proto::looks`).
pub fn leonida_air_of(peer_id: u32) -> u8 {
    looks().others.iter().find(|l| l.peer_id == peer_id).map_or(0, LooksPacket::air)
}

/// For the tests of the title's side: that player said so.
#[cfg(test)]
pub(crate) fn leonida_air_said(peer_id: u32, air: u8) {
    let mut looks = looks();
    looks.others.retain(|l| l.peer_id != peer_id);
    if air != 0 {
        looks.others.push(LooksPacket { peer_id, ..LooksPacket::default() }.in_the_air(air));
    }
}

impl Looks {
    /// Whether it is time to say it.
    fn is_due(&mut self, now_ms: u64) -> bool {
        let (own, said, since) = (self.own, self.said, now_ms.saturating_sub(self.said_ms));
        if own.air() != said.air() {
            self.again = AIR_AGAIN;
            return true;
        }
        if self.again > 0 && since >= AIR_AGAIN_MS {
            self.again -= 1;
            return true;
        }
        let every_ms = if own.foot == said.foot { LOOKS_EVERY_MS } else { FOOT_EVERY_MS };
        (own.away, own.lamps) != (said.away, said.lamps) || since >= every_ms
    }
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
    if !looks.is_due(now_ms) {
        return;
    }
    let (own, said) = (looks.own, looks.said);
    let packet = LooksPacket {
        peer_id: rt.local_peer_id,
        seq: said.seq.wrapping_add(1),
        ..own
    };
    (looks.said, looks.said_ms) = (packet, now_ms);
    drop(looks);
    send_raw_to_all_locked(rt, &packet.encode());
}

#[cfg(test)]
mod leonida_looks_tests {
    use super::*;

    #[test]
    fn a_parachute_that_opens_is_said_four_times_and_a_lamp_once() {
        let new = || Looks { own: LooksPacket::default(), said: LooksPacket::default(), said_ms: 1_000, again: 0, others: Vec::new() };
        // What `say_looks` does with it, for a second and a half.
        let times = |looks: &mut Looks| {
            let due = |ms: &u64| looks.is_due(*ms) && { (looks.said, looks.said_ms) = (looks.own, *ms); true };
            (1_016..2_500).step_by(16).filter(due).collect::<Vec<u64>>()
        };
        let mut looks = new();
        assert!(times(&mut looks).is_empty());
        looks.said_ms = 1_000;
        looks.own = looks.own.in_the_air(2);
        let said = times(&mut looks);
        assert_eq!((said.len(), said[0]), (4, 1_016), "{said:?}");
        assert!(said[3] - said[0] < 300, "{said:?}");
        let mut looks = new();
        looks.own.lamps = 1;
        assert_eq!(times(&mut looks), [1_016]);
    }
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
