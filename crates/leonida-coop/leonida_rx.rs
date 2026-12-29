// Leonida's checks on what the network brings to the co-op engine: included into `coop.rs` so they
// can read its session. Written for Leonida.
//
// The protocol is not encrypted and carries no signature: a packet says which player it speaks
// for, and the engine believed it from any address. These checks tie a player's number to where
// their packets come from (the relay's own word for it, the host of a direct session, the
// address a player joined from), so that a stranger who learned an address, or one player of the
// lobby, cannot speak for another player, for the host or for a server. In a session with a door
// (`leonida_door.rs`: every one this PC hosts, or joins with a whole invitation) that is the
// address a player proved to be at, and every packet is sealed besides; the rest here is for a
// guest of an older host, where a forged source address still passes.

#[cfg(test)]
#[test]
fn a_game_listens_everywhere_and_a_test_here_alone() {
    assert!(leonida_is_on_this_pc() && any_v4().is_loopback() && any_v6().is_loopback());
    assert!(on_adapter(Ipv4Addr::new(192, 168, 1, 20)).is_loopback());
    assert_eq!((listens_v4(false), listens_v6(false)), (Ipv4Addr::UNSPECIFIED, Ipv6Addr::UNSPECIFIED));
    let relay = own_relay(0).expect("a relay");
    assert!(relay.local_addr().ip().is_loopback() && relay.local_v6_addr().is_none());
}

/// Whether the engine is heard on this PC alone: in its own tests, and in those of who uses it, for which it is built as for
/// a game ([`leonida_stay_on_this_pc`]).
static ON_THIS_PC: AtomicBool = AtomicBool::new(cfg!(test));

pub fn leonida_is_on_this_pc() -> bool {
    ON_THIS_PC.load(Ordering::Acquire)
}

/// For a test, before anything of a session: Windows' firewall asks the person at the PC about each new test program that
/// listens on a network, over whatever they do. No setting and no variable leads here, and there is no way back.
#[doc(hidden)]
pub fn leonida_stay_on_this_pc() {
    ON_THIS_PC.store(true, Ordering::Release);
}

const fn listens_v4(here: bool) -> Ipv4Addr {
    if here { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED }
}

const fn listens_v6(here: bool) -> Ipv6Addr {
    if here { Ipv6Addr::LOCALHOST } else { Ipv6Addr::UNSPECIFIED }
}

/// Where the engine's sockets listen: everywhere, or in the tests on this PC alone, from where
/// Windows lets nothing out to the network.
fn any_v4() -> Ipv4Addr {
    listens_v4(leonida_is_on_this_pc())
}

fn any_v6() -> Ipv6Addr {
    listens_v6(leonida_is_on_this_pc())
}

/// The address of this PC on one of its networks, for a socket of that network: not in the tests either.
fn on_adapter(ip: Ipv4Addr) -> Ipv4Addr {
    if leonida_is_on_this_pc() { Ipv4Addr::LOCALHOST } else { ip }
}

/// The relay of this PC's own rooms; the tests' is heard on this PC alone, as their sockets are.
fn own_relay(port: u16) -> std::io::Result<RelayServerHandle> {
    if leonida_is_on_this_pc() { RelayServerHandle::spawn_loopback(port) } else { RelayServerHandle::spawn_local(port) }
}

