// The door where the engine meets the network, over this PC's own loopback: the engine is one of
// the players and the others are sockets with a door of their own, or without one. For each way
// into a session: a friend with the invitation is in, and somebody without gets nothing of it.

use super::*;

use std::sync::atomic::Ordering::Relaxed;

const SPOT: [f32; 3] = [210.0, 300.0, 18.0];
/// The name of the player whose engine this is.
const OURS: &str = "Zorglub";
const FRIEND: u32 = 0x4652_0001;
const OTHER: u32 = 0x4652_0002;
const EVE: u32 = 0x4556_4500;
/// Whoever came later, too.
const PALS: [u32; 7] = [FRIEND, OTHER, EVE, FRIEND + 7, EVE + 7, FRIEND + 9, EVE + 9];

/// Shuts the door of the sessions hosted here, for one test at a time.
struct Shut {
    _alone: std::sync::MutexGuard<'static, ()>,
}

impl Shut {
    fn new() -> Self {
        let alone = crate::TEST_INPUT_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        DOORS.store(true, Relaxed);
        leonida_carry(None);
        leonida_older_players_are_told("Copy the whole invitation");
        Self { _alone: alone }
    }

    /// A direct session here: where it is on this PC, and its secret.
    fn direct() -> (Self, SocketAddr, Secret) {
        let shut = Self::new();
        let (_, port) = host_lobby_ephemeral(OURS).expect("host");
        (
            shut,
            SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            secret(),
        )
    }

    /// A room here, at a relay of this PC.
    fn room() -> (Self, RelayServerHandle, SocketAddr, RoomCode, Secret) {
        let shut = Self::new();
        let (relay, at) = a_relay();
        let code = create_room(&at.to_string(), OURS).expect("a room");
        (shut, relay, at, RoomCode::parse(&code).unwrap(), secret())
    }
}

impl Drop for Shut {
    fn drop(&mut self) {
        let _ = leave_lobby();
        let _ = drain_pending_despawns();
        DOORS.store(false, Relaxed);
        leonida_carry(None);
    }
}

fn a_relay() -> (RelayServerHandle, SocketAddr) {
    let relay = own_relay(0).expect("a relay of our own");
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, relay.local_addr().port()));
    (relay, at)
}

/// The secret of the session hosted here.
fn secret() -> Secret {
    held(&INVITATION).clone().expect("an invitation")
}

fn wrong() -> Secret {
    Secret::parse("7777-7777").unwrap()
}

fn update() -> CoopTickActions {
    tick_network_and_peers(&LocalPlayerSnapshot {
        pos: SPOT,
        ..Default::default()
    })
}

/// The players the engine has.
fn there() -> Vec<u32> {
    COOP_RUNTIME
        .lock()
        .unwrap()
        .peers
        .iter()
        .map(|p| p.peer_id)
        .collect()
}

/// Another player's PC: a socket, and a door when they were invited or host.
struct Pal {
    id: u32,
    sock: UdpSocket,
    /// The host, or the relay of the room.
    to: SocketAddr,
    room: Option<RoomCode>,
    door: Option<Door>,
    /// Says where they are, thirty times a second, whoever hears it.
    talks: bool,
    /// Answers a question as who has the session's key does, but with a proof of nothing.
    bluffs: bool,
    /// Nothing but what the relay brings gets to them.
    behind: bool,
    seq: u16,
    last: Option<Instant>,
    /// What came that is not the door's, and all that was sent and came, as it was.
    heard: Vec<(Way, Vec<u8>)>,
    /// The session's name and rules, as the host said them.
    rules: Vec<Vec<u8>>,
    said: Vec<(SocketAddr, Vec<u8>)>,
    came: Vec<Vec<u8>>,
    news: Vec<News>,
    kicked: bool,
}

impl Pal {
    fn at(from: IpAddr, id: u32, to: SocketAddr, room: Option<RoomCode>) -> Self {
        let sock = UdpSocket::bind((from, 0)).expect("a socket");
        sock.set_nonblocking(true).unwrap();
        Self {
            id,
            sock,
            to,
            room,
            door: None,
            talks: true,
            bluffs: false,
            behind: false,
            seq: 0,
            last: None,
            heard: Vec::new(),
            rules: Vec::new(),
            said: Vec::new(),
            came: Vec::new(),
            news: Vec::new(),
            kicked: false,
        }
    }

    /// Who comes to a direct session, with this secret or none.
    fn comes(id: u32, to: SocketAddr, secret: Option<Secret>) -> Self {
        let from = if to.is_ipv6() {
            Ipv6Addr::LOCALHOST.into()
        } else {
            Ipv4Addr::LOCALHOST.into()
        };
        let mut pal = Self::at(from, id, to, None);
        pal.door = secret.map(|s| Door::guest(s, &[], id, Way::Straight(to), 0).unwrap());
        pal
    }

    /// Who comes into a room by its code: the relay lets anybody in.
    fn enters(id: u32, relay: SocketAddr, code: RoomCode, secret: Option<Secret>) -> Self {
        let mut pal = Self::at(Ipv4Addr::LOCALHOST.into(), id, relay, Some(code));
        let port = pal.sock.local_addr().unwrap().port();
        let join = RelayMessage::JoinRoom {
            room_code: code,
            peer_id: id,
            name: "Pal".into(),
            platform: PlatformTag::PcWindows,
            local_lan_port: port,
        };
        pal.sock.send_to(&join.encode(), relay).unwrap();
        let mut buf = [0u8; 1500];
        for _ in 0..400 {
            std::thread::sleep(Duration::from_millis(5));
            let Ok(n) = pal.sock.recv(&mut buf) else {
                continue;
            };
            if let Some(RelayMessage::RoomJoined {
                host_peer_id: host,
                peers,
                ..
            }) = RelayMessage::decode(&buf[..n])
            {
                let there = |s: Secret| {
                    let mut door = Door::guest(s, &code.0, id, Way::Relay(host), host).unwrap();
                    for p in &peers {
                        door.is_there(p.peer_id, None, coop_now_ms());
                    }
                    door
                };
                pal.door = secret.map(there);
                return pal;
            }
        }
        panic!("the relay did not answer");
    }

    /// Who opens a room; without a secret, as an older game does.
    fn opens(id: u32, relay: SocketAddr, secret: Option<Secret>) -> (Self, RoomCode) {
        let mut pal = Self::at(Ipv4Addr::LOCALHOST.into(), id, relay, None);
        let create = RelayMessage::CreateRoom {
            peer_id: id,
            host_name: "Pal".into(),
            platform: PlatformTag::PcWindows,
            local_lan_port: 0,
        };
        pal.sock.send_to(&create.encode(), relay).unwrap();
        let mut buf = [0u8; 1500];
        let code = (0..400)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(5));
                let n = pal.sock.recv(&mut buf).ok()?;
                match RelayMessage::decode(&buf[..n]) {
                    Some(RelayMessage::RoomCreated { room_code, .. }) => Some(room_code),
                    _ => None,
                }
            })
            .expect("a room");
        pal.room = Some(code);
        pal.door = secret.map(|s| Door::host(s, &code.0, id).unwrap());
        (pal, code)
    }

    /// Out of the room, with a goodbye.
    fn leaves(&mut self) {
        let bye = CoopPacket {
            kind: PKT_BYE,
            peer_id: self.id,
            ..CoopPacket::default()
        };
        self.says(&bye.encode());
        let leave = RelayMessage::LeaveRoom {
            room_code: self.room.unwrap(),
            peer_id: self.id,
        };
        self.sock.send_to(&leave.encode(), self.to).unwrap();
    }

    /// A direct host, for the engine to come to.
    fn hosts(id: u32, secret: Secret) -> Self {
        let nobody = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        let mut pal = Self::at(Ipv4Addr::LOCALHOST.into(), id, nobody, None);
        pal.door = Some(Door::host(secret, &[], id).unwrap());
        pal
    }

    fn here(&self) -> SocketAddr {
        self.sock.local_addr().unwrap()
    }

    /// As a player's engine does: sealed for who is in.
    fn send(&mut self, way: Way, bytes: &[u8]) {
        let door = self
            .door
            .as_ref()
            .filter(|_| !leonida_invite::is_ours(bytes));
        let sealed = door.and_then(|door| {
            let id = match way {
                Way::Relay(id) => Some(id),
                Way::Straight(at) => door.at(at),
            };
            door.seals(id?, bytes)
        });
        self.sends_as_it_is(way, sealed.as_deref().unwrap_or(bytes));
    }

    fn sends_as_it_is(&mut self, way: Way, bytes: &[u8]) {
        let (to, bytes) = match way {
            Way::Straight(to) => (to, bytes.to_vec()),
            Way::Relay(id) => {
                let fwd = RelayMessage::RelayForward {
                    room_code: self.room.unwrap_or_default(),
                    sender_peer_id: self.id,
                    target_peer_id: id,
                    payload: bytes.to_vec(),
                };
                (self.to, fwd.encode())
            }
        };
        let _ = self.sock.send_to(&bytes, to);
        self.said.push((to, bytes));
    }

    /// To everybody they can say it to; who is not in shouts it to the whole room.
    fn says(&mut self, bytes: &[u8]) {
        let in_it = |d: &Door| d.by_relay().map(Way::Relay).collect::<Vec<_>>();
        let mut ways = self.door.as_ref().map(in_it).unwrap_or_default();
        if self.room.is_none() {
            ways = vec![Way::Straight(self.to)];
        } else if ways.is_empty() {
            ways = vec![Way::Relay(0)];
        }
        for way in ways {
            self.send(way, bytes);
        }
    }

    fn state(&mut self) -> Vec<u8> {
        self.seq += 1;
        CoopPacket {
            kind: PKT_STATE,
            peer_id: self.id,
            name: "Pal".into(),
            pos: [SPOT[0] + 3.0, SPOT[1], SPOT[2]],
            health_pct: 100,
            seq: self.seq,
            tx_stamp_ms: 1_000 + u32::from(self.seq) * 33,
            ..CoopPacket::default()
        }
        .encode()
        .to_vec()
    }

    fn step(&mut self) {
        let now = coop_now_ms();
        let mut buf = [0u8; 1500];
        while let Ok((n, src)) = self.sock.recv_from(&mut buf) {
            if self.behind && src != self.to {
                continue;
            }
            let bytes = &buf[..n];
            let (way, payload) = match RelayMessage::peek_relay_forward(bytes) {
                Some((_, from, _, len)) => (Way::Relay(from), &bytes[24..len]),
                None => (Way::Straight(src), bytes),
            };
            // (The other pals shout to the whole room; the engine does not.)
            let of_a_pal = matches!(way, Way::Relay(id) if PALS.contains(&id));
            if !of_a_pal {
                self.came.push(bytes.to_vec());
            }
            if leonida_invite::is_ours(payload) {
                if self.bluffs && payload[8] == 1 {
                    let (asks, cookie) = (&payload[9..13], &payload[17..49]);
                    let mut here = [&payload[..8], &[7]].concat();
                    here.extend(self.id.to_le_bytes());
                    here.extend([asks, cookie, &[7; 32 + 16]].concat());
                    self.send(way, &here);
                }
                // (The relay says where the engine is.)
                let known = self.room.is_some() && src == us().0;
                if let Some(door) = &mut self.door {
                    door.hear(way, known, payload, now);
                }
                continue;
            }
            if of_a_pal {
                continue;
            }
            let opened = self.door.as_ref().and_then(|d| d.opens(way, payload, now));
            let payload = opened.as_deref().unwrap_or(payload);
            match RelayMessage::decode(payload) {
                // As every engine did, whoever asked.
                Some(RelayMessage::Ping { nonce, client_ms }) => {
                    self.send(way, &RelayMessage::Pong { nonce, client_ms }.encode());
                }
                Some(RelayMessage::PeerIntro { peer, .. }) => {
                    if let Some(door) = &mut self.door {
                        door.introduced(peer.peer_id, None, now);
                    }
                }
                Some(RelayMessage::PeerRemoved { peer_id, .. }) => {
                    if let Some(door) = &mut self.door {
                        door.gone(peer_id);
                    }
                }
                Some(RelayMessage::HostMigrated {
                    new_host_peer_id, ..
                }) => {
                    if let Some(door) = &mut self.door {
                        door.host_is(new_host_peer_id);
                    }
                }
                Some(RelayMessage::RoomError {
                    code: RoomErrorCode::Kicked,
                    ..
                }) => {
                    self.kicked = true;
                }
                Some(RelayMessage::SetRoomMeta { .. }) => self.rules.push(payload.to_vec()),
                Some(_) => {}
                None => self.heard.push((way, payload.to_vec())),
            }
        }
        if let Some(door) = &mut self.door {
            door.step(now);
            self.news.extend(door.take_news());
            for (way, bytes) in door.take_out() {
                self.send(way, &bytes);
            }
        }
        if self.talks
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(33))
        {
            self.last = Some(Instant::now());
            let state = self.state();
            self.says(&state);
        }
    }

    /// Whether the engine's player was heard to say where they are.
    fn hears_us(&self) -> bool {
        self.states().any(|s| s.name == OURS && s.pos == SPOT)
    }

    fn states(&self) -> impl Iterator<Item = CoopPacket> + '_ {
        self.heard
            .iter()
            .filter_map(|(_, b)| match MycpPacket::decode(b) {
                Some(MycpPacket::State(s)) => Some(s),
                _ => None,
            })
    }

    /// Nothing that came to them could be read on the way: no name and no place.
    fn is_read_by_nobody_else(&self) {
        for b in &self.came {
            let has = |what: &[u8]| b.windows(what.len()).any(|w| w == what);
            assert!(
                !has(OURS.as_bytes()) && !has(&SPOT[0].to_le_bytes()),
                "{b:?}"
            );
        }
    }

    /// Nothing of the session came to them: no name, no place, no packet of the game, but what an
    /// older player is told.
    fn knows_nothing(&self) {
        for (way, b) in &self.heard {
            assert!(
                matches!(MycpPacket::decode(b), Some(MycpPacket::Chat(_))),
                "{way:?} {b:?}"
            );
        }
        self.is_read_by_nobody_else();
    }

    fn told(&self) -> usize {
        let told = |b: &[u8]| match MycpPacket::decode(b) {
            Some(MycpPacket::Chat(c)) => c.text == "Copy the whole invitation",
            _ => false,
        };
        self.heard.iter().filter(|(_, b)| told(b)).count()
    }
}

