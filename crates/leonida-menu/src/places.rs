//! The places the Teleport page knows by name: where the story's missions start, for build 1.0.2.1. From ViceHook's
//! `landmarks.h` (MIT, (c) 2026 Ethan Aldrich; `docs/credits.md`), converted to a table here.

/// A place: its item's id, its name, and where it is in the title's world (metres).
pub struct Place {
    pub id: &'static str,
    pub name: &'static str,
    pub at: [f32; 3],
}

/// The place of the item `id`.
pub fn find(id: &str) -> Option<&'static Place> {
    PLACES.iter().find(|p| p.id == id)
}

const fn place(id: &'static str, name: &'static str, at: [f32; 3]) -> Place {
    Place { id, name, at }
}

/// In alphabetical order.
#[rustfmt::skip]
pub static PLACES: &[Place] = &[
    place("teleport.place.adventures_in_babysitting", "Adventures in Babysitting", [658.5, 359.7, 4.70]),
    place("teleport.place.afternoon_delight", "Afternoon Delight", [-6361.1, 3588.8, 7.72]),
    place("teleport.place.amateur_hour", "Amateur Hour", [1455.6, 1746.8, 7.44]),
    place("teleport.place.ambulance_chaser", "Ambulance Chaser", [-5058.8, 3654.2, 36.00]),
    place("teleport.place.audacity_stunts_1", "AudaCity Stunts 1", [-522.9, 1581.3, 3.50]),
    place("teleport.place.audacity_stunts_2", "AudaCity Stunts 2", [-1054.2, -881.7, 4.17]),
    place("teleport.place.audacity_stunts_3", "AudaCity Stunts 3", [1897.7, -1475.6, 11.84]),
    place("teleport.place.audacity_stunts_4", "AudaCity Stunts 4", [1833.0, 787.1, 26.65]),
    place("teleport.place.audacity_stunts_5", "AudaCity Stunts 5", [1154.5, 1912.1, 26.89]),
    place("teleport.place.audacity_stunts_downtown", "AudaCity Stunts: Downtown", [-510.0, -458.5, 4.54]),
    place("teleport.place.audacity_stunts_vcia", "AudaCity Stunts: VCIA", [-3764.1, -421.5, 9.27]),
    place("teleport.place.bad_driver", "Bad Driver!", [-1106.4, 6478.7, 31.39]),
    place("teleport.place.bird_in_the_hand", "Bird in the Hand", [4.3, -949.5, 188.34]),
    place("teleport.place.blood_sweat_and_gear", "Blood Sweat and Gear", [1408.3, 1764.9, 7.24]),
    place("teleport.place.boobie_time", "Boobie Time", [-679.3, 1225.5, 4.20]),
    place("teleport.place.breakfast_run", "Breakfast Run", [-5366.9, 3480.4, 66.80]),
    place("teleport.place.bricked_up", "Bricked Up", [-473.0, 1237.2, 7.12]),
    place("teleport.place.bring_out_the_chimp", "Bring Out the Chimp", [-2170.0, -1969.1, 1.45]),
    place("teleport.place.brother_to_brother", "Brother to Brother", [-1153.6, 16.0, 1.83]),
    place("teleport.place.buck_me", "Buck Me", [-2689.2, -6149.8, 4.80]),
    place("teleport.place.buddy", "Buddy...?", [-3988.5, 4038.0, 43.42]),
    place("teleport.place.building_a_life", "Building a Life", [-2350.1, -5535.9, 6.04]),
    place("teleport.place.bumper_to_bumper", "Bumper to Bumper", [-1178.4, 13.9, 1.96]),
    place("teleport.place.car_service", "Car Service", [-1434.1, -1345.6, 5.00]),
    place("teleport.place.cash_injections", "Cash Injections", [2020.0, 394.6, 3.31]),
    place("teleport.place.catching_a_whale", "Catching a Whale", [-878.1, 4477.3, 24.96]),
    place("teleport.place.caught_slipping", "Caught Slipping", [-475.7, 1231.3, 7.99]),
    place("teleport.place.checking_out", "Checking Out", [-5369.5, 3481.8, 66.80]),
    place("teleport.place.child_s_play", "Child's Play", [-476.2, -294.4, 4.01]),
    place("teleport.place.clear_skies", "Clear Skies", [-6346.6, -6678.3, 3.49]),
    place("teleport.place.climbing_the_cellerichain_1", "Climbing the Cellerichain 1", [-1444.2, 2988.0, 15.81]),
    place("teleport.place.climbing_the_cellerichain_2", "Climbing the Cellerichain 2", [-1435.2, 2988.1, 14.24]),
    place("teleport.place.clock_in", "Clock In", [-2351.2, -5529.9, 5.98]),
    place("teleport.place.clock_out", "Clock Out", [-2744.8, -6213.3, 4.16]),
    place("teleport.place.close_surveillance", "Close Surveillance", [1853.4, 772.8, 26.16]),
    place("teleport.place.coffee_break", "Coffee Break", [-5365.4, 3481.8, 66.74]),
    place("teleport.place.collect_felipe_s_gift", "Collect Felipe's Gift", [-1332.9, 6538.5, 33.30]),
    place("teleport.place.collect_your_venturas_blvd_elegy", "Collect your Venturas BLVD Elegy", [-670.8, 1385.5, 3.50]),
    place("teleport.place.coming_home", "Coming Home", [-2692.4, -2952.0, 12.45]),
    place("teleport.place.company_cars", "Company Cars", [1953.4, 1573.6, 4.54]),
    place("teleport.place.company_property", "Company Property", [-2595.5, -3884.2, 3.34]),
    place("teleport.place.cooties", "Cooties", [-625.3, 954.7, 3.00]),
    place("teleport.place.credit_check", "Credit Check", [-359.3, 1693.6, 3.34]),
    place("teleport.place.dale_mamba", "¡Dale Mamba!", [537.3, 2290.9, 4.97]),
    place("teleport.place.day_release", "Day Release", [-2246.8, -5273.6, 4.01]),
    place("teleport.place.dealer_s_choice", "Dealer's Choice", [-689.9, 1205.9, 7.00]),
    place("teleport.place.delivery_day", "Delivery Day", [-2641.6, 825.9, 3.90]),
    place("teleport.place.delivery_method", "Delivery Method", [-351.0, 1677.1, 3.28]),
    place("teleport.place.dirty_work", "Dirty Work", [-336.4, 1680.6, 6.10]),
    place("teleport.place.doggie_bag", "Doggie Bag", [0.7, -903.1, 183.52]),
    place("teleport.place.don_gone", "Don Gone", [-2683.7, -6050.1, 4.36]),
    place("teleport.place.down_to_earth", "Down to Earth", [-2547.6, -5863.2, 5.69]),
    place("teleport.place.dre_quan_s_gift", "Dre'Quan's Gift", [-1120.0, 1210.0, 4.00]),
    place("teleport.place.dubious_provenance_1", "Dubious Provenance 1", [-6839.8, 183.1, 12.75]),
    place("teleport.place.dubious_provenance_2", "Dubious Provenance 2", [-6847.0, 176.5, 19.01]),
    place("teleport.place.dubious_provenance_3", "Dubious Provenance 3", [-470.7, 1234.3, 7.74]),
    place("teleport.place.dubious_provenance_4", "Dubious Provenance 4", [-625.4, 732.3, 27.48]),
    place("teleport.place.dubious_provenance_5", "Dubious Provenance 5", [-6845.9, 175.9, 19.00]),
    place("teleport.place.feng_shui", "Feng Shui", [-2351.5, -5526.7, 7.64]),
    place("teleport.place.first_impressions", "First Impressions", [435.6, 204.2, 3.04]),
    place("teleport.place.flowers_for_a_lady", "Flowers For a Lady", [-2928.8, -6367.1, 3.65]),
    place("teleport.place.fresh_evidence", "Fresh Evidence", [-693.7, 1223.6, 6.41]),
    place("teleport.place.fully_catered", "Fully Catered", [-3289.9, 53.8, 14.58]),
    place("teleport.place.gear_up", "Gear Up", [-2145.4, -5531.0, 4.95]),
    place("teleport.place.girls_trip", "Girls' Trip", [-5350.2, 3460.2, 67.20]),
    place("teleport.place.go_home_and_sleep", "Go Home and Sleep", [-2349.9, -5538.3, 6.95]),
    place("teleport.place.gone_fishing", "Gone Fishing", [-1739.3, -4256.4, 2.50]),
    place("teleport.place.headliners", "Headliners", [1965.1, 1165.9, 6.35]),
    place("teleport.place.heavy_lifting", "Heavy Lifting", [-610.6, 739.5, 3.80]),
    place("teleport.place.hey_arnold", "Hey Arnold!", [-2741.2, -6418.5, 5.32]),
    place("teleport.place.hidden_charges", "Hidden Charges", [-341.1, 1674.9, 6.23]),
    place("teleport.place.home_sweet_home", "Home Sweet Home", [-2351.3, -5523.4, 5.99]),
    place("teleport.place.hometown_heroes", "Hometown Heroes", [-3779.1, 4916.4, 18.40]),
    place("teleport.place.honest_abe", "Honest Abe", [-549.4, 188.9, 2.58]),
    place("teleport.place.if_the_clothes_fit", "If the Clothes Fit", [-1900.8, -5500.1, 3.31]),
    place("teleport.place.island_dreams", "Island Dreams", [-2012.2, -5711.2, 2.74]),
    place("teleport.place.it_s_a_date", "It's a Date!", [-387.6, 1741.8, 2.84]),
    place("teleport.place.just_a_scratch", "Just a Scratch", [-3089.7, -6606.5, 2.39]),
    place("teleport.place.just_moved_in", "Just Moved In", [-5282.4, 3589.2, 65.00]),
    place("teleport.place.keepsake", "Keepsake", [-3174.4, -6665.4, 3.77]),
    place("teleport.place.lab_fees", "Lab Fees", [-2950.0, -6374.4, 3.63]),
    place("teleport.place.lawyer_up", "Lawyer Up", [-549.4, 189.0, 2.75]),
    place("teleport.place.making_gainz", "Making Gainz", [-331.2, 1668.1, 3.75]),
    place("teleport.place.mall_rats", "Mall Rats", [1829.3, -94.2, 4.18]),
    place("teleport.place.mami_knows_best", "Mami Knows Best", [-1219.4, -1813.0, 4.26]),
    place("teleport.place.mansion_thrax", "Mansion Thrax", [1731.6, -1491.3, 4.50]),
    place("teleport.place.maritime_disputes", "Maritime Disputes", [-2012.2, -5711.2, 2.74]),
    place("teleport.place.meet_the_heders", "Meet the Heders", [-475.1, 1236.5, 7.41]),
    place("teleport.place.missing_person", "Missing Person", [-6419.8, 3320.1, 5.84]),
    place("teleport.place.moses", "Moses", [-6438.4, 3280.1, 4.57]),
    place("teleport.place.ocean_beach", "Ocean Beach", [-472.6, 1238.4, 8.14]),
    place("teleport.place.operation_savage_glory_1", "Operation Savage Glory 1", [-9.6, -940.9, 193.40]),
    place("teleport.place.operation_savage_glory_2", "Operation Savage Glory 2", [1160.4, 69.2, 19.09]),
    place("teleport.place.overnight_charges", "Overnight Charges", [-5339.9, 3508.6, 67.42]),
    place("teleport.place.party_hard", "Party Hard", [-2697.9, -79.0, 5.18]),
    place("teleport.place.peach", "PEACH!", [-1187.5, 2706.8, 10.35]),
    place("teleport.place.photo_shoot", "Photo/Shoot", [-850.0, -1538.2, 8.40]),
    place("teleport.place.pick_up_groceries", "Pick Up Groceries", [-2795.7, -6292.8, 5.42]),
    place("teleport.place.pick_up_the_kit_car", "Pick Up the Kit Car", [-6013.7, -194.5, 4.00]),
    place("teleport.place.pick_up_the_transgressor", "Pick Up the Transgressor", [-5982.1, -177.1, 3.36]),
    place("teleport.place.pipework", "Pipework", [-2214.2, -5453.8, 4.01]),
    place("teleport.place.play_nurse", "Play Nurse", [-5362.9, 3483.1, 67.23]),
    place("teleport.place.pool_day", "Pool Day", [2015.4, 1596.1, 25.80]),
    place("teleport.place.power_play", "Power Play", [-1257.6, -408.7, 4.30]),
    place("teleport.place.protective_custody", "Protective Custody", [-549.4, 188.9, 2.60]),
    place("teleport.place.puff_puff_pass", "Puff Puff Pass", [-1005.1, 2921.4, 13.25]),
    place("teleport.place.quit_your_job_sell_your_house", "Quit Your Job, Sell Your House", [-1127.1, -2036.2, 7.19]),
    place("teleport.place.read_the_label", "Read the Label", [-486.3, 2294.4, 5.00]),
    place("teleport.place.recalibration", "Recalibration", [-2351.9, -5529.4, 7.93]),
    place("teleport.place.recover_stashed_cocaine", "Recover Stashed Cocaine", [-2348.7, -5519.4, 2.90]),
    place("teleport.place.ride_or_die", "Ride or Die", [-686.3, 1237.9, 3.67]),
    place("teleport.place.risen_from_the_ashes", "Risen From the Ashes", [-3082.2, -6629.7, 2.25]),
    place("teleport.place.safe_word", "Safe Word", [-350.9, 1677.0, 3.60]),
    place("teleport.place.security_expert", "Security Expert", [-54.7, 3620.9, 3.34]),
    place("teleport.place.see_you_again", "See You Again", [-1326.3, -425.7, 3.66]),
    place("teleport.place.sinfrontera_national_bank", "Sinfrontera National Bank", [-939.2, -1250.3, 4.88]),
    place("teleport.place.slam_dunk", "Slam Dunk", [-6438.4, 3691.7, 8.80]),
    place("teleport.place.south_leonida_real_estate", "South Leonida Real Estate", [-2592.1, -3177.1, 9.65]),
    place("teleport.place.spin_on_this", "Spin on This", [-5158.6, 6904.2, 39.49]),
    place("teleport.place.starting_from_zero", "Starting From Zero", [-2173.7, -1875.1, 0.80]),
    place("teleport.place.sunset", "Sunset", [1959.5, 1587.9, 4.50]),
    place("teleport.place.swamped", "Swamped", [-2542.4, -5829.3, 5.39]),
    place("teleport.place.taking_liberties", "Taking Liberties", [-7.6, -918.3, 183.37]),
    place("teleport.place.team_building", "Team Building", [1435.3, 1740.0, 6.00]),
    place("teleport.place.that_s_where_the_money_is", "That's Where The Money Is...", [1707.3, 1120.5, 4.30]),
    place("teleport.place.the_audacity", "The AudaCity", [-858.0, -799.8, 4.75]),
    place("teleport.place.the_cartel_heist", "The Cartel Heist", [-330.1, 1669.7, 3.15]),
    place("teleport.place.the_chimpathon", "The Chimpathon", [-2239.1, -1678.2, 6.97]),
    place("teleport.place.the_impaler", "The Impaler", [-2874.0, 4255.0, 25.00]),
    place("teleport.place.the_last_mile_passing_the_torch", "The Last Mile: Passing the Torch", [-780.0, 4373.6, 20.43]),
    place("teleport.place.the_missing_link", "The Missing Link", [-5282.0, -2947.3, 3.50]),
    place("teleport.place.the_unknown_stuntman", "The Unknown Stuntman", [1574.3, -357.0, 5.05]),
    place("teleport.place.thrillbillies", "Thrillbillies", [-4820.3, 4348.9, 22.30]),
    place("teleport.place.too_much_baggage", "Too Much Baggage", [-1900.8, -551.9, 2.80]),
    place("teleport.place.top_billing", "Top Billing", [-679.5, 1241.8, 2.74]),
    place("teleport.place.tourist_trap_1", "Tourist Trap 1", [-3405.6, -6843.2, 3.87]),
    place("teleport.place.tourist_trap_2", "Tourist Trap 2", [-2352.3, -5528.4, 7.40]),
    place("teleport.place.trial_by_tire", "Trial by Tire", [-1073.0, 1497.2, 4.78]),
    place("teleport.place.twin_flames", "Twin Flames", [-4840.1, -3401.9, 2.90]),
    place("teleport.place.twist_wrist_smash_grab", "Twist Wrist, Smash, Grab", [-6402.2, 3926.0, 17.34]),
    place("teleport.place.tyrone", "Tyrone", [-813.0, 1420.5, 7.16]),
    place("teleport.place.unwanted_attention", "Unwanted Attention", [-1486.6, -4755.7, 3.60]),
    place("teleport.place.vc_baby", "VC Baby", [-14.8, -929.2, 184.75]),
    place("teleport.place.vc_oceanarium", "VC Oceanarium", [-54.2, -1695.4, 5.80]),
    place("teleport.place.vcia_takedown", "VCIA Takedown", [-351.0, 1677.0, 3.28]),
    place("teleport.place.veteran_hunted", "Veteran Hunted", [-2787.9, 7371.3, 70.34]),
    place("teleport.place.watch_it", "Watch It", [1538.4, 2087.5, 6.60]),
    place("teleport.place.welcome_to_vice_city", "Welcome to Vice City", [-1324.7, -1300.1, 15.10]),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The place where a vehicle of a paid edition is picked up.
    #[test]
    fn the_place_of_a_sold_vehicle_is_not_one() {
        assert!(PLACES.iter().all(|p| !p.id.contains("dominator_buggy")));
    }

    #[test]
    fn places_are_once_each_and_in_the_world() {
        let mut ids: Vec<_> = PLACES.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PLACES.len());
        assert!(PLACES.iter().all(|p| p.at.iter().all(|c| c.is_finite() && c.abs() < 1.0e4) && !p.name.is_empty()));
        assert_eq!(find("teleport.place.swamped").map(|p| p.name), Some("Swamped"));
        assert!(find("teleport.place.nowhere").is_none());
    }
}