/// The player a packet speaks for. Of a death it is the one who died: their own game says so.
fn packet_speaker(packet: &MycpPacket) -> u32 {
    match packet {
        MycpPacket::State(p) => p.peer_id,
        MycpPacket::Event(p) => p.peer_id,
        MycpPacket::WorldSync(p) => p.host_peer_id,
        MycpPacket::StateBag(p) => p.peer_id,
        MycpPacket::StorySync(p) => p.peer_id,
        MycpPacket::PartySync(p) => p.peer_id,
        MycpPacket::Chat(p) => p.sender_peer_id,
        MycpPacket::Share(p) => p.peer_id,
        MycpPacket::Time(p) => p.peer_id,
        MycpPacket::Sure(p) => p.peer_id,
        MycpPacket::Looks(p) => p.peer_id,
        MycpPacket::Lives(p) => p.peer_id,
        MycpPacket::Doors(p) => p.peer_id,
        MycpPacket::Burns(p) => p.peer_id,
        MycpPacket::Named(p) => p.host_peer_id,
        MycpPacket::Colours(p) => p.host_peer_id,
        MycpPacket::Room(p) => p.peer_id,
        MycpPacket::Turned(p) => p.host_peer_id,
        MycpPacket::Riders(p) => p.host_peer_id,
        MycpPacket::DeadRiders(p) => p.host_peer_id,
        MycpPacket::Blows(p) => p.peer_id,
        MycpPacket::Holds(p) => p.peer_id,
        MycpPacket::Pins(p) => p.peer_id,
        MycpPacket::Cars(p) => p.host_peer_id,
        MycpPacket::Clothes(p) => p.host_peer_id,
        MycpPacket::Busy(p) => p.host_peer_id,
        MycpPacket::Asks(p) => p.peer_id,
        MycpPacket::Heard(p) => p.peer_id,
        MycpPacket::Able(p) => p.peer_id,
        MycpPacket::StoryAt(p) => p.peer_id,
        MycpPacket::KillNotice(p) => p.victim_peer_id,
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
        && packet_speaker(packet) == sender
}

/// Whether this PC is the host of a direct session: anyone may knock at its port.
#[inline]
fn is_direct_host(rt: &CoopRuntime) -> bool {
    rt.mode == COOP_MODE_HOST && rt.relay_addr.is_none()
}

/// The ranges that a virtual network borrows from the public Internet, 25/8, 26/8 and 100.64/10,
/// this PC has an address in (bits 0 to 2), as [`look_up_lan_addr`] found them.
static VPN_RANGES: AtomicU8 = AtomicU8::new(0);

/// The bit of such a range.
fn vpn_range(ip: IpAddr) -> Option<u8> {
    let IpAddr::V4(ip) = ip else { return None };
    match ip.octets() {
        [25, ..] => Some(1),
        [26, ..] => Some(2),
        [100, b, ..] if b & 0xC0 == 64 => Some(4),
        _ => None,
    }
}

/// Whether an address is of a network of one's own: a private one, or one of a virtual network
/// this PC is on too. Elsewhere those ranges are other people's: 100.64/10 is where a provider has
/// its customers, 25/8 and 26/8 are on the Internet.
fn is_home_ip(ip: IpAddr) -> bool {
    is_lan_or_vpn_ip(ip)
        && vpn_range(ip).is_none_or(|bit| VPN_RANGES.load(Ordering::Relaxed) & bit != 0)
}

/// Whether the player whom the relay sees at `public` is on this PC's own network: the relay sees
/// both of us behind one address, or both at private ones (a relay on this network or VPN).
/// Anyone may have a private address on their own network.
fn on_our_network(rt: &CoopRuntime, public: Option<SocketAddr>) -> bool {
    let ip = |a: SocketAddr| canonicalize_socket_addr(a).ip();
    match (public.map(ip), rt.local_public_addr.to_peer_socket_addr().map(ip)) {
        (Some(theirs), Some(ours)) => {
            theirs == ours || (is_home_ip(theirs) && is_home_ip(ours))
        }
        _ => false,
    }
}

/// Whether the relay said that player `id` is at `ip`, or they gave it as theirs on a network we
/// share.
fn introduced_at(rt: &CoopRuntime, id: u32, ip: IpAddr) -> bool {
    let same_ip = |a: Option<SocketAddr>| a.is_some_and(|a| canonicalize_socket_addr(a).ip() == ip);
    let of = |public: Option<SocketAddr>, lan: Option<SocketAddr>| {
        same_ip(public)
            || same_ip(lan)
            // On the player's own network or VPN, an address has several faces.
            || (is_home_ip(ip) && on_our_network(rt, public))
    };
    if let Some(p) = rt.peers.iter().find(|p| p.peer_id == id) {
        return rt.relay_addr.is_some() && of(p.punch_public_addr, p.punch_lan_addr);
    }
    let pending = rt.pending_punch_targets.iter().find(|m| m.peer_id == id);
    pending.is_some_and(|m| of(Some(m.public_addr), m.lan_addr))
}

/// Whether a packet that came straight from `src` (not through the relay) may speak for whom it
/// names.
fn direct_sender_ok(rt: &CoopRuntime, src: SocketAddr, packet: &MycpPacket) -> bool {
    if let Some(door) = &rt.door {
        return door_speaks(rt, door, src, packet);
    }
    let ip = src.ip();
    let same_ip = |a: Option<SocketAddr>| a.is_some_and(|a| canonicalize_socket_addr(a).ip() == ip);
    // A guest of a direct session, or of a dedicated server, hears everybody through the host.
    if rt.relay_addr.is_none() && rt.mode == COOP_MODE_CLIENT {
        return same_ip(rt.host_addr) && (rt.is_dedicated_server || !is_server_order(packet));
    }
    if is_server_order(packet) {
        return false;
    }
    let id = packet_speaker(packet);
    if let Some(p) = rt.peers.iter().find(|p| p.peer_id == id) {
        return introduced_at(rt, id, ip) || same_ip(Some(p.addr));
    }
    if !matches!(packet, MycpPacket::State(_)) {
        return false;
    }
    // A room's players are introduced by its relay: none comes unannounced. A direct host without
    // a door is one of the engine's own tests: nobody walks in elsewhere.
    introduced_at(rt, id, ip) || (cfg!(test) && is_direct_host(rt))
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
    (is_home_ip(ip) || public.is_some_and(|p| canonicalize_socket_addr(p).ip() == ip))
        .then_some(sa)
}

/// How far from a player's character its explosions may be: a rocket's way, from the air. (It was a hundred metres when what
/// they did to a friend was sent on its own.)
const BLAST_REACH_M: f32 = 500.0;
/// How far a vehicle may be from who says to be in it.
const IN_VEHICLE_M: f32 = 30.0;
/// After a jump, a player's explosions count again once they have been there this long, for all to
/// see: else one could say to be beside somebody, blow them up and be gone, in three packets.
const SETTLED_MS: u64 = 3_000;

/// The way of a player by the places they say, to tell it from a jump.
struct Moves {
    id: u32,
    pos: [f32; 3],
    /// When the packet with that place came.
    heard: Instant,
    /// How fast they went lately, measured over half a second at least; the way since.
    speed: f32,
    leg_m: f32,
    leg_s: f32,
    /// Since when they go their way without a jump.
    since_ms: u64,
}

impl Moves {
    /// How far a player may be after `s` seconds with no packet, who went at `speed`: from
    /// standing, a car that sets off; the way they were on, half as much again, for the time a
    /// line may fail. A plane is on its way for seconds before it goes fast, and is seen on it.
    fn reach_m(speed: f32, s: f32) -> f32 {
        25.0 + 40.0 * s.min(1.0) + 1.5 * speed * s.min(5.0)
    }

    fn is_way_to(&self, pos: [f32; 3], heard: Instant) -> bool {
        let s = heard.saturating_duration_since(self.heard).as_secs_f32();
        dist3(self.pos, pos) <= Self::reach_m(self.speed, s)
    }

    /// The most ground in `s` seconds, the fastest plane's twice: else a jump in small steps, a
    /// packet each, would be a way.
    fn most_m(s: f32) -> f32 {
        40.0 + 225.0 * s
    }

    fn goes_to(&mut self, pos: [f32; 3], heard: Instant, now_ms: u64) {
        let leg_m = self.leg_m + dist3(self.pos, pos);
        let leg_s = self.leg_s + heard.saturating_duration_since(self.heard).as_secs_f32();
        if self.is_way_to(pos, heard) && leg_m <= Self::most_m(leg_s) {
            (self.leg_m, self.leg_s) = (leg_m, leg_s);
            if self.leg_s >= 0.5 {
                self.speed = (self.leg_m / self.leg_s).min(150.0);
                (self.leg_m, self.leg_s) = (0.0, 0.0);
            }
        } else {
            (self.speed, self.leg_m, self.leg_s, self.since_ms) = (0.0, 0.0, 0.0, now_ms);
        }
        (self.pos, self.heard) = (pos, heard);
    }
}

/// Follows the players by what the updates before this one brought.
fn note_moves(rt: &mut CoopRuntime, now_ms: u64) {
    let peers = &rt.peers;
    rt.moves.retain(|m| peers.iter().any(|p| p.peer_id == m.id && p.has_valid_pose));
    for p in peers.iter().filter(|p| p.has_valid_pose) {
        match rt.moves.iter_mut().find(|m| m.id == p.peer_id) {
            Some(m) if m.heard == p.last_rx => {}
            Some(m) => m.goes_to(p.last_pos, p.last_rx, now_ms),
            None => rt.moves.push(Moves {
                id: p.peer_id,
                pos: p.last_pos,
                heard: p.last_rx,
                speed: 0.0,
                leg_m: 0.0,
                leg_s: 0.0,
                since_ms: now_ms,
            }),
        }
    }
}

/// Whether a player went where they are, and did not only just say to be there.
fn is_settled(rt: &CoopRuntime, p: &RemotePeer, now_ms: u64) -> bool {
    rt.moves.iter().find(|m| m.id == p.peer_id).is_some_and(|m| {
        now_ms.saturating_sub(m.since_ms) >= SETTLED_MS && m.is_way_to(p.last_pos, p.last_rx)
    })
}

/// Whether a packet is no explosion, or one near the character of the player it names, who did
/// not jump there for it. And of a kind that is told: no game tells of a jet of water or of steam, and one that did would
/// fill the title's list of explosions, which has thirty-two places, with what goes on for long.
fn blast_ok(rt: &CoopRuntime, packet: &MycpPacket, now_ms: u64) -> bool {
    let MycpPacket::Event(CoopEvent { peer_id, kind }) = packet else {
        return true;
    };
    let (pos, tag) = match kind {
        CoopEventKind::Explosion { pos, tag } => (pos, i32::try_from(*tag).unwrap_or(-1)),
        CoopEventKind::ExplosionEx { pos, explosion_tag, .. } => (pos, *explosion_tag & !crate::hook::OF_A_VEHICLE),
        _ => return true,
    };
    if !crate::hook::is_syncable_coop_explosion_tag(tag) {
        return false;
    }
    rt.peers.iter().find(|p| p.peer_id == *peer_id).is_some_and(|p| {
        let near = |at: [f32; 3]| dist3(at, *pos) <= BLAST_REACH_M;
        let in_it = p.in_vehicle && dist3(p.last_veh_pos, p.last_pos) <= IN_VEHICLE_M;
        p.has_valid_pose
            && (near(p.last_pos) || (in_it && near(p.last_veh_pos)))
            // (The engine's own tests run without Leonida's limits.)
            && (!crate::guard::on() || is_settled(rt, p, now_ms))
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
    /// The doors they move: eight times a second, and how all are to who comes later.
    Doors,
    /// The host's cars and people, for a guest.
    Streets,
    /// Everything else.
    Any,
}

/// Whether a packet is one of those a host tells its streets by (`leonida_far.rs`).
fn is_of_the_streets(packet: &MycpPacket) -> bool {
    match packet {
        MycpPacket::WorldSync(_)
        | MycpPacket::Named(_)
        | MycpPacket::Colours(_)
        | MycpPacket::Turned(_)
        | MycpPacket::Riders(_)
        | MycpPacket::DeadRiders(_)
        | MycpPacket::Cars(_)
        | MycpPacket::Clothes(_)
        | MycpPacket::Busy(_) => true,
        MycpPacket::Event(e) => matches!(
            e.kind,
            CoopEventKind::WorldNpcCombatState { .. } | CoopEventKind::VehDamage { net_ent_id: 1.., .. }
        ),
        _ => false,
    }
}

/// Whose streets this PC is told of: the host's, where it is a guest; 0: nobody's.
fn streets_host(rt: &CoopRuntime) -> u32 {
    if rt.mode == COOP_MODE_CLIENT { rt.host_peer_id } else { 0 }
}

impl RxClass {
    fn of(packet: &MycpPacket, host: u32) -> Self {
        match packet {
            _ if host != 0 && packet_speaker(packet) == host && is_of_the_streets(packet) => Self::Streets,
            MycpPacket::Chat(_) | MycpPacket::KillNotice(_) => Self::Talk,
            MycpPacket::Share(_) => Self::Share,
            MycpPacket::Doors(_) => Self::Doors,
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
            // Eight a second ([`BLASTS_A_SECOND`]): without a door the engine sends each twice, in case one is lost, and what
            // was told within one second may come within less.
            Self::Blast => 16,
            Self::Shot => 160,
            Self::Share => 50,
            Self::Doors => 40,
            // A host looks at its streets every 12 ms at the most, 83 times a second. While a guest arrives, one look is up
            // to four packets of places, three of how people are, two of harm and two of how cars are turned, and a few of
            // looks and clothes come between: less than a thousand. It is the host alone: everybody else has what they had.
            Self::Streets => 1_200,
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

/// Counts a packet against its player's budget; false drops it. By the second it came in, not the one it is looked at in:
/// after a game stood still for three seconds, three seconds' worth was one's, and most of it was dropped. `host`: whose
/// streets this PC is told of ([`streets_host`]).
fn within_rx_budget(budgets: &mut Vec<RxBudget>, packet: &MycpPacket, host: u32, came_ms: u64) -> bool {
    let id = packet_speaker(packet);
    let class = RxClass::of(packet, host);
    let second = came_ms / 1000;
    if let Some(b) = budgets.iter_mut().find(|b| b.id == id && b.class == class) {
        // (Never back: one of the second before, by another way, is counted with those of this one.)
        if b.second < second {
            b.second = second;
            b.used = 0;
        }
        b.used = b.used.saturating_add(1);
        return b.used <= class.per_second();
    }
    if budgets.len() >= 512 {
        budgets.retain(|b| b.second >= second);
        if budgets.len() >= 512 {
            return false;
        }
    }
    budgets.push(RxBudget { id, class, second, used: 1 });
    true
}

/// A word of the relay about a player or, for 0, about the whole room has all of the session said to them again and their
/// addresses tried: once a second for each at the most.
fn introduces(rt: &CoopRuntime, peer_id: u32, now_ms: u64) -> bool {
    let mut lately = rt.introduced.borrow_mut();
    lately.retain(|(_, at)| now_ms.saturating_sub(*at) < 1_000);
    let is = lately.len() <= usize::from(MAX_LOBBY_PLAYERS) && lately.iter().all(|(id, _)| *id != peer_id);
    if is {
        lately.push((peer_id, now_ms));
    }
    is
}

/// An error of the relay is told, in the log and on the screen, once in five seconds.
fn relay_error_is_told(rt: &mut CoopRuntime, now_ms: u64) -> bool {
    let is = rt.last_relay_err_ms == 0 || now_ms.saturating_sub(rt.last_relay_err_ms) >= 5_000;
    if is {
        rt.last_relay_err_ms = now_ms.max(1);
    }
    is
}

/// How far a player of a race is. Only of those who are in the session: a host could name new ones for ever.
fn note_race_progress(rt: &mut CoopRuntime, is: RacePeerProgress, now_ms: u64) {
    let Some(name) = rt.peers.iter().find(|p| p.peer_id == is.peer_id).map(|p| p.name.clone()) else {
        return;
    };
    if is.finished && rt.race_first_finish_ms == 0 {
        rt.race_first_finish_ms = now_ms;
    }
    let is = RacePeerProgress { name, ..is };
    match rt.race.peer_progress.iter_mut().find(|e| e.peer_id == is.peer_id) {
        Some(was) => *was = is,
        None => rt.race.peer_progress.push(is),
    }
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
    let ours = enumerate_windows_ipv4_adapters();
    let bits = ours.iter().filter_map(|a| vpn_range(a.ip.into())).fold(0, |all, bit| all | bit);
    VPN_RANGES.store(bits, Ordering::Relaxed);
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

/// How long ago this PC's own boat was where another player saw it when they said where they stand on it: each side draws
/// the other where they are now, but for what is shown late of who is far away. `None` when the session is busy.
pub fn deck_echo_ms(peer_id: u32) -> Option<u64> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let peer = rt.peers.iter().find(|p| p.peer_id == peer_id)?;
    Some(2 * peer.ways.foot.late_ms() as u64)
}

#[cfg(test)]
mod leonida_rx_tests {
    use super::*;

    use menyoo_mp_proto::COOP_STATE_PACKET_SIZE;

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

    /// An older host asks an address to send two numbers back before it lets it in: as its guest,
    /// this engine does, from the port it plays from; and for nobody else.
    #[test]
    fn a_guest_answers_the_question_of_its_host_and_of_nobody_else() {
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
        let other = guest_socket();
        other.send_to(&ask.encode(), guest).expect("send");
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
        assert!(answered && other.recv(&mut buf).is_err());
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
        rt.relay_addr = Some(addr("147.224.15.4:27019"));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:4000"), &packet));
        rt.relay_addr = None;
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
            let ok = |e| blast_ok(&rt, &MycpPacket::Event(e), coop_now_ms());
            assert!(ok(boom(GUEST, 60.0, 0)) && ok(boom(GUEST, 300.0, 0)) && !ok(boom(GUEST, 650.0, 0)));
            assert!(!ok(boom(STRANGER, 2.0, 0)), "nobody's");
            let old = CoopEventKind::Explosion { pos: [SPOT[0] + 650.0, SPOT[1], SPOT[2]], tag: 0 };
            assert!(!ok(CoopEvent { peer_id: GUEST, kind: old }));
        }
        assert!(hosted.hear(&guest, &boom(GUEST, 650.0, 0).encode()).incoming_explosions.is_empty());
        assert_eq!(hosted.hear(&guest, &boom(GUEST, 220.0, 1).encode()).incoming_explosions.len(), 1, "a rocket from the air");
        assert_eq!(hosted.hear(&guest, &boom(GUEST, 9.0, 0).encode()).incoming_explosions.len(), 1);
        let (mut budget, e) = (Vec::new(), MycpPacket::Event(boom(GUEST, 9.0, 0)));
        let passed = (0..200).filter(|_| within_rx_budget(&mut budget, &e, HOST, 5_000)).count();
        assert!((2 * BLASTS_A_SECOND..=20).contains(&passed), "{passed} in a second: all a player tells of, each said twice");
        // Of a kind no game tells of (a jet of water, steam, smoke), or none of the title's; and one that hurts five times over.
        for tag in [10, 8, 13, 10 | crate::hook::OF_A_VEHICLE, 99, -1] {
            assert!(hosted.hear(&guest, &boom(GUEST, 30.0, tag).encode()).incoming_explosions.is_empty(), "{tag}");
        }
        let mut strong = boom(GUEST, 40.0, 0);
        if let CoopEventKind::ExplosionEx { dmg_scale, .. } = &mut strong.kind {
            *dmg_scale = 5.0;
        }
        let came = hosted.hear(&guest, &strong.encode()).incoming_explosions;
        assert_eq!(came.iter().map(|e| e.dmg_scale).collect::<Vec<_>>(), [1.0]);
    }

    /// A player who says to be somewhere else all at once blows nothing up there until they have
    /// stayed for three seconds; one who went there does at once. (In a process of its own.)
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_who_jumped_somewhere_blows_nothing_up_at_once() {
        let hosted = Hosted::start();
        let guest = guest_socket();
        crate::guard::set(true);
        let boom = |ahead: f32| {
            CoopEvent {
                peer_id: GUEST,
                kind: CoopEventKind::ExplosionEx {
                    pos: [SPOT[0] + ahead, SPOT[1], SPOT[2]],
                    explosion_tag: 0,
                    dmg_scale: 1.0,
                },
            }
            .encode()
        };
        let mut seq = 0;
        let mut at = |ahead: f32| {
            seq += 1;
            let _ = hosted.hear(&guest, &guest_at(PKT_STATE, seq, ahead).encode());
            let _ = hosted.hear(&guest, &guest_at(PKT_STATE, seq, ahead).encode());
        };
        let booms = |ahead| hosted.hear(&guest, &boom(ahead)).incoming_explosions.len();
        // As if they had been there for so long.
        let ago = |ms: u64| {
            for m in &mut COOP_RUNTIME.lock().unwrap().moves {
                m.since_ms = coop_now_ms().saturating_sub(ms);
            }
        };
        at(2.0);
        ago(SETTLED_MS);
        let there = booms(9.0);
        at(4_000.0);
        let jumped = booms(4_002.0);
        ago(SETTLED_MS - 500);
        let soon = booms(4_002.0);
        ago(SETTLED_MS);
        let stayed = booms(4_002.0);
        at(4_010.0);
        let walked = booms(4_012.0);
        assert_eq!((there, jumped, soon, stayed, walked), (1, 0, 0, 1, 1));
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
        let ok = |rt: &CoopRuntime| direct_sender_ok(rt, near, &state(HOST, 0));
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

    /// Somebody who says to be the host is answered only at the very address where the host is known
    /// to be: else they would pass its question on to this player, and the answer to it, and be
    /// this player there. One who may be the host at another port is asked in turn.
    #[test]
    fn a_question_is_answered_only_at_an_address_known_for_the_player_it_speaks_for() {
        let mut rt = session(COOP_MODE_CLIENT);
        let secret = || leonida_invite::Secret::parse("4HTQ-XB7P").unwrap();
        rt.door = leonida_invite::Door::guest(secret(), b"K7M9P2", GUEST, Way::Relay(HOST), HOST);
        let mut ask =
            [COOP_MAGIC.as_slice(), &[COOP_PROTO_VER, leonida_invite::KIND, b'M', 4, 1]].concat();
        ask.extend([HOST.to_le_bytes(), GUEST.to_le_bytes()].concat());
        ask.extend([0; 64]);
        // (Answered there; asked in turn.)
        let does = |rt: &CoopRuntime, from: &str| {
            let (mut seen, mut buf, mut n) = (Vec::new(), ask.clone(), ask.len());
            assert!(!door_lets_in(rt, addr(from), &mut buf, &mut n, &mut seen), "for the engine");
            (
                matches!(seen[0], AtDoor::Said { known: true, .. }),
                matches!(seen[1..], [AtDoor::Stranger { id: HOST, .. }]),
            )
        };
        let (there, beside, elsewhere) =
            ("203.0.113.5:4000", "203.0.113.5:9000", "198.51.100.9:4000");
        let all = |rt: &CoopRuntime| [there, beside, elsewhere].map(|from| does(rt, from));
        const NO: (bool, bool) = (false, false);
        // In a room, by the relay's word.
        rt.relay_addr = Some(addr(OFFICIAL_PUBLIC_RELAY_ADDR));
        assert_eq!(all(&rt), [NO; 3], "not known yet");
        rt.pending_punch_targets.push(PendingPunchMeta {
            peer_id: HOST,
            public_addr: addr(there),
            lan_addr: None,
            nat_type: NAT_UNKNOWN,
            last_tx_ms: 0,
            burst_count: 0,
        });
        assert_eq!(all(&rt), [(true, false), NO, NO], "nor in, for a port nobody knows");
        // On the network they share, the address the player gave through the relay.
        rt.pending_punch_targets[0].lan_addr = Some(addr("192.168.1.20:7788"));
        assert_eq!(does(&rt, "192.168.1.20:7788"), (true, false));
        assert_eq!(does(&rt, "192.168.1.66:7788"), NO);
        // In a direct session, the address this player joined.
        rt.door = leonida_invite::Door::guest(secret(), &[], GUEST, Way::Straight(addr(there)), 0);
        (rt.relay_addr, rt.host_addr) = (None, Some(addr(there)));
        assert_eq!(all(&rt), [(true, false), (false, true), NO]);
        // Its host knows of nobody where they are before they have shown it.
        rt.mode = COOP_MODE_HOST;
        assert_eq!(all(&rt), [NO; 3]);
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
    fn a_relay_that_repeats_itself_is_heard_once() {
        let mut rt = session(COOP_MODE_HOST);
        let told = (0..60_000u64).step_by(30).filter(|ms| relay_error_is_told(&mut rt, 1 + ms)).count();
        assert_eq!(told, 12, "a minute of errors");
        // The same player over and over, and as many others as there are numbers.
        let same = (0..10_000u64).step_by(30).filter(|ms| introduces(&rt, GUEST, 100_000 + ms)).count();
        assert_eq!(same, 10);
        assert!(introduces(&rt, 0, 200_000) && introduces(&rt, HOST, 200_010) && !introduces(&rt, HOST, 200_020));
        let new = (1..5_000).filter(|id| introduces(&rt, 0x5000_0000 + id, 300_000)).count();
        assert!(new <= usize::from(MAX_LOBBY_PLAYERS) + 1, "{new}");
        assert!(introduces(&rt, GUEST, 301_000));
    }

    #[test]
    fn a_death_is_told_by_who_died() {
        let died = |victim: u32| {
            MycpPacket::KillNotice(KillNoticePacket {
                killer_peer_id: HOST,
                victim_peer_id: victim,
                weapon_hash: 1,
                flags: 0,
                killer: "A".into(),
                victim: "B".into(),
                weapon: "C".into(),
            })
        };
        assert!(relay_vouches_for(GUEST, &died(GUEST)));
        assert!(!relay_vouches_for(STRANGER, &died(GUEST)) && !relay_vouches_for(HOST, &died(GUEST)));
        // A guest of a direct session has it from the host, who heard it from the one who died.
        let mut rt = session(COOP_MODE_CLIENT);
        rt.host_addr = Some(addr("203.0.113.5:7788"));
        assert!(direct_sender_ok(&rt, addr("203.0.113.5:7788"), &died(GUEST)));
        assert!(!direct_sender_ok(&rt, addr("198.51.100.9:7788"), &died(GUEST)));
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
        // Nobody acts in the game before having joined it.
        let boom = event(STRANGER, CoopEventKind::Explosion { pos: [1.0; 3], tag: 0 });
        assert!(!direct_sender_ok(&rt, from, &boom));
        rt.relay_addr = Some(addr("147.224.15.4:27019"));
        assert!(!direct_sender_ok(&rt, from, &state(STRANGER, 0)));
    }

    /// Those ranges are the Internet's, or a provider's customers': this PC's own only when it is
    /// on such a virtual network.
    #[test]
    fn a_virtual_networks_address_is_of_ours_only_when_we_are_on_it() {
        let ranges = VPN_RANGES.swap(0, Ordering::Relaxed);
        let home = |ip: &str| is_home_ip(ip.parse().unwrap());
        for ip in ["25.1.2.3", "26.1.2.3", "100.64.0.1", "100.127.9.9"] {
            assert!(!home(ip) && is_lan_or_vpn_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["192.168.1.20", "10.0.0.4", "172.16.0.9", "127.0.0.1", "fd00::1", "fe80::1"] {
            assert!(home(ip), "{ip}");
        }
        assert!(!home("100.63.0.1") && !home("8.8.8.8") && !home("2001:db8::1"));
        let public = Some(addr("203.0.113.5:4000"));
        let radmin = WireAddr::v4([26, 1, 2, 3], 7788);
        assert!(plausible_lan_addr(radmin, public).is_none());
        VPN_RANGES.store(2, Ordering::Relaxed);
        assert!(home("26.1.2.3") && !home("25.1.2.3") && !home("100.64.0.1"));
        assert!(plausible_lan_addr(radmin, public).is_some());
        VPN_RANGES.store(ranges, Ordering::Relaxed);
    }

    /// The way of a player who says a place `m` metres further on every `ms`, from standing.
    fn went(m: f32, ms: u64, times: u32) -> Moves {
        let (from, mut pos) = (Instant::now(), SPOT);
        let mut moves = Moves {
            id: GUEST,
            pos,
            heard: from,
            speed: 0.0,
            leg_m: 0.0,
            leg_s: 0.0,
            since_ms: 1_000,
        };
        for n in 1..=times {
            pos[0] += m;
            let after = ms * u64::from(n);
            moves.goes_to(pos, from + Duration::from_millis(after), 1_000 + after);
        }
        moves
    }

    #[test]
    fn a_way_on_foot_by_car_or_by_plane_is_no_jump_and_a_teleport_is() {
        // At 30 packets a second: a run, a car at 60 m/s, a plane at 120 m/s, that set off.
        for speed in [5.0, 60.0, 120.0] {
            assert_eq!(went(speed * 0.033, 33, 300).since_ms, 1_000, "{speed} m/s");
        }
        // Few packets on a slow line, four a second from far away, and all at once after a second.
        assert_eq!(went(120.0 * 0.25, 250, 40).since_ms, 1_000);
        let later = |m: &Moves, ahead: f32, ms: u64| {
            let pos = [m.pos[0] + ahead, m.pos[1], m.pos[2]];
            m.is_way_to(pos, m.heard + Duration::from_millis(ms))
        };
        let plane = went(120.0 * 0.033, 33, 300);
        assert!(later(&plane, 120.0, 1_000) && later(&plane, 480.0, 4_000), "a line that failed");
        // From standing: a jump from anywhere further than an explosion reaches.
        let still = went(0.0, 33, 100);
        assert!(!later(&still, 120.0, 33) && !later(&still, 120.0, 60_000));
        assert!(!later(&still, 5_000.0, 60_000) && !later(&plane, 5_000.0, 60_000));
        assert!(later(&still, 40.0, 1_000), "a car that sets off");
        // The same jump in steps, one a packet: as far as that, and no way either.
        for (step, ms) in [(24.0, 1), (24.0, 16), (24.0, 33), (90.0, 250)] {
            assert!(went(step, ms, 100).since_ms > 1_000, "{step} m every {ms} ms");
        }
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
        let passed = (0..500).filter(|_| within_rx_budget(&mut b, &chat, HOST, 5_000)).count();
        assert_eq!(passed, usize::from(RxClass::Talk.per_second()));
        assert!(within_rx_budget(&mut b, &chat, HOST, 6_000), "the next second");
        assert!((0..500).all(|n| within_rx_budget(&mut b, &chat, HOST, 5_000 + n % 2 * 1_000) == (n < 11)), "nor by turns");
        // The game sends at most 60 positions a second.
        assert!((0..60).all(|_| within_rx_budget(&mut b, &state(GUEST, 0), HOST, 5_000)));
        for id in 0..5_000 {
            within_rx_budget(&mut b, &state(id, 0), HOST, 5_000);
        }
        assert!(b.len() <= 512);
    }

    /// How one of `id`'s people is, as a host tells it.
    fn of_a_street(id: u32, n: u32) -> MycpPacket {
        let kind = CoopEventKind::WorldNpcCombatState { net_ent_id: n, weapon_hash: 0, health_pct: 100, flags: 0, outfit_hash: 0 };
        event(id, kind)
    }

    #[test]
    fn a_guest_whose_game_stood_still_hears_all_of_the_hosts_streets() {
        let mut b = Vec::new();
        // Three seconds of the fullest street, all looked at at once.
        let heard = (0..2_340).filter(|n| within_rx_budget(&mut b, &of_a_street(HOST, *n), HOST, 5_000 + u64::from(n * 3_000 / 2_340)));
        assert_eq!(heard.count(), 2_340);
        // A host that floods is cut all the same, and another player at as much as before, whoever they speak of.
        let mut passed = |id: u32, host: u32| (0..5_000).filter(|n| within_rx_budget(&mut b, &of_a_street(id, *n), host, 9_000)).count();
        assert_eq!((passed(HOST, HOST), passed(STRANGER, HOST), passed(GUEST, 0)), (1_200, 600, 600));
        // Its streets take nothing away from where it stands.
        assert!((0..600).all(|_| within_rx_budget(&mut b, &state(HOST, 0), HOST, 9_000)));
        assert_eq!((streets_host(&session(COOP_MODE_CLIENT)), streets_host(&session(COOP_MODE_HOST))), (HOST, 0));
    }

    #[test]
    fn who_has_a_vehicle_is_known_though_the_line_was_quiet_as_it_was_said() {
        let rt = session(COOP_MODE_HOST);
        let said = |kind| CoopEvent { peer_id: HOST, kind }.encode();
        let owns = CoopEventKind::VehOwnership { veh_net_id: 9, owner_peer_id: HOST, epoch: 2, seat_mask: 1, flags: 0 };
        let harmed = CoopEventKind::VehDamage {
            net_ent_id: 7,
            doors_broken_mask: 1,
            doors_open_mask: 0,
            windows_broken_mask: 0,
            lights_state_mask: 0,
            tire_burst_mask: 0,
            damage_flags: 0,
        };
        for packet in [said(owns), said(harmed)] {
            let (mut host, mut guest) = (Sure::default(), Sure::default());
            let lives_ms = must_arrive(&rt, &packet).unwrap().lives_ms;
            host.say((HOST, GUEST), &packet, 1_000, lives_ms).unwrap();
            // Nothing comes for eight seconds.
            (1_100..9_000).step_by(100).for_each(|ms| drop(host.due((HOST, GUEST), ms, 50)));
            let heard = |one: &Vec<u8>| guest.hear(SurePacket::decode(one).unwrap());
            let after: Vec<_> = (9_000..10_000).step_by(100).flat_map(|ms| host.due((HOST, GUEST), ms, 50)).collect();
            assert_eq!(after.iter().filter_map(heard).collect::<Vec<_>>(), [packet.to_vec()]);
        }
        // A shot is not heard eight seconds late.
        let shot = said(CoopEventKind::Gunshot { origin: SPOT, target: SPOT, weapon_hash: 1, damage: 1.0 });
        assert_eq!(must_arrive(&rt, &shot).unwrap().lives_ms, SHOT_LIVES_MS);
    }

    #[test]
    fn that_a_player_is_home_arrives_and_how_far_they_are_is_said_again() {
        let rt = session(COOP_MODE_HOST);
        let progress = |finished, elapsed_ms| {
            let msg = PartySyncMsg::RaceProgress { race_id: 3, dist_to_finish_m: 9.0, finished, elapsed_ms };
            PartySyncPacket { peer_id: HOST, seq: 1, flags: 0, msg }.encode()
        };
        assert_eq!(must_arrive(&rt, &progress(false, 4_000)), None);
        let (mut host, mut guest) = (Sure::default(), Sure::default());
        // Five times a second while the race goes on: the last word alone waits.
        for n in 0..10 {
            let packet = progress(true, 5_000 + n);
            let lives_ms = must_arrive(&rt, &packet).unwrap().lives_ms;
            let new = MycpPacket::decode(&packet).unwrap();
            host.forget(|old| replaces(&new, old));
            host.say((HOST, GUEST), &packet, 1_000 + 200 * n, lives_ms).unwrap();
            assert_eq!(host.waits(), 1);
        }
        // None of them came.
        let again = host.due((HOST, GUEST), 3_000, 50);
        let heard: Vec<_> = again.iter().filter_map(|one| guest.hear(SurePacket::decode(one).unwrap())).collect();
        assert_eq!(heard, [progress(true, 5_009)]);
    }

    #[test]
    fn what_must_arrive_is_not_said_to_have_come_while_there_is_no_room_for_it() {
        let hosted = Hosted::start();
        hosted.hear(&guest_socket(), &guest_at(PKT_STATE, 1, 2.0).encode());
        let mut rt = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        let me = rt.local_peer_id;
        let mut theirs = Sure::default();
        let chat = |id: u32| {
            CoopEvent { peer_id: id, kind: CoopEventKind::QuickChat { sender: "x".into(), text: "y".into() } }.encode()
        };
        // (What is no word of theirs is dropped, came, and costs nobody anything.)
        let mut comes = |inside: &[u8], came_ms: u64| {
            let said = theirs.say((GUEST, me), inside, 1_000, 60_000).unwrap();
            hear_surely(&mut rt, SurePacket::decode(&said).unwrap(), came_ms).is_some()
        };
        assert!((0..20).all(|_| !comes(&chat(STRANGER), 5_000)));
        assert_eq!((0..20).filter(|_| comes(&chat(GUEST), 5_000)).count(), 12);
        let said = |rt: &CoopRuntime| rt.peers[0].sure.borrow_mut().due((me, GUEST), 1_001, 20);
        for answer in said(&rt) {
            theirs.hear(SurePacket::decode(&answer).unwrap());
        }
        assert_eq!(theirs.waits(), 8);
        // They say it again, and in the next second there is room.
        let again = theirs.due((GUEST, me), 2_000, 20);
        assert_eq!(again.len(), 8);
        let heard = again.iter().filter(|said| hear_surely(&mut rt, SurePacket::decode(said).unwrap(), 6_000).is_some());
        assert_eq!(heard.count(), 8);
        for answer in said(&rt) {
            theirs.hear(SurePacket::decode(&answer).unwrap());
        }
        assert_eq!(theirs.waits(), 0);
        drop(rt);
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

        // A player who came in: what a guest may do is done, and nothing of what is a host's.
        let guest = guest_socket();
        assert_eq!(hear(&guest, &guest_at(PKT_STATE, 2, 2.0).encode()).peers.len(), 1);
        assert_eq!(ask(&guest, GUEST), 4, "a car, a gift, and two hits on what is the host's");

        // In the name of somebody else, as the host, as nobody (from another address:
        // `leonida_door.rs`).
        let host = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).local_peer_id;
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
    fn an_explosion_right_after_a_jump_does_not_count() {
        alone("alone_who_jumped_somewhere_blows_nothing_up_at_once");
    }

    #[test]
    fn being_taken_along_is_a_question_unless_everything_is_shared() {
        alone("alone_a_guest_is_taken_along_only_when_everything_is_shared");
    }
}