/// `ms` go by for the engine and for them.
fn go(pals: &mut [&mut Pal], ms: u64) -> Vec<CoopTickActions> {
    let from = Instant::now();
    let mut all = Vec::new();
    while from.elapsed() < Duration::from_millis(ms) {
        all.push(update());
        for p in pals.iter_mut() {
            p.step();
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    all
}

/// Until `done`, half a minute at most: on a PC that builds at the same time a wrong secret takes its host seconds.
fn until(pals: &mut [&mut Pal], mut done: impl FnMut(&[&mut Pal]) -> bool) -> bool {
    let from = Instant::now();
    while from.elapsed() < Duration::from_secs(30) {
        go(pals, 20);
        if done(pals) {
            return true;
        }
    }
    false
}

#[test]
fn direct_a_friend_is_in_and_a_stranger_who_answers_is_not() {
    let (_shut, host, secret) = Shut::direct();
    // One who knows nothing of invitations and answers whatever is asked, as was enough; one who
    // takes part with a secret of their own.
    let mut old = Pal::comes(OTHER, host, None);
    let mut eve = Pal::comes(EVE, host, Some(wrong()));
    eve.bluffs = true;
    let mut friend = Pal::comes(FRIEND, host, Some(secret));
    assert!(until(&mut [&mut old, &mut eve, &mut friend], |p| p[2].hears_us()));
    go(&mut [&mut old, &mut eve, &mut friend], 2_500);
    assert_eq!(there(), [FRIEND]);
    old.knows_nothing();
    eve.knows_nothing();
    assert!(eve.news.contains(&News::Refused(Why::Wrong)));
    assert!((1..=2).contains(&old.told()), "{} times", old.told());
    let size = |all: &[Vec<u8>]| all.iter().map(Vec::len).sum::<usize>();
    let said: Vec<Vec<u8>> = old.said.iter().map(|(_, b)| b.clone()).collect();
    assert!(
        size(&old.came) <= size(&said),
        "no more than they sent themselves"
    );
}

#[test]
fn direct_over_ipv6_too() {
    let (_shut, host, secret) = Shut::direct();
    let host = SocketAddr::from((Ipv6Addr::LOCALHOST, host.port()));
    let mut eve = Pal::comes(EVE, host, Some(wrong()));
    eve.bluffs = true;
    let mut friend = Pal::comes(FRIEND, host, Some(secret));
    if !until(&mut [&mut eve, &mut friend], |p| p[1].hears_us()) {
        // (Windows may have no IPv6 at all; then there is no way in by it.)
        assert!(UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).is_err());
        return;
    }
    assert_eq!(there(), [FRIEND]);
    eve.knows_nothing();
}

/// What went by on the way in, sent again from another port of the same PC, or by somebody in
/// the friend's name, does nothing.
#[test]
fn direct_what_was_overheard_opens_nothing() {
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us()));
    let caught = friend.said.clone();
    assert!(
        caught
            .iter()
            .any(|(_, b)| b.len() > 8 && b[5] == leonida_invite::KIND && b[8] == 4)
    );
    let mut thief = Pal::comes(FRIEND, host, None);
    thief.bluffs = true;
    let quit = CoopPacket {
        kind: PKT_BYE,
        peer_id: FRIEND,
        ..CoopPacket::default()
    }
    .encode();
    for (_, bytes) in &caught {
        thief.says(bytes);
        thief.says(&quit);
        go(&mut [&mut friend, &mut thief], 8);
    }
    thief.knows_nothing();
    assert_eq!(there(), [FRIEND], "her friend is still there");
    let at = COOP_RUNTIME.lock().unwrap().peers[0].addr;
    assert_eq!(at, friend.here());
    // Once she left, the same again: nobody is let in.
    friend.says(&quit);
    friend.talks = false;
    friend.door = None;
    go(&mut [&mut friend], 1_500);
    assert!(there().is_empty());
    for (_, bytes) in &caught {
        thief.says(bytes);
        go(&mut [&mut thief], 8);
    }
    assert!(there().is_empty());
    thief.knows_nothing();
}

#[test]
fn direct_a_new_port_shows_it_before_it_is_believed() {
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us()));
    // Her router gives her another port: the same player, the same door, another socket.
    let old = friend.here();
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    sock.set_nonblocking(true).unwrap();
    let gone = std::mem::replace(&mut friend.sock, sock);
    let mut thief = Pal::comes(FRIEND, host, None);
    thief.bluffs = true;
    let addr = || COOP_RUNTIME.lock().unwrap().peers[0].addr;
    go(&mut [&mut thief], 300);
    assert_eq!(addr(), old, "somebody in her name, from the port beside");
    friend.heard.clear();
    assert!(until(&mut [&mut friend, &mut thief], |p| p[0].hears_us()));
    assert_eq!((addr(), there()), (friend.here(), vec![FRIEND]));
    thief.knows_nothing();
    drop(gone);
}

/// Who is in speaks for themselves: not for another player, for the host, nor for a new one.
#[test]
fn direct_a_friend_speaks_for_nobody_else() {
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut other = Pal::comes(OTHER, host, Some(secret));
    let mut all = [&mut friend, &mut other];
    assert!(until(&mut all, |p| p[0].hears_us()
        && p[1].hears_us()
        && there().len() == 2));
    let us = COOP_RUNTIME.lock().unwrap().local_peer_id;
    let state = |id: u32, kind: u8, x: f32| CoopPacket {
        kind,
        peer_id: id,
        name: "Liar".into(),
        pos: [SPOT[0] + x, SPOT[1], SPOT[2]],
        seq: 30_000,
        ..CoopPacket::default()
    };
    for id in [OTHER, EVE, us] {
        friend.says(&state(id, PKT_STATE, 900.0).encode());
        friend.says(&state(id, PKT_HELLO, 900.0).encode());
        let boom = CoopEventKind::ExplosionEx {
            pos: SPOT,
            explosion_tag: 0,
            dmg_scale: 1.0,
        };
        friend.says(
            &CoopEvent {
                peer_id: id,
                kind: boom,
            }
            .encode(),
        );
    }
    let did = go(&mut [&mut friend, &mut other], 500);
    assert!(did.iter().all(|a| a.incoming_explosions.is_empty()));
    let mut now = there();
    now.sort_unstable();
    assert_eq!(now, [FRIEND, OTHER]);
    let rt = COOP_RUNTIME.lock().unwrap();
    let theirs = rt
        .peers
        .iter()
        .find(|p| p.peer_id == OTHER)
        .map(|p| (p.addr, p.last_pos[0]));
    drop(rt);
    assert_eq!(theirs, Some((other.here(), SPOT[0] + 3.0)));
}

#[test]
fn direct_after_a_cut_a_friend_is_back_by_themselves() {
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us()));
    // (As if nothing had come for a minute. What of theirs is on its way comes first, or they are there again by it.)
    go(&mut [], 50);
    let ago = Instant::now()
        .checked_sub(Duration::from_secs(60))
        .expect("a PC on for a minute");
    {
        let mut rt = COOP_RUNTIME.lock().unwrap();
        (rt.peers[0].last_rx, rt.peers[0].joined_at) = (ago, ago);
    }
    go(&mut [], 100);
    assert!(there().is_empty());
    let mut eve = Pal::comes(FRIEND, host, None);
    eve.bluffs = true;
    go(&mut [&mut eve], 500);
    assert!(there().is_empty(), "her number alone does not do");
    let before = friend.said.len();
    friend.heard.clear();
    // (What was sent to them before the cut may come only now.)
    assert!(until(&mut [&mut friend], |p| p[0].hears_us() && !there().is_empty()));
    assert_eq!(there(), [FRIEND]);
    let again = friend.said[before..]
        .iter()
        .any(|(_, b)| b[5] == leonida_invite::KIND && b[8] == 4);
    assert!(!again, "no second exchange");
    eve.knows_nothing();
}

#[test]
fn direct_an_invitation_is_for_one_session() {
    let (_shut, host, first) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(first.clone()));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us()));
    // The host leaves, and opens another at the same address.
    let _ = leave_lobby();
    assert_eq!(
        leonida_invite_text("K7M-9P2"),
        "K7M-9P2",
        "no session, no secret"
    );
    host_lobby_inner(host.port(), OURS).expect("host again");
    assert_ne!(secret(), first);
    // (What the first one had sent is still on its way.)
    std::thread::sleep(Duration::from_millis(50));
    friend.step();
    friend.heard.clear();
    go(&mut [&mut friend], 1_000);
    assert!(there().is_empty() && friend.news.contains(&News::Refused(Why::Over)));
    let mut late = Pal::comes(OTHER, host, Some(first));
    go(&mut [&mut friend, &mut late], 1_500);
    assert!(there().is_empty() && late.news.contains(&News::Refused(Why::Wrong)));
    friend.knows_nothing_new();
    late.knows_nothing();
    let mut invited = Pal::comes(FRIEND, host, Some(secret()));
    assert!(until(&mut [&mut late, &mut invited], |p| p[1].hears_us()));
}

impl Pal {
    /// [`Self::knows_nothing`], for what came since `heard` was cleared.
    fn knows_nothing_new(&self) {
        assert!(self.states().next().is_none());
    }
}

/// Somebody tries secrets from ten addresses, without a pause, before, while and after a friend
/// comes in.
#[test]
fn direct_a_friend_comes_in_and_stays_while_somebody_tries_secrets() {
    let (_shut, host, secret) = Shut::direct();
    let mut eves: Vec<Pal> = (0..10)
        .map(|n| {
            let mut eve = Pal::at(Ipv4Addr::new(127, 0, 0, 2 + n).into(), EVE, host, None);
            eve.door = Door::guest(wrong(), &[], EVE, Way::Straight(host), 0);
            eve
        })
        .collect();
    let mut friend = Pal::comes(FRIEND, host, Some(secret));
    let mut all: Vec<&mut Pal> = eves.iter_mut().collect();
    go(&mut all, 2_000);
    all.push(&mut friend);
    let from = Instant::now();
    assert!(until(&mut all, |p| p[10].hears_us()));
    assert!(
        from.elapsed() < Duration::from_secs(3),
        "{:?}",
        from.elapsed()
    );
    go(&mut all, 2_000);
    assert_eq!(there(), [FRIEND]);
    let refused: usize = eves.iter().map(|e| e.news.len()).sum();
    assert!(
        (10..80).contains(&refused),
        "{refused} tries by ten addresses in 5 s"
    );
    eves.iter().for_each(Pal::knows_nothing);
}

