// The door of a session (`leonida_invite`), where the engine meets the network: included into
// `coop.rs` so it can read its session. Written for Leonida.
//
// Two places decide, and everything goes through them. What comes from a socket is looked at by
// [`door_lets_in`] before the engine reads it: from somebody who has not shown the invitation it
// gets nothing. What goes to one passes [`door_sends`], in the engine's only way out
// (`send_udp_locked`): nothing leaves for them either, on any way, whatever part of the engine
// sends it. So a player is added, and a position sent, only between players who proved it.
//
// The same two places open and seal every packet between those players (`Door::opens`,
// `Door::seals`): an address, or the relay's word, is then only where a packet comes from, not
// who sent it. The addresses the players tell each other of themselves go that way too
// (`PunchSync`): the relay passes them on for anybody at a player's public address. What it reads
// itself, its own frame and the heartbeats, is as it was.
//
// A session this PC hosts always has a door. A guest has one when they came with a whole
// invitation; with the short code or the address alone they join as before, for the hosts that
// know nothing of invitations (Menyoo DX12, an older Mandy), and one that does turns them away
// with a word on why ([`leonida_refused`]). If the relay then makes such a guest the host, they
// leave: this version hosts no session without a door.

use leonida_invite::{Door, News, Secret, Way, Why};

/// In the engine's own tests a host has no door, as before there were any: they play guests that
/// are bare sockets. The tests of the door shut it.
#[cfg(test)]
static DOORS: AtomicBool = AtomicBool::new(false);

/// What the next [`join_lobby`] or [`join_room_by_code`] shows at the door.
static CARRIED: Mutex<Option<Secret>> = Mutex::new(None);
/// The secret of the session on, for its invitation.
static INVITATION: Mutex<Option<Secret>> = Mutex::new(None);
/// Why the host did not let this player in, until the next session.
static REFUSED: Mutex<Option<Why>> = Mutex::new(None);
/// What an older player is told (`leonida_older_players_are_told`).
static WORDS: Mutex<String> = Mutex::new(String::new());

/// What the relay is told instead of the player's name and the session's: whoever finds the short
/// code is told both by it, before they have shown anything.
const NOBODY: &str = "Player";

fn held<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Before joining: the secret of the invitation, if it was whole.
pub fn leonida_carry(secret: Option<Secret>) {
    *held(&REFUSED) = None;
    *held(&CARRIED) = secret;
}

/// The words for a player whose game knows nothing of invitations, in the chat.
pub fn leonida_older_players_are_told(words: &str) {
    *held(&WORDS) = words.to_owned();
}

/// `to`, where to go, with the secret of the session on behind it: what a friend needs whole.
/// Never for a log.
pub fn leonida_invite_text(to: &str) -> String {
    held(&INVITATION)
        .as_ref()
        .map_or_else(|| to.to_owned(), |s| leonida_invite::whole(to, s))
}

/// Why the last session ended when it was the host who did not let this player in.
pub fn leonida_refused() -> Option<Why> {
    *held(&REFUSED)
}

fn set_door(rt: &mut CoopRuntime, door: Option<Door>) {
    *held(&INVITATION) = door.as_ref().map(|d| d.secret().clone());
    rt.door = door;
    rt.door_peers.clear();
    rt.door_host = None;
}

/// Whether the sessions this PC hosts have a door: always, but in the engine's own tests.
fn host_has_door() -> bool {
    #[cfg(test)]
    return DOORS.load(Ordering::Relaxed);
    #[cfg(not(test))]
    true
}

/// The door of the session this PC opens, at `place` (its room's code, nothing for a direct one).
/// Without one there is no session. Takes a fifth of a second: not for the game's thread.
fn door_of_host(place: &[u8], me: u32) -> Result<Option<Door>, String> {
    if !host_has_door() {
        return Ok(None);
    }
    Secret::random()
        .and_then(|secret| Door::host(secret, place, me))
        .map(Some)
        .ok_or_else(|| "Windows gives no random numbers for the invitation".to_owned())
}

/// The door of a guest who carries a whole invitation, to that host.
fn door_of_guest(place: &[u8], me: u32, host: Way, host_id: u32) -> Option<Door> {
    let secret = held(&CARRIED).take()?;
    let host = match host {
        Way::Straight(at) => Way::Straight(canonicalize_socket_addr(at)),
        room => room,
    };
    Door::guest(secret, place, me, host, host_id)
}

