//! What a stranger can send: random, truncated and damaged datagrams on every decoder. No decoder
//! may panic, and what it lets through must be safe to use (finite numbers in range, clean text).
//! The generator is seeded, so a failure repeats.

use leonida_mp::*;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    /// A byte that is often one of the values lengths and counts go wrong on.
    fn byte(&mut self) -> u8 {
        match self.below(6) {
            0 => 0,
            1 => 0xFF,
            2 => self.below(20) as u8,
            _ => self.next() as u8,
        }
    }

    /// A float as an attacker would choose it.
    fn float(&mut self) -> f32 {
        const PICKS: [f32; 12] = [
            0.0,
            -0.0,
            1.0,
            -99_999.0,
            99_999.0,
            1e30,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        match self.below(3) {
            0 => PICKS[self.below(PICKS.len())],
            1 => f32::from_bits(self.next() as u32),
            _ => (self.next() as i32 as f32) * 1e-5,
        }
    }
}

fn assert_text(what: &str, s: &str, max: usize) {
    assert!(s.len() <= max, "{what}: {} bytes, at most {max}", s.len());
    assert!(
        !s.chars().any(|c| (c.is_control() && c != '\n')
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')),
        "{what}: {s:?}"
    );
}

fn assert_line(what: &str, s: &str, max: usize) {
    assert_text(what, s, max);
    assert!(!s.contains('\n'), "{what}: {s:?}");
}

fn assert_pos(p: [f32; 3]) {
    assert!(is_valid_pos3(p), "{p:?}");
}

fn assert_angle(a: f32) {
    assert!(a.is_finite() && a.abs() <= 720.0, "{a}");
}

fn check_mycp(p: &MycpPacket) {
    match p {
        MycpPacket::State(s) => {
            assert_line("name", &s.name, 12);
            for v in [s.pos, s.veh_pos, s.aim_pos] {
                assert_pos(v);
            }
            assert!(is_valid_vel3(s.vel));
            for a in [s.heading_deg, s.veh_heading_deg, s.veh_pitch_deg, s.veh_roll_deg] {
                assert_angle(a);
            }
            assert!((-1..=MAX_WIRE_WEATHER_ID).contains(&s.weather_id));
            assert!((-1..=7).contains(&s.seat_idx));
            assert!(s.hour < 24 && s.minute < 60 && s.health_pct <= 100 && s.wanted_level <= 6);
        }
        MycpPacket::Event(e) => match &e.kind {
            CoopEventKind::QuickChat { sender, text } => {
                assert_line("sender", sender, 12);
                assert_line("text", text, 255);
            }
            CoopEventKind::ServerNotify { title, body } => {
                assert_line("title", title, MAX_SERVER_NOTIFY_TITLE_BYTES);
                assert_text("body", body, MAX_SERVER_NOTIFY_BODY_BYTES);
            }
            CoopEventKind::WeaponShot { start, end, .. } => {
                assert_pos(*start);
                assert_pos(*end);
            }
            CoopEventKind::Gunshot { origin, target, damage, .. } => {
                assert_pos(*origin);
                assert_pos(*target);
                assert!((0.0..=10_000.0).contains(damage));
            }
            CoopEventKind::Explosion { pos, .. }
            | CoopEventKind::TeleportInvite { pos }
            | CoopEventKind::SummonAll { pos }
            | CoopEventKind::ServerTeleport { pos } => assert_pos(*pos),
            CoopEventKind::ExplosionEx { pos, dmg_scale, .. } => {
                assert_pos(*pos);
                assert!((0.0..=10.0).contains(dmg_scale));
            }
            CoopEventKind::DamageHit { damage, .. }
            | CoopEventKind::WorldNpcDamage { damage, .. } => {
                assert!((0.0..=10_000.0).contains(damage));
            }
            CoopEventKind::CutsceneStart { origin, yaw_deg, .. } => {
                assert_pos(*origin);
                assert_angle(*yaw_deg);
            }
            CoopEventKind::ServerSpawnVeh { pos, heading_deg, .. } => {
                assert_pos(*pos);
                assert_angle(*heading_deg);
            }
            CoopEventKind::MissionObjective { objective_pos, .. } => assert_pos(*objective_pos),
            _ => {}
        },
        MycpPacket::WorldSync(w) => {
            assert!(w.entities.len() <= WORLD_SYNC_MAX_PER_PACKET);
            for e in &w.entities {
                assert_pos(e.pos);
                assert_angle(e.heading_deg);
                assert!(e.vel.iter().all(|v| v.abs() <= 330.0));
            }
        }
        MycpPacket::StateBag(b) => match &b.bag {
            BagKind::PedAppearance { items, body, .. } => {
                assert!(items.len() <= MAX_PED_OUTFIT_ITEMS);
                assert!((0.35..=3.0).contains(&body.scale_f32()));
            }
            BagKind::VehicleAppearance { mods, plate, .. } => {
                assert!(mods.len() <= MAX_VEH_MOD_ITEMS);
                assert!(plate.iter().all(|&c| c == 0 || (0x20..0x7F).contains(&c)));
            }
            BagKind::PlayerMeta { display_name, .. } => {
                assert_line("display name", display_name, MAX_PLAYER_META_NAME_BYTES);
            }
        },
        MycpPacket::StorySync(s) => match &s.msg {
            StorySyncMsg::MissionState { anchor_pos, objective_pos, .. } => {
                assert_pos(*anchor_pos);
                assert_pos(*objective_pos);
            }
            StorySyncMsg::MissionFeed { line1, body, .. } => {
                assert_line("line1", line1, STORY_FEED_MAX_LINE1_BYTES);
                assert_text("body", body, STORY_FEED_MAX_BODY_BYTES);
            }
            StorySyncMsg::MissionBlips { blips, .. } => {
                assert!(blips.len() <= STORY_BLIPS_MAX_PER_CHUNK);
                for b in blips {
                    assert_pos(b.pos);
                    assert!((0.0..=50_000.0).contains(&b.radius));
                    assert!(b.mods.len() <= STORY_BLIP_MAX_MODS);
                    assert_line("blip", &b.name, STORY_BLIP_MAX_NAME_BYTES);
                }
            }
            StorySyncMsg::MissionObjects { objects, .. } => {
                assert!(objects.len() <= STORY_OBJECTS_MAX_PER_CHUNK);
                for o in objects {
                    assert_pos(o.pos);
                    let len: f32 = o.quat.iter().map(|v| v * v).sum();
                    assert!((0.97..=1.03).contains(&len), "{:?}", o.quat);
                }
            }
            StorySyncMsg::ScriptCamFallback { mat_cols, fov_deg, .. } => {
                assert!(mat_cols.iter().flatten().all(|v| v.abs() < MAX_WORLD_COORD));
                assert!((5.0..=150.0).contains(fov_deg));
            }
            StorySyncMsg::MissionVehicleSync { pos, heading, .. }
            | StorySyncMsg::PartnerControl { pos, heading, .. } => {
                assert_pos(*pos);
                assert_angle(*heading);
            }
            StorySyncMsg::WorldEnvSync { weather_id, hour, minute, rain_level, .. } => {
                assert!((-1..=MAX_WIRE_WEATHER_ID).contains(weather_id));
                assert!(*hour < 24 && *minute < 60 && (0.0..=1.0).contains(rain_level));
            }
            StorySyncMsg::ScreenFade { duration_ms, .. } => assert!(*duration_ms <= MAX_WIRE_FADE_MS),
            _ => {}
        },
        MycpPacket::PartySync(p) => match &p.msg {
            PartySyncMsg::SpoonerPropBatch { props, .. } => {
                assert!(props.len() <= MAX_SPOONER_PROPS_PER_BATCH);
                for q in props {
                    assert_pos(q.pos);
                    q.rot_deg.iter().for_each(|&a| assert_angle(a));
                }
            }
            PartySyncMsg::RaceProgress { dist_to_finish_m, .. } => {
                assert!(dist_to_finish_m.is_finite() && *dist_to_finish_m >= 0.0);
            }
            PartySyncMsg::ChaosEventBroadcast { duration_ms, interval_ms, .. } => {
                assert!((*duration_ms).max(*interval_ms) <= MAX_WIRE_EFFECT_MS);
            }
            _ => {}
        },
        MycpPacket::Burns(b) => match &b.msg {
            leonida_mp::burns::BurnsMsg::Fires(all) => {
                assert!(all.len() <= leonida_mp::burns::MAX_FIRES);
                all.iter().for_each(|f| assert_pos(f.pos));
            }
            leonida_mp::burns::BurnsMsg::Alight(_) => {}
            leonida_mp::burns::BurnsMsg::Streets(all) => {
                assert!(all.len() <= leonida_mp::burns::MAX_STREETS && all.iter().all(|id| *id != 0));
            }
            leonida_mp::burns::BurnsMsg::Clouds(all) => {
                assert!(all.len() <= leonida_mp::burns::MAX_CLOUDS);
                for c in all {
                    assert_pos(c.pos);
                    assert!(c.id != 0 && (0.0..=6_553.5).contains(&c.left_s));
                }
            }
            leonida_mp::burns::BurnsMsg::Thrown(all) => {
                assert!(all.len() <= leonida_mp::burns::MAX_THROWN);
                for t in all {
                    assert_pos(t.pos);
                    t.turn.iter().for_each(|&a| assert_angle(a));
                    assert!(t.model != 0 && t.vel.iter().all(|v| v.abs() <= 330.0));
                }
            }
        },
        MycpPacket::Colours(c) => {
            assert!(c.host_peer_id != 0 && c.cars.len() <= leonida_mp::named::COLOURS_MOST);
        }
        MycpPacket::Room(r) => assert!(r.peer_id != 0),
        MycpPacket::Cars(c) => {
            use leonida_mp::cars::{CARS_MOST, ITEMS_MOST};
            assert!(c.host_peer_id != 0 && (1..=CARS_MOST).contains(&c.cars.len()));
            assert!(c.cars.iter().all(|car| car.net_id != 0 && car.items.len() <= ITEMS_MOST && !car.items.contains(&0)));
        }
        MycpPacket::Asks(a) => assert!(a.peer_id != 0 && a.all.len() <= leonida_mp::cars::ASKS_MOST),
        MycpPacket::Busy(b) => {
            assert!(b.host_peer_id != 0 && (1..=leonida_mp::busy::BUSY_MOST).contains(&b.people.len()));
            assert!(b.people.iter().all(|one| one.net_id != 0 && one.turned.is_finite() && one.at.iter().all(|v| v.abs() < 20_000.0)));
        }
        MycpPacket::Clothes(c) => {
            use leonida_mp::clothes::{LISTS_MOST, PEOPLE_MOST, PIECES_MOST, VALUES_MOST};
            assert!(c.host_peer_id != 0 && (1..=PEOPLE_MOST).contains(&c.people.len()));
            for one in &c.people {
                assert!(one.net_id != 0 && one.model != 0 && one.pieces.len() <= PIECES_MOST && one.pieces.iter().all(|p| p[0] != 0));
                assert!(one.keys.len().max(one.numbers.len()) <= LISTS_MOST);
                assert!(one.keys.iter().chain(&one.numbers).all(|list| list.0 != 0 && (1..=VALUES_MOST).contains(&list.1.len())));
            }
        }
        MycpPacket::Pins(p) => {
            assert!(p.peer_id != 0 && p.net_ids.len() <= leonida_mp::pins::PINS_MOST && !p.net_ids.contains(&0));
        }
        MycpPacket::StoryAt(s) => assert!(s.peer_id != 0 && s.mission != 0),
        MycpPacket::Heard(h) => assert!(h.peer_id != 0),
        MycpPacket::Able(a) => assert!(a.peer_id != 0),
        MycpPacket::Holds(h) => assert!(h.peer_id != 0 && h.held.is_none_or(|held| held.net_id != 0)),
        MycpPacket::Blows(b) => {
            use leonida_mp::blows::{BLOWS_MOST, DOWNS_MOST};
            assert!(b.peer_id != 0 && b.blows.len() <= BLOWS_MOST && b.downs.len() <= DOWNS_MOST);
            assert!(b.blows.iter().all(|one| one.blow != 0 && one.who.id() != 0));
            assert!(b.downs.iter().all(|one| one.net_id != 0 && one.vel.iter().all(|v| v.abs() <= 60.0)));
        }
        MycpPacket::Turned(t) => {
            assert!(t.host_peer_id != 0 && t.things.len() <= leonida_mp::turned::TURNED_MOST);
            t.things.iter().flat_map(|one| one.lean).for_each(|angle| assert!(angle.abs() <= 180.0));
        }
        MycpPacket::Riders(r) => {
            assert!(r.host_peer_id != 0);
            assert!(r.cars.iter().all(|c| c.net_id != 0 && c.all.len() <= leonida_mp::riders::SEATS_MOST && c.all.iter().all(|one| one.model != 0)));
        }
        MycpPacket::DeadRiders(r) => {
            assert!(r.host_peer_id != 0 && r.cars.iter().all(|c| c.0 != 0));
        }
        MycpPacket::Named(n) => {
            assert!(n.host_peer_id != 0);
            assert!(n.vehicles.len() + n.people.len() <= leonida_mp::named::NAMED_MOST);
        }
        MycpPacket::Chat(c) => {
            assert_line("name", &c.name, MAX_CHAT_NAME_BYTES);
            assert_line("text", &c.text, MAX_CHAT_TEXT_BYTES);
        }
        MycpPacket::KillNotice(k) => {
            assert_line("killer", &k.killer, MAX_KILL_NAME_BYTES);
            assert_line("victim", &k.victim, MAX_KILL_NAME_BYTES);
            assert_line("weapon", &k.weapon, MAX_KILL_WEAPON_BYTES);
        }
        MycpPacket::Looks(p) => assert!(p.peer_id != 0 && p.lamps < 4),
        MycpPacket::Lives(p) => {
            let is = |life: u8| life <= leonida_mp::lives::WHOLE || life == leonida_mp::lives::NOT_KNOWN;
            assert!(p.peer_id != 0 && p.lives.all().into_iter().all(is));
        }
        MycpPacket::Doors(p) => {
            assert!(p.peer_id != 0 && (1..=leonida_mp::doors::MOST).contains(&p.doors.len()));
            assert!(p.doors.iter().all(|d| d.key != 0 && (-1.0..=1.0).contains(&d.open)));
        }
        MycpPacket::Sure(p) => {
            assert!(p.peer_id != 0 && p.to != 0 && p.peer_id != p.to);
            assert!(p.inside.len() <= leonida_mp::sure::MAX_INSIDE && (p.number == 0) == p.inside.is_empty());
        }
        MycpPacket::Time(t) => assert!(t.peer_id != 0 && t.to != 0 && t.peer_id != t.to),
        MycpPacket::Share(s) => {
            assert!(s.peer_id != 0);
            if let ShareMsg::Things { things, .. } = &s.msg {
                assert!(things.len() <= MAX_THINGS);
                for t in things {
                    assert!(t.id != 0);
                    assert_pos(t.pos);
                    t.turn.iter().for_each(|&a| assert_angle(a));
                    assert!(t.vel.iter().all(|v| v.abs() <= 330.0));
                }
            }
        }
    }
}

fn check_myrl(m: &RelayMessage) {
    match m {
        RelayMessage::CreateRoom { host_name: n, .. }
        | RelayMessage::CreateRoomWithSecret { host_name: n, .. }
        | RelayMessage::JoinRoom { name: n, .. }
        | RelayMessage::JoinRoomWithSecret { name: n, .. } => {
            assert_line("name", n, MAX_RELAY_NAME_BYTES);
        }
        RelayMessage::RoomJoined { peers, .. } => {
            assert!(peers.len() <= MAX_LISTED_PEERS);
            for p in peers {
                assert_line("peer", &p.name, MAX_RELAY_NAME_BYTES);
                if let Some(sa) = p.public_addr.to_peer_socket_addr() {
                    assert!(sa.port() != 0 && !sa.ip().is_multicast() && !sa.ip().is_unspecified());
                }
            }
        }
        RelayMessage::PublicRooms { rooms } => {
            assert!(rooms.len() <= MAX_PUBLIC_ROOMS_LIST);
            for r in rooms {
                assert_line("room", &r.name, MAX_ROOM_NAME_BYTES);
                assert_line("host", &r.host_name, MAX_HOST_NAME_BYTES);
            }
        }
        RelayMessage::MasterServers { entries, .. } => {
            assert!(entries.len() <= MAX_MASTER_SERVERS_LIST);
            for e in entries {
                assert_line("server", &e.name, MAX_SERVER_NAME_BYTES);
                assert_line("addr", &e.server_addr, MAX_SERVER_ADDR_BYTES);
                assert_line("description", &e.description, MAX_SERVER_DESC_BYTES);
            }
        }
        RelayMessage::RoomError { msg, .. } => assert_line("error", msg, MAX_RELAY_ERROR_MSG_BYTES),
        RelayMessage::RelayForward { payload, .. } => {
            assert!(!payload.is_empty() && payload.len() <= MAX_RELAY_INNER_PAYLOAD);
        }
        _ => {}
    }
}

/// Runs every decoder on `buf`; returns how many accepted it.
fn feed(buf: &[u8]) -> usize {
    let mut accepted = 0;
    if let Some(p) = MycpPacket::decode(buf) {
        check_mycp(&p);
        // What was accepted can be sent on (a host does) and is still acceptable.
        let again = p.encode();
        assert!(again.len() <= MAX_UDP_PAYLOAD, "{} bytes from {p:?}", again.len());
        if let Some(q) = MycpPacket::decode(&again) {
            check_mycp(&q);
        }
        accepted += 1;
    }
    if let Some(m) = RelayMessage::decode(buf) {
        check_myrl(&m);
        assert!(m.encode().len() <= MAX_UDP_PAYLOAD + 64);
        accepted += 1;
    }
    if let Some((_, _, _, len)) = RelayMessage::peek_relay_forward(buf) {
        assert!(len <= buf.len());
    }
    if let Some(q) = DedicatedAuthRequest::decode(buf) {
        assert_line("uid", &q.player_uid, MAX_PLAYER_UID_BYTES);
        assert_line("name", &q.display_name, MAX_RELAY_NAME_BYTES);
        accepted += 1;
    }
    if let Some(q) = DedicatedAuthReply::decode(buf) {
        assert_line("message", &q.message, MAX_RELAY_ERROR_MSG_BYTES);
        accepted += 1;
    }
    let _ = DedicatedAuthReply::peek_server_flags(buf);
    let _ = CoopEvent::peek_damage_hit_seq(buf);
    let _ = CoopEvent::peek_world_npc_damage_seq(buf);
    let _ = StateBagPacket::peek_veh_type_icon(buf);
    if let Some((_, origin, yaw)) = CoopEvent::peek_cutscene_sync_ext(buf) {
        assert_pos(origin);
        assert_angle(yaw);
    }
    accepted
}

/// Every message kind of the three protocols, with a header that says it is well formed.
fn headers() -> Vec<Vec<u8>> {
    let mut v = Vec::new();
    for kind in PKT_HELLO..=PKT_KILL_NOTICE {
        for sub in 0..=32u8 {
            let mut h = COOP_MAGIC.to_vec();
            h.extend([COOP_PROTO_VER, kind, sub]);
            v.push(h);
        }
    }
    // Leonida's packet: from player 9, one header for each message and each kind of thing.
    for (msg, kind) in (1..=6).map(|k| (1, k)).chain((2..=6).map(|m| (m, 0))) {
        let mut h = COOP_MAGIC.to_vec();
        h.extend([COOP_PROTO_VER, PKT_SHARE, b'M', 1, 9, 0, 0, 0, 1, 0, msg]);
        if msg == 1 {
            h.extend([kind, 0]);
        }
        v.push(h);
    }
    // And those that only it has besides.
    for kind in [leonida_mp::time::PKT_TIME, leonida_mp::sure::PKT_SURE, leonida_mp::looks::PKT_LOOKS, leonida_mp::lives::PKT_LIVES, leonida_mp::burns::PKT_BURNS, leonida_mp::turned::PKT_TURNED, leonida_mp::named::PKT_NAMED, leonida_mp::blows::PKT_BLOWS, leonida_mp::holds::PKT_HOLDS, leonida_mp::heard::PKT_HEARD, leonida_mp::cars::PKT_CARS, leonida_mp::cars::PKT_ASKS, leonida_mp::clothes::PKT_CLOTHES, leonida_mp::busy::PKT_BUSY, leonida_mp::pins::PKT_PINS, leonida_mp::riders::PKT_RIDERS, leonida_mp::able::PKT_ABLE] {
        let mut h = COOP_MAGIC.to_vec();
        h.extend([COOP_PROTO_VER, kind, b'M', 1, 9, 0, 0, 0, 7, 0, 0, 0]);
        v.push(h);
    }
    // (Its second form.)
    let mut dead = COOP_MAGIC.to_vec();
    dead.extend([COOP_PROTO_VER, leonida_mp::riders::PKT_RIDERS, b'M', 2, 9, 0, 0, 0, 7, 0, 0, 0]);
    v.push(dead);
    for doors in [1, 4, leonida_mp::doors::MOST as u8] {
        let mut h = COOP_MAGIC.to_vec();
        h.extend([COOP_PROTO_VER, leonida_mp::doors::PKT_DOORS, b'M', 1, 9, 0, 0, 0, 7, 0, 1, doors]);
        v.push(h);
    }
    for kind in 1..=RLY_MASTER_SERVERS {
        let mut h = RELAY_MAGIC.to_vec();
        h.extend([RELAY_PROTO_VER, kind]);
        v.push(h);
    }
    for kind in [DEDICATED_AUTH_REQ, DEDICATED_AUTH_REPLY] {
        let mut h = DEDICATED_AUTH_MAGIC.to_vec();
        h.extend([DEDICATED_AUTH_VER, kind]);
        v.push(h);
    }
    v
}

/// A datagram with a real header and a body made of counts, floats and garbage, its length fields
/// right more often than not so the body is reached.
fn hostile(rng: &mut Rng, header: &[u8]) -> Vec<u8> {
    let mut buf = header.to_vec();
    let len = match rng.below(4) {
        0 => rng.below(40),
        1 => rng.below(200),
        2 => rng.below(1200),
        _ => MAX_UDP_PAYLOAD - header.len(),
    };
    while buf.len() < header.len() + len {
        if rng.below(3) == 0 {
            let f = rng.float();
            buf.extend(f.to_le_bytes());
        } else {
            let b = rng.byte();
            buf.push(b);
        }
    }
    buf.truncate((header.len() + len).min(MAX_UDP_PAYLOAD + 8));
    if header.get(5) == Some(&leonida_mp::time::PKT_TIME) && header.get(6) == Some(&b'M') && rng.below(4) != 0 {
        buf.resize(28, 1);
    }
    if header.get(5) == Some(&leonida_mp::doors::PKT_DOORS) && header[..4] == COOP_MAGIC && rng.below(4) != 0 {
        // To the byte here too.
        buf.resize(16 + 9 * usize::from(header[15]), 1);
        return buf;
    }
    if header.get(5) == Some(&PKT_SHARE) && header[..4] == COOP_MAGIC && rng.below(4) != 0 {
        // Its length has to be right to the byte.
        let whole = match header[14] {
            1 => {
                let count = (buf.len() - 17) / 47;
                buf[16] = count as u8;
                17 + count * 47
            }
            2 => 30,
            3 => 22,
            _ => 21,
        };
        buf.resize(whole, 1);
        return buf;
    }
    if rng.below(4) != 0 {
        let total = buf.len();
        if header[..4] == RELAY_MAGIC && total >= 8 {
            buf[6..8].copy_from_slice(&((total - 8) as u16).to_le_bytes());
        } else if header[..4] == COOP_MAGIC && total >= 16 {
            match header[5] {
                PKT_EVENT => buf[7] = (total - 12).min(255) as u8,
                PKT_STATE_BAG | PKT_STORY_SYNC | PKT_PARTY_SYNC => {
                    buf[14..16].copy_from_slice(&((total - 16) as u16).to_le_bytes());
                }
                _ => {}
            }
        }
    }
    buf
}

#[test]
fn random_datagrams_never_panic_and_never_pass_an_unsafe_value() {
    let mut rng = Rng(0x4D59_4350_2026);
    let mut accepted = 0usize;
    for _ in 0..40_000 {
        let n = rng.below(MAX_UDP_PAYLOAD + 65);
        let buf: Vec<u8> = (0..n).map(|_| rng.byte()).collect();
        accepted += feed(&buf);
    }
    assert_eq!(accepted, 0, "a datagram without a magic was accepted");
    let headers = headers();
    for _ in 0..700 {
        for h in &headers {
            let buf = hostile(&mut rng, h);
            accepted += feed(&buf);
        }
    }
    assert!(accepted > 10_000, "only {accepted} reached a decoder's end: the test tests little");
}

/// One well-formed packet of every kind the game sends or receives.
fn valid_packets() -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = Vec::new();
    let mut rng = Rng(7);
    // Taken from what the generator gets accepted, so a new message kind is covered by itself.
    let mut seen = std::collections::HashSet::new();
    for _ in 0..400 {
        for h in headers() {
            let buf = hostile(&mut rng, &h);
            let key = match (MycpPacket::decode(&buf), RelayMessage::decode(&buf)) {
                (Some(p), _) => {
                    let e = p.encode();
                    (e[5], e[6], 0)
                }
                (_, Some(m)) => (m.encode()[5], 0, 1),
                _ => continue,
            };
            if seen.insert(key) {
                v.push(buf);
            }
        }
    }
    v.push(CoopStatePacket { name: "Player".into(), peer_id: 5, ..Default::default() }.encode().to_vec());
    v.push(leonida_mp::story_at::StoryAtPacket { peer_id: 5, mission: 0x1234_5678 }.encode());
    v
}