/// An invitation without its secret, in this engine's hands: the host says so, and it ends.
#[test]
fn a_guest_with_the_address_alone_is_told_to_copy_the_whole_invitation() {
    let _shut = Shut::new();
    let mut host = Pal::hosts(FRIEND, wrong());
    host.talks = false;
    join_lobby(&host.here().to_string(), OURS).expect("join");
    let from = Instant::now();
    while is_active() && from.elapsed() < Duration::from_secs(5) {
        // (A host asks whoever speaks to it.)
        host.step();
        if let Some((Way::Straight(at), b)) = host.heard.pop()
            && let Some(MycpPacket::State(s)) = MycpPacket::decode(&b)
        {
            host.door
                .as_mut()
                .unwrap()
                .stranger(Way::Straight(at), s.peer_id, coop_now_ms());
        }
        update();
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(!is_active());
    assert_eq!(leonida_refused(), Some(Why::Short));
    leonida_carry(None);
    assert_eq!(leonida_refused(), None);
}

/// This engine as a guest: it says nothing of its player before the host has proved it gave the
/// invitation, and nothing gets in from a host that has not.
#[test]
fn a_guest_says_nothing_before_the_host_has_shown_itself() {
    let _shut = Shut::new();
    let mut host = Pal::hosts(FRIEND, wrong());
    host.talks = false;
    leonida_carry(Some(Secret::parse("2222-2222").unwrap()));
    join_lobby(&host.here().to_string(), OURS).expect("join");
    let from = Instant::now();
    while is_active() && from.elapsed() < Duration::from_secs(5) {
        let at = COOP_RUNTIME.lock().unwrap().bind_port;
        host.to = SocketAddr::from((Ipv4Addr::LOCALHOST, at));
        let state = host.state();
        host.says(&state);
        let a = update();
        assert!(a.peers.is_empty() && a.auto_teleport_pos.is_none());
        host.step();
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(!is_active() && leonida_refused() == Some(Why::Wrong));
    host.knows_nothing();

    // With the right one: in, and beside the host.
    leonida_carry(Some(wrong()));
    host.talks = true;
    join_lobby(&host.here().to_string(), OURS).expect("join");
    let at = COOP_RUNTIME.lock().unwrap().bind_port;
    host.to = SocketAddr::from((Ipv4Addr::LOCALHOST, at));
    assert!(until(&mut [&mut host], |p| p[0].hears_us() && there() == [FRIEND]));
    assert_eq!(COOP_RUNTIME.lock().unwrap().host_peer_id, FRIEND);
    // Somebody else on this PC speaks for the host, or for another player: not heard.
    let mut thief = Pal::comes(OTHER, host.to, None);
    thief.bluffs = true;
    let mut liar = Pal::comes(FRIEND, host.to, None);
    liar.bluffs = true;
    go(&mut [&mut host, &mut thief, &mut liar], 500);
    assert_eq!(there(), [FRIEND]);
    assert_eq!(COOP_RUNTIME.lock().unwrap().peers[0].addr, host.here());
    thief.knows_nothing();
    liar.knows_nothing();
}

/// In a room anybody with the short code is let in by the relay, and told of everybody there.
#[test]
fn room_a_stranger_with_the_code_hears_nothing_and_is_sent_away() {
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut old = Pal::enters(OTHER, at, code, None);
    let mut eve = Pal::enters(EVE, at, code, Some(wrong()));
    eve.bluffs = true;
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    let mut all = [&mut old, &mut eve, &mut friend];
    assert!(until(&mut all, |p| p[2].hears_us()));
    // The host does things that go to everybody, and a stranger asks for some.
    assert!(send_chat("hello there"));
    let boom = CoopEventKind::ExplosionEx {
        pos: SPOT,
        explosion_tag: 0,
        dmg_scale: 1.0,
    };
    for p in &mut all[..2] {
        p.says(
            &CoopEvent {
                peer_id: p.id,
                kind: boom.clone(),
            }
            .encode(),
        );
        // And in the friend's name, straight at the host's own port.
        let port = COOP_RUNTIME.lock().unwrap().bind_port;
        let host = Way::Straight(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        let state = CoopPacket {
            peer_id: FRIEND,
            ..CoopPacket::default()
        }
        .encode();
        p.send(host, &state);
    }
    let did = go(&mut all, 2_000);
    assert!(did.iter().all(|a| a.incoming_explosions.is_empty()));
    assert_eq!(there(), [FRIEND]);
    let [old, eve, friend] = all;
    old.knows_nothing();
    eve.knows_nothing();
    assert!(old.told() >= 1 && eve.news.contains(&News::Refused(Why::Wrong)));
    let chat = |p: &Pal| {
        p.heard
            .iter()
            .any(|(_, b)| b.windows(11).any(|w| w == b"hello there"))
    };
    assert!(chat(friend) && !chat(eve) && !chat(old));
    // After a quarter of a minute they are sent out of the room; the friend is not.
    assert!(!old.kicked && !eve.kicked);
    let from = Instant::now();
    while !(old.kicked && eve.kicked) && from.elapsed() < Duration::from_secs(20) {
        go(&mut [&mut *old, &mut *eve, &mut *friend], 100);
    }
    assert!(old.kicked && eve.kicked && !friend.kicked);
    assert_eq!(there(), [FRIEND]);
}

/// The way straight between two players of a room, by the ports the relay names: each proves it
/// to the other, and somebody at another port of the same PC does not.
#[test]
fn room_the_way_straight_is_shown_too() {
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    let straight = |id: u32| {
        let rt = COOP_RUNTIME.lock().unwrap();
        rt.peers
            .iter()
            .find(|p| p.peer_id == id)
            .filter(|p| p.direct_verified)
            .map(|p| p.addr)
    };
    assert!(until(&mut [&mut friend], |p| straight(FRIEND)
        == Some(p[0].here())));
    friend.heard.clear();
    assert!(until(&mut [&mut friend], |p| {
        let from = |(way, b): &(Way, Vec<u8>)| {
            matches!(way, Way::Straight(_))
                && matches!(MycpPacket::decode(b), Some(MycpPacket::State(_)))
        };
        p[0].heard.iter().any(from)
    }));
    let port = COOP_RUNTIME.lock().unwrap().bind_port;
    let mut liar = Pal::comes(FRIEND, SocketAddr::from((Ipv4Addr::LOCALHOST, port)), None);
    liar.bluffs = true;
    go(&mut [&mut friend, &mut liar], 600);
    assert_eq!(straight(FRIEND), Some(friend.here()));
    liar.knows_nothing();
}

/// This engine as a guest of a room, beside a friend and a stranger; the host leaves, the relay
/// makes this engine the host, and the invitation still works.
#[test]
fn room_the_next_host_lets_in_with_the_same_invitation() {
    let _shut = Shut::new();
    let (_relay, at) = a_relay();
    let (mut host, code) = Pal::opens(FRIEND, at, Some(wrong()));

    leonida_carry(Some(wrong()));
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    let whole = format!("{}-7777-7777", code.format_string());
    assert_eq!(leonida_invite_text(&code.format_string()), whole);
    let mut eve = Pal::enters(EVE, at, code, Some(Secret::parse("2222-2222").unwrap()));
    eve.bluffs = true;
    let mut friend = Pal::enters(OTHER, at, code, Some(wrong()));
    let mut all = [&mut host, &mut eve, &mut friend];
    let both = |p: &[&mut Pal]| p[0].hears_us() && p[2].hears_us() && there().len() == 2;
    assert!(
        until(&mut all, both),
        "each other's, not the host's word alone"
    );
    let mut now = there();
    now.sort_unstable();
    assert_eq!(now, [FRIEND, OTHER]);
    all[1].knows_nothing();

    // The host leaves.
    host.leaves();
    assert!(until(&mut [&mut eve, &mut friend], |_| current_mode()
        == COOP_MODE_HOST));
    assert_eq!(leonida_invite_text(&code.format_string()), whole);
    friend.heard.clear();
    let mut late = Pal::enters(FRIEND + 7, at, code, Some(wrong()));
    let mut again = Pal::enters(EVE + 7, at, code, Some(Secret::parse("2222-2222").unwrap()));
    again.bluffs = true;
    let mut all = [&mut eve, &mut friend, &mut late, &mut again];
    assert!(until(&mut all, |p| p[1].hears_us() && p[2].hears_us()));
    go(&mut all, 1_500);
    let mut now = there();
    now.sort_unstable();
    assert_eq!(now, [OTHER, FRIEND + 7]);
    eve.knows_nothing();
    again.knows_nothing();
    assert!(again.news.contains(&News::Refused(Why::Wrong)));
}

/// A guest with the short code alone, in this engine's hands.
#[test]
fn room_a_guest_with_the_short_code_is_told_to_copy_the_whole_invitation() {
    let _shut = Shut::new();
    let (_relay, at) = a_relay();
    let (mut host, code) = Pal::opens(FRIEND, at, Some(wrong()));
    host.talks = false;
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    let from = Instant::now();
    while is_active() && from.elapsed() < Duration::from_secs(5) {
        go(&mut [&mut host], 20);
    }
    assert!(!is_active() && leonida_refused() == Some(Why::Short));
}

/// On the local network: a session is found there by its address, which the PCs are told every two
/// seconds, and the room of a relay on this PC by the code. Neither says the secret.
#[test]
fn lan_who_finds_the_address_is_not_in_and_the_invitation_is_whole() {
    let _shut = Shut::new();
    let (code, _) = start_local_relay_and_create_room(OURS).expect("a room of our own");
    let port = embedded_relay_port().expect("its relay");
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let secret = secret();
    assert_eq!(
        leonida_invite_text(&format!("192.168.1.40:{port} {code}")),
        format!("192.168.1.40:{port} {code}-{}", secret.text())
    );
    let code = RoomCode::parse(&code).unwrap();
    let mut eve = Pal::enters(EVE, at, code, None);
    eve.bluffs = true;
    let mut liar = Pal::enters(OTHER, at, code, Some(wrong()));
    liar.bluffs = true;
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    let mut all = [&mut eve, &mut liar, &mut friend];
    let met = |p: &[&mut Pal]| p[2].hears_us() && there() == [FRIEND] && !p[1].news.is_empty();
    assert!(until(&mut all, met));
    eve.knows_nothing();
    liar.knows_nothing();
    let _ = leave_lobby();

    let (_, port) = host_lobby_ephemeral(OURS).expect("host");
    let text = held(&INVITATION).as_ref().unwrap().text();
    let beacon = encode_lan_beacon(1, port, 0, OURS, None);
    let half = text.split('-').next().unwrap();
    assert!(!beacon.windows(4).any(|w| w == half.as_bytes()));
    let found = decode_lan_beacon(&beacon, Ipv4Addr::LOCALHOST.into()).expect("a session");
    let at: SocketAddr = found.addr.parse().unwrap();
    let mut eve = Pal::comes(EVE, at, None);
    let mut liar = Pal::comes(OTHER, at, Some(wrong()));
    liar.bluffs = true;
    go(&mut [&mut eve, &mut liar], 2_000);
    assert!(there().is_empty());
    eve.knows_nothing();
    liar.knows_nothing();
    assert!(eve.told() >= 1 && liar.news.contains(&News::Refused(Why::Wrong)));
}

/// What the engine sends goes through one place: to somebody who is not in, nothing passes it.
#[test]
fn nothing_is_sent_past_the_door() {
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut eve = Pal::enters(EVE, at, code, None);
    eve.bluffs = true;
    eve.talks = false;
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    assert!(until(&mut [&mut eve, &mut friend], |p| p[1].hears_us()));
    let rt = COOP_RUNTIME.lock().unwrap();
    let state = CoopPacket {
        kind: PKT_STATE,
        name: OURS.into(),
        ..CoopPacket::default()
    }
    .encode();
    let to = |target_peer_id| {
        let (room_code, payload) = (rt.room_code, state.to_vec());
        let sender_peer_id = rt.local_peer_id;
        RelayMessage::RelayForward {
            room_code,
            sender_peer_id,
            target_peer_id,
            payload,
        }
        .encode()
    };
    assert!(!door_sends(&rt, &to(EVE), at));
    assert!(door_sends(&rt, &to(FRIEND), at));
    assert!(!door_sends(&rt, &state, at), "not to the relay itself");
    assert!(!door_sends(&rt, &state, eve.here()));
    assert!(!door_sends(
        &rt,
        &state,
        "198.51.100.9:4000".parse().unwrap()
    ));
    drop(rt);
    friend.heard.clear();
    let rt = COOP_RUNTIME.lock().unwrap();
    send_raw_to_all_locked(&rt, &state);
    assert!(!send_raw_to_peer_locked(&rt, EVE, None, &state));
    assert!(!send_raw_to_peer_locked(&rt, EVE, Some(eve.here()), &state));
    drop(rt);
    std::thread::sleep(Duration::from_millis(50));
    friend.step();
    eve.step();
    assert!(friend.states().next().is_some());
    friend.is_read_by_nobody_else();
    eve.knows_nothing();
}

/// The longest packets there are go through a relay sealed, whole; and as many bytes more are too
/// many, which the relay's frame would cut without a word.
#[test]
fn the_longest_packets_go_through_a_relay_sealed() {
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us()));
    use menyoo_mp_proto::{WORLD_SYNC_ENTRY_SIZE, WORLD_SYNC_MAX_PER_PACKET};
    let thing = menyoo_mp_proto::Thing {
        model: 7,
        pos: SPOT,
        ..Default::default()
    };
    let things = menyoo_mp_proto::SharePacket {
        peer_id: 1,
        seq: 1,
        msg: menyoo_mp_proto::ShareMsg::Things {
            kind: menyoo_mp_proto::ThingKind::Object,
            things: vec![thing; menyoo_mp_proto::MAX_THINGS],
        },
    }
    .encode();
    let most = menyoo_mp_proto::MAX_RELAY_INNER_PAYLOAD - leonida_invite::SEALING;
    let world = 12 + WORLD_SYNC_MAX_PER_PACKET * (WORLD_SYNC_ENTRY_SIZE + 1);
    assert!(
        things.len() <= most && world <= most,
        "{} {world}",
        things.len()
    );
    let mut long = things.clone();
    long.resize(most, 9);
    friend.heard.clear();
    let rt = COOP_RUNTIME.lock().unwrap();
    let door = rt.door.as_ref().unwrap();
    let out = |b: &[u8]| sealed_out_locked(&rt, door, FRIEND, Way::Relay(FRIEND), b);
    assert!(out(&things) && out(&long));
    assert!(!out(&[long.as_slice(), &[9]].concat()));
    drop(rt);
    std::thread::sleep(Duration::from_millis(50));
    friend.step();
    let came = |b: &Vec<u8>| friend.heard.iter().any(|(_, h)| h == b);
    assert!(came(&things) && came(&long));
}

/// The port of the engine on this PC, and its number.
fn us() -> (SocketAddr, u32) {
    let rt = COOP_RUNTIME.lock().unwrap();
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, rt.bind_port));
    (at, rt.local_peer_id)
}