/// The name for the relay: the player's own only in a session without a door.
fn name_at_relay(name: &str, door: bool) -> String {
    if door {
        NOBODY.to_owned()
    } else {
        name.to_owned()
    }
}

/// Every packet an update reads may be answered with a question ([`leonida_invite::ASKS`]).
const _: () = assert!(leonida_invite::ASKS >= 2 * MAX_UDP_DRAIN_PER_SOCKET);

/// What came at the door in an update, for [`door_step`].
enum AtDoor {
    /// A packet of the door.
    Said {
        way: Way,
        known: bool,
        bytes: Vec<u8>,
    },
    /// Something else, of somebody who has not shown the invitation.
    Stranger {
        way: Way,
        id: u32,
    },
    /// Of the room, the relay says: who comes in, who was there, who left, who hosts it now.
    Comes {
        id: u32,
        ip: Option<IpAddr>,
    },
    IsThere {
        id: u32,
        ip: Option<IpAddr>,
    },
    Left(u32),
    Host(u32),
    /// A goodbye of a player who is in.
    Goodbye(u32),
}

/// Puts `packet` in the place of what is in `buf` from `at` on; how long the whole is then.
fn put_in(buf: &mut [u8], at: usize, packet: &[u8]) -> Option<usize> {
    let end = at + packet.len();
    buf.get_mut(at..end)?.copy_from_slice(packet);
    Some(end)
}

