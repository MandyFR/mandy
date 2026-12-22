// Leonida's checks on what the network brings to the co-op engine: included into `coop.rs` so they
// can read its session. Written for Leonida.
//
// The protocol is not encrypted and carries no signature: a packet says which player it speaks
// for, and the engine believed it from any address. These checks tie a player's number to where
// their packets come from (the relay's own word for it, the host of a direct session, the
// address a player joined from), so that a stranger who learned an address, or one player of the
// lobby, cannot speak for another player, for the host or for a server. A forged source address
// still passes: only encryption would stop that.

/// Where the engine's sockets listen: everywhere, or in the tests on this PC alone, from where
/// Windows lets nothing out to the network.
const ANY_V4: Ipv4Addr = if cfg!(test) { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
const ANY_V6: Ipv6Addr = if cfg!(test) { Ipv6Addr::LOCALHOST } else { Ipv6Addr::UNSPECIFIED };

/// The address of this PC on one of its networks, for a socket of that network: not in the tests
/// either, where Windows' firewall would ask the person at the PC about each new test program.
const fn on_adapter(ip: Ipv4Addr) -> Ipv4Addr {
    if cfg!(test) { Ipv4Addr::LOCALHOST } else { ip }
}

/// The relay of this PC's own rooms; the tests' is heard on this PC alone, as their sockets are.
fn own_relay(port: u16) -> std::io::Result<RelayServerHandle> {
    if cfg!(test) { RelayServerHandle::spawn_loopback(port) } else { RelayServerHandle::spawn_local(port) }
}

/// The player a packet speaks for. A kill notice names two and speaks for neither.
fn packet_speaker(packet: &MycpPacket) -> Option<u32> {
    match packet {
        MycpPacket::State(p) => Some(p.peer_id),
        MycpPacket::Event(p) => Some(p.peer_id),
        MycpPacket::WorldSync(p) => Some(p.host_peer_id),
        MycpPacket::StateBag(p) => Some(p.peer_id),
        MycpPacket::StorySync(p) => Some(p.peer_id),
        MycpPacket::PartySync(p) => Some(p.peer_id),
        MycpPacket::Chat(p) => Some(p.sender_peer_id),
        MycpPacket::Share(p) => Some(p.peer_id),
        MycpPacket::KillNotice(_) => None,
    }
}

/// Whether a packet is one only a dedicated server sends.
fn is_server_order(packet: &MycpPacket) -> bool {
    matches!(
        packet,
        MycpPacket::Event(CoopEvent {
            kind: CoopEventKind::ServerNotify { .. }
                | CoopEventKind::ServerTeleport { .. }
                | CoopEventKind::ServerWorldState { .. }
                | CoopEventKind::ServerSpawnVeh { .. }
                | CoopEventKind::ServerSetCash { .. }
                | CoopEventKind::WorldSyncAuthority { .. },
            ..
        })
    )
}

/// Whether the relay's word on who sent a forwarded packet agrees with the packet. The relay
/// checked `sender` against the address that player joined from.
fn relay_vouches_for(sender: u32, packet: &MycpPacket) -> bool {
    sender != 0
        && !is_server_order(packet)
        && packet_speaker(packet).is_none_or(|id| id == sender)
}

/// Players a direct host takes from one address: a household or a LAN party, not a flood.
const MAX_NEW_PEERS_PER_IP: usize = 4;

/// Whether this PC is the host of a direct session: anyone may knock at its port.
#[inline]
fn is_direct_host(rt: &CoopRuntime) -> bool {
    rt.mode == COOP_MODE_HOST && rt.relay_addr.is_none()
}

// A direct host answers a player with everybody's positions, many times the size of what it was
// sent: to an address somebody else wrote on a packet, that is a flood aimed at a stranger. So an
// address first has to answer. The protocol already has the question: the relay protocol's Ping,
// whose two numbers the engine sends back from the same port, whoever asks (Menyoo DX12 4.3.2 and
// the engines made from it do, as this one does). The numbers cannot be guessed: a keyed hash of
// the address and of the time. Nothing is kept of an address until it has answered, and the
// question (20 bytes) is far shorter than the position (160 bytes) that causes it.
//
// What is left: a PC that runs such an engine answers for its own address, so a stranger could
// have a host send to it. Menyoo's public relays answer too, and are refused by address.

/// An address that sent back what this host asked it, and when.
struct ProvenAddr {
    addr: SocketAddr,
    at_ms: u64,
}

/// How long an answer is good for: a player joins at the next packet.
const PROOF_KEPT_MS: u64 = 60_000;
/// How often the question changes; the one before is still taken.
const QUESTION_MS: u64 = 10_000;
/// Addresses kept, in all and of one IP address (each port is one).
const MAX_PROVEN: usize = 256;
const MAX_PROVEN_PER_IP: usize = 8;

/// This PC itself needs no proof, but in the tests of the proof: Windows takes no packet from the
/// network that says it comes from 127.0.0.1.
#[cfg(test)]
static PROVE_LOOPBACK: AtomicBool = AtomicBool::new(false);

fn needs_no_proof(ip: IpAddr) -> bool {
    #[cfg(test)]
    if PROVE_LOOPBACK.load(Ordering::Relaxed) {
        return false;
    }
    ip.is_loopback()
}

fn is_proven(rt: &CoopRuntime, src: SocketAddr, now_ms: u64) -> bool {
    needs_no_proof(src.ip())
        || rt
            .proven
            .iter()
            .any(|p| p.addr == src && now_ms.saturating_sub(p.at_ms) < PROOF_KEPT_MS)
}

/// The two numbers `addr` has to send back, in the period `period` of [`QUESTION_MS`].
fn address_question(addr: SocketAddr, period: u64) -> (u32, u64) {
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;
    static KEYS: std::sync::OnceLock<[RandomState; 2]> = std::sync::OnceLock::new();
    let keys = KEYS.get_or_init(|| [RandomState::new(), RandomState::new()]);
    let of = |key: &RandomState| key.hash_one((addr, period));
    (of(&keys[0]) as u32, of(&keys[1]))
}

/// What to ask `src`, whose packet [`direct_sender_ok`] refused, before it may join: `None` when
/// the packet does not ask to join, or the refusal had another reason.
fn address_challenge(
    rt: &CoopRuntime,
    src: SocketAddr,
    packet: &MycpPacket,
    now_ms: u64,
) -> Option<Vec<u8>> {
    let asks = matches!(packet, MycpPacket::State(p) if p.kind != PKT_BYE && p.peer_id != 0);
    if !asks || !is_direct_host(rt) || is_proven(rt, src, now_ms) || is_relay_ip(src.ip()) {
        return None;
    }
    let (nonce, client_ms) = address_question(src, now_ms / QUESTION_MS);
    Some(RelayMessage::Ping { nonce, client_ms }.encode())
}

fn is_relay_ip(ip: IpAddr) -> bool {
    is_official_relay_host(&ip.to_string())
}

/// Takes the answer `said` of `src`; false if it is not the one asked of that address lately.
fn take_address_proof(
    proven: &mut Vec<ProvenAddr>,
    src: SocketAddr,
    said: (u32, u64),
    now_ms: u64,
) -> bool {
    let period = now_ms / QUESTION_MS;
    if is_relay_ip(src.ip())
        || ![period, period.saturating_sub(1)]
            .into_iter()
            .any(|p| address_question(src, p) == said)
    {
        return false;
    }
    proven.retain(|p| p.addr != src && now_ms.saturating_sub(p.at_ms) < PROOF_KEPT_MS);
    // The oldest goes first: they are in the order of their answers.
    let of_ip = |p: &ProvenAddr| p.addr.ip() == src.ip();
    if proven.iter().filter(|p| of_ip(p)).count() >= MAX_PROVEN_PER_IP
        && let Some(oldest) = proven.iter().position(of_ip)
    {
        proven.remove(oldest);
    }
    if proven.len() >= MAX_PROVEN {
        proven.remove(0);
    }
    proven.push(ProvenAddr { addr: src, at_ms: now_ms });
    true
}

/// Whether the player whom the relay sees at `public` is on this PC's own network: the relay sees
/// both of us behind one address, or both at private ones (a relay on this network or VPN).
/// Anyone may have a private address on their own network.
fn on_our_network(rt: &CoopRuntime, public: Option<SocketAddr>) -> bool {
    let ip = |a: SocketAddr| canonicalize_socket_addr(a).ip();
    match (public.map(ip), rt.local_public_addr.to_peer_socket_addr().map(ip)) {
        (Some(theirs), Some(ours)) => {
            theirs == ours || (is_lan_or_vpn_ip(theirs) && is_lan_or_vpn_ip(ours))
        }
        _ => false,
    }
}

/// Whether a packet that came straight from `src` (not through the relay) may speak for whom it
/// names.
fn direct_sender_ok(rt: &CoopRuntime, src: SocketAddr, packet: &MycpPacket, now_ms: u64) -> bool {
    let ip = src.ip();
    let same_ip = |a: Option<SocketAddr>| {
        a.is_some_and(|a| canonicalize_socket_addr(a).ip() == ip)
    };
    // A guest of a direct session, or of a dedicated server, hears everybody through the host.
    if rt.relay_addr.is_none() && rt.mode == COOP_MODE_CLIENT {
        return same_ip(rt.host_addr) && (rt.is_dedicated_server || !is_server_order(packet));
    }
    if is_server_order(packet) {
        return false;
    }
    let Some(id) = packet_speaker(packet) else {
        // A kill notice: from an address of the session.
        return rt.peers.iter().any(|p| same_ip(Some(p.addr)) || same_ip(p.punch_public_addr));
    };
    if let Some(p) = rt.peers.iter().find(|p| p.peer_id == id) {
        let introduced = rt.relay_addr.is_some()
            && (same_ip(p.punch_public_addr)
                || same_ip(p.punch_lan_addr)
                // On the player's own network or VPN, an address has several faces.
                || (is_lan_or_vpn_ip(ip) && on_our_network(rt, p.punch_public_addr)));
        // A direct host goes on sending where it did until the player's new port has answered.
        let known = same_ip(Some(p.addr))
            && (!is_direct_host(rt) || src == p.addr || is_proven(rt, src, now_ms));
        return introduced || known;
    }
    if !matches!(packet, MycpPacket::State(_)) {
        return false;
    }
    if let Some(m) = rt.pending_punch_targets.iter().find(|m| m.peer_id == id) {
        return same_ip(Some(m.public_addr))
            || same_ip(m.lan_addr)
            || (is_lan_or_vpn_ip(ip) && on_our_network(rt, Some(m.public_addr)));
    }
    // A stranger at the port of a direct session's host: welcome, as the engine has it, once its
    // address has answered. A room's players are introduced by its relay, which asks for the
    // password: none comes unannounced.
    is_direct_host(rt)
        && is_proven(rt, src, now_ms)
        && (ip.is_loopback()
            || rt.peers.iter().filter(|p| same_ip(Some(p.addr))).count() < MAX_NEW_PEERS_PER_IP)
}

/// Whether a lobby's name and rules sent straight from `src` come from its host.
fn direct_meta_ok(rt: &CoopRuntime, src: SocketAddr) -> bool {
    let ip = src.ip();
    let same_ip = |a: Option<SocketAddr>| {
        a.is_some_and(|a| canonicalize_socket_addr(a).ip() == ip)
    };
    same_ip(rt.host_addr)
        || (rt.host_peer_id != 0
            && rt.peers.iter().any(|p| {
                p.peer_id == rt.host_peer_id
                    && (same_ip(Some(p.addr)) || same_ip(p.punch_public_addr))
            }))
}

/// Whether player `id` may speak for the host: the host itself, anyone while the host is not
/// known yet, or a dedicated server, which sorts that out before it forwards.
#[inline]
fn speaks_for_host(rt: &CoopRuntime, id: u32) -> bool {
    rt.is_dedicated_server || rt.host_peer_id == 0 || id == rt.host_peer_id
}

/// Whether the reported position packet is the host's. The flag alone is not proof: any player
/// can set it.
#[inline]
fn is_host_state(rt: &CoopRuntime, pkt: &CoopPacket) -> bool {
    let flagged = (pkt.flags & FLAG_IS_HOST) != 0;
    if rt.is_dedicated_server {
        flagged || (rt.host_peer_id != 0 && pkt.peer_id == rt.host_peer_id)
    } else if rt.host_peer_id != 0 {
        pkt.peer_id == rt.host_peer_id
    } else {
        flagged
    }
}

/// The address another player says it has on its own network, if it is one: a player must not make
/// the others send to an address of its choosing.
fn plausible_lan_addr(addr: WireAddr, public: Option<SocketAddr>) -> Option<SocketAddr> {
    let sa = canonicalize_socket_addr(addr.to_peer_socket_addr()?);
    let ip = sa.ip();
    (is_lan_or_vpn_ip(ip) || public.is_some_and(|p| canonicalize_socket_addr(p).ip() == ip))
        .then_some(sa)
}

/// How far from a player's character its explosions may be: a rocket's or a grenade's way.
const BLAST_REACH_M: f32 = 100.0;

/// Whether a packet is no explosion, or one near the character of the player it names.
fn blast_ok(rt: &CoopRuntime, packet: &MycpPacket) -> bool {
    let MycpPacket::Event(CoopEvent {
        peer_id,
        kind: CoopEventKind::Explosion { pos, .. } | CoopEventKind::ExplosionEx { pos, .. },
    }) = packet
    else {
        return true;
    };
    rt.peers.iter().find(|p| p.peer_id == *peer_id).is_some_and(|p| {
        p.has_valid_pose
            && (dist3(p.last_pos, *pos) <= BLAST_REACH_M
                || (p.in_vehicle && dist3(p.last_veh_pos, *pos) <= BLAST_REACH_M))
    })
}

/// How often a player's packets of one kind may take effect.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RxClass {
    /// Text and invitations: what fills the screen.
    Talk,
    /// Explosions, each a call into the title.
    Blast,
    /// Shots and hits: an automatic weapon's rate, for a carful of players.
    Shot,
    /// What a player makes appear: four lists, ten times a second at most, and what is asked.
    Share,
    /// Everything else.
    Any,
}

