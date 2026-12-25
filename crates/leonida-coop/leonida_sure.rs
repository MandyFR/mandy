// What must arrive: the engine's side of `leonida-mp`'s `sure.rs`, included into `coop.rs` so it can read its session.
// Written for Leonida.
//
// The engine sends an event as it sends a place: to all, once. What is lost by not coming goes by [`must_arrive`] instead,
// to each player on their own, and again until they say it came. It is still the engine's own way out
// ([`send_raw_to_all_locked`]) that looks: no part of the engine has to know.
//
// Only in a session with a door: every engine in one has this version, and an older one would drop these packets.

use menyoo_mp_proto::sure::{Sure, SurePacket};

/// How long it is worth saying something again: a shot is heard at once or not at all.
const SHOT_LIVES_MS: u32 = 400;
const HIT_LIVES_MS: u32 = 3_000;
const WORD_LIVES_MS: u32 = 10_000;
/// How something is from now on, which is said once: for longer than a silent player is kept (twenty seconds). A line that
/// was quiet for three left a vehicle with the player who had it before for as long as it was driven. What is said of the
/// same thing meanwhile takes its place ([`replaces`]), and an older claim to a vehicle is told by its number.
const STATE_LIVES_MS: u32 = 25_000;

/// Whom what is said once is for, and how long it matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MustArrive {
    /// One player, or everybody.
    only: Option<u32>,
    lives_ms: u32,
}

/// Whether `packet` is one that is said once and missed when it does not come; the others are said again and again anyway.
fn must_arrive(rt: &CoopRuntime, packet: &[u8]) -> Option<MustArrive> {
    /// The parts of a story packet and of one of the party games that are orders, not the state of things.
    const STORY: [u8; 5] = [
        menyoo_mp_proto::STORY_CUTSCENE_SKIP_VOTE,
        menyoo_mp_proto::STORY_MISSION_ENEMY_HIT,
        menyoo_mp_proto::STORY_MISSION_RETRY_SYNC,
        menyoo_mp_proto::STORY_MISSION_LIFECYCLE,
        menyoo_mp_proto::STORY_SCREEN_FADE,
    ];
    let to_all = |lives_ms| {
        Some(MustArrive {
            only: None,
            lives_ms,
        })
    };
    match *packet.get(5)? {
        PKT_CHAT | PKT_KILL_NOTICE => to_all(WORD_LIVES_MS),
        // (Where a door came to rest; on its way it is said again and again.)
        PKT_DOORS => DoorsPacket::decode(packet)?.still.then_some(MustArrive {
            only: None,
            lives_ms: WORD_LIVES_MS,
        }),
        PKT_STORY_SYNC => {
            // (Its kind is the byte after the protocol's head.)
            STORY.contains(packet.get(6)?).then_some(MustArrive {
                only: None,
                lives_ms: if packet.get(6) == Some(&menyoo_mp_proto::STORY_MISSION_LIFECYCLE) { STATE_LIVES_MS } else { HIT_LIVES_MS },
            })
        }
        PKT_PARTY_SYNC => match PartySyncPacket::decode(packet)?.msg {
            // (The last one home says it once: the race is over for them then, and with it their word on how far they are.)
            PartySyncMsg::RaceProgress { finished: true, .. } => to_all(STATE_LIVES_MS),
            PartySyncMsg::RaceProgress { .. } => None,
            PartySyncMsg::RaceControl { .. } => to_all(STATE_LIVES_MS),
            // (Who is it is said by one player after another, with nothing that tells the older word: no late one of it.)
            _ => to_all(HIT_LIVES_MS),
        },
        PKT_EVENT => match CoopEvent::decode(packet)?.kind {
            CoopEventKind::DamageHit { target_peer_id, .. } => Some(MustArrive {
                only: Some(target_peer_id),
                lives_ms: HIT_LIVES_MS,
            }),
            // The host's passers-by and cars are the host's.
            CoopEventKind::WorldNpcDamage { .. } | CoopEventKind::WorldVehDamage { .. } => {
                Some(MustArrive {
                    only: Some(rt.host_peer_id).filter(|id| *id != 0),
                    lives_ms: HIT_LIVES_MS,
                })
            }
            CoopEventKind::Gunshot { .. } | CoopEventKind::WeaponShot { .. } => {
                to_all(SHOT_LIVES_MS)
            }
            CoopEventKind::VehDamage { .. } | CoopEventKind::VehOwnership { .. } => to_all(STATE_LIVES_MS),
            // Said again as long as they last.
            CoopEventKind::CutsceneSync { .. }
            | CoopEventKind::VehRadio { .. }
            | CoopEventKind::MissionObjective { .. }
            | CoopEventKind::WorldNpcCombatState { .. } => None,
            _ => to_all(HIT_LIVES_MS),
        },
        _ => None,
    }
}