/// Somebody at a port of their own, on the host's PC, asks the host in this player's name, and
/// passes on to each what the other sends there.
fn passes_on(host: &mut Pal) -> usize {
    let between = guest_between();
    let eve = between.local_addr().unwrap();
    let (ours, id) = us();
    let mut passed = 0;
    let from = Instant::now();
    while from.elapsed() < Duration::from_millis(1_500) {
        let door = host.door.as_mut().unwrap();
        door.stranger(Way::Straight(eve), id, coop_now_ms());
        go(&mut [&mut *host], 10);
        let mut buf = [0u8; 1500];
        while let Ok((n, src)) = between.recv_from(&mut buf) {
            let to = if src == ours { host.here() } else { ours };
            between.send_to(&buf[..n], to).unwrap();
            passed += 1;
        }
        let at = host.door.as_ref().unwrap().at(eve);
        assert_eq!(at, None, "taken for this player after {passed} packets");
        let at = COOP_RUNTIME.lock().unwrap().door.as_ref().unwrap().at(eve);
        assert_eq!(at, None, "taken for the host");
    }
    passed
}

fn guest_between() -> UdpSocket {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    sock.set_nonblocking(true).unwrap();
    sock
}

/// This player is nobody's way in: a question that comes from beside the host is not answered.
#[test]
fn direct_a_question_passed_on_lets_nobody_in() {
    let _shut = Shut::new();
    let mut host = Pal::hosts(FRIEND, wrong());
    leonida_carry(Some(wrong()));
    join_lobby(&host.here().to_string(), OURS).expect("join");
    host.to = us().0;
    assert!(until(&mut [&mut host], |p| p[0].hears_us() && there() == [FRIEND]));
    assert!(passes_on(&mut host) > 2);
    assert!(is_active() && there() == [FRIEND]);
}

#[test]
fn room_a_question_passed_on_lets_nobody_in() {
    let _shut = Shut::new();
    let (_relay, at) = a_relay();
    let (mut host, code) = Pal::opens(FRIEND, at, Some(wrong()));
    leonida_carry(Some(wrong()));
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    assert!(until(&mut [&mut host], |p| p[0].hears_us() && there() == [FRIEND]));
    assert!(passes_on(&mut host) > 2);
    assert!(is_active() && there() == [FRIEND]);
}

/// What comes from a friend's own address, or from the relay in their name, counts only as they
/// sealed it: an address can be forged, and the relay or somebody at home can speak for them.
#[test]
fn only_what_a_friend_sealed_is_theirs() {
    let far = |seq: u16| {
        let state = CoopPacket {
            kind: PKT_STATE,
            peer_id: FRIEND,
            name: "Pal".into(),
            pos: [SPOT[0] + 900.0, SPOT[1], SPOT[2]],
            seq,
            tx_stamp_ms: 900_000 + u32::from(seq),
            ..CoopPacket::default()
        };
        state.encode()
    };
    let quit = CoopPacket {
        kind: PKT_BYE,
        peer_id: FRIEND,
        ..CoopPacket::default()
    }
    .encode();
    let forges = |friend: &mut Pal, way: Way| {
        for n in 0..40 {
            friend.sends_as_it_is(way, &far(20_000 + n));
            friend.sends_as_it_is(way, &quit);
            // Sealed, by nobody.
            let is = |b: &[u8]| {
                leonida_invite::is_sealed(b)
                    || (b.len() > 24 && leonida_invite::is_sealed(&b[24..]))
            };
            let mut torn = friend.said.iter().rfind(|(_, b)| is(b)).unwrap().1.clone();
            let last = torn.len() - 1;
            torn[last] ^= 1;
            let _ = friend.sock.send_to(&torn, friend.to);
            go(&mut [&mut *friend], 10);
        }
        assert_eq!(there(), [FRIEND]);
        let x = COOP_RUNTIME.lock().unwrap().peers[0].last_pos[0];
        assert_eq!(x, SPOT[0] + 3.0);
        friend.is_read_by_nobody_else();
    };
    {
        let (_shut, host, secret) = Shut::direct();
        let mut friend = Pal::comes(FRIEND, host, Some(secret));
        assert!(until(&mut [&mut friend], |p| p[0].hears_us()
            && there() == [FRIEND]));
        forges(&mut friend, Way::Straight(host));
    }
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us()
        && there() == [FRIEND]));
    let (_, us) = us();
    forges(&mut friend, Way::Relay(us));
}

/// Where a player is on their network, only they say: the relay passes on what anybody at their
/// public address says in their name, and a question is answered at an address so named.
#[test]
fn room_nobody_gives_an_address_in_a_friends_name() {
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    let mut eve = Pal::enters(EVE, at, code, None);
    let mut all = [&mut friend, &mut eve];
    assert!(until(&mut all, |p| p[0].hears_us() && there() == [FRIEND]));
    let (_, us) = us();
    let says = |lan: SocketAddr| {
        RelayMessage::PunchSync {
            room_code: code,
            nat_type: NAT_UNKNOWN,
            punch_epoch: 9,
            sender_peer_id: FRIEND,
            target_peer_id: us,
            local_lan_addr: WireAddr::from_socket_addr(lan),
            tx_stamp_ms: 0,
        }
        .encode()
    };
    let named = |a: SocketAddr| is_named_at(&COOP_RUNTIME.lock().unwrap(), FRIEND, a);
    let there = eve.here();
    for _ in 0..20 {
        eve.sock.send_to(&says(there), at).unwrap();
        eve.sends_as_it_is(Way::Relay(us), &says(there));
        go(&mut [&mut friend, &mut eve], 10);
        assert!(!named(there), "by a stranger");
    }
    let hers = SocketAddr::from((Ipv4Addr::LOCALHOST, 4_321));
    friend.send(Way::Relay(us), &says(hers));
    assert!(until(&mut [&mut friend, &mut eve], |_| named(hers)));
}

/// The relay makes the one who has been in the room for longest its host. A stranger with the
/// short code is no host here, and the friends go on without one; the next one the relay names
/// is, once they have shown the invitation.
#[test]
fn room_a_stranger_the_relay_makes_the_host_is_none() {
    let _shut = Shut::new();
    let (_relay, at) = a_relay();
    let (mut host, code) = Pal::opens(FRIEND, at, Some(wrong()));
    let mut eve = Pal::enters(EVE, at, code, None);
    leonida_carry(Some(wrong()));
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    let mut friend = Pal::enters(OTHER, at, code, Some(wrong()));
    let mut all = [&mut host, &mut eve, &mut friend];
    assert!(until(&mut all, |p| p[2].hears_us() && there().len() == 2));
    host.leaves();
    let host_now = || COOP_RUNTIME.lock().unwrap().host_peer_id;
    let named = || COOP_RUNTIME.lock().unwrap().door_host.map(|h| h.1);
    assert!(until(&mut [&mut eve, &mut friend], |_| named() == Some(EVE)));
    friend.heard.clear();
    go(&mut [&mut eve, &mut friend], 1_000);
    assert!(friend.hears_us() && there().contains(&OTHER));
    assert!(host_now() != EVE && current_mode() == COOP_MODE_CLIENT);
    eve.knows_nothing();
    // She goes: the relay names the next, who is this player.
    eve.leaves();
    let is_host = |_: &[&mut Pal]| current_mode() == COOP_MODE_HOST;
    assert!(until(&mut [&mut friend], is_host));
    assert!(host_now() == us().1 && named().is_none());
    let mut late = Pal::enters(FRIEND + 7, at, code, Some(wrong()));
    assert!(until(&mut [&mut friend, &mut late], |p| p[1].hears_us()));
}

/// In a session that never had a door (an older game's), the relay makes this player the host when
/// the one before leaves: this version hosts none without one, so they leave, and say why.
#[test]
fn room_a_guest_without_a_door_does_not_become_its_host() {
    let _shut = Shut::new();
    let (_relay, at) = a_relay();
    let (mut host, code) = Pal::opens(FRIEND, at, None);
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    let mut old = Pal::enters(OTHER, at, code, None);
    let mut all = [&mut host, &mut old];
    assert!(until(&mut all, |p| p[1].hears_us() && there().len() == 2));
    host.leaves();
    let from = Instant::now();
    while is_active() && from.elapsed() < Duration::from_secs(5) {
        go(&mut [&mut old], 20);
        assert_ne!(current_mode(), COOP_MODE_HOST);
    }
    assert!(!is_active() && leonida_refused() == Some(Why::Over));
    // The room goes on: the relay names the next.
    go(&mut [&mut old], 500);
    let hosts = |b: &Vec<u8>| match RelayMessage::decode(b) {
        Some(RelayMessage::HostMigrated {
            new_host_peer_id, ..
        }) => new_host_peer_id == OTHER,
        _ => false,
    };
    assert!(old.came.iter().any(hosts));
}

/// A relay of ours that lets this player into a room of `FRIEND`'s and then says what it is told
/// to: a real one says such things after a cut.
fn a_relay_that_says(code: RoomCode) -> (UdpSocket, SocketAddr) {
    let relay = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let (at, answers) = (relay.local_addr().unwrap(), relay.try_clone().unwrap());
    std::thread::spawn(move || {
        let mut buf = [0u8; 1500];
        while let Ok((n, src)) = answers.recv_from(&mut buf) {
            if let Some(RelayMessage::JoinRoom { .. }) = RelayMessage::decode(&buf[..n]) {
                let _ = answers.send_to(&joined(code, FRIEND), src);
                return;
            }
        }
    });
    (relay, at)
}

fn joined(room_code: RoomCode, host_peer_id: u32) -> Vec<u8> {
    RelayMessage::RoomJoined {
        room_code,
        assigned_slot: 1,
        host_peer_id,
        public_addr: WireAddr::from_socket_addr("203.0.113.9:7788".parse().unwrap()),
        peers: Vec::new(),
    }
    .encode()
}

/// The relay names the host in two ways: when it changes, and to who comes in again after a cut.
/// The second is as good as the first.
#[test]
fn room_who_is_named_the_host_as_they_come_in_again_is_as_by_a_change() {
    let _shut = Shut::new();
    let code = RoomCode::parse("K7M-9P2").unwrap();
    let ends = || {
        let from = Instant::now();
        while is_active() && from.elapsed() < Duration::from_secs(3) {
            go(&mut [], 20);
            assert_ne!(current_mode(), COOP_MODE_HOST);
        }
        assert!(!is_active() && leonida_refused() == Some(Why::Over));
    };
    // Without a door this player hosts nothing.
    let (relay, at) = a_relay_that_says(code);
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    go(&mut [], 50);
    let (here, id) = us();
    relay.send_to(&joined(code, FRIEND), here).unwrap();
    go(&mut [], 50);
    assert!(is_active(), "the same host");
    relay.send_to(&joined(code, id), here).unwrap();
    ends();

    // With an invitation, but not in yet: another host is given nothing.
    let (relay, at) = a_relay_that_says(code);
    leonida_carry(Some(wrong()));
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    go(&mut [], 50);
    relay.send_to(&joined(code, EVE), us().0).unwrap();
    ends();
    relay.set_nonblocking(true).unwrap();
    let mut buf = [0u8; 1500];
    while let Ok(n) = relay.recv(&mut buf) {
        let to = RelayMessage::peek_relay_forward(&buf[..n]).map(|f| f.2);
        assert_ne!(to, Some(EVE));
    }

    // And who is named themselves opens the room for the friends to come.
    let (relay, at) = a_relay_that_says(code);
    leonida_carry(Some(wrong()));
    join_room_by_code(&at.to_string(), &code.format_string(), OURS).expect("join");
    go(&mut [], 50);
    let (here, id) = us();
    relay.send_to(&joined(code, id), here).unwrap();
    assert!(until(&mut [], |_| current_mode() == COOP_MODE_HOST));
}

/// Sealed packets of nobody, from all over the Internet and between two updates, do not hide the
/// one a friend sends from a new port.
#[test]
fn a_friends_new_port_is_seen_in_a_crowd() {
    let sees = |friend: &Pal| {
        let rt = COOP_RUNTIME.lock().unwrap();
        let door = friend.door.as_ref().unwrap();
        let mut look = |from: SocketAddr, packet: &[u8]| {
            let (mut buf, mut n, mut seen) = (packet.to_vec(), packet.len(), Vec::new());
            assert!(!door_lets_in(&rt, from, &mut buf, &mut n, &mut seen));
            seen
        };
        // (As long as a player's place.)
        let state = [b"MYCP\x03\x02".as_slice(), &[0; 154]].concat();
        let sealed = door.seals(rt.local_peer_id, &state).unwrap();
        let short = door.seals(rt.local_peer_id, b"MYCP\x03\x02 here").unwrap();
        let from = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 9), 4_000));
        assert!(
            look(from, &short).is_empty(),
            "less than the question would be"
        );
        let mut torn = sealed.clone();
        torn[20] ^= 1;
        let mut asked = 0;
        for n in 1..=250u8 {
            let from = SocketAddr::from((Ipv4Addr::new(198, 51, 100, n), 4_000));
            asked += look(from, &torn).len();
        }
        let port = SocketAddr::from((Ipv4Addr::LOCALHOST, 4_321));
        let seen = look(port, &sealed);
        assert!(matches!(seen[..], [AtDoor::Stranger { id: FRIEND, .. }]));
        asked
    };
    {
        let (_shut, host, secret) = Shut::direct();
        let mut friend = Pal::comes(FRIEND, host, Some(secret));
        assert!(until(&mut [&mut friend], |p| p[0].hears_us()
            && there() == [FRIEND]));
        assert_eq!(
            sees(&friend),
            250,
            "whoever knocks at a host's port is asked"
        );
    }
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us()
        && there() == [FRIEND]));
    assert_eq!(sees(&friend), 0, "to a room one comes by its relay");
}