impl RxClass {
    fn of(packet: &MycpPacket) -> Self {
        match packet {
            MycpPacket::Chat(_) | MycpPacket::KillNotice(_) => Self::Talk,
            MycpPacket::Share(_) => Self::Share,
            MycpPacket::Event(e) => match e.kind {
                CoopEventKind::QuickChat { .. }
                | CoopEventKind::TeleportInvite { .. }
                | CoopEventKind::EmoteTrigger { .. }
                | CoopEventKind::SummonAll { .. } => Self::Talk,
                CoopEventKind::Explosion { .. } | CoopEventKind::ExplosionEx { .. } => Self::Blast,
                CoopEventKind::WeaponShot { .. }
                | CoopEventKind::Gunshot { .. }
                | CoopEventKind::DamageHit { .. }
                | CoopEventKind::WorldNpcDamage { .. } => Self::Shot,
                _ => Self::Any,
            },
            _ => Self::Any,
        }
    }

    const fn per_second(self) -> u16 {
        match self {
            Self::Talk => 12,
            // Four a second: the engine sends each twice, in case one is lost.
            Self::Blast => 8,
            Self::Shot => 160,
            Self::Share => 50,
            Self::Any => 600,
        }
    }
}

struct RxBudget {
    id: u32,
    class: RxClass,
    second: u64,
    used: u16,
}