#[test]
fn truncated_and_damaged_packets_never_panic() {
    let packets = valid_packets();
    assert!(packets.len() > 45, "only {} kinds", packets.len());
    let mut rng = Rng(99);
    for p in &packets {
        for cut in 0..p.len() {
            feed(&p[..cut]);
        }
        for _ in 0..400 {
            let mut q = p.clone();
            for _ in 0..=rng.below(4) {
                let at = rng.below(q.len());
                q[at] = rng.byte();
            }
            if rng.below(3) == 0 && q.len() > 12 {
                let at = 8 + rng.below(q.len() - 11);
                let f = rng.float().to_le_bytes();
                q[at..at + 4].copy_from_slice(&f);
            }
            feed(&q);
        }
    }
}

#[test]
fn a_state_packet_with_a_value_the_title_cannot_take_is_refused_or_repaired() {
    let ok = CoopStatePacket { peer_id: 5, pos: [1.0, 2.0, 3.0], ..Default::default() };
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30] {
        let p = CoopStatePacket { pos: [0.0, bad, 0.0], ..ok.clone() };
        assert!(CoopStatePacket::decode(&p.encode()).is_none(), "{bad}");
        let p = CoopStatePacket { veh_pos: [bad, 0.0, 0.0], ..ok.clone() };
        assert!(CoopStatePacket::decode(&p.encode()).is_none(), "{bad}");
    }
    for id in [i32::MAX, i32::MIN, 64, 1000, -2] {
        let p = CoopStatePacket { weather_id: id, ..ok.clone() };
        assert_eq!(CoopStatePacket::decode(&p.encode()).unwrap().weather_id, -1);
    }
    let p = CoopStatePacket { heading_deg: 1e30, ..ok.clone() };
    assert_angle(CoopStatePacket::decode(&p.encode()).unwrap().heading_deg);
    // What an honest game sends is not touched.
    let p = CoopStatePacket { weather_id: 12, heading_deg: 359.9, name: "Zoé".into(), ..ok };
    let q = CoopStatePacket::decode(&p.encode()).unwrap();
    assert_eq!((q.weather_id, q.heading_deg, q.name.as_str()), (12, 359.9, "Zoé"));
}