/// The players are told the session's name; the relay, and who has the short code, are not.
#[test]
fn room_the_sessions_name_is_for_the_players() {
    let (_shut, _relay, at, code, secret) = Shut::room();
    let mut friend = Pal::enters(FRIEND, at, code, Some(secret));
    let mut eve = Pal::enters(EVE, at, code, None);
    let name = format!("{OURS}'s Lobby");
    let told = |b: &[u8]| match RelayMessage::decode(b) {
        Some(RelayMessage::SetRoomMeta { name, .. }) => Some(name),
        _ => None,
    };
    let is_told = |p: &[&mut Pal]| p[0].rules.iter().any(|b| told(b).as_ref() == Some(&name));
    assert!(until(&mut [&mut friend, &mut eve], is_told));
    friend.is_read_by_nobody_else();
    eve.knows_nothing();
    for b in &eve.came {
        assert!(told(b).is_none_or(|n| n == NOBODY));
    }
}

/// The host of an older game knows of no invitation: once it is there, a question with its address
/// forged on it does not send this player away.
#[test]
fn a_question_from_an_older_host_ends_nothing_once_it_was_met() {
    let _shut = Shut::new();
    let nobody = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
    let mut host = Pal::at(Ipv4Addr::LOCALHOST.into(), FRIEND, nobody, None);
    join_lobby(&host.here().to_string(), OURS).expect("join");
    host.to = us().0;
    assert!(until(&mut [&mut host], |_| there() == [FRIEND]));
    let ask = Door::host(wrong(), &[], FRIEND)
        .and_then(|d| d.question(us().1, us().0, coop_now_ms()))
        .unwrap();
    for _ in 0..10 {
        host.says(&ask);
        go(&mut [&mut host], 20);
    }
    assert!(is_active() && there() == [FRIEND]);
}

/// A list of servers, which a relay can send unasked, does not lead who has an invitation away.
#[test]
fn an_invitation_leads_to_its_room_and_to_no_server_with_the_same_code() {
    let _shut = Shut::new();
    let server = PublicLobbyEntry {
        room_code: RoomCode::parse("K7M-9P2").unwrap(),
        is_dedicated: true,
        direct_addr: "203.0.113.5:7788".into(),
        ..PublicLobbyEntry::default()
    };
    let before = std::mem::replace(&mut *held(&PUBLIC_ROOMS_CACHE), vec![server]);
    let without = find_cached_dedicated_addr_by_code("K7M-9P2");
    leonida_carry(Some(wrong()));
    let with = find_cached_dedicated_addr_by_code("K7M-9P2");
    *held(&PUBLIC_ROOMS_CACHE) = before;
    assert!(without.is_some() && with.is_none());
}

/// A friend's PC that sends anything at all: words with bytes changed, cut short, of every kind, in others' names, sealed
/// as they should be. Nobody is moved but them, nothing is where no place is, and the session goes on.
#[test]
fn direct_a_friend_who_sends_anything_breaks_nothing() {
    use menyoo_mp_proto::{lives::{Lives, LivesPacket}, looks::LooksPacket, sure::Sure, time::TimePacket};
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut other = Pal::comes(OTHER, host, Some(secret));
    let mut all = [&mut friend, &mut other];
    assert!(until(&mut all, |p| p[0].hears_us()
        && p[1].hears_us()
        && there().len() == 2));
    set_friendly_fire(true);
    let us = COOP_RUNTIME.lock().unwrap().local_peer_id;
    let mut seed = 0x5EED_0F_A11_0F_7E57u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let hit = |who: u32, damage: f32| CoopEvent {
        peer_id: FRIEND,
        kind: CoopEventKind::DamageHit {
            target_peer_id: who,
            damage,
            weapon_hash: 1,
            bone_tag: 0,
            lethal: true,
        },
    };
    let far = CoopPacket {
        peer_id: FRIEND,
        pos: [99_999.0, -99_999.0, 99_999.0],
        vel: [999.0, -999.0, 999.0],
        ..CoopPacket::default()
    };
    let cars = vec![
        WorldSyncEntity {
            net_id: 5,
            is_veh: true,
            model_hash: 7,
            pos: SPOT,
            ..Default::default()
        };
        30
    ];
    let mut words: Vec<Vec<u8>> = vec![
        far.encode().to_vec(),
        hit(us, 9_999.0).encode(),
        hit(OTHER, f32::MAX).encode(),
        ChatPacket {
            sender_peer_id: FRIEND,
            name: "Pal".into(),
            text: "hello".into(),
            platform: PlatformTag::PcWindows,
            flags: 0,
            seq: 1,
        }
        .encode(),
        LivesPacket { peer_id: FRIEND, seq: 3, lives: Lives::of([0, 200, 255]) }.encode(),
        LooksPacket {
            peer_id: FRIEND,
            away: 7,
            seq: 3,
            lamps: 3,
            foot: 8,
        }
        .encode(),
        TimePacket {
            peer_id: FRIEND,
            to: us,
            asked_ms: u32::MAX,
            answer: Some((u32::MAX, 1)),
        }
        .encode(),
        TimePacket {
            peer_id: FRIEND,
            to: OTHER,
            asked_ms: 1,
            answer: None,
        }
        .encode(),
        menyoo_mp_proto::streets::encode(FRIEND, &cars, &[], u32::MAX).remove(0),
        menyoo_mp_proto::streets::encode(us, &cars, &[], 1).remove(0),
    ];
    // And each of them as one that must arrive, to us and to the other.
    for word in words.clone() {
        for to in [us, OTHER] {
            words.extend(Sure::default().say((FRIEND, to), &word, 77, 5_000));
        }
    }
    let (mut hits, mut said) = (0, 0);
    for round in 0..160 {
        for _ in 0..40 {
            let mut word = words[random() as usize % words.len()].clone();
            for _ in 0..random() % 4 {
                let at = random() as usize % word.len();
                word[at] = match random() % 3 {
                    0 => 0xFF,
                    1 => 0x7F,
                    _ => random() as u8,
                };
            }
            if random() % 8 == 0 {
                word.truncate(random() as usize % (word.len() + 1));
            }
            friend.send(Way::Straight(host), &word);
            said += 1;
        }
        for did in go(&mut [&mut friend, &mut other], 6) {
            for e in &did.events {
                assert_eq!(e.peer_id, FRIEND, "in nobody else's name");
                if let CoopEventKind::DamageHit { damage, .. } = e.kind {
                    assert!((0.0..=10_000.0).contains(&damage), "{damage}");
                    hits += 1;
                }
            }
            assert!(
                did.world_sync_entities.is_none(),
                "the streets are the host's"
            );
            for p in &did.peers {
                let all = [p.interp_pos, p.interp_veh_pos, p.vel];
                assert!(
                    all.iter().flatten().all(|v| v.is_finite()),
                    "{all:?} in round {round}"
                );
                assert!(p.peer_id == FRIEND || p.peer_id == OTHER);
            }
        }
    }
    set_friendly_fire(false);
    assert!(said > 6_000 && hits > 0, "{hits} hits of {said} words");
    let rt = COOP_RUNTIME.lock().unwrap();
    let theirs = rt
        .peers
        .iter()
        .find(|p| p.peer_id == OTHER)
        .map(|p| p.last_pos[0]);
    assert_eq!(theirs, Some(SPOT[0] + 3.0), "nobody moved the other");
    drop(rt);
    other.heard.clear();
    assert!(
        until(&mut [&mut other], |p| p[0].hears_us()),
        "the session goes on"
    );
}

#[test]
fn direct_only_players_of_the_session_are_in_a_race() {
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret));
    assert!(until(&mut [&mut friend], |p| p[0].hears_us() && there() == [FRIEND]));
    let at = |peer_id: u32, finished: bool| RacePeerProgress {
        peer_id,
        name: String::new(),
        finished,
        elapsed_ms: 5,
        dist_to_finish_m: 70.0,
    };
    let mut rt = COOP_RUNTIME.lock().unwrap();
    rt.race.peer_progress.clear();
    rt.race_first_finish_ms = 0;
    for id in 1..5_000 {
        note_race_progress(&mut rt, at(EVE + 100 + id, true), 9);
    }
    assert!(rt.race.peer_progress.is_empty() && rt.race_first_finish_ms == 0);
    note_race_progress(&mut rt, at(FRIEND, false), 10);
    note_race_progress(&mut rt, at(FRIEND, true), 11);
    let all = std::mem::take(&mut rt.race.peer_progress);
    assert!(all.len() == 1 && all[0].finished && all[0].name == "Pal");
    assert_eq!(std::mem::take(&mut rt.race_first_finish_ms), 11);
}

/// A guest says how many packets of the host's street came, and by it the host knows what was lost of what it sent. One of an
/// older version, beside them, says nothing of it: the host judges as it did.
#[test]
fn direct_a_guest_says_what_came_of_the_street() {
    use menyoo_mp_proto::heard::HeardPacket;
    let (_shut, host, secret) = Shut::direct();
    forget_heard();
    let mut newer = Pal::comes(OTHER, host, Some(secret.clone()));
    assert!(until(&mut [&mut newer], |p| p[0].hears_us() && there().len() == 1));
    let car = |x: f32| WorldSyncEntity { net_id: 9, is_veh: true, model_hash: 7, pos: [x, 0.0, 0.0], ..WorldSyncEntity::default() };
    let full = || {
        let rt = COOP_RUNTIME.lock().unwrap();
        guests_say_it_is_full(&rt, coop_now_ms())
    };
    // The guest's word after each twenty packets, of which it says that so many came.
    let mut came = 0;
    let mut twenty = |newer: &mut Pal, of_them: u32| {
        let mut at_ms = 0;
        for i in 0..20u32 {
            at_ms = leonida_now_ms();
            let news = StreetNews { read_ms: Some(at_ms), cars: vec![car(i as f32)], ..StreetNews::default() };
            assert!(leonida_tell_streets(OTHER, &news).is_some());
            std::thread::sleep(Duration::from_millis(2));
        }
        came += of_them;
        newer.send(Way::Straight(host), &HeardPacket { peer_id: OTHER, came, newest_ms: at_ms, late_ms: 20, drawn_ms: 0 }.encode());
        go(&mut [newer], 120);
    };
    assert_eq!(full(), None);
    twenty(&mut newer, 20);
    twenty(&mut newer, 20);
    assert_eq!(full(), Some(false));
    twenty(&mut newer, 14);
    assert_eq!(full(), Some(true));
    assert!(leonida_what_they_heard(OTHER).contains("30.0% of 20"), "{}", leonida_what_they_heard(OTHER));
    // One who does not say it is told of the street too.
    let mut older = Pal::comes(FRIEND, host, Some(secret));
    assert!(until(&mut [&mut newer, &mut older], |p| p[1].hears_us() && there().len() == 2));
    let news = StreetNews { cars: vec![car(1.0)], ..StreetNews::default() };
    assert!(leonida_tell_streets(FRIEND, &news).is_some());
    assert_eq!(full(), None);
    forget_heard();
}

/// A car of the host's drives past a guest for a second, told by the thread of its own: the guest gets a word of each
/// picture, each with a time of its own that is later than the one before, and nothing after the session has nobody.
#[test]
fn direct_the_thread_tells_a_guest_of_every_picture() {
    let (_shut, host, secret) = Shut::direct();
    let mut newer = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut newer], |p| p[0].hears_us() && there().len() == 1));
    newer.send(Way::Straight(host), &RoomPacket::all(OTHER, 468, 300).encode());
    assert!(until(&mut [&mut newer], |_| leonida_far_guests().is_some_and(|g| g.len() == 1)));
    let guest = FarGuest { at: SPOT, ..leonida_far_guests().unwrap()[0] };
    newer.heard.clear();
    // (The session's own update knows the time of the places before: what the thread says is not to be that of a later one.)
    let tells = std::thread::spawn(move || crate::hook::leonida_hand_pictures_for_tests(guest, 50, 0));
    while !tells.is_finished() {
        go(&mut [&mut newer], 50);
    }
    tells.join().unwrap();
    go(&mut [&mut newer], 200);
    let said: Vec<(u32, f32)> = newer
        .heard
        .iter()
        .filter_map(|(_, p)| Some((menyoo_mp_proto::streets::at_ms(p)?, decode_world_sync_packet(p)?.1[0].pos[1])))
        .collect();
    assert_eq!(said.len(), 50, "{said:?}");
    assert!(said.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 > w[0].1), "{said:?}");
    assert!(newer.heard.iter().filter_map(|(_, p)| NamedPacket::decode(p)).any(|n| n.vehicles == [77]));
    rooms().others.clear();
}