/// Counts a packet against its player's budget; false drops it.
fn within_rx_budget(budgets: &mut Vec<RxBudget>, packet: &MycpPacket, now_ms: u64) -> bool {
    let id = packet_speaker(packet).unwrap_or(0);
    let class = RxClass::of(packet);
    let second = now_ms / 1000;
    if let Some(b) = budgets.iter_mut().find(|b| b.id == id && b.class == class) {
        if b.second != second {
            b.second = second;
            b.used = 0;
        }
        b.used = b.used.saturating_add(1);
        return b.used <= class.per_second();
    }
    if budgets.len() >= 512 {
        budgets.retain(|b| b.second == second);
        if budgets.len() >= 512 {
            return false;
        }
    }
    budgets.push(RxBudget { id, class, second, used: 1 });
    true
}

/// The most a vehicle's claim number may jump by: it grows by one a claim, and one near the top
/// of its range would keep everybody else from ever claiming the vehicle.
const MAX_CLAIM_JUMP: u32 = 4096;

/// Whether a player's word on who owns a vehicle is one it may give: for itself, and by a step.
fn veh_claim_ok(rt: &CoopRuntime, from: u32, veh_net_id: u64, owner: u32, epoch: u32) -> bool {
    let known = rt
        .veh_ownership
        .iter()
        .find(|r| r.veh_net_id == veh_net_id)
        .map_or(0, |r| r.epoch);
    (rt.is_dedicated_server || owner == from) && epoch <= known.saturating_add(MAX_CLAIM_JUMP)
}

/// An address for the log, which players post: enough to tell two apart, not to find anybody.
fn log_addr(addr: &str) -> String {
    match addr.parse::<SocketAddr>().map(|sa| sa.ip()) {
        Ok(ip) if is_lan_or_vpn_ip(ip) => "an address of this network".to_owned(),
        Ok(IpAddr::V4(v4)) if is_official_relay_host(&v4.to_string()) => addr.to_owned(),
        Ok(IpAddr::V4(v4)) => format!("{}.x.x.x", v4.octets()[0]),
        Ok(IpAddr::V6(_)) => "an IPv6 address".to_owned(),
        Err(_) => "an address".to_owned(),
    }
}

static BEACON_BUSY: AtomicBool = AtomicBool::new(false);

/// [`broadcast_lan_beacon_v2`] off the game's thread: it lists the network cards and opens a
/// socket on each, which can take longer than a frame.
fn send_lan_beacon(rt: &CoopRuntime, beacon: [u8; LAN_BEACON_SIZE]) {
    if cfg!(test) {
        broadcast_lan_beacon_v2(
            rt.beacon_tx_socket.as_ref(),
            rt.beacon_tx_v6_socket.as_ref(),
            &beacon,
        );
        return;
    }
    if BEACON_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let s4 = rt.beacon_tx_socket.as_ref().and_then(|s| s.try_clone().ok());
    let s6 = rt.beacon_tx_v6_socket.as_ref().and_then(|s| s.try_clone().ok());
    let started = std::thread::Builder::new()
        .name("leonida-lan-beacon".to_owned())
        .spawn(move || {
            broadcast_lan_beacon_v2(s4.as_ref(), s6.as_ref(), &beacon);
            BEACON_BUSY.store(false, Ordering::Release);
        });
    if started.is_err() {
        BEACON_BUSY.store(false, Ordering::Release);
    }
}

/// This PC's address on its network and when it was looked up.
static LAN_ADDR: Mutex<Option<(WireAddr, Instant)>> = Mutex::new(None);
static LAN_ADDR_BUSY: AtomicBool = AtomicBool::new(false);
const LAN_ADDR_FRESH: Duration = Duration::from_secs(30);

fn look_up_lan_addr() -> WireAddr {
    let found = if let Some(v4) = detect_local_ipv4() {
        WireAddr::v4(v4.octets(), 1)
    } else if let Some(v6) = detect_local_ipv6() {
        WireAddr::v6(v6.octets(), 1)
    } else {
        WireAddr::NONE
    };
    if let Ok(mut g) = LAN_ADDR.lock() {
        *g = Some((found, Instant::now()));
    }
    found
}

/// This PC's address on its network with `local_port`. Looking it up lists the network cards and
/// asks for the PC's own name, so only the first answer is waited for (creating and joining a room
/// look it up on their own thread); after that a stale one is refreshed in the background.
fn local_lan_wire_addr(local_port: u16) -> WireAddr {
    let known = LAN_ADDR.lock().ok().and_then(|g| *g);
    let addr = match known {
        Some((addr, at)) if !cfg!(test) => {
            if at.elapsed() > LAN_ADDR_FRESH && !LAN_ADDR_BUSY.swap(true, Ordering::AcqRel) {
                let started = std::thread::Builder::new()
                    .name("leonida-lan-addr".to_owned())
                    .spawn(|| {
                        look_up_lan_addr();
                        LAN_ADDR_BUSY.store(false, Ordering::Release);
                    });
                if started.is_err() {
                    LAN_ADDR_BUSY.store(false, Ordering::Release);
                }
            }
            addr
        }
        _ => look_up_lan_addr(),
    };
    if addr.family == WireAddr::NONE.family {
        WireAddr::NONE
    } else {
        WireAddr { port: local_port, ..addr }
    }
}

