// What is seen of a player besides where they are (`leonida-mp`'s `looks.rs`): the engine's side of it, included into
// `coop.rs`. Written for Leonida.

use menyoo_mp_proto::looks::LooksPacket;

/// Said again after this, changed or not; and oftener when it changed ([`Said`]).
const LOOKS_EVERY_MS: u64 = 2_000;

/// What this PC's player shows, and what the others do, the last each said.
#[derive(Default)]
struct Looks {
    own: LooksPacket,
    said: LooksPacket,
    when: Said,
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
    when: Said::NEVER,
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
    fn is_due(&mut self, now_ms: u64, room: &Room) -> bool {
        let shows = |looks: LooksPacket| (looks.away, looks.lamps, looks.foot, looks.air());
        self.when.is_due(shows(self.own) != shows(self.said), LOOKS_EVERY_MS, now_ms, room)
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

/// How often it is still to be said that this player's vehicle is whole, after the others heard that it, or the one before
/// it, was not. It was said once, and not at all of another vehicle: a word that was lost, or a new car of the same model,
/// and a friend drove about in a wreck from then on, at the others'. Four times at once, and then for as long as the line may
/// be cut ([`PEER_SILENCE_TIMEOUT`]).
static WHOLE_TO_SAY: AtomicU32 = AtomicU32::new(0);
const WHOLE_SAYS: u32 = 4 + WHOLE_SAYS_LATER;
const WHOLE_SAYS_LATER: u32 = 5;
const WHOLE_EVERY_MS: u64 = 1_000;

/// Whether that is to be said now, of a vehicle with this `harm`.
fn whole_is_said(harm: VehDamageSnapshot, now_ms: u64) -> bool {
    if harm.has_any_damage() {
        WHOLE_TO_SAY.store(WHOLE_SAYS, Ordering::Relaxed);
        return false;
    }
    let left = WHOLE_TO_SAY.load(Ordering::Relaxed);
    let every_ms = if left > WHOLE_SAYS_LATER { WHOLE_EVERY_MS } else { HARM_EVERY_MS };
    let is_time = left == WHOLE_SAYS || now_ms.saturating_sub(HARM_SAID_MS.load(Ordering::Relaxed)) >= every_ms;
    if left == 0 || !is_time {
        return false;
    }
    WHOLE_TO_SAY.store(left - 1, Ordering::Relaxed);
    true
}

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
    let mut room = room_to_say_again(now_ms);
    if !looks.is_due(now_ms, &room) {
        return;
    }
    room.takes(1);
    drop(room);
    let (own, said) = (looks.own, looks.said);
    let packet = LooksPacket {
        peer_id: rt.local_peer_id,
        seq: said.seq.wrapping_add(1),
        ..own
    };
    looks.said = packet;
    drop(looks);
    send_raw_to_all_locked(rt, &packet.encode());
}

#[cfg(test)]
mod leonida_looks_tests {
    use super::*;

    #[test]
    fn a_parachute_that_opens_and_a_lamp_are_said_at_once_and_for_a_while() {
        let when = Said { changed_ms: 0, said_ms: 1_000 };
        let new = || Looks { when, ..Looks::default() };
        // What `say_looks` does with it, for a second and a half.
        let times = |looks: &mut Looks| {
            let due = |ms: &u64| looks.is_due(*ms, &Room::new()) && { looks.said = looks.own; true };
            (1_016..2_500).step_by(16).filter(due).collect::<Vec<u64>>()
        };
        let mut looks = new();
        assert!(times(&mut looks).is_empty());
        let with = |own: LooksPacket| Looks { own, ..new() };
        for mut looks in [with(LooksPacket::default().in_the_air(2)), with(LooksPacket { lamps: 1, ..LooksPacket::default() })] {
            let said = times(&mut looks);
            assert!(said[0] == 1_016 && said[20] <= 1_340 && said.len() > 30 && said[said.len() - 1] > 2_200, "{said:?}");
        }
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

#[cfg(test)]
mod leonida_whole_tests {
    use super::*;

    const WHOLE: VehDamageSnapshot = VehDamageSnapshot {
        doors_broken_mask: 0,
        doors_open_mask: 0,
        windows_broken_mask: 0,
        lights_state_mask: 0,
        tire_burst_mask: 0,
        damage_flags: 0,
    };
    const WRECK: VehDamageSnapshot = VehDamageSnapshot { damage_flags: VEH_DMG_FLAG_WRECKED, ..WHOLE };

    #[test]
    fn that_it_is_whole_again_is_said_a_few_times_and_never_of_one_that_always_was() {
        let _alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        WHOLE_TO_SAY.store(0, Ordering::Relaxed);
        HARM_SAID_MS.store(0, Ordering::Relaxed);
        let says = |harm, now_ms| {
            let is = whole_is_said(harm, now_ms);
            if is {
                HARM_SAID_MS.store(now_ms, Ordering::Relaxed);
            }
            is
        };
        assert!(!says(WHOLE, 10_000) && !says(WRECK, 10_000));
        let said: Vec<u64> = (10_100..90_000).step_by(100).filter(|ms| says(WHOLE, *ms)).collect();
        assert_eq!(said, [10_100, 11_100, 12_100, 13_100, 18_100, 23_100, 28_100, 33_100, 38_100]);
        WHOLE_TO_SAY.store(0, Ordering::Relaxed);
    }

    #[test]
    fn a_new_car_after_a_wreck_is_told_to_be_whole() {
        let _alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        let _ = host_lobby(0, "Whole");
        let friend = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = COOP_RUNTIME.lock().unwrap().bind_port;
        let hello = CoopPacket { kind: PKT_HELLO, peer_id: 0x4150_7777, name: "Friend".to_owned(), ..CoopPacket::default() };
        friend.send_to(&hello.encode(), SocketAddr::from(([127, 0, 0, 1], port))).unwrap();
        std::thread::sleep(Duration::from_millis(15));
        let _ = tick_network_and_peers(&LocalCoopFrame::default());
        let [wreck, new, newer] = [0x3000_0000, 0x3100_0000, 0x3200_0000];
        assert!(!submit_local_veh_damage(new, WHOLE), "nobody heard of any harm");
        assert!(submit_local_veh_damage(wreck, WRECK));
        assert!(submit_local_veh_damage(new, WHOLE), "another, and that one is whole");
        assert!(!submit_local_veh_damage(new, WHOLE), "not at every update");
        // The wreck was taken away first, and for a while there was no vehicle at all.
        assert!(submit_local_veh_damage(wreck, WRECK));
        assert!(!submit_local_veh_damage(0, WHOLE));
        assert!(submit_local_veh_damage(newer, WHOLE));
        let _ = leave_lobby();
        let _ = drain_pending_despawns();
        let _ = drain_async_toasts();
    }
}