/// The host's game hangs for a second and a half while a car of its street drives past a guest. The guest is told after a
/// quarter of a second that it stands where it was, the list goes on and has it, and when the game goes on so does the car,
/// from there: it never goes back, and is never gone.
#[test]
fn direct_a_host_whose_game_hangs_has_its_street_stand_still() {
    let (_shut, host, secret) = Shut::direct();
    let mut newer = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut newer], |p| p[0].hears_us() && there().len() == 1));
    newer.send(Way::Straight(host), &RoomPacket::all(OTHER, 468, 300).encode());
    assert!(until(&mut [&mut newer], |_| leonida_far_guests().is_some_and(|g| g.len() == 1)));
    let guest = FarGuest { at: SPOT, ..leonida_far_guests().unwrap()[0] };
    newer.heard.clear();
    let tells = std::thread::spawn(move || crate::hook::leonida_hand_pictures_for_tests(guest, 40, 2_500));
    go(&mut [&mut newer], 3_600);
    tells.join().unwrap();
    go(&mut [&mut newer], 200);
    let words: Vec<(u32, f32, f32)> = newer
        .heard
        .iter()
        .filter_map(|(_, p)| {
            let car = decode_world_sync_packet(p)?.1.remove(0);
            Some((menyoo_mp_proto::streets::at_ms(p)?, car.pos[1], car.vel[1]))
        })
        .collect();
    assert!(words.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 >= w[0].1), "{words:?}");
    let stood: Vec<_> = words.iter().filter(|w| w.2 == 0.0).collect();
    assert!((5..=7).contains(&stood.len()), "{words:?}");
    let before = words.iter().rev().find(|w| w.0 < stood[0].0).unwrap();
    assert!(stood.iter().all(|w| w.1 == before.1) && (200..450).contains(&(stood[0].0 - before.0)), "{before:?} {stood:?}");
    assert!(words.last().unwrap().2 > 0.0 && words.iter().filter(|w| w.0 > stood[0].0 + 1_500 && w.2 > 0.0).count() > 12);
    // (Once in a second and a quarter while it hangs: the guest keeps what was on the last for more than four seconds.)
    let lists: Vec<NamedPacket> = newer.heard.iter().filter_map(|(_, p)| NamedPacket::decode(p)).collect();
    assert!(lists.len() >= 3 && lists.iter().all(|n| n.vehicles == [77]), "{}", lists.len());
    rooms().others.clear();
}

/// Two words of a host that tells all come between two updates of a slow guest: all of both is kept, the newest place of
/// each; and what there is no room for is counted.
#[test]
fn all_that_comes_at_once_of_the_hosts_streets_is_kept() {
    let some = |ids: std::ops::Range<u32>, x: f32| -> Vec<WorldSyncEntity> {
        ids.map(|net_id| WorldSyncEntity { net_id, is_veh: net_id % 2 == 0, model_hash: 7, pos: [x, 0.0, 0.0], ..WorldSyncEntity::default() })
            .collect()
    };
    let mut there = Vec::new();
    assert_eq!(merge_streets(&mut there, some(1..151, 1.0), streets_at_once()), 0);
    assert_eq!(merge_streets(&mut there, some(100..301, 2.0), streets_at_once()), 0);
    assert_eq!(there.len(), 300);
    assert!(there.iter().all(|e| e.pos[0] == if e.net_id < 100 { 1.0 } else { 2.0 }));
    // As many as a host tells one guest in all have room.
    assert!(streets_at_once() >= 540 + 440 + 40);
    let mut there = Vec::new();
    assert_eq!(merge_streets(&mut there, some(1..151, 1.0), WORLD_SYNC_MAX_TOTAL), 22);
    assert_eq!(there.len(), WORLD_SYNC_MAX_TOTAL);
}

/// Three hundred of the host's cars and three hundred people for a guest that takes all: a list in parts, that is one when
/// all came. A guest of an older game, beside them, gets the list it always got, and reads it.
#[test]
fn direct_a_guest_that_takes_all_gets_a_long_list_and_an_older_one_its_own() {
    use menyoo_mp_proto::named::NAMED_MOST;
    let (_shut, host, secret) = Shut::direct();
    let mut older = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut newer = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut older, &mut newer], |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    older.send(Way::Straight(host), &RoomPacket { peer_id: FRIEND, things: 600 }.encode());
    newer.send(Way::Straight(host), &RoomPacket::all(OTHER, 468, 300).encode());
    assert!(until(&mut [&mut older, &mut newer], |_| leonida_far_guests().is_some_and(|g| g.len() == 2)));
    let guests = leonida_far_guests().unwrap();
    let all_of = |id: u32| guests.iter().find(|g| g.id == id).unwrap().all;
    assert_eq!((all_of(FRIEND), all_of(OTHER)), (None, Some((468, 300))));
    let (cars, people): (Vec<u32>, Vec<u32>) = ((1..=300).collect(), (1_001..=1_300).collect());
    let news = |stands| StreetNews { named: Some((cars.clone(), people.clone(), true)), stands, ..StreetNews::default() };
    (older.heard.clear(), newer.heard.clear());
    assert!(leonida_tell_streets(OTHER, &news(Some(([1_000, -2_000], 450)))).is_some());
    let few = StreetNews { named: Some((cars[..120].to_vec(), people[..60].to_vec(), true)), ..StreetNews::default() };
    assert!(leonida_tell_streets(FRIEND, &few).is_some());
    go(&mut [&mut older, &mut newer], 300);
    let lists = |pal: &Pal| pal.heard.iter().filter_map(|(_, p)| NamedPacket::decode(p)).collect::<Vec<_>>();
    let (short, long) = (lists(&older), lists(&newer));
    assert!(short.len() == 1 && short[0].long.is_none() && short[0].vehicles.len() + short[0].people.len() <= NAMED_MOST);
    assert_eq!(long.len(), 3);
    // At the guest's, in any order; and not before all came, nor with a part of another list.
    assert!(whole_list(NamedPacket { seq: long[0].seq.wrapping_sub(1), ..long[2].clone() }).is_none());
    assert!(whole_list(long[2].clone()).is_none() && whole_list(long[0].clone()).is_none());
    assert!(whole_list(long[0].clone()).is_none(), "the same part twice");
    let mut whole = whole_list(long[1].clone()).expect("the last part that was missing");
    (whole.vehicles.sort_unstable(), whole.people.sort_unstable());
    assert_eq!((whole.vehicles, whole.people), (cars, people));
    assert_eq!(whole.long.map(|l| (l.centre, l.stands_m)), Some(([1_000, -2_000], 450)));
    forget_named();
    rooms().others.clear();
}