/// Whether the engine may look at the first `n` bytes of `buf`, which came from `src`; what the
/// door has to do with them goes into `seen`. A sealed packet is opened there, and `n` is how long
/// it is then.
fn door_lets_in(
    rt: &CoopRuntime,
    src: SocketAddr,
    buf: &mut [u8],
    n: &mut usize,
    seen: &mut Vec<AtDoor>,
) -> bool {
    let bytes = &buf[..*n];
    let now_ms = coop_now_ms();
    let same = |a: Option<SocketAddr>| a.map(canonicalize_socket_addr) == Some(src);
    let is_state = |b: &[u8], kinds: &[u8]| {
        b.len() > 5 && b[..4] == COOP_MAGIC && b[4] == COOP_PROTO_VER && kinds.contains(&b[5])
    };
    if same(rt.relay_addr) {
        if let Some((_, sender, _, len)) = RelayMessage::peek_relay_forward(bytes) {
            let (way, payload) = (Way::Relay(sender), &bytes[24..len]);
            if leonida_invite::is_ours(payload) {
                seen.push(AtDoor::Said {
                    way,
                    known: true,
                    bytes: payload.to_vec(),
                });
                return false;
            }
            let Some(door) = &rt.door else { return true };
            if !door.knows(sender) {
                seen.push(AtDoor::Stranger { way, id: sender });
                return false;
            }
            let Some(packet) = door.opens(way, payload, now_ms) else {
                return false;
            };
            if is_state(&packet, &[PKT_BYE]) {
                seen.push(AtDoor::Goodbye(sender));
            }
            // Read by the engine as it comes from the relay in a session without a door.
            if let Some(RelayMessage::PunchSync { sender_peer_id, .. }) =
                RelayMessage::decode(&packet)
            {
                let Some(end) = put_in(buf, 0, &packet).filter(|_| sender_peer_id == sender) else {
                    return false;
                };
                *n = end;
                return true;
            }
            // (The relay's frame says how long the rest of it is.)
            let long = u16::try_from(FORWARD_HEAD - 8 + packet.len());
            let (Ok(long), Some(end)) = (long, put_in(buf, FORWARD_HEAD, &packet)) else {
                return false;
            };
            buf[6..8].copy_from_slice(&long.to_le_bytes());
            *n = end;
            return true;
        }
        let Some(door) = &rt.door else { return true };
        let ip = |p: &PeerEndpoint| {
            p.public_addr
                .to_peer_socket_addr()
                .map(|a| canonicalize_socket_addr(a).ip())
        };
        match RelayMessage::decode(bytes) {
            Some(RelayMessage::PeerIntro { peer, .. }) => {
                seen.push(AtDoor::Comes {
                    id: peer.peer_id,
                    ip: ip(&peer),
                });
            }
            Some(RelayMessage::RoomJoined {
                peers,
                host_peer_id,
                ..
            }) => {
                let there = |p: &PeerEndpoint| AtDoor::IsThere {
                    id: p.peer_id,
                    ip: ip(p),
                };
                seen.extend(peers.iter().map(there));
                if rt.mode == COOP_MODE_CLIENT {
                    seen.push(AtDoor::Host(host_peer_id));
                }
            }
            Some(RelayMessage::PeerRemoved { peer_id, .. }) => seen.push(AtDoor::Left(peer_id)),
            Some(RelayMessage::HostMigrated {
                new_host_peer_id, ..
            }) => {
                seen.push(AtDoor::Host(new_host_peer_id));
            }
            // The rules of the session: the host says them to each player, sealed.
            // And where a player is on their network, they say themselves.
            Some(RelayMessage::SetRoomMeta { .. } | RelayMessage::PunchSync { .. }) => {
                return false;
            }
            _ => {}
        }
        return true;
    }
    if leonida_invite::is_ours(bytes) {
        if (rt.door.is_some() || same(rt.host_addr)) && !rt.direct_banned_ips.contains(&src.ip()) {
            let from = bytes[9..13].try_into().map_or(0, u32::from_le_bytes);
            let (way, known) = (Way::Straight(src), is_named_at(rt, from, src));
            seen.push(AtDoor::Said {
                way,
                known,
                bytes: bytes.to_vec(),
            });
            // Nothing is shown to who asks from a port nobody knows, but they may be a player
            // whose router gave them another: asked in turn, they show it to where this one is
            // known to be, and this one then to them.
            let asks = leonida_invite::who_asks(bytes).is_some();
            if asks && !known && is_a_players(rt, from, src) {
                seen.push(AtDoor::Stranger { way, id: from });
            }
        }
        return false;
    }
    let Some(door) = &rt.door else { return true };
    let way = Way::Straight(src);
    if let Some(id) = door.at(src) {
        let Some(packet) = door.opens(way, bytes, now_ms) else {
            return false;
        };
        if is_state(&packet, &[PKT_BYE]) {
            seen.push(AtDoor::Goodbye(id));
        }
        let Some(end) = put_in(buf, 0, &packet) else {
            return false;
        };
        *n = end;
        return true;
    }
    // Asked for the invitation: whoever knocks at a host's port, and the others only from where
    // the player they speak for may be.
    // (Not for less than the question is long: whoever forged that address would have more sent there than they send.
    // A player who is there says where they are thirty times a second, which is longer.)
    if rt.direct_banned_ips.contains(&src.ip()) || bytes.len() < leonida_invite::ASKING {
        return false;
    }
    // (All that a guest of a direct session hears comes from its host.)
    let guest = rt.relay_addr.is_none() && rt.mode == COOP_MODE_CLIENT;
    // Before a packet is tried with anybody's key: it can come from anywhere on the Internet.
    let likely = if guest {
        may_be_at(rt, rt.host_peer_id, src)
    } else {
        door.members().any(|id| may_be_at(rt, id, src))
    };
    if !likely && !is_direct_host(rt) {
        return false;
    }
    let id = if leonida_invite::is_sealed(bytes) {
        // (Of nobody: a guest of the session that was at this address before this one.)
        door.whose(bytes, likely).unwrap_or(0)
    } else if is_state(bytes, &[PKT_STATE, PKT_HELLO])
        && let Some(MycpPacket::State(p)) = MycpPacket::decode(bytes)
    {
        p.peer_id
    } else {
        return false;
    };
    let id = if guest { rt.host_peer_id } else { id };
    if is_direct_host(rt) || is_a_players(rt, id, src) {
        seen.push(AtDoor::Stranger { way, id });
    }
    false
}

/// Whether `src` may be a new port of player `id`, who is in.
fn is_a_players(rt: &CoopRuntime, id: u32, src: SocketAddr) -> bool {
    let guest = rt.relay_addr.is_none() && rt.mode == COOP_MODE_CLIENT;
    let knows = rt.door.as_ref().is_some_and(|d| d.knows(id));
    id != 0 && (guest || knows) && may_be_at(rt, id, src)
}

/// Whether player `id` is at that very address by something else than what comes from it: the relay
/// says it sees them there, they gave it through the relay as theirs on their network, or it is
/// the one this player joined.
fn is_named_at(rt: &CoopRuntime, id: u32, src: SocketAddr) -> bool {
    let is = |a: Option<SocketAddr>| a.map(canonicalize_socket_addr) == Some(src);
    if rt.relay_addr.is_none() {
        return rt.mode == COOP_MODE_CLIENT && is(rt.host_addr);
    }
    let peer = rt.peers.iter().find(|p| p.peer_id == id);
    let named = rt.pending_punch_targets.iter().find(|m| m.peer_id == id);
    peer.is_some_and(|p| is(p.punch_public_addr) || is(p.punch_lan_addr))
        || named.is_some_and(|m| is(Some(m.public_addr)) || is(m.lan_addr))
}

