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

/// Whether a packet that came straight from `src` (not through the relay) may speak for whom it
/// names.
fn direct_sender_ok(rt: &CoopRuntime, src: SocketAddr, packet: &MycpPacket) -> bool {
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
                || is_lan_or_vpn_ip(ip));
        return introduced || same_ip(Some(p.addr));
    }
    if !matches!(packet, MycpPacket::State(_)) {
        return false;
    }
    if let Some(m) = rt.pending_punch_targets.iter().find(|m| m.peer_id == id) {
        return same_ip(Some(m.public_addr)) || same_ip(m.lan_addr) || is_lan_or_vpn_ip(ip);
    }
    // A stranger at the port of a direct session's host: welcome, as the engine has it. A room's
    // players are introduced by its relay, which asks for the password: none comes unannounced.
    rt.mode == COOP_MODE_HOST
        && rt.relay_addr.is_none()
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

/// How often a player's packets of one kind may take effect.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RxClass {
    /// Text and invitations: what fills the screen.
    Talk,
    /// Explosions, each a call into the title.
    Blast,
    /// Shots and hits: an automatic weapon's rate, for a carful of players.
    Shot,
    /// Everything else.
    Any,
}

impl RxClass {
    fn of(packet: &MycpPacket) -> Self {
        match packet {
            MycpPacket::Chat(_) | MycpPacket::KillNotice(_) => Self::Talk,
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
            Self::Blast => 30,
            Self::Shot => 160,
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

#[cfg(test)]
mod leonida_rx_tests {
    use super::*;

    const HOST: u32 = 10;
    const GUEST: u32 = 20;
    const STRANGER: u32 = 30;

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

    #[test]
    fn a_guest_of_a_direct_session_only_hears_its_host() {
        let mut rt = session(COOP_MODE_CLIENT);
        rt.host_addr = Some(addr("203.0.113.5:7788"));
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:7788"), &state(HOST, 0)));
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:9000"), &state(STRANGER, 0)), "forwarded");
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:7788"), &state(HOST, 0)));
        // A server's orders: from a dedicated server only, and only from its address.
        assert!(!direct_sender_ok(&rt, addr("203.0.113.5:7788"), &cash(0)));
        rt.is_dedicated_server = true;
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:7788"), &cash(0)));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:7788"), &cash(0)));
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
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:4001"), &state(HOST, 0)));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:4000"), &state(HOST, 0)));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:4000"), &state(STRANGER, 0)));
        assert!(!direct_sender_ok(&rt, addr("203.0.113.5:4000"), &cash(0)));
    }

    #[test]
    fn a_room_keeps_out_who_knocks_at_the_hosts_own_port() {
        let mut rt = session(COOP_MODE_HOST);
        let from = addr("198.51.100.9:4000");
        assert!(direct_sender_ok(&rt, from, &state(STRANGER, 0)));
        // Nobody acts in the game before having joined it.
        let boom = event(STRANGER, CoopEventKind::Explosion { pos: [1.0; 3], tag: 0 });
        assert!(!direct_sender_ok(&rt, from, &boom));
        rt.relay_addr = Some(addr("147.224.15.4:27019"));
        assert!(!direct_sender_ok(&rt, from, &state(STRANGER, 0)));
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
}