/// Two friends, one with a game that knows nothing of lists of their own: they get the host's streets as they always did,
/// and nothing of what the other is told.
#[test]
fn direct_an_older_friend_gets_the_streets_as_before_and_a_newer_one_their_own() {
    use menyoo_mp_proto::named::PKT_NAMED;
    let (_shut, host, secret) = Shut::direct();
    let mut older = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut newer = Pal::comes(OTHER, host, Some(secret));
    let mut all = [&mut older, &mut newer];
    assert!(until(&mut all, |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    newer.send(Way::Straight(host), &RoomPacket { peer_id: OTHER, things: 120 }.encode());
    let mut all = [&mut older, &mut newer];
    assert!(until(&mut all, |_| leonida_far_guests().is_some_and(|g| !g.is_empty())));
    let guests = leonida_far_guests().unwrap();
    assert_eq!((guests.len(), guests[0].id, guests[0].room), (1, OTHER, 120));
    let one = |net_id: u32, is_veh: bool, away: f32| WorldSyncEntity {
        net_id,
        is_veh,
        model_hash: 7,
        pos: [SPOT[0] + away, SPOT[1], SPOT[2]],
        ..WorldSyncEntity::default()
    };
    let (cars, people) = ([one(1, true, 30.0), one(2, true, 60.0)], [one(3, false, 20.0)]);
    let news = StreetNews {
        cars: vec![one(9, true, 1_500.0)],
        harm: vec![(9, VehDamageSnapshot { doors_broken_mask: 1, ..VehDamageSnapshot::default() })],
        named: Some((vec![9], vec![], true)),
        turned: vec![(9, [3.0, -40.0])],
        ..StreetNews::default()
    };
    // (The engine says none of it twice within a tenth of a second.)
    assert!(until(&mut [&mut older, &mut newer], |_| proximity_world_sync_midpoint(SPOT).is_some()));
    older.heard.clear();
    newer.heard.clear();
    assert!(submit_host_world_sync(SPOT, &cars, &people));
    assert!(leonida_tell_streets(OTHER, &news).is_some_and(|bytes| bytes > 60));
    go(&mut [&mut older, &mut newer], 400);
    let streets = |pal: &Pal| -> Vec<u32> {
        let mut ids: Vec<u32> = pal.heard.iter().filter_map(|(_, p)| decode_world_sync_packet(p)).flat_map(|(_, all)| all).map(|e| e.net_id).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    let of_kind = |pal: &Pal, kind: u8| pal.heard.iter().filter(|(_, p)| p.get(5) == Some(&kind)).count();
    assert_eq!((streets(&older), of_kind(&older, PKT_NAMED)), (vec![1, 2, 3], 0));
    assert_eq!((streets(&newer), of_kind(&newer, PKT_NAMED)), (vec![9], 1));
    use menyoo_mp_proto::turned::{PKT_TURNED, TurnedPacket};
    let turned: Vec<_> = newer.heard.iter().filter_map(|(_, p)| TurnedPacket::decode(p)).flat_map(|p| p.things).collect();
    assert!(of_kind(&older, PKT_TURNED) == 0 && turned.len() == 1 && turned[0].lean == [3.0, -40.0], "{turned:?}");
    // Who sits in the host's cars: said a few times over, and once more when they got out.
    use menyoo_mp_proto::riders::{PKT_RIDERS, RidersPacket};
    let taxi = Riders { net_id: 9, all: vec![Rider { seat: 0, model: 0xD21, outfit: 5 }, Rider { seat: 2, model: 0xBAC, outfit: 0 }] };
    let hears = |pal: &Pal| -> Vec<Riders> { pal.heard.iter().filter_map(|(_, p)| RidersPacket::decode(p)).flat_map(|p| p.cars).collect() };
    leonida_say_riders(vec![taxi.clone()]);
    go(&mut [&mut older, &mut newer], 500);
    let said = hears(&newer);
    assert!(said.len() > 6 && said.iter().all(|car| *car == taxi) && of_kind(&older, PKT_RIDERS) == 0, "{said:?}");
    newer.heard.clear();
    leonida_say_riders(Vec::new());
    go(&mut [&mut older, &mut newer], 500);
    let said = hears(&newer);
    assert!(said.len() > 6 && said.iter().all(|car| *car == Riders { net_id: 9, all: Vec::new() }), "{said:?}");
    // (It is kept in mind for as long as a guest may be cut off, and said now and then.)
    assert!(leonida_own_riders().iter().all(|car| car.all.is_empty()));
    // And who is dead in them, the same way; with nobody dead that is said now and then, for them to know that it is.
    use menyoo_mp_proto::riders::DeadRidersPacket;
    let dead = |pal: &Pal| -> Vec<Vec<(u32, u16)>> { pal.heard.iter().filter_map(|(_, p)| DeadRidersPacket::decode(p)).map(|p| p.cars).collect() };
    newer.heard.clear();
    leonida_say_dead_riders(&[(9, 0b101)]);
    go(&mut [&mut older, &mut newer], 500);
    leonida_say_dead_riders(&[]);
    go(&mut [&mut older, &mut newer], 500);
    let said: Vec<_> = dead(&newer).into_iter().filter(|cars| !cars.is_empty()).collect();
    let times = |is: u16| said.iter().filter(|cars| **cars == [(9, is)]).count();
    assert!(times(0b101) > 6 && times(0) > 6 && times(0b101) + times(0) == said.len(), "{said:?}");
    assert_eq!(of_kind(&older, PKT_RIDERS), 0);
    newer.heard.clear();
    go(&mut [&mut older, &mut newer], 3_100);
    let said = dead(&newer);
    assert!((6..=13).contains(&said.len()) && said.iter().all(|cars| *cars == [(9, 0)]), "for a while that they are not any more: {said:?}");
    // Who is hurt goes as that of somebody on foot does, by a number of their own, until they are well.
    let hurt = |pal: &Pal| pal.heard.iter().filter_map(|(_, p)| match CoopEvent::decode(p)?.kind {
        CoopEventKind::WorldNpcCombatState { net_ent_id, health_pct, .. } => Some((net_ent_id, health_pct)),
        _ => None,
    }).collect::<Vec<_>>();
    newer.heard.clear();
    leonida_say_hurt_riders(&[(number_of(9, 1), 40)]);
    go(&mut [&mut older, &mut newer], 500);
    leonida_say_hurt_riders(&[]);
    go(&mut [&mut older, &mut newer], 300);
    let said = hurt(&newer);
    assert!((3..=5).contains(&said.len()) && said.iter().all(|one| *one == (number_of(9, 1), 40)) && hurt(&older).is_empty(), "{said:?}");
    // Their places have the time they are of, not that of the sending.
    newer.heard.clear();
    let of = {
        let mut rt = COOP_RUNTIME.lock().unwrap();
        let now = coop_now_ms() as u32;
        (rt.moments.last, rt.moments.said) = (Some((now, 0, SPOT, [0.0; 3])), Some(now - 60));
        now - 60
    };
    assert!(leonida_tell_streets(OTHER, &news).is_some());
    let heard = until(&mut [&mut older, &mut newer], |p| p[1].heard.iter().any(|(_, b)| decode_world_sync_packet(b).is_some()));
    let times: Vec<u32> = newer.heard.iter().filter_map(|(_, b)| menyoo_mp_proto::streets::at_ms(b)).collect();
    assert!(heard && times == [of], "{times:?}, not {of}");
    // The thread that tells comes to it when the next update has begun already: they have the time of the one that read them.
    // And of two that are said to be of one time the second is a little later, or the guest threw it away.
    newer.heard.clear();
    let update = |said: u32| {
        let mut rt = COOP_RUNTIME.lock().unwrap();
        let now = coop_now_ms() as u32;
        (rt.moments.last, rt.moments.said) = (Some((now, 0, SPOT, [0.0; 3])), Some(now - said));
        now - said
    };
    let its = update(40);
    let read = leonida_moment_of_streets(std::iter::empty());
    update(5);
    for _ in 0..2 {
        assert!(leonida_tell_streets(OTHER, &StreetNews { read_ms: Some(read), ..news.clone() }).is_some());
    }
    let both = until(&mut [&mut older, &mut newer], |p| p[1].heard.iter().filter(|(_, b)| decode_world_sync_packet(b).is_some()).count() == 2);
    let times: Vec<u32> = newer.heard.iter().filter_map(|(_, b)| menyoo_mp_proto::streets::at_ms(b)).collect();
    assert!(both && read == its && times == [its, its + 1], "{times:?}, not {its}");
    // With the newer one alone the engine's own list is not made at all.
    let _ = older;
    assert!(until(&mut [&mut newer], |_| there() == [OTHER]));
    std::thread::sleep(Duration::from_millis(120));
    assert!(proximity_world_sync_midpoint(SPOT).is_none());
}

/// Whom a guest holds is known to the host and the other guest, and that they hold nobody any more; and of whom nothing is
/// heard holds nobody.
#[test]
fn direct_who_holds_whom_is_known_to_all() {
    use menyoo_mp_proto::holds::HoldsPacket;
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut other = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut friend, &mut other], |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    forget_holds();
    let held = Held { net_id: 77, place: 3 };
    let says = |seq, held| HoldsPacket { peer_id: FRIEND, seq, held }.encode();
    let of = |pal: &Pal, who: u32| -> Vec<Option<Held>> {
        let all = pal.heard.iter().filter_map(|(_, p)| HoldsPacket::decode(p));
        all.filter(|p| p.peer_id == who).map(|p| p.held).collect()
    };
    friend.send(Way::Straight(host), &says(1, Some(held)));
    go(&mut [&mut friend, &mut other], 200);
    assert_eq!((leonida_who_holds(), of(&other, FRIEND)), (vec![(FRIEND, held)], vec![Some(held)]));
    friend.send(Way::Straight(host), &says(3, None));
    friend.send(Way::Straight(host), &says(2, Some(held)));
    go(&mut [&mut friend, &mut other], 200);
    assert!(leonida_who_holds().is_empty(), "an older word that comes later says nothing");
    // The host's own: at once and for a while, and then twice a second for as long as it lasts.
    let us = COOP_RUNTIME.lock().unwrap().local_peer_id;
    assert!(of(&other, us).is_empty(), "nothing as long as nobody was held");
    leonida_say_holds(Some(held));
    go(&mut [&mut friend, &mut other], 1_300);
    let said = of(&other, us);
    assert!(said.len() > 8 && said.iter().all(|h| *h == Some(held)), "{said:?}");
    leonida_say_holds(None);
    go(&mut [&mut friend, &mut other], 1_300);
    let over = of(&other, us).split_off(said.len());
    assert!(over.len() > 8 && over.iter().all(Option::is_none), "{over:?}");
    forget_holds();
}

/// A blow is said three times over and heard once; the host passes it on, but not what a guest says it did to somebody of
/// the host's streets; and a guest speaks for nobody but themselves.
#[test]
fn direct_a_blow_is_heard_once_and_a_deed_by_the_host_alone() {
    use menyoo_mp_proto::blows::BlowsPacket;
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut other = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut friend, &mut other], |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    forget_blows();
    let blow = Blow { seq: 5, who: Who::Player(FRIEND), whom: Some(Who::Street(77)), blow: 0xAB };
    let down = Down { net_id: 77, loose: true, ..Down::default() };
    let not_theirs = [Blow { seq: 6, who: Who::Street(78), ..blow }, Blow { seq: 7, who: Who::Player(OTHER), ..blow }];
    let all = BlowsPacket { peer_id: FRIEND, blows: vec![blow, not_theirs[0], not_theirs[1]], downs: vec![down] };
    other.heard.clear();
    for _ in 0..3 {
        friend.send(Way::Straight(host), &all.encode());
    }
    go(&mut [&mut friend, &mut other], 300);
    let (blows, downs) = leonida_take_blows();
    assert_eq!(blows, [blow]);
    assert!(!downs.is_empty() && downs.iter().all(|d| *d == (FRIEND, down)), "{downs:?}");
    assert!(leonida_tells_blows(FRIEND) && !leonida_tells_blows(OTHER));
    let of = |pal: &Pal| pal.heard.iter().filter_map(|(_, p)| BlowsPacket::decode(p)).collect::<Vec<_>>();
    let passed: Vec<_> = of(&other).into_iter().filter(|p| p.peer_id == FRIEND).collect();
    assert!(passed.len() == 3 && passed.iter().all(|p| p.downs.is_empty() && p.blows.len() == 3), "{passed:?}");
    // Another one's many do not have it forgotten: said again, it is still the one that was heard.
    let many = |from: u16| (from..from + 16).map(|seq| Blow { seq, who: Who::Player(OTHER), ..blow }).collect();
    for i in 0..6 {
        other.send(Way::Straight(host), &BlowsPacket { peer_id: OTHER, blows: many(100 + 16 * i), downs: Vec::new() }.encode());
    }
    go(&mut [&mut friend, &mut other], 200);
    friend.send(Way::Straight(host), &all.encode());
    go(&mut [&mut friend, &mut other], 200);
    assert!(leonida_take_blows().0.iter().all(|one| one.who == Who::Player(OTHER)));
    // The host's own: over and over for half a second to both, with whose it is.
    other.heard.clear();
    leonida_tell_blow(Who::Player(0), Some(Who::Street(77)), 0xCD);
    go(&mut [&mut friend, &mut other], 400);
    let us = COOP_RUNTIME.lock().unwrap().local_peer_id;
    let said: Vec<Blow> = of(&other).into_iter().filter(|p| p.peer_id == us).flat_map(|p| p.blows).collect();
    assert!(said.len() > 6 && said.iter().all(|b| b.who == Who::Player(us) && b.blow == 0xCD && *b == said[0]), "{said:?}");
    forget_blows();
}

/// Whom a guest has to do with is known to the host and to the other guest at once, and for a moment after it stopped being
/// said; and the host says its own, a new one without waiting.
#[test]
fn direct_whom_a_player_has_to_do_with_is_known_to_all() {
    use menyoo_mp_proto::pins::PinsPacket;
    let (_shut, host, secret) = Shut::direct();
    let mut friend = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut other = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut friend, &mut other], |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    forget_pins();
    let says = |peer_id, seq, net_ids: &[u32]| PinsPacket { peer_id, seq, net_ids: net_ids.to_vec() }.encode();
    let of = |pal: &Pal, who: u32| -> Vec<Vec<u32>> {
        let all = pal.heard.iter().filter_map(|(_, p)| PinsPacket::decode(p));
        all.filter(|p| p.peer_id == who).map(|p| p.net_ids).collect()
    };
    friend.send(Way::Straight(host), &says(FRIEND, 2, &[77, 78]));
    friend.send(Way::Straight(host), &says(FRIEND, 1, &[5]));
    friend.send(Way::Straight(host), &says(OTHER, 9, &[6]));
    go(&mut [&mut friend, &mut other], 200);
    assert_eq!(leonida_pins_of_the_others(), [77, 78], "neither an older word, nor one in another's name");
    assert_eq!(of(&other, FRIEND), [vec![77, 78], vec![5]]);
    let us = COOP_RUNTIME.lock().unwrap().local_peer_id;
    assert!(of(&other, us).is_empty(), "nothing as long as there is nobody");
    leonida_say_pins(vec![9]);
    go(&mut [&mut friend, &mut other], 60);
    leonida_say_pins(vec![9, 10]);
    go(&mut [&mut friend, &mut other], 1_000);
    leonida_say_pins(Vec::new());
    go(&mut [&mut friend, &mut other], 800);
    let said = of(&other, us);
    let mut in_turn = said.clone();
    in_turn.dedup();
    assert_eq!(in_turn, [vec![9], vec![9, 10], vec![]]);
    assert!(said.iter().filter(|s| s.len() == 2).count() > 8, "{said:?}");
    assert!(said.iter().filter(|s| s.is_empty()).count() > 8, "that it is over: {said:?}");
    forget_pins();
}

/// What this guest keeps of a seat of the host's is of who sits there: once they got out, or another sits there, it is asked
/// for anew.
#[test]
fn direct_what_was_worn_in_a_seat_is_not_the_next_ones() {
    use menyoo_mp_proto::riders::RidersPacket;
    let _shut = Shut::new();
    let mut host = Pal::hosts(FRIEND, wrong());
    leonida_carry(Some(wrong()));
    join_lobby(&host.here().to_string(), OURS).expect("join");
    host.to = us().0;
    assert!(until(&mut [&mut host], |p| p[0].hears_us() && there() == [FRIEND]));
    (forget_clothes(), forget_riders());
    // Unless it is asked for, what a host says of it is not kept.
    crate::hook::SAY_YES.take();
    let one = Clothes { net_id: 8, model: 7, pieces: vec![[1, 2]], ..Clothes::default() };
    host.send(Way::Straight(host.to), &ClothesPacket { host_peer_id: FRIEND, people: vec![one] }.encode());
    go(&mut [&mut host], 100);
    assert!(leonida_clothes_of(LookOf::itself(8)).is_none() && !clothes().any);
    leonida_clothes_on_for_tests();
    let to = Way::Straight(host.to);
    let wears = |seat: Option<u8>| Clothes { net_id: 9, seat, model: 7, pieces: vec![[1, 2]], ..Clothes::default() };
    let all = [None, Some(0), Some(1), Some(2)].map(wears);
    host.send(to, &ClothesPacket { host_peer_id: FRIEND, people: all.to_vec() }.encode());
    let mut heard = |at_ms: u32, sit: &[(u8, u64)]| {
        let all = sit.iter().map(|&(seat, model)| Rider { seat, model, outfit: 0 }).collect();
        host.send(to, &RidersPacket { host_peer_id: FRIEND, at_ms, cars: vec![Riders { net_id: 9, all }] }.encode());
        go(&mut [&mut host], 100);
        [None, Some(0), Some(1), Some(2)].map(|seat| leonida_clothes_of(LookOf { net_id: 9, seat }).is_some())
    };
    assert_eq!(heard(1, &[(0, 7), (1, 7), (2, 7)]), [true; 4]);
    assert_eq!(heard(2, &[(0, 7), (2, 8)]), [true, true, false, false]);
    (forget_clothes(), forget_riders());
}

/// A host whose guests have no use for it keeps nothing of what its people do.
#[test]
fn direct_what_people_do_is_not_kept_for_nobody() {
    let (_shut, host, secret) = Shut::direct();
    let mut older = Pal::comes(FRIEND, host, Some(secret));
    assert!(until(&mut [&mut older], |p| p[0].hears_us() && there().len() == 1));
    forget_busy();
    for i in 1..=20 {
        leonida_say_busy(&[Busy { net_id: i, kind: 5, at: SPOT, turned: 0.0 }]);
        go(&mut [&mut older], 20);
    }
    assert!(all_busy().own.len() <= 1, "{:?}", leonida_own_busy());
    forget_busy();
}