/// How far from its last known place a moving vehicle's driver may be for a packet that has them
/// on foot to be a slip (the engine holds one for [`DRIVER_EXIT_JITTER_GRACE_MS`]): the 2.5 m from
/// a vehicle's middle to its driver, and the way the vehicle itself went since. Without that way a
/// helicopter at 40 m/s, whose packets come every 66 ms from 150 m on, was 2.6 m further by the
/// next one, and its pilot was put out of it in the air and back in.
fn driver_blip_reach_m(speed_mps: f32) -> f32 {
    2.5 + speed_mps.clamp(0.0, 120.0) * (DRIVER_EXIT_JITTER_GRACE_MS as f32 / 1000.0)
}

/// How long ago this PC's own boat was where another player saw it when they said where they stand
/// on it: the way there and back, and what each side waits to smooth what it hears. `None` when the
/// session is busy.
pub fn deck_echo_ms(peer_id: u32) -> Option<u64> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let peer = rt.peers.iter().find(|p| p.peer_id == peer_id)?;
    let wait = peer.net_jitter.interp_delay_u32().clamp(60, 180);
    Some(u64::from(rt.last_rtt_ms.unwrap_or(0).min(1_000) + 2 * wait))
}

#[cfg(test)]
mod leonida_rx_tests {
    use super::*;

    use menyoo_mp_proto::COOP_STATE_PACKET_SIZE;

    const HOST: u32 = 10;
    const GUEST: u32 = 20;
    const STRANGER: u32 = 30;
    const NOW: u64 = 500_000;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn state(id: u32, flags: u16) -> MycpPacket {
        MycpPacket::State(CoopPacket { kind: PKT_STATE, peer_id: id, flags, ..Default::default() })
    }

    fn event(id: u32, kind: CoopEventKind) -> MycpPacket {
        MycpPacket::Event(CoopEvent { peer_id: id, kind })
    }

    fn cash(id: u32) -> MycpPacket {
        event(id, CoopEventKind::ServerSetCash { cash: 0, bank: 0 })
    }

    fn session(mode: u8) -> CoopRuntime {
        let mut rt = CoopRuntime::new();
        rt.mode = mode;
        rt.local_peer_id = if mode == COOP_MODE_HOST { HOST } else { GUEST };
        rt.host_peer_id = HOST;
        rt
    }

    /// `from` answers what the host asks it.
    fn prove(rt: &mut CoopRuntime, from: SocketAddr, now_ms: u64) {
        let ask = address_challenge(rt, from, &state(STRANGER, 0), now_ms).expect("asked");
        let Some(RelayMessage::Ping { nonce, client_ms }) = RelayMessage::decode(&ask) else {
            panic!("the question is the protocol's Ping");
        };
        assert!(take_address_proof(&mut rt.proven, from, (nonce, client_ms), now_ms));
    }

    #[test]
    fn a_stranger_joins_only_from_an_address_that_answers() {
        let mut rt = session(COOP_MODE_HOST);
        let (here, there) = (addr("198.51.100.9:4000"), addr("198.51.100.9:4001"));
        let hello = state(STRANGER, 0);
        let ask = address_challenge(&rt, here, &hello, NOW).expect("asked");
        assert!(ask.len() * 3 < COOP_STATE_PACKET_SIZE, "{} bytes", ask.len());
        let said = address_question(here, NOW / QUESTION_MS);
        // Not guessed, not another port's, and not for ever.
        assert!(!take_address_proof(&mut rt.proven, here, (said.0, said.1 ^ 1), NOW));
        assert!(!take_address_proof(&mut rt.proven, here, (said.0 ^ 1, said.1), NOW));
        assert!(!take_address_proof(&mut rt.proven, there, said, NOW));
        assert!(!take_address_proof(&mut rt.proven, here, said, NOW + 2 * QUESTION_MS));
        assert!(rt.proven.is_empty() && !direct_sender_ok(&rt, here, &hello, NOW));
        // The answer to the question before is still good.
        let now = NOW + QUESTION_MS;
        assert!(take_address_proof(&mut rt.proven, here, said, now));
        assert!(direct_sender_ok(&rt, here, &hello, now));
        assert!(!direct_sender_ok(&rt, there, &hello, now));
        assert!(address_challenge(&rt, here, &hello, now).is_none(), "asked no more");
        assert!(!direct_sender_ok(&rt, here, &hello, now + PROOF_KEPT_MS));
    }

    #[test]
    fn only_who_asks_to_join_a_direct_host_is_asked_anything() {
        let mut rt = session(COOP_MODE_HOST);
        let from = addr("198.51.100.9:4000");
        let hello = state(STRANGER, 0);
        let bye = CoopPacket { kind: PKT_BYE, peer_id: STRANGER, ..Default::default() };
        assert!(address_challenge(&rt, from, &MycpPacket::State(bye), NOW).is_none());
        assert!(address_challenge(&rt, from, &cash(0), NOW).is_none());
        // A public relay echoes whatever it is asked: its address proves nothing.
        let relay = addr(OFFICIAL_PUBLIC_RELAY_ADDR);
        assert!(address_challenge(&rt, relay, &hello, NOW).is_none());
        let said = address_question(relay, NOW / QUESTION_MS);
        assert!(!take_address_proof(&mut rt.proven, relay, said, NOW));
        rt.relay_addr = Some(relay);
        assert!(address_challenge(&rt, from, &hello, NOW).is_none(), "a room");
        rt.relay_addr = None;
        rt.mode = COOP_MODE_CLIENT;
        assert!(address_challenge(&rt, from, &hello, NOW).is_none(), "a guest");
    }

    #[test]
    fn the_answers_kept_are_few_and_the_newest() {
        let mut proven = Vec::new();
        let answer = |proven: &mut Vec<ProvenAddr>, ip: Ipv4Addr, port| {
            let src = SocketAddr::from((ip, port));
            let said = address_question(src, NOW / QUESTION_MS);
            assert!(take_address_proof(proven, src, said, NOW));
        };
        for port in 1..=100 {
            answer(&mut proven, Ipv4Addr::new(198, 51, 100, 9), port);
            assert!(proven.len() <= MAX_PROVEN_PER_IP);
        }
        for i in 0..2_000u32 {
            answer(&mut proven, Ipv4Addr::from(0x0808_0000 + i), 7);
            assert!(proven.len() <= MAX_PROVEN);
        }
        assert_eq!(proven.last().unwrap().addr, addr("8.8.7.207:7"));
    }

    /// Hosts for the test and leaves at its end; the engine has one session at a time.
    struct Hosted {
        host: SocketAddr,
        _alone: std::sync::MutexGuard<'static, ()>,
    }

