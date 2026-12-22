// The door of a session (`leonida_invite`), where the engine meets the network: included into
// `coop.rs` so it can read its session. Written for Leonida.
//
// Two places decide, and everything goes through them. What comes from a socket is looked at by
// [`door_lets_in`] before the engine reads it: from somebody who has not shown the invitation it
// gets nothing. What goes to one passes [`door_sends`], in the engine's only way out
// (`send_udp_locked`): nothing leaves for them either, on any way, whatever part of the engine
// sends it. So a player is added, and a position sent, only between players who proved it.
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

/// Whether the engine may look at a packet that came from `src`; what the door has to do with it
/// goes into `seen`.
fn door_lets_in(rt: &CoopRuntime, src: SocketAddr, bytes: &[u8], seen: &mut Vec<AtDoor>) -> bool {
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
            if is_state(payload, &[PKT_BYE]) {
                seen.push(AtDoor::Goodbye(sender));
            }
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
            Some(RelayMessage::RoomJoined { peers, .. }) => {
                let there = |p: &PeerEndpoint| AtDoor::IsThere {
                    id: p.peer_id,
                    ip: ip(p),
                };
                seen.extend(peers.iter().map(there));
            }
            Some(RelayMessage::PeerRemoved { peer_id, .. }) => seen.push(AtDoor::Left(peer_id)),
            Some(RelayMessage::HostMigrated {
                new_host_peer_id, ..
            }) => {
                seen.push(AtDoor::Host(new_host_peer_id));
            }
            // The rules of the session, which are the host's to say.
            Some(RelayMessage::SetRoomMeta { peer_id, .. }) => return door.knows(peer_id),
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
        if is_state(bytes, &[PKT_BYE]) {
            seen.push(AtDoor::Goodbye(id));
        }
        return true;
    }
    // Asked for the invitation: whoever knocks at a host's port, and the others only from where
    // the player they speak for may be.
    if rt.direct_banned_ips.contains(&src.ip()) {
        return false;
    }
    let id = if is_state(bytes, &[PKT_STATE, PKT_HELLO])
        && let Some(MycpPacket::State(p)) = MycpPacket::decode(bytes)
    {
        p.peer_id
    } else {
        return false;
    };
    // (All that a guest of a direct session hears comes from its host.)
    let guest = rt.relay_addr.is_none() && rt.mode == COOP_MODE_CLIENT;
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
/// says it sees them there, or it is the one this player joined. (Not the one they have on their
/// network: anybody at their public address can say it for them, by the relay.)
fn is_named_at(rt: &CoopRuntime, id: u32, src: SocketAddr) -> bool {
    let is = |a: Option<SocketAddr>| a.map(canonicalize_socket_addr) == Some(src);
    if rt.relay_addr.is_none() {
        return rt.mode == COOP_MODE_CLIENT && is(rt.host_addr);
    }
    let peer = rt.peers.iter().find(|p| p.peer_id == id);
    let named = rt.pending_punch_targets.iter().find(|m| m.peer_id == id);
    peer.is_some_and(|p| is(p.punch_public_addr)) || named.is_some_and(|m| is(Some(m.public_addr)))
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

/// What the engine sends to `dst`, in a session with a door: `None`, it goes as it is; else
/// whether something was sent. To the whole room is to each player who is in, one by one: the
/// relay would give it to all who came with the short code. A probe of the way to somebody who is
/// in becomes the door's question: it says neither a name nor a place, and its answer proves the
/// address.
fn door_sends(rt: &CoopRuntime, bytes: &[u8], dst: SocketAddr) -> Option<bool> {
    /// Where the relay's `RelayForward` and `PunchSync` say whom they are for.
    const TARGET: std::ops::Range<usize> = 20..24;
    const FORWARD: u8 = menyoo_mp_proto::RLY_RELAY_FORWARD;
    let door = rt.door.as_ref()?;
    let dst = canonicalize_socket_addr(dst);
    if rt.relay_addr.map(canonicalize_socket_addr) == Some(dst) {
        if bytes.len() < 8 || bytes[..4] != RELAY_MAGIC {
            return Some(false);
        }
        if !matches!(bytes[5], FORWARD | RLY_PUNCH_SYNC) || bytes.len() < TARGET.end {
            return None;
        }
        let to = bytes[TARGET].try_into().map_or(0, u32::from_le_bytes);
        if to != 0 {
            return if door.knows(to) { None } else { Some(false) };
        }
        let straight = |id| {
            rt.peers
                .iter()
                .any(|p| p.peer_id == id && p.direct_verified)
        };
        let (mut one, mut sent) = (bytes.to_vec(), false);
        for id in door.by_relay() {
            // (They have it straight.)
            if bytes[5] == FORWARD && straight(id) {
                continue;
            }
            one[TARGET].copy_from_slice(&id.to_le_bytes());
            sent |= udp_out_locked(rt, &one, dst);
        }
        return Some(sent);
    }
    if door.at(dst).is_some() {
        return None;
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
        return Some(sent);
    }
    Some(false)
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
    packet_speaker(packet).is_none_or(|who| who == id)
}

/// Goodbye to who is in, before the sockets close.
fn door_goodbye(rt: &CoopRuntime, bye: &[u8]) {
    let Some(door) = &rt.door else { return };
    for id in door.by_relay() {
        put_out_locked(rt, Way::Relay(id), bye);
    }
    let straight = rt.peers.iter().map(|p| p.addr).chain(rt.host_addr);
    for at in straight.filter(|a| door.at(canonicalize_socket_addr(*a)).is_some()) {
        udp_out_locked(rt, bye, at);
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
    if let Some(id) = named.rejoined.filter(|id| *id != 0 && !is_in(*id)) {
        rt.door_host = Some((rt.room_code, id, rt.host_peer_id));
        named.rejoined = Some(rt.host_peer_id);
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
                    p.last_direct_rx = Some(Instant::now());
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