/// Whether player `id` may be at `src`, by what the session knows of them: only there are they
/// asked who they are.
fn may_be_at(rt: &CoopRuntime, id: u32, src: SocketAddr) -> bool {
    if rt.relay_addr.is_some() {
        return introduced_at(rt, id, src.ip());
    }
    match rt.mode {
        COOP_MODE_CLIENT => rt
            .host_addr
            .is_some_and(|a| canonicalize_socket_addr(a).ip() == src.ip()),
        _ => rt.door.as_ref().is_some_and(|d| d.is_from(id, src.ip())),
    }
}

/// Sends as it is, past the door: its own packets, and the word for an older player.
fn put_out_locked(rt: &CoopRuntime, way: Way, bytes: &[u8]) -> bool {
    match way {
        Way::Straight(at) => udp_out_locked(rt, bytes, at),
        Way::Relay(id) => rt.relay_addr.is_some_and(|relay| {
            let fwd = RelayMessage::RelayForward {
                room_code: rt.room_code,
                sender_peer_id: rt.local_peer_id,
                target_peer_id: id,
                payload: bytes.to_vec(),
            };
            udp_out_locked(rt, &fwd.encode(), relay)
        }),
    }
}

/// How long the relay's frame is before what it carries.
const FORWARD_HEAD: usize = 24;

/// Sends `packet` to a player who is in, sealed. (One that is too long for the relay's frame once
/// sealed does not go: `leonida-mp` has none.)
fn sealed_out_locked(rt: &CoopRuntime, door: &Door, id: u32, way: Way, packet: &[u8]) -> bool {
    let Some(sealed) = door.seals(id, packet) else {
        return false;
    };
    if matches!(way, Way::Relay(_)) && sealed.len() > menyoo_mp_proto::MAX_RELAY_INNER_PAYLOAD {
        tracing::warn!("online: a packet of {} bytes is too long", packet.len());
        return false;
    }
    put_out_locked(rt, way, &sealed)
}

/// What the engine sends to `dst`; whether something was sent. In a session with a door, to a
/// player who is in, sealed, and to nobody else. To the whole room is to each of them, one by one:
/// the relay would give it to all who came with the short code. A probe of the way to somebody who
/// is in becomes the door's question: it says neither a name nor a place, and its answer proves
/// the address.
fn door_sends(rt: &CoopRuntime, bytes: &[u8], dst: SocketAddr) -> bool {
    /// Where the relay's `PunchSync` says whom it is for.
    const TARGET: std::ops::Range<usize> = 20..24;
    const FORWARD: u8 = menyoo_mp_proto::RLY_RELAY_FORWARD;
    let Some(door) = &rt.door else {
        return udp_out_locked(rt, bytes, dst);
    };
    let dst = canonicalize_socket_addr(dst);
    if rt.relay_addr.map(canonicalize_socket_addr) == Some(dst) {
        if let Some((_, _, to, long)) = RelayMessage::peek_relay_forward(bytes) {
            let packet = &bytes[FORWARD_HEAD..long];
            let send = |id| sealed_out_locked(rt, door, id, Way::Relay(id), packet);
            if to != 0 {
                return door.knows(to) && send(to);
            }
            // (Who has it straight does not get it twice.)
            let straight = |id| {
                rt.peers
                    .iter()
                    .any(|p| p.peer_id == id && p.direct_verified)
            };
            return door
                .by_relay()
                .filter(|id| !straight(*id))
                .fold(false, |sent, id| send(id) | sent);
        }
        if bytes.len() < 8 || bytes[..4] != RELAY_MAGIC || bytes[5] == FORWARD {
            return false;
        }
        if bytes[5] != RLY_PUNCH_SYNC || bytes.len() < TARGET.end {
            return udp_out_locked(rt, bytes, dst);
        }
        let to = bytes[TARGET].try_into().map_or(0, u32::from_le_bytes);
        return door
            .by_relay()
            .filter(|id| to == 0 || to == *id)
            .fold(false, |sent, id| {
                sealed_out_locked(rt, door, id, Way::Relay(id), bytes) | sent
            });
    }
    if let Some(id) = door.at(dst) {
        return sealed_out_locked(rt, door, id, Way::Straight(dst), bytes);
    }
    let probe = bytes.len() > 5 && bytes[..4] == COOP_MAGIC && bytes[5] == PKT_HELLO;
    if probe && rt.relay_addr.is_some() {
        let mut sent = false;
        for id in door
            .by_relay()
            .filter(|id| introduced_at(rt, *id, dst.ip()))
        {
            if let Some(ask) = door.question(id, dst, coop_now_ms()) {
                sent |= udp_out_locked(rt, &ask, dst);
            }
        }
        return sent;
    }
    false
}