    impl Hosted {
        fn start() -> Self {
            let alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let _ = leave_lobby();
            let (_, port) = host_lobby_ephemeral("Host").expect("host");
            Self { host: SocketAddr::from(([127, 0, 0, 1], port)), _alone: alone }
        }

        /// `bytes` from `guest`, and a step of the host.
        fn hear(&self, guest: &UdpSocket, bytes: &[u8]) -> CoopTickActions {
            guest.send_to(bytes, self.host).expect("send");
            std::thread::sleep(Duration::from_millis(4));
            tick_network_and_peers(&LocalPlayerSnapshot { pos: SPOT, ..Default::default() })
        }
    }

    impl Drop for Hosted {
        fn drop(&mut self) {
            PROVE_LOOPBACK.store(false, Ordering::Relaxed);
            let _ = leave_lobby();
            let _ = drain_pending_despawns();
        }
    }

    const SPOT: [f32; 3] = [210.0, 300.0, 18.0];

    fn guest_socket() -> UdpSocket {
        let s = UdpSocket::bind("127.0.0.1:0").expect("bind");
        s.set_read_timeout(Some(Duration::from_millis(30))).expect("timeout");
        s
    }

    /// The guest's packet number `seq`, `ahead` metres from the host along X.
    fn guest_at(kind: u8, seq: u16, ahead: f32) -> CoopPacket {
        CoopPacket {
            kind,
            peer_id: GUEST,
            name: "Guest".into(),
            pos: [SPOT[0] + ahead, SPOT[1], SPOT[2]],
            seq,
            tx_stamp_ms: 1_000 + u32::from(seq) * 33,
            ..Default::default()
        }
    }

    /// The guest at the controls of a helicopter at 40 m/s, two of their packets 66 ms apart.
    fn pilot_at(seq: u16, ahead: f32) -> CoopPacket {
        let at = guest_at(PKT_STATE, seq, ahead);
        CoopPacket {
            flags: FLAG_IN_VEHICLE,
            action_flags: ACT_IN_VEH,
            seat_idx: 0,
            veh_model: 0xDEAD_BEEF,
            veh_pos: [at.pos[0] - 1.8, at.pos[1], at.pos[2]],
            veh_pitch_deg: -15.0,
            vel: [40.0, 0.0, 0.0],
            tx_stamp_ms: 1_000 + u32::from(seq) * 66,
            ..at
        }
    }

    #[test]
    fn one_packet_on_foot_does_not_put_a_pilot_out_in_the_air() {
        const PILOT: u64 = 0x7_1111_0000;
        const HELICOPTER: u64 = 0x7_8888_0000;
        let hosted = Hosted::start();
        let guest = guest_socket();
        hosted.hear(&guest, &pilot_at(1, 0.0).encode());
        hosted.hear(&guest, &pilot_at(2, 2.64).encode());
        set_peer_synced_state(GUEST, PILOT, HELICOPTER, 0xDEAD_BEEF, 0);

        // The seat not read for a moment: where the pilot is, on foot, 2.64 m further on.
        let slip = |seq, ahead| CoopPacket {
            tx_stamp_ms: 1_000 + u32::from(seq) * 66,
            ..guest_at(PKT_STATE, seq, ahead)
        };
        let held = hosted.hear(&guest, &slip(3, 5.28).encode());
        let p = &held.peers[0];
        assert!(p.in_vehicle && p.spawned_veh_ptr == HELICOPTER && p.parked_veh_ptr == 0);
        let last = COOP_RUNTIME.lock().unwrap().peers[0].last_veh_pitch_deg;
        assert!((last + 15.0).abs() < 0.1, "the helicopter keeps its own pose, not {last}");
        let after = hosted.hear(&guest, &pilot_at(4, 7.92).encode());
        assert!(after.peers[0].in_vehicle && after.peers[0].spawned_veh_ptr == HELICOPTER);

        // Out for good: too far behind to be at the controls.
        let out = hosted.hear(&guest, &slip(5, -10.0).encode());
        let p = &out.peers[0];
        assert!(!p.in_vehicle && p.spawned_veh_ptr == 0 && p.parked_veh_ptr == HELICOPTER);
    }

    #[test]
    fn a_slip_reaches_as_far_as_the_vehicle_went_and_no_further() {
        assert_eq!(driver_blip_reach_m(0.0), 2.5);
        assert!((driver_blip_reach_m(40.0) - 9.7).abs() < 0.01);
        assert!(driver_blip_reach_m(1e9) < 25.0);
    }

    #[test]
    fn a_vehicle_is_not_claimed_by_another_when_only_its_own_player_has_it() {
        const STAND_IN: u64 = 0x7_9999_0000;
        let hosted = Hosted::start();
        hosted.hear(&guest_socket(), &pilot_at(1, 0.0).encode());
        set_peer_synced_state(GUEST, 0, STAND_IN, 0xCAFE, 0);
        assert!(is_veh_ptr_claimed_by_any_peer(STAND_IN));
        assert!(!is_veh_ptr_claimed_by_other(STAND_IN, GUEST));
        assert!(is_veh_ptr_claimed_by_other(STAND_IN, STRANGER));
    }

    /// The host as an address that does not answer sees it, then as one that does.
    #[test]
    fn a_direct_host_sends_a_silent_address_next_to_nothing() {
        let hosted = Hosted::start();
        PROVE_LOOPBACK.store(true, Ordering::Relaxed);
        let mut buf = [0u8; 2048];

        // Somebody else's address: it hears questions, a small part of what was sent in its name.
        let silent = guest_socket();
        let (mut sent, mut heard) = (0, 0);
        for seq in 0..30 {
            let packet = guest_at(if seq % 10 == 0 { PKT_HELLO } else { PKT_STATE }, seq, 2.0).encode();
            sent += packet.len();
            assert!(hosted.hear(&silent, &packet).peers.is_empty());
        }
        while let Ok(n) = silent.recv(&mut buf) {
            let ask = RelayMessage::decode(&buf[..n]);
            assert!(matches!(ask, Some(RelayMessage::Ping { .. })), "{ask:?}");
            heard += n;
        }
        assert!(heard > 0 && heard * 3 < sent, "{heard} bytes for {sent}");

        // A guest as the engines are: it sends the question's numbers back, and is in.
        let guest = guest_socket();
        assert!(hosted.hear(&guest, &guest_at(PKT_HELLO, 0, 2.0).encode()).peers.is_empty());
        let n = guest.recv(&mut buf).expect("asked");
        let Some(RelayMessage::Ping { nonce, client_ms }) = RelayMessage::decode(&buf[..n]) else {
            panic!("not the question");
        };
        let _ = hosted.hear(&guest, &RelayMessage::Pong { nonce, client_ms }.encode());
        assert_eq!(hosted.hear(&guest, &guest_at(PKT_STATE, 1, 2.0).encode()).peers.len(), 1);
    }