/// Whether `new` says how something is now that `old` said how it was: `old` is not to come after it.
fn replaces(new: &MycpPacket, old: &[u8]) -> bool {
    use std::mem::discriminant as kind;
    match (new, MycpPacket::decode(old)) {
        (MycpPacket::Event(a), Some(MycpPacket::Event(b))) => match (&a.kind, &b.kind) {
            (
                CoopEventKind::VehDamage { net_ent_id: a, .. },
                CoopEventKind::VehDamage { net_ent_id: b, .. },
            ) => a == b,
            (
                CoopEventKind::VehOwnership { veh_net_id: a, .. },
                CoopEventKind::VehOwnership { veh_net_id: b, .. },
            ) => a == b,
            _ => false,
        },
        (MycpPacket::PartySync(a), Some(MycpPacket::PartySync(b))) => {
            // (Each batch of things is another.)
            kind(&a.msg) == kind(&b.msg) && !matches!(a.msg, PartySyncMsg::SpoonerPropBatch { .. })
        }
        (MycpPacket::StorySync(a), Some(MycpPacket::StorySync(b))) => {
            kind(&a.msg) == kind(&b.msg) && !matches!(a.msg, StorySyncMsg::MissionEnemyHit { .. })
        }
        _ => false,
    }
}

/// Whether there is somebody and each can be told apart. Who is let in and has said nothing yet is no player here: what
/// is said then goes to all, as the engine sends it.
fn every_one_is_known(rt: &CoopRuntime) -> bool {
    rt.door.is_some() && !rt.peers.is_empty() && !door_waits(rt)
}

/// Sends `packet` the sure way, if it is one of those and the session has it. Whether something was sent.
fn say_surely(rt: &CoopRuntime, packet: &[u8]) -> Option<bool> {
    say_surely_to(rt, None, packet)
}

/// The same to one player alone, whomever it is for.
fn say_surely_to(rt: &CoopRuntime, to: Option<u32>, packet: &[u8]) -> Option<bool> {
    if !every_one_is_known(rt) {
        return None;
    }
    let MustArrive { only, lives_ms } = must_arrive(rt, packet)?;
    let only = to.or(only);
    let (me, now_ms) = (rt.local_peer_id, coop_now_ms() as u32);
    let new = MycpPacket::decode(packet);
    let mut sent = false;
    for p in rt
        .peers
        .iter()
        .filter(|p| only.is_none_or(|id| id == p.peer_id))
    {
        let mut sure = p.sure.borrow_mut();
        if let Some(new) = &new {
            sure.forget(|old| replaces(new, old));
        }
        let said = sure.say((me, p.peer_id), packet, now_ms, lives_ms);
        sent |= send_raw_to_peer_locked(rt, p.peer_id, None, said.as_deref().unwrap_or(packet));
    }
    Some(sent)
}

/// What goes again in this update, and the word that something came.
fn say_again(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() {
        return;
    }
    for p in &rt.peers {
        let rtt_ms = p.ways.clock.rtt_ms().or(rt.last_rtt_ms).unwrap_or(100);
        let due = p
            .sure
            .borrow_mut()
            .due((rt.local_peer_id, p.peer_id), now_ms as u32, rtt_ms);
        for bytes in due {
            send_raw_to_peer_locked(rt, p.peer_id, None, &bytes);
        }
    }
}

/// The engine sends an event of its own choice two or three times over: not one that goes until it is there.
fn no_second_copies(rt: &mut CoopRuntime) {
    if every_one_is_known(rt) {
        let mut events = std::mem::take(&mut rt.pending_reliable_events);
        let mut hits = std::mem::take(&mut rt.pending_damage_hits);
        events.retain(|e| must_arrive(rt, &e.encoded).is_none());
        hits.retain(|h| must_arrive(rt, &h.encoded).is_none());
        (rt.pending_reliable_events, rt.pending_damage_hits) = (events, hits);
    }
}

/// A packet that must arrive did, at `came_ms`: what is inside, the first time, as it was sent. One for another player is
/// passed on by a direct host. What is over its player's budget ([`within_rx_budget`]) is not said to have come.
fn hear_surely(rt: &mut CoopRuntime, packet: SurePacket, came_ms: u64) -> Option<(Vec<u8>, MycpPacket)> {
    if packet.to != rt.local_peer_id {
        if is_direct_host(rt) && rt.peers.iter().any(|p| p.peer_id == packet.to) {
            send_raw_to_peer_locked(rt, packet.to, None, &packet.encode());
        }
        return None;
    }
    let who = packet.peer_id;
    let host = streets_host(rt);
    let peer = rt.peers.iter().find(|p| p.peer_id == who)?;
    let budgets = &mut rt.rx_budgets;
    let mut what = None;
    let inside = peer.sure.borrow_mut().hear_if(packet, |inside| {
        what = MycpPacket::decode(inside);
        // (Nobody uses up another's: what is not theirs is dropped below.)
        what.as_ref().is_none_or(|what| packet_speaker(what) != who || within_rx_budget(budgets, what, host, came_ms))
    })?;
    let what = what?;
    // Nobody speaks for another here either, and nothing else is brought in this way.
    let theirs = packet_speaker(&what) == who && !is_server_order(&what);
    let once = must_arrive(rt, &inside).is_some();
    (theirs && once).then_some((inside, what))
}