/// Whether somebody in the room showed the invitation and has not been heard since: they learn
/// that this player is there from what is sent to the room.
fn door_waits(rt: &CoopRuntime) -> bool {
    rt.door.as_ref().is_some_and(|d| {
        d.by_relay()
            .any(|id| rt.peers.iter().all(|p| p.peer_id != id))
    })
}

/// Whether what came straight from `src`, in a session with a door, speaks for who sent it.
fn door_speaks(rt: &CoopRuntime, door: &Door, src: SocketAddr, packet: &MycpPacket) -> bool {
    let Some(id) = door.at(src) else { return false };
    if is_server_order(packet) {
        return false;
    }
    // A guest of a direct session hears everybody through the host.
    if rt.relay_addr.is_none() && rt.mode == COOP_MODE_CLIENT {
        return id == rt.host_peer_id;
    }
    packet_speaker(packet) == id
}

/// Goodbye to who is in, before the sockets close.
fn door_goodbye(rt: &CoopRuntime, bye: &[u8]) {
    let Some(door) = &rt.door else { return };
    for id in door.by_relay() {
        sealed_out_locked(rt, door, id, Way::Relay(id), bye);
    }
    let straight = rt.peers.iter().map(|p| p.addr).chain(rt.host_addr);
    for at in straight.map(canonicalize_socket_addr) {
        if let Some(id) = door.at(at) {
            sealed_out_locked(rt, door, id, Way::Straight(at), bye);
        }
    }
}

/// The place in the room goes back to those who are invited.
fn leave_room_locked(rt: &CoopRuntime) {
    if let Some(relay) = rt.relay_addr {
        let (room_code, peer_id) = (rt.room_code, rt.local_peer_id);
        let leave = RelayMessage::LeaveRoom { room_code, peer_id };
        udp_out_locked(rt, &leave.encode(), relay);
    }
}

/// The host the relay names, in an update: by a change of host, or as this player came in again.
#[derive(Default)]
struct NamedHost {
    /// The room, the new host and the one before.
    moved: Option<(RoomCode, u32, u32)>,
    rejoined: Option<u32>,
}

/// The relay makes the player who has been in the room for longest its host, whoever they are: one
/// with the short code alone too. They are the host here only once they have shown the invitation;
/// until then the session goes on among those who are in, without one.
fn believe_the_relay(rt: &mut CoopRuntime, named: &mut NamedHost) {
    let Some(door) = &rt.door else { return };
    let is_in = |id: u32| id == rt.local_peer_id || door.knows(id);
    if named.moved.is_some() {
        rt.door_host = named.moved;
    }
    let now = rt.door_host.is_some_and(|(_, id, _)| is_in(id));
    named.moved = if now { rt.door_host.take() } else { None };
}

/// What the door did in an update, for the engine.
#[derive(Default)]
struct DoorDid {
    /// The host does not let this player in: the session ends here.
    refused: Option<Why>,
    /// Who is in since now, by the relay: they are told all there is to know, as a newcomer is.
    came: Vec<u32>,
}