    /// The other half: as a guest, this engine sends a host's question back as it was, from the
    /// port it plays from.
    #[test]
    fn a_guest_answers_the_question_of_its_host() {
        let _alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        let host = UdpSocket::bind("127.0.0.1:0").expect("bind");
        host.set_read_timeout(Some(Duration::from_millis(500))).expect("timeout");
        join_lobby(&host.local_addr().expect("address").to_string(), "Guest").expect("join");
        let mut buf = [0u8; 2048];
        let (n, guest) = host.recv_from(&mut buf).expect("its hello");
        assert_eq!(n, COOP_STATE_PACKET_SIZE);
        const ODD: u64 = u64::MAX - 5;
        let ask = RelayMessage::Ping { nonce: 0xDEAD_BEEF, client_ms: ODD };
        host.send_to(&ask.encode(), guest).expect("send");
        std::thread::sleep(Duration::from_millis(5));
        let _ = tick_network_and_peers(&LocalPlayerSnapshot { pos: SPOT, ..Default::default() });
        let answered = (0..8).any(|_| {
            host.recv_from(&mut buf).is_ok_and(|(n, src)| {
                src == guest
                    && matches!(
                        RelayMessage::decode(&buf[..n]),
                        Some(RelayMessage::Pong { nonce: 0xDEAD_BEEF, client_ms: ODD })
                    )
            })
        });
        let _ = leave_lobby();
        assert!(answered);
    }

    /// A player whose router gives it another port is heard again once that port has answered; the
    /// host sends there only then.
    #[test]
    fn a_players_new_port_answers_before_it_is_believed() {
        let hosted = Hosted::start();
        let guest = guest_socket();
        assert_eq!(hosted.hear(&guest, &guest_at(PKT_STATE, 1, 2.0).encode()).peers.len(), 1);
        let mut rt = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        rt.peers[0].addr = addr("203.0.113.5:4000");
        let (old, new) = (addr("203.0.113.5:4000"), addr("203.0.113.5:4001"));
        assert!(direct_sender_ok(&rt, old, &state(GUEST, 0), NOW));
        assert!(!direct_sender_ok(&rt, new, &state(GUEST, 0), NOW));
        prove(&mut rt, new, NOW);
        assert!(direct_sender_ok(&rt, new, &state(GUEST, 0), NOW));
        // Another address does not take the player over, answer or not.
        let other = addr("198.51.100.9:4000");
        prove(&mut rt, other, NOW);
        assert!(!direct_sender_ok(&rt, other, &state(GUEST, 0), NOW));
    }

    /// An old packet sent again changes nothing: not the position, not who is there; and one
    /// caught on the way does not work from elsewhere.
    #[test]
    fn an_old_packet_sent_again_changes_nothing() {
        let hosted = Hosted::start();
        let guest = guest_socket();
        let ahead = || {
            let rt = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(rt.peers.len(), 1);
            (rt.peers[0].last_pos[0] - SPOT[0], rt.peers[0].last_seq, rt.peers[0].addr)
        };
        let packets: Vec<_> =
            (1..=30u16).map(|seq| guest_at(PKT_STATE, seq, f32::from(seq)).encode()).collect();
        for p in &packets {
            let _ = hosted.hear(&guest, p);
        }
        let now = ahead();
        assert!((now.0 - 30.0).abs() < 0.1 && now.1 == Some(30), "{now:?}");
        // The last, one just before it, and one from long before.
        for old in [29, 27, 2] {
            let _ = hosted.hear(&guest, &packets[old]);
            assert_eq!(ahead(), now, "packet {}", old + 1);
        }
        let thief = packets[29];
        let packet = MycpPacket::decode(&thief).expect("a state");
        let mut rt = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        rt.peers[0].addr = addr("203.0.113.5:4000");
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:4000"), &packet, NOW));
    }

    #[test]
    fn a_player_blows_up_what_is_near_it_and_not_all_the_time() {
        let hosted = Hosted::start();
        let guest = guest_socket();
        let _ = hosted.hear(&guest, &guest_at(PKT_STATE, 1, 2.0).encode());
        let boom = |id, ahead: f32, tag: i32| CoopEvent {
            peer_id: id,
            kind: CoopEventKind::ExplosionEx {
                pos: [SPOT[0] + ahead, SPOT[1], SPOT[2]],
                explosion_tag: tag,
                dmg_scale: 1.0,
            },
        };
        {
            let rt = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
            let ok = |e| blast_ok(&rt, &MycpPacket::Event(e));
            assert!(ok(boom(GUEST, 60.0, 0)) && !ok(boom(GUEST, 150.0, 0)));
            assert!(!ok(boom(STRANGER, 2.0, 0)), "nobody's");
            let old = CoopEventKind::Explosion { pos: [SPOT[0] + 150.0, SPOT[1], SPOT[2]], tag: 0 };
            assert!(!ok(CoopEvent { peer_id: GUEST, kind: old }));
        }
        assert!(hosted.hear(&guest, &boom(GUEST, 150.0, 0).encode()).incoming_explosions.is_empty());
        assert_eq!(hosted.hear(&guest, &boom(GUEST, 9.0, 0).encode()).incoming_explosions.len(), 1);
        let (mut budget, e) = (Vec::new(), MycpPacket::Event(boom(GUEST, 9.0, 0)));
        let passed = (0..200).filter(|_| within_rx_budget(&mut budget, &e, 5_000)).count();
        assert!((2..=10).contains(&passed), "{passed} in a second");
    }

    /// A private address is on every network: it speaks for a player of ours only.
    #[test]
    fn a_private_address_is_a_neighbours_only_when_the_player_is_one() {
        let mut rt = session(COOP_MODE_CLIENT);
        rt.relay_addr = Some(addr(OFFICIAL_PUBLIC_RELAY_ADDR));
        rt.local_public_addr = WireAddr::v4([198, 51, 100, 7], 5000);
        rt.pending_punch_targets.push(PendingPunchMeta {
            peer_id: HOST,
            public_addr: addr("203.0.113.5:4000"),
            lan_addr: None,
            nat_type: NAT_UNKNOWN,
            last_tx_ms: 0,
            burst_count: 0,
        });
        let near = addr("192.168.1.66:4000");
        let ok = |rt: &CoopRuntime| direct_sender_ok(rt, near, &state(HOST, 0), NOW);
        assert!(!ok(&rt), "the player is elsewhere");
        rt.pending_punch_targets[0].lan_addr = Some(addr("192.168.1.66:7788"));
        assert!(ok(&rt), "the address the player gave as its own (a VPN's)");
        rt.pending_punch_targets[0].lan_addr = None;
        rt.pending_punch_targets[0].public_addr = addr("198.51.100.7:4100");
        assert!(ok(&rt), "behind our router");
        // A relay on this network sees private addresses; ours has to be one too.
        rt.pending_punch_targets[0].public_addr = addr("192.168.1.20:4100");
        assert!(!ok(&rt));
        rt.local_public_addr = WireAddr::v4([192, 168, 1, 30], 5000);
        assert!(ok(&rt));
        rt.local_public_addr = WireAddr::NONE;
        assert!(!ok(&rt), "not known: no");
    }