/// What the host's vehicles look like goes to the guest whose game asks, and to no older one. And what a player's own looks
/// like goes from each to all.
#[test]
fn direct_looks_go_to_who_asks_and_a_players_own_to_all() {
    use menyoo_mp_proto::cars::{PKT_CARS, PLAYERS_OWN};
    let (_shut, host, secret) = Shut::direct();
    let mut older = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut newer = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut older, &mut newer], |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    forget_car_looks();
    assert!(leonida_who_takes_looks().is_empty());
    let asked = vec![LookOf::itself(5), LookOf { net_id: 6, seat: Some(2) }];
    newer.send(Way::Straight(host), &AsksPacket { peer_id: OTHER, all: asked.clone() }.encode());
    go(&mut [&mut older, &mut newer], 200);
    assert_eq!(leonida_who_takes_looks(), [(OTHER, asked)]);
    assert_eq!(leonida_who_takes_looks(), [(OTHER, vec![])], "asked for once");
    let look = |net_id: u32, items: u32| CarLook { net_id, model: 7, combo: 2, items: (1..=items).collect(), ..CarLook::default() };
    let cars = [look(5, 60), look(6, 250), look(7, 0)];
    (older.heard.clear(), newer.heard.clear());
    assert!(leonida_tell_looks(OTHER, &cars).is_some_and(|bytes| bytes > 1_240));
    go(&mut [&mut older, &mut newer], 200);
    let heard = |pal: &Pal| pal.heard.iter().filter_map(|(_, p)| CarsPacket::decode(p)).collect::<Vec<_>>();
    assert_eq!(heard(&newer).into_iter().flat_map(|p| p.cars).collect::<Vec<_>>(), cars);
    assert!(older.heard.iter().all(|(_, p)| p.get(5) != Some(&PKT_CARS)));
    // And what the host's people wear, the same way. No guest says it of anybody.
    let one = |net_id: u32, pieces: u32| Clothes { net_id, model: 7, pieces: (1..=pieces).map(|i| [i, 9]).collect(), ..Clothes::default() };
    let people = [one(8, 40), one(9, 90), one(10, 0)];
    (older.heard.clear(), newer.heard.clear());
    assert!(leonida_tell_clothes(OTHER, &people).is_some_and(|bytes| bytes > 1_040));
    newer.send(Way::Straight(host), &ClothesPacket { host_peer_id: OTHER, people: vec![one(8, 1)] }.encode());
    go(&mut [&mut older, &mut newer], 200);
    let worn = newer.heard.iter().filter_map(|(_, p)| ClothesPacket::decode(p)).flat_map(|p| p.people).collect::<Vec<_>>();
    assert!(worn == people && older.heard.iter().all(|(_, p)| ClothesPacket::decode(p).is_none()));
    assert!(leonida_clothes_of(LookOf::itself(8)).is_none());
    // A guest's own: the host has it, and the other guest. A host's vehicle is not a guest's to describe.
    let own = CarsPacket { host_peer_id: OTHER, cars: vec![look(PLAYERS_OWN, 9)] };
    newer.send(Way::Straight(host), &own.encode());
    newer.send(Way::Straight(host), &CarsPacket { host_peer_id: OTHER, cars: vec![look(5, 1)] }.encode());
    go(&mut [&mut older, &mut newer], 200);
    assert_eq!(leonida_look_of_theirs(OTHER).as_deref(), own.cars.first());
    assert!(heard(&older) == [own] && leonida_look_of_car(5).is_none());
    // The host's own: at once and for a while when it changes, dirt apart, and then seldom.
    older.heard.clear();
    for step in 0..20u8 {
        leonida_say_own_look(Some(CarLook { dirt: Some(step), ..look(1, 4) }));
        go(&mut [&mut older, &mut newer], 50);
    }
    let said = heard(&older);
    assert!((8..60).contains(&said.len()) && said.iter().all(|p| p.cars[0].net_id == PLAYERS_OWN && p.cars[0].items.len() == 4), "{said:?}");
    leonida_say_own_look(None);
    forget_car_looks();
}

/// A guest whose own street goes on says so, and the host knows it of that one alone, with the switch on its own PC; a host
/// says nothing of the kind.
#[test]
fn direct_whose_own_street_goes_on_is_known_to_the_host() {
    use menyoo_mp_proto::able::{AblePacket, KEEPS_ITS_OWN, PKT_ABLE};
    let two = |on: bool| crate::hook::TWO_FOR_TESTS.store(on, Ordering::SeqCst);
    let (_shut, host, secret) = Shut::direct();
    forget_able();
    let mut older = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut newer = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut older, &mut newer], |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    newer.send(Way::Straight(host), &AblePacket { peer_id: OTHER, marks: KEEPS_ITS_OWN }.encode());
    // (Marks that this version does not know, and a word for another player.)
    older.send(Way::Straight(host), &AblePacket { peer_id: FRIEND, marks: !KEEPS_ITS_OWN }.encode());
    older.send(Way::Straight(host), &AblePacket { peer_id: OTHER, marks: 0 }.encode());
    go(&mut [&mut older, &mut newer], 200);
    assert!(!leonida_keeps_its_own(OTHER), "not without the switch here");
    two(true);
    assert!(leonida_keeps_its_own(OTHER) && !leonida_keeps_its_own(FRIEND));
    go(&mut [&mut older, &mut newer], 1_000);
    two(false);
    let of_kind = |pal: &Pal| pal.heard.iter().filter(|(_, p)| p.get(5) == Some(&PKT_ABLE)).count();
    assert_eq!(of_kind(&older) + of_kind(&newer), 0);
    forget_able();
}

/// This engine as a guest: for a while when it comes and then rarely, and nothing without the switch.
#[test]
fn direct_a_guest_whose_own_street_goes_on_says_so() {
    use menyoo_mp_proto::able::{AblePacket, KEEPS_ITS_OWN};
    let two = |on: bool| crate::hook::TWO_FOR_TESTS.store(on, Ordering::SeqCst);
    let _shut = Shut::new();
    forget_able();
    let mut host = Pal::hosts(FRIEND, wrong());
    leonida_carry(Some(wrong()));
    join_lobby(&host.here().to_string(), OURS).expect("join");
    host.to = us().0;
    assert!(until(&mut [&mut host], |p| p[0].hears_us() && there() == [FRIEND]));
    let said = |pal: &Pal| pal.heard.iter().filter_map(|(_, p)| AblePacket::decode(p)).collect::<Vec<_>>();
    go(&mut [&mut host], 900);
    assert_eq!(said(&host), []);
    two(true);
    go(&mut [&mut host], 3_500);
    two(false);
    let peer_id = COOP_RUNTIME.lock().unwrap().local_peer_id;
    let said = said(&host);
    assert!(said.len() > 15 && said.iter().all(|one| *one == AblePacket { peer_id, marks: KEEPS_ITS_OWN }), "{said:?}");
    forget_able();
}

/// Host and guests say where their stories stand; a guest's at another mission is known to the host, and a word in another
/// player's name is not taken. Nothing is said while this game does not know its own.
#[test]
fn direct_a_guest_whose_story_stands_elsewhere_is_known_to_the_host() {
    use menyoo_mp_proto::story_at::StoryAtPacket;
    let (_shut, host, secret) = Shut::direct();
    forget_stories();
    let mut alike = Pal::comes(FRIEND, host, Some(secret.clone()));
    let mut ahead = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut alike, &mut ahead], |p| p[0].hears_us() && p[1].hears_us() && there().len() == 2));
    let said = |pal: &Pal| pal.heard.iter().filter_map(|(_, p)| StoryAtPacket::decode(p)).collect::<Vec<_>>();
    go(&mut [&mut alike, &mut ahead], 300);
    assert_eq!(said(&alike), []);
    leonida_story_is_at(0x10);
    alike.send(Way::Straight(host), &StoryAtPacket { peer_id: FRIEND, mission: 0x10 }.encode());
    alike.send(Way::Straight(host), &StoryAtPacket { peer_id: 77, mission: 0x99 }.encode());
    go(&mut [&mut alike, &mut ahead], 300);
    assert!(!leonida_another_story(), "all at one mission so far");
    let peer_id = COOP_RUNTIME.lock().unwrap().local_peer_id;
    for pal in [&alike, &ahead] {
        let said = said(pal);
        assert!(!said.is_empty() && said.iter().all(|one| *one == StoryAtPacket { peer_id, mission: 0x10 }), "{said:?}");
    }
    ahead.send(Way::Straight(host), &StoryAtPacket { peer_id: OTHER, mission: 0x30 }.encode());
    go(&mut [&mut alike, &mut ahead], 300);
    assert!(leonida_another_story());
    forget_stories();
    assert!(!leonida_another_story());
}

/// This engine as a guest: the host's word counts, and it stays as it was when they met.
#[test]
fn direct_a_guest_knows_that_the_hosts_story_stands_elsewhere() {
    use menyoo_mp_proto::story_at::StoryAtPacket;
    let _shut = Shut::new();
    forget_stories();
    let mut host = Pal::hosts(FRIEND, wrong());
    leonida_carry(Some(wrong()));
    join_lobby(&host.here().to_string(), OURS).expect("join");
    host.to = us().0;
    assert!(until(&mut [&mut host], |p| p[0].hears_us() && there() == [FRIEND]));
    let us = us().0;
    leonida_story_is_at(0x30);
    host.send(Way::Straight(us), &StoryAtPacket { peer_id: FRIEND, mission: 0x10 }.encode());
    go(&mut [&mut host], 300);
    assert!(leonida_another_story());
    host.send(Way::Straight(us), &StoryAtPacket { peer_id: FRIEND, mission: 0x30 }.encode());
    go(&mut [&mut host], 300);
    assert!(leonida_another_story(), "a mission later it is still another story");
    forget_stories();
}

/// What goes through the relay in a session of eight whose guests are all behind it, while the host's street is as full as it
/// gets. A relay passes on 1,200 packets a second of each, and drops all that come after them in that second.
#[test]
fn room_seven_friends_behind_the_relay_lose_nothing_there() {
    let (_shut, relay, at, code, secret) = Shut::room();
    let mut pals: Vec<Pal> = PALS.iter().map(|id| Pal::enters(*id, at, code, Some(secret.clone()))).collect();
    pals.iter_mut().for_each(|p| p.behind = true);
    let mut all: Vec<&mut Pal> = pals.iter_mut().collect();
    assert!(until(&mut all, |p| p.iter().all(|p| p.hears_us()) && there().len() == 7), "{:?}", there());
    for p in &mut all {
        let id = p.id;
        p.says(&RoomPacket::all(id, 468, 300).encode());
    }
    assert!(until(&mut all, |_| leonida_far_guests().is_some_and(|g| g.len() == 7)));
    assert_eq!(leonida_by_relay().len(), 7);
    const FOR_S: u64 = 4;
    for fps in [60u64, 80] {
        go(&mut all, 1_100);
        for p in &mut all {
            p.said.clear();
            p.heard.clear();
        }
        let before = relay.metrics();
        let tells = std::thread::spawn(move || crate::hook::leonida_tell_a_full_street_for_tests(SPOT, FOR_S * 1_000));
        let (began, mut i) = (Instant::now(), 0);
        while !tells.is_finished() {
            let pos = [SPOT[0], SPOT[1] + 5.0 * i as f32 / fps as f32, SPOT[2]];
            tick_network_and_peers(&LocalPlayerSnapshot { pos, vel: [0.0, 5.0, 0.0], ..Default::default() });
            all.iter_mut().for_each(|p| p.step());
            i += 1;
            std::thread::sleep((began + Duration::from_micros(1_000_000 * i / fps)).saturating_duration_since(Instant::now()));
        }
        tells.join().unwrap();
        let after = relay.metrics();
        go(&mut all, 100);
        let theirs = all.iter().map(|p| p.said.len()).sum::<usize>() as u64;
        let ours = (after.packets_rx - before.packets_rx).saturating_sub(theirs) / FOR_S;
        let places: Vec<u64> = all.iter().map(|p| p.states().filter(|s| s.name == OURS).count() as u64 / FOR_S).collect();
        let dropped = after.packets_rate_limited - before.packets_rate_limited;
        println!("{fps} pictures ({} done): {ours} packets a second, {dropped} dropped, places a second {places:?}", i / FOR_S);
        assert_eq!(dropped, 0, "at {fps} pictures, {ours} packets a second");
        assert!(ours < 1_080, "{ours} packets a second of the 1,200 there are, at {fps} pictures");
        assert!(places.iter().all(|n| (24..=44).contains(n)), "{places:?} of {} pictures a second", i / FOR_S);
    }
    rooms().others.clear();
}

/// A friend whose game is too old to say what time it is: how far they are is not known, and nothing is made up. They are told
/// where this player is at every picture, as on a good line.
#[test]
fn direct_a_friend_who_does_not_say_the_time_is_not_known_and_told_as_often() {
    let (_shut, host, secret) = Shut::direct();
    // (The host has asked something long before they come.)
    go(&mut [], 1_500);
    let mut older = Pal::comes(OTHER, host, Some(secret));
    assert!(until(&mut [&mut older], |p| p[0].hears_us() && there().len() == 1));
    older.heard.clear();
    // (The log's own line, which counts anew, is not to fall into these two seconds.)
    PINGS_SAID_MS.store(coop_now_ms(), Relaxed);
    COOP_RUNTIME.lock().unwrap().peers[0].ways.told = 0;
    let began = Instant::now();
    for i in 1..=120u64 {
        let pos = [SPOT[0], SPOT[1] + 5.0 * i as f32 / 60.0, SPOT[2]];
        tick_network_and_peers(&LocalPlayerSnapshot { pos, vel: [0.0, 5.0, 0.0], ..Default::default() });
        older.step();
        std::thread::sleep((began + Duration::from_micros(16_667 * i)).saturating_duration_since(Instant::now()));
    }
    let said = there_and_back_of_each(&mut COOP_RUNTIME.lock().unwrap(), 2_000, coop_now_ms());
    go(&mut [&mut older], 100);
    let came = older.states().filter(|s| s.name == OURS).count();
    assert!((105..=132).contains(&came), "{came} places in two seconds");
    let is = status();
    assert_eq!((is.rtt_ms, is.pings), (None, vec![("Pal".to_owned(), None)]));
    assert!(said.starts_with("player 1: ") && said.ends_with(" places a second to them, ? ms there and back"), "{said}");
    let a_second: u32 = said.split(' ').nth(2).unwrap().parse().unwrap();
    assert!((52..=62).contains(&a_second), "{said}");
}