#[test]
fn a_name_cannot_hide_or_forge_a_line() {
    let chat = |name: &str, text: &str| {
        let p = ChatPacket {
            sender_peer_id: 9,
            platform: PlatformTag::PcWindows,
            flags: 0,
            seq: 1,
            name: name.into(),
            text: text.into(),
        };
        ChatPacket::decode(&p.encode())
    };
    let c = chat("A\u{202E}B\u{200B}\x1b[2J", "one\ntwo\r\n[SRV] three\x07").unwrap();
    assert_eq!(c.name, "AB[2J");
    assert_eq!(c.text, "one two  [SRV] three");
    assert!(chat("A", "\u{200B}\u{200E}\x01").is_none(), "an invisible message");
    assert_eq!(chat("\u{200B}", "x").unwrap().name, "Peer", "an invisible name");
    // An invalid byte becomes three: the length limit still holds.
    let raw = [0xFFu8; 12];
    assert!(clean_wire_text(&raw, false).len() <= 12);
}

#[test]
fn an_address_from_the_network_is_only_kept_if_a_datagram_may_go_there() {
    for (ip, port) in [
        ([255, 255, 255, 255], 7788),
        ([192, 168, 1, 255], 7788),
        ([224, 0, 0, 1], 7788),
        ([0, 0, 0, 0], 7788),
        ([8, 8, 8, 8], 0),
    ] {
        assert!(WireAddr::v4(ip, port).to_peer_socket_addr().is_none(), "{ip:?}:{port}");
    }
    assert!(WireAddr::NONE.to_peer_socket_addr().is_none());
    let sa = WireAddr::v4([203, 0, 113, 7], 7788).to_peer_socket_addr().unwrap();
    assert_eq!(sa.to_string(), "203.0.113.7:7788");
}