    #[test]
    fn a_guest_of_a_direct_session_only_hears_its_host() {
        let mut rt = session(COOP_MODE_CLIENT);
        rt.host_addr = Some(addr("203.0.113.5:7788"));
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:7788"), &state(HOST, 0), NOW));
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:9000"), &state(STRANGER, 0), NOW), "forwarded");
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:7788"), &state(HOST, 0), NOW));
        // A server's orders: from a dedicated server only, and only from its address.
        assert!(!direct_sender_ok(&rt, addr("203.0.113.5:7788"), &cash(0), NOW));
        rt.is_dedicated_server = true;
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:7788"), &cash(0), NOW));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:7788"), &cash(0), NOW));
    }

    #[test]
    fn a_relay_only_vouches_for_the_player_it_heard() {
        assert!(relay_vouches_for(HOST, &state(HOST, 0)));
        assert!(!relay_vouches_for(GUEST, &state(HOST, 0)));
        assert!(!relay_vouches_for(0, &state(0, 0)));
        assert!(!relay_vouches_for(GUEST, &cash(0)));
        assert!(!relay_vouches_for(GUEST, &cash(GUEST)));
    }

    #[test]
    fn in_a_room_a_direct_packet_needs_the_address_the_relay_named() {
        let mut rt = session(COOP_MODE_CLIENT);
        rt.relay_addr = Some(addr("147.224.15.4:27019"));
        rt.pending_punch_targets.push(PendingPunchMeta {
            peer_id: HOST,
            public_addr: addr("203.0.113.5:4000"),
            lan_addr: None,
            nat_type: NAT_UNKNOWN,
            last_tx_ms: 0,
            burst_count: 0,
        });
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:4001"), &state(HOST, 0), NOW));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:4000"), &state(HOST, 0), NOW));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:4000"), &state(STRANGER, 0), NOW));
        assert!(!direct_sender_ok(&rt, addr("203.0.113.5:4000"), &cash(0), NOW));
    }

    #[test]
    fn a_room_keeps_out_who_knocks_at_the_hosts_own_port() {
        let mut rt = session(COOP_MODE_HOST);
        let from = addr("198.51.100.9:4000");
        assert!(!direct_sender_ok(&rt, from, &state(STRANGER, 0), NOW), "not proven yet");
        prove(&mut rt, from, NOW);
        assert!(direct_sender_ok(&rt, from, &state(STRANGER, 0), NOW));
        // Nobody acts in the game before having joined it.
        let boom = event(STRANGER, CoopEventKind::Explosion { pos: [1.0; 3], tag: 0 });
        assert!(!direct_sender_ok(&rt, from, &boom, NOW));
        rt.relay_addr = Some(addr("147.224.15.4:27019"));
        assert!(!direct_sender_ok(&rt, from, &state(STRANGER, 0), NOW));
    }

    #[test]
    fn the_host_flag_is_not_proof_of_being_the_host() {
        let rt = session(COOP_MODE_CLIENT);
        let pkt = |id| CoopPacket { peer_id: id, flags: FLAG_IS_HOST, ..Default::default() };
        assert!(is_host_state(&rt, &pkt(HOST)));
        assert!(!is_host_state(&rt, &pkt(STRANGER)));
        assert!(speaks_for_host(&rt, HOST) && !speaks_for_host(&rt, STRANGER));
    }

    #[test]
    fn a_player_cannot_send_the_others_to_an_address_of_its_choosing() {
        let public = Some(addr("203.0.113.5:4000"));
        let of = |ip| plausible_lan_addr(WireAddr::v4(ip, 7788), public);
        assert!(of([192, 168, 1, 20]).is_some());
        assert!(of([203, 0, 113, 5]).is_some(), "no router in between");
        assert!(of([8, 8, 8, 8]).is_none());
        assert!(of([192, 168, 1, 255]).is_none());
    }

    #[test]
    fn a_flood_of_chat_or_explosions_is_cut_and_an_honest_second_is_not() {
        let mut b = Vec::new();
        let chat = event(GUEST, CoopEventKind::QuickChat { sender: "x".into(), text: "y".into() });
        let passed = (0..500).filter(|_| within_rx_budget(&mut b, &chat, 5_000)).count();
        assert_eq!(passed, usize::from(RxClass::Talk.per_second()));
        assert!(within_rx_budget(&mut b, &chat, 6_000), "the next second");
        // The game sends at most 60 positions a second.
        assert!((0..60).all(|_| within_rx_budget(&mut b, &state(GUEST, 0), 5_000)));
        for id in 0..5_000 {
            within_rx_budget(&mut b, &state(id, 0), 5_000);
        }
        assert!(b.len() <= 512);
    }

    #[test]
    fn a_vehicle_is_claimed_for_oneself_and_by_steps() {
        let rt = session(COOP_MODE_HOST);
        assert!(veh_claim_ok(&rt, GUEST, 9, GUEST, 1));
        assert!(!veh_claim_ok(&rt, GUEST, 9, STRANGER, 1));
        assert!(!veh_claim_ok(&rt, GUEST, 9, GUEST, u32::MAX));
    }

    #[test]
    fn the_log_holds_no_players_address() {
        assert!(!log_addr("203.0.113.5:7788").contains("113"));
        assert!(!log_addr("[2001:db8::7]:7788").contains("db8"));
        assert!(!log_addr("192.168.1.20:7788").contains("192"));
        assert_eq!(log_addr(OFFICIAL_PUBLIC_RELAY_ADDR), OFFICIAL_PUBLIC_RELAY_ADDR);
    }
    /// One of each packet by which `id` would do something to the host's game.
    fn all_a_player_may_ask(id: u32, seq: u16) -> Vec<Vec<u8>> {
        use menyoo_mp_proto::{Offer, OfferKind, ShareMsg, SharePacket, Thing, ThingKind};
        let share = |msg| SharePacket { peer_id: id, seq, msg }.encode();
        let event = |kind| CoopEvent { peer_id: id, kind }.encode().to_vec();
        let party = |msg| PartySyncPacket { peer_id: id, seq, flags: 0, msg }.encode();
        let car = Thing { id: 1, model: 7, pos: SPOT, ..Thing::default() };
        let offer = Offer { kind: OfferKind::Money, item: 0, amount: 5 };
        let host = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).local_peer_id;
        let damage = 10.0 + f32::from(seq);
        vec![
            share(ShareMsg::Things { kind: ThingKind::Vehicle, things: vec![car] }),
            share(ShareMsg::Offer { to: host, id: seq, offer }),
            event(CoopEventKind::WorldNpcDamage { net_ent_id: 5, damage, weapon_hash: 1, lethal: false }),
            event(CoopEventKind::WorldVehDamage { ws_net_id: 5, hp_delta: damage, flags: 0 }),
            event(CoopEventKind::SummonAll { pos: SPOT }),
            event(CoopEventKind::CutsceneStart {
                scene_hash: 9,
                playback_list_hash: 0,
                time_ms: 0,
                origin: SPOT,
                yaw_deg: 0.0,
            }),
            party(PartySyncMsg::ChaosEventBroadcast { event_id: 10, seed: 1, duration_ms: 5_000, interval_ms: 0 }),
            party(PartySyncMsg::SpoonerPropBatch {
                batch_id: 1,
                chunk_index: 0,
                clear_existing: false,
                props: vec![SpoonerPropEntry { model_hash: 3, pos: SPOT, rot_deg: [0.0; 3] }],
            }),
        ]
    }

    /// How many of those did something.
    fn done(a: &CoopTickActions) -> usize {
        a.shared.len()
            + a.world_npc_damage.len()
            + a.world_veh_damage_from_guest.len()
            + a.party_chaos_events.len()
            + a.party_spooner_batches.len()
            + a.partner_control.len()
            + usize::from(a.summon_pos.is_some())
            + usize::from(a.sync_wanted_level.is_some())
            + usize::from(a.synced_radio_station.is_some())
            + usize::from(a.cutscene_cmd.is_some() || a.cutscene_paused || a.script_cam_fallback.is_some())
    }

    /// In a process of its own ([`with_everything_shared_only_the_players_there_are_heard`]):
    /// Leonida's limits are on or off for all of one.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_only_the_players_there_are_heard() {
        crate::guard::set(true);
        assert!(crate::guard::everything(), "as it is by itself");
        let hosted = Hosted::start();
        let hear = |from: &UdpSocket, bytes: &[u8]| {
            let mut a = hosted.hear(from, bytes);
            crate::guard::keep(&mut a);
            a
        };
        let mut seq = 0;
        let mut ask = |from: &UdpSocket, id: u32| {
            seq += 1;
            all_a_player_may_ask(id, seq).iter().map(|p| done(&hear(from, p))).sum::<usize>()
        };

        // Somebody who only knocked: their address has not answered, whatever name they say.
        PROVE_LOOPBACK.store(true, Ordering::Relaxed);
        let stranger = guest_socket();
        let a = hear(&stranger, &guest_at(PKT_STATE, 1, 2.0).encode());
        assert!(a.peers.is_empty() && ask(&stranger, GUEST) == 0 && ask(&stranger, STRANGER) == 0);
        PROVE_LOOPBACK.store(false, Ordering::Relaxed);

        // A player who came in: what a guest may do is done, and nothing of what is a host's.
        let guest = guest_socket();
        assert_eq!(hear(&guest, &guest_at(PKT_STATE, 2, 2.0).encode()).peers.len(), 1);
        assert_eq!(ask(&guest, GUEST), 4, "a car, a gift, and two hits on what is the host's");

        // In the name of somebody else: from another address, and the player who is in as another
        // one, as the host, as nobody.
        let host = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).local_peer_id;
        // (All the addresses here are this PC's: that one has not answered.)
        PROVE_LOOPBACK.store(true, Ordering::Relaxed);
        assert_eq!(ask(&stranger, GUEST), 0);
        PROVE_LOOPBACK.store(false, Ordering::Relaxed);
        for id in [STRANGER, host, 0] {
            assert_eq!(ask(&guest, id), 0, "{id:#x}");
        }
        assert_eq!(ask(&guest, GUEST), 4, "still in");

        // Gone: what still arrives of them does nothing.
        assert!(hear(&guest, &guest_at(PKT_BYE, 3, 2.0).encode()).peers.is_empty());
        assert_eq!(ask(&guest, GUEST), 0);
    }

    /// In a process of its own too: this player is the guest, of a host that is a socket.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_a_guest_is_taken_along_only_when_everything_is_shared() {
        use menyoo_mp_proto::OfferKind;
        crate::guard::set(true);
        const HOST: u32 = 0x5354_4F02;
        const PLACE: [f32; 3] = [600.0, 300.0, 18.0];
        let host = guest_socket();
        join_lobby(&host.local_addr().unwrap().to_string(), "Guest").expect("join");
        // What the engine does when the application attaches it.
        set_accept_summons(true);
        let mut buf = [0u8; 2048];
        let (mut seq, mut to) = (0, None);
        let mut step = |kind: Option<CoopEventKind>| {
            seq += 1;
            while let Ok((_, src)) = host.recv_from(&mut buf) {
                to = Some(src);
            }
            if let Some(to) = to {
                let flags = FLAG_IS_HOST;
                let state = CoopPacket { peer_id: HOST, pos: PLACE, flags, ..guest_at(PKT_STATE, seq, 0.0) };
                let _ = host.send_to(&state.encode(), to);
                if let Some(kind) = kind {
                    let _ = host.send_to(&CoopEvent { peer_id: HOST, kind }.encode(), to);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
            let mut a = tick_network_and_peers(&LocalPlayerSnapshot { pos: SPOT, ..Default::default() });
            crate::guard::keep(&mut a);
            a
        };
        let come = |a: &CoopTickActions| {
            a.shared.iter().any(|c| match c.msg {
                menyoo_mp_proto::ShareMsg::Offer { offer, .. } => c.peer_id == HOST && offer.kind == OfferKind::Come,
                _ => false,
            })
        };
        assert!((0..40).any(|_| !step(None).peers.is_empty()), "never met");
        let summon = || Some(CoopEventKind::SummonAll { pos: PLACE });
        let taken = (0..8).map(|_| step(summon())).filter(|a| a.summon_pos.is_some() && !come(a)).count();
        assert_eq!(taken, 1, "taken along, once");
        // An invitation of the original engine is a question, whatever is shared.
        let invite = step(Some(CoopEventKind::TeleportInvite { pos: PLACE }));
        assert!(come(&invite) && invite.summon_pos.is_none());
        // Without it « everybody here » is one too.
        crate::guard::set_everything(false);
        COOP_RUNTIME.lock().unwrap().last_summon_rx_ms = 0;
        let all: Vec<_> = (0..8).map(|_| step(summon())).collect();
        assert!(all.iter().all(|a| a.summon_pos.is_none()) && all.iter().any(come));
        let _ = leave_lobby();
    }

    /// Runs one of the tests above that needs a process of its own.
    fn alone(test: &str) {
        let run = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", "--ignored", &format!("coop::leonida_rx_tests::{test}")])
            .output()
            .expect("run");
        let said = String::from_utf8_lossy(&run.stdout);
        let why = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    #[test]
    fn with_everything_shared_only_the_players_there_are_heard() {
        alone("alone_only_the_players_there_are_heard");
    }

    #[test]
    fn being_taken_along_is_a_question_unless_everything_is_shared() {
        alone("alone_a_guest_is_taken_along_only_when_everything_is_shared");
    }
}