/// The door's share of an update, once the sockets are read.
fn door_step(
    rt: &mut CoopRuntime,
    seen: Vec<AtDoor>,
    named: &mut NamedHost,
    now_ms: u64,
) -> DoorDid {
    let mut did = DoorDid::default();
    // Another host, named as this player came into the room again, is a change of host as any.
    let before = rt.host_peer_id;
    if host_has_door()
        && rt.mode == COOP_MODE_CLIENT
        && let Some(id) = named.rejoined.filter(|id| *id != 0 && *id != before)
    {
        named.moved = named.moved.or(Some((rt.room_code, id, before)));
        named.rejoined = Some(before);
    }
    let Some(mut door) = rt.door.take() else {
        // A guest with the short code or the address alone: a host that knows of invitations asks
        // for one. (Not once the host is there, or in a direct session anybody, who came through
        // it: it knew of none.)
        let host = |way: &Way| match way {
            Way::Relay(id) => *id == rt.host_peer_id,
            Way::Straight(_) => rt.relay_addr.is_none(),
        };
        let direct = rt.relay_addr.is_none();
        let met = rt
            .peers
            .iter()
            .any(|p| direct || p.peer_id == rt.host_peer_id);
        let asked = seen
            .iter()
            .any(|s| matches!(s, AtDoor::Said { way, .. } if host(way)));
        if asked && !met && rt.mode == COOP_MODE_CLIENT {
            did.refused = Some(Why::Short);
        }
        // Made the host of a session that never had a door: the players in it have nothing to
        // show at one. The relay asks the next.
        let hosts = |id: u32| id != 0 && id == rt.local_peer_id && rt.mode != COOP_MODE_HOST;
        if host_has_door() && named.moved.is_some_and(|(_, id, _)| hosts(id)) {
            leave_room_locked(rt);
            did.refused = Some(Why::Over);
        }
        return did;
    };
    // Who the engine took away since the last update: they left, or were silent for too long.
    let there: Vec<u32> = rt.peers.iter().map(|p| p.peer_id).collect();
    for id in std::mem::replace(&mut rt.door_peers, there.clone()) {
        if !there.contains(&id) {
            door.silent(id, now_ms);
        }
    }
    door.lets_in(
        usize::from(effective_lobby_max_players())
            .saturating_sub(1)
            .max(1),
    );
    for s in seen {
        match s {
            AtDoor::Said { way, known, bytes } => door.hear(way, known, &bytes, now_ms),
            AtDoor::Stranger { way, id } => door.stranger(way, id, now_ms),
            AtDoor::Comes { id, ip } if id != rt.local_peer_id => door.introduced(id, ip, now_ms),
            AtDoor::IsThere { id, ip } => door.is_there(id, ip, now_ms),
            AtDoor::Left(id) => door.gone(id),
            AtDoor::Host(id) if id != 0 && id != rt.host_peer_id => door.host_is(id),
            AtDoor::Goodbye(id) => door.leaves(id, now_ms),
            AtDoor::Comes { .. } | AtDoor::Host(_) => {}
        }
    }
    door.step(now_ms);
    // Not a ban: a friend may share their address.
    for id in door.overdue(now_ms) {
        if let Some(relay) = rt.relay_addr {
            let kick = RelayMessage::KickPeer {
                room_code: rt.room_code,
                host_peer_id: rt.local_peer_id,
                target_peer_id: id,
                ban: false,
            };
            udp_out_locked(rt, &kick.encode(), relay);
        }
    }
    for (way, bytes) in door.take_out() {
        put_out_locked(rt, way, &bytes);
    }
    for news in door.take_news() {
        match news {
            News::In {
                id,
                way: Way::Relay(_),
                ..
            } => did.came.push(id),
            News::In {
                id,
                way: Way::Straight(at),
                ..
            } if rt.relay_addr.is_some() => {
                // The way there works, both ways: no need of the relay for them.
                if let Some(p) = rt.peers.iter_mut().find(|p| p.peer_id == id) {
                    p.addr = at;
                    p.last_direct_rx = Some(crate::clock::now());
                    p.direct_rx_streak = p.direct_rx_streak.max(2);
                    p.direct_verified = true;
                }
            }
            News::In {
                id,
                way: Way::Straight(at),
                ..
            } if rt.mode == COOP_MODE_CLIENT => {
                (rt.host_peer_id, rt.host_addr) = (id, Some(at));
                rt.last_tx = None;
            }
            News::In { .. } => {}
            News::Refused(why) => did.refused = Some(why),
            News::Old { way, .. } => {
                let text = held(&WORDS).clone();
                rt.chat_seq = rt.chat_seq.wrapping_add(1);
                let chat = ChatPacket {
                    sender_peer_id: rt.local_peer_id,
                    platform: PlatformTag::PcWindows,
                    flags: 0,
                    seq: rt.chat_seq,
                    name: "Mandy".to_owned(),
                    text,
                };
                if !chat.text.is_empty() {
                    put_out_locked(rt, way, &chat.encode());
                }
            }
        }
    }
    if did.refused.is_some() {
        leave_room_locked(rt);
    }
    rt.door = Some(door);
    believe_the_relay(rt, named);
    did
}

/// The end of a session its host did not let this player into: why, for [`leonida_refused`], and
/// the engine's word for it.
fn turned_away(why: Why) -> &'static str {
    tracing::info!("online: the host did not let this player in ({why:?})");
    *held(&REFUSED) = Some(why);
    "The host did not let you in."
}

#[cfg(test)]
mod leonida_door_tests {
    include!("leonida_door_tests.rs");
}
