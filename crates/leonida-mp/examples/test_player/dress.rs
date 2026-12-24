//! What the host's vehicles look like: what the pretend player notes of a real host's, and what the pretend host says of the
//! cars it shows a real guest.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use leonida_mp::cars::{ASKS_MOST, AsksPacket, CarLook, CarsPacket, PLAYERS_OWN};

use crate::streets::Seen;

const ASKED_EVERY: Duration = Duration::from_millis(200);
const ASKED_AGAIN: Duration = Duration::from_millis(600);
const TOLD_EVERY: Duration = Duration::from_secs(10);

/// What a host's game told this player of its vehicles' looks.
#[derive(Default)]
pub struct Looks {
    asked: BTreeMap<u32, Instant>,
    asked_last: Option<Instant>,
    heard: BTreeMap<u32, CarLook>,
    told: Option<Instant>,
}

impl Looks {
    /// Asks for the vehicles seen whose looks are not known.
    pub fn ask(&mut self, seen: &BTreeMap<u32, Seen>, me: u32, now: Instant) -> Option<Vec<u8>> {
        if self.asked_last.is_some_and(|at| now.duration_since(at) < ASKED_EVERY) {
            return None;
        }
        self.heard.retain(|id, _| seen.contains_key(id));
        self.asked.retain(|_, at| now.duration_since(*at) < ASKED_AGAIN);
        let unknown = |id: &u32| !self.heard.contains_key(id) && !self.asked.contains_key(id);
        let net_ids: Vec<u32> = seen.iter().filter(|(id, s)| s.vehicle && unknown(id)).map(|(id, _)| *id).take(ASKS_MOST).collect();
        if net_ids.is_empty() && self.asked_last.is_some() {
            return None;
        }
        self.asked_last = Some(now);
        self.asked.extend(net_ids.iter().map(|id| (*id, now)));
        Some(AsksPacket { peer_id: me, net_ids }.encode())
    }

    pub fn heard(&mut self, packet: &CarsPacket, seen: usize, now: Instant) -> Option<String> {
        self.heard.extend(packet.cars.iter().filter(|car| car.net_id != PLAYERS_OWN).map(|car| (car.net_id, car.clone())));
        if self.heard.is_empty() || self.told.is_some_and(|at| now.duration_since(at) < TOLD_EVERY) {
            return None;
        }
        self.told = Some(now);
        let all = || self.heard.values();
        let items: usize = all().map(|car| car.items.len()).sum();
        let of = |is: fn(&CarLook) -> bool| all().filter(|car| is(car)).count();
        Some(format!(
            "apparences : {} véhicules dits sur {seen}, {} pièces chacun ({} au plus), {} sans aucune, {} avec un kit, {} avec une \
             plaque, {} dont la première couleur se lit",
            self.heard.len(),
            items / self.heard.len(),
            all().map(|car| car.items.len()).max().unwrap_or(0),
            of(|car| car.items.is_empty()),
            of(|car| car.kit != 0),
            of(|car| car.plate != [0; 8]),
            of(|car| car.paint.is_some()),
        ))
    }
}

/// The pretend host knows no item of the title's: its cars are said to look as the one the real guest drives, if that is of
/// the same model. So one sees by eye whether all of it is put on.
pub fn like_the_guests(asked: &AsksPacket, own: Option<&CarLook>, model: u64, host: u32) -> Vec<Vec<u8>> {
    let Some(own) = own.filter(|own| own.model == model) else { return Vec::new() };
    let cars: Vec<CarLook> = asked.net_ids.iter().map(|id| CarLook { net_id: *id, ..own.clone() }).collect();
    CarsPacket::of(host, &cars).iter().map(CarsPacket::encode).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_not_heard_is_asked_for_and_a_host_answers_with_the_guests_own_car() {
        let now = Instant::now();
        let one = |vehicle| Seen { vehicle, pos: [0.0; 3], heading: 0.0, vel: [0.0; 3], at: now };
        let seen: BTreeMap<u32, Seen> = [(5, one(true)), (6, one(true)), (7, one(false))].into();
        let mut looks = Looks::default();
        let asks = |looks: &mut Looks, ms| looks.ask(&seen, 9, now + Duration::from_millis(ms)).and_then(|p| AsksPacket::decode(&p));
        let first = asks(&mut looks, 0).unwrap();
        assert_eq!(first.net_ids, [5, 6]);
        assert_eq!(asks(&mut looks, 300), None);
        let own = CarLook { net_id: PLAYERS_OWN, model: 3, items: vec![1, 2], ..CarLook::default() };
        assert!(like_the_guests(&first, Some(&own), 4, 1).is_empty() && like_the_guests(&first, None, 3, 1).is_empty());
        let said = like_the_guests(&AsksPacket { net_ids: vec![5], ..first }, Some(&own), 3, 1);
        let said = CarsPacket::decode(&said[0]).unwrap();
        assert_eq!((said.cars[0].net_id, said.cars[0].items.as_slice()), (5, &[1, 2][..]));
        assert!(looks.heard(&said, 2, now).is_some_and(|line| line.contains("1 véhicules dits sur 2, 2 pièces chacun")));
        assert_eq!(asks(&mut looks, 700).map(|p| p.net_ids), Some(vec![6]));
    }
}
