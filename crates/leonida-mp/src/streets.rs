//! When the places of the host's traffic and passers-by were taken. Written for Leonida.
//!
//! A `PKT_WORLD_SYNC` says where the host's cars are and how fast they go, not when that was. Between engines that have
//! this, the host's own time follows its last byte, and there is one less in a packet, to make room for it: a
//! guest can then bring them to now, as it does the players (`course.rs`).

use alloc::vec::Vec;

use crate::mycp::{
    PKT_WORLD_SYNC, WORLD_SYNC_ENTRY_SIZE, WORLD_SYNC_MAX_PER_PACKET, WorldSyncEntity,
    encode_world_sync_chunks,
};
use crate::wire::{COOP_MAGIC, COOP_PROTO_VER};

const HEAD: usize = 12;
/// The most in a packet with the time.
const MOST: usize = WORLD_SYNC_MAX_PER_PACKET - 1;

/// [`encode_world_sync_chunks`], with the time each place is of.
pub fn encode(
    host_peer_id: u32,
    vehs: &[WorldSyncEntity],
    peds: &[WorldSyncEntity],
    at_ms: u32,
) -> Vec<Vec<u8>> {
    if vehs.is_empty() && peds.is_empty() {
        return encode_world_sync_chunks(host_peer_id, vehs, peds);
    }
    // (A mission's own go first, as in the packets without.)
    let first = |all: &[WorldSyncEntity]| {
        let (mut of, others): (Vec<_>, Vec<_>) = all.iter().cloned().partition(|e| e.is_mission());
        of.extend(others);
        of
    };
    let mut all: Vec<WorldSyncEntity> = first(vehs);
    all.extend(first(peds));
    all.chunks(MOST)
        .flat_map(|some| {
            let (vehs, peds): (Vec<_>, Vec<_>) = some.iter().cloned().partition(|e| e.is_veh);
            encode_world_sync_chunks(host_peer_id, &vehs, &peds)
        })
        .map(|mut packet| {
            let n = usize::from(packet[6]) + usize::from(packet[7]);
            // Their flags are there or left out for all; with the time they are there.
            packet.resize(HEAD + n * (WORLD_SYNC_ENTRY_SIZE + 1), 0);
            packet.extend(at_ms.to_le_bytes());
            packet
        })
        .collect()
}

/// The time after the last byte of such a packet, if there is one.
pub fn at_ms(packet: &[u8]) -> Option<u32> {
    if packet.len() < HEAD
        || packet[..4] != COOP_MAGIC
        || packet[4..6] != [COOP_PROTO_VER, PKT_WORLD_SYNC]
    {
        return None;
    }
    let n = usize::from(packet[6]) + usize::from(packet[7]);
    let (_, last) = packet.split_last_chunk::<4>()?;
    let whole =
        (1..=MOST).contains(&n) && packet.len() == HEAD + n * (WORLD_SYNC_ENTRY_SIZE + 1) + 4;
    whole.then_some(u32::from_le_bytes(*last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mycp::decode_world_sync;
    use crate::wire::MAX_UDP_PAYLOAD;

    fn street(n: u32, is_veh: bool, flags: u8) -> Vec<WorldSyncEntity> {
        (0..n)
            .map(|i| WorldSyncEntity {
                net_id: 100 + i,
                is_veh,
                model_hash: 7,
                pos: [100.0 + i as f32, 200.0, 10.0],
                heading_deg: 90.0,
                vel: [5.0, 0.0, 0.0],
                flags,
            })
            .collect()
    }

    #[test]
    fn everybody_is_in_and_the_time_is_after_them() {
        for (cars, people, flags) in [(1, 0, 0), (40, 60, 0), (40, 60, 1), (35, 0, 0), (0, 36, 2)] {
            let (vehs, peds) = (street(cars, true, flags), street(people, false, flags));
            let packets = encode(9, &vehs, &peds, 123_456);
            let mut there = Vec::new();
            for p in &packets {
                assert!(p.len() <= MAX_UDP_PAYLOAD.min(1_200));
                assert_eq!(at_ms(p), Some(123_456));
                let (host, all) = decode_world_sync(p).unwrap();
                assert_eq!(host, 9);
                there.extend(all);
            }
            assert_eq!(there.len(), (cars + people) as usize);
            assert_eq!(there.iter().filter(|e| e.is_veh).count(), cars as usize);
            assert!(there.iter().all(|e| e.flags == flags && e.vel[0] == 5.0));
        }
    }

    #[test]
    fn a_packet_without_the_time_has_none() {
        for flags in [0, 1] {
            for p in encode_world_sync_chunks(9, &street(40, true, flags), &street(9, false, flags))
            {
                assert_eq!(at_ms(&p), None);
            }
        }
        assert_eq!(at_ms(&encode(9, &[], &[], 5)[0]), None);
        assert_eq!(at_ms(&[]), None);
    }
}
