// The host's things here, found by their numbers: included into `hook.rs`. Written for Leonida.
//
// At every picture the host says where some hundreds of its things are by now, and each was looked for from the first of all
// that are here, twice: among the slots, and among the ways they went. That was made for the forty things a guest had once.
// With a whole street of nine hundred it is a quarter of a million slots gone through at each update.

/// Where each of the slots is, by whether it is a vehicle and its number: the first of them, if two have the same.
fn where_they_are(slots: &[CoopWorldSyncSlot]) -> std::collections::HashMap<(bool, u32), usize> {
    slots.iter().enumerate().rev().map(|(i, slot)| ((slot.is_veh, slot.net_id), i)).collect()
}

/// A thing of the host's, and the way it went by its words.
type WayOf = (bool, u32, crate::coop::StreetWay);

/// The way of one of them, if any of it is known. (They are kept in order.)
fn way_known(all: &mut [WayOf], one: (bool, u32)) -> Option<&mut crate::coop::StreetWay> {
    let i = all.binary_search_by_key(&one, |way| (way.0, way.1)).ok()?;
    all.get_mut(i).map(|way| &mut way.2)
}

/// The same, or a new one, if there are fewer than `most`.
fn way_of(all: &mut Vec<WayOf>, one: (bool, u32), most: usize) -> Option<&mut crate::coop::StreetWay> {
    let i = match all.binary_search_by_key(&one, |way| (way.0, way.1)) {
        Ok(i) => i,
        Err(_) if all.len() >= most => return None,
        Err(i) => {
            all.insert(i, (one.0, one.1, crate::coop::StreetWay::new()));
            i
        }
    };
    all.get_mut(i).map(|way| &mut way.2)
}

#[cfg(test)]
mod leonida_numbers_tests {
    use super::*;

    #[test]
    fn each_is_found_by_its_number_as_by_going_through_all() {
        let number = |i: u32| i.wrapping_mul(0x9E37_79B9) % 700;
        let slots: Vec<CoopWorldSyncSlot> = (0..900)
            .map(|i| {
                let mut slot = leonida_streets_tests::slot(number(i), [i as f32, 0.0, 0.0]);
                slot.is_veh = i % 3 != 0;
                slot
            })
            .collect();
        let place = where_they_are(&slots);
        for id in 0..700 {
            for is_veh in [false, true] {
                let through_all = slots.iter().position(|s| s.is_veh == is_veh && s.net_id == id);
                assert_eq!(place.get(&(is_veh, id)).copied(), through_all);
            }
        }
        let mut ways: Vec<WayOf> = Vec::new();
        for slot in &slots {
            let there = ways.iter().any(|way| (way.0, way.1) == (slot.is_veh, slot.net_id));
            assert_eq!(way_known(&mut ways, (slot.is_veh, slot.net_id)).is_some(), there);
            assert!(way_of(&mut ways, (slot.is_veh, slot.net_id), 1_000).is_some());
        }
        assert!(ways.len() == place.len() && ways.is_sorted_by_key(|way| (way.0, way.1)));
        assert!(way_of(&mut ways, (true, 5_000), place.len()).is_none(), "there is room for so many");
    }
}