#[test]
fn hostile_timestamps_and_speeds_keep_the_smoothed_position_finite() {
    let mut rng = Rng(0xB0FF);
    for _ in 0..300 {
        let mut clock = SenderClockMapper::new();
        let mut jitter = AdaptiveJitterEstimator::new();
        let mut buf = SnapshotJitterBuffer::<24>::new();
        let mut now = rng.next() as u32;
        for _ in 0..200 {
            now = now.wrapping_add(rng.below(40) as u32);
            let tx = if rng.below(3) == 0 { rng.next() as u32 } else { now };
            let (stamp, delta) = clock.map_timestamp_with_delta(tx, now);
            jitter.record_arrival_delta(delta);
            jitter.record_rtt(rng.float());
            let mut coord = |m: f32| (rng.next() as i32 as f32) / (i32::MAX as f32) * m;
            buf.push(PoseSnapshot {
                stamp_ms: stamp,
                pos: [coord(99_999.0), coord(99_999.0), coord(99_999.0)],
                vel: [coord(999.0), coord(999.0), coord(999.0)],
                yaw_deg: coord(720.0),
                pitch_deg: coord(180.0),
                roll_deg: coord(180.0),
                yaw_rate_deg_s: coord(3276.0),
            });
            if let Some(p) = buf.sample_monotonic(now, jitter.interp_delay_u32()) {
                assert!(p.pos.iter().all(|v| v.is_finite() && v.abs() < 130_000.0), "{p:?}");
                assert!(p.vel.iter().all(|v| v.is_finite()));
                assert!([p.yaw_deg, p.pitch_deg, p.roll_deg].iter().all(|v| v.is_finite()));
                assert!([p.rot_quat.x, p.rot_quat.y, p.rot_quat.z, p.rot_quat.w]
                    .iter()
                    .all(|v| v.is_finite()));
            }
        }
    }
}

#[test]
fn an_answer_from_another_address_is_not_the_relays() {
    use std::net::UdpSocket;
    use std::time::Duration;
    let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
    let stranger = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = relay.local_addr().unwrap().to_string();
    let forged = std::thread::spawn(move || {
        let mut buf = [0u8; 256];
        relay.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (n, src) = relay.recv_from(&mut buf).unwrap();
        let Some(RelayMessage::Ping { nonce, client_ms }) = RelayMessage::decode(&buf[..n]) else {
            panic!("no ping");
        };
        // The right numbers from the wrong place.
        let pong = RelayMessage::Pong { nonce, client_ms }.encode();
        stranger.send_to(&pong, src).unwrap();
        relay
    });
    assert_eq!(ping_relay_ms(&addr, Duration::from_millis(200)), None);
    forged.join().unwrap();
}
