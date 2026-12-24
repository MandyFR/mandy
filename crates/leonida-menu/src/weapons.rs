//! The weapons given one at a time: those the title's inventory takes from a pickup (seen in a run of "Get all
//! weapons"), by kind. The names and the items' hashes come from modpapi/scripthook-vi's native database
//! (CC BY 4.0; "GTA VI NativeDB from ScriptHook VI"), build 1.0.2.1.
//!
//! One of them is left out: the long revolver the public pages name among what a paid edition of the title brings. Whether
//! the title has one of its own beside it is not known, and nothing here gives what is sold.

/// One weapon: the menu item's id, the name shown, and the item's hash.
pub struct Weapon {
    pub id: &'static str,
    pub label: &'static str,
    pub hash: u32,
}

macro_rules! w {
    ($item:literal, $label:literal, $hash:literal) => {
        Weapon { id: concat!("weapons.give.", $item), label: $label, hash: $hash }
    };
}

/// The weapon behind a menu item's id.
pub fn find(id: &str) -> Option<&'static Weapon> {
    if !id.starts_with("weapons.give.") {
        return None;
    }
    KINDS.iter().flat_map(|(_, weapons)| *weapons).find(|w| w.id == id)
}

/// The weapon with this hash, if it is one of the list: whoever gives one, the menu or a friend, gives none but these. The
/// title's registry has others, and what an edition of the title or a shop keeps apart is not marked in it.
pub fn named(hash: u32) -> Option<&'static Weapon> {
    KINDS.iter().flat_map(|(_, weapons)| *weapons).find(|w| w.hash == hash)
}

/// The kinds, each with its weapons in alphabetical order.
#[rustfmt::skip]
pub const KINDS: &[(&str, &[Weapon])] = &[
    ("Pistols", &[
        w!("pistol_service_default", "Duke 1922", 0x6370_1876),
        w!("revolver_magnum_default", "Duke Mustang .357", 0x6390_0E61),
        w!("pistol_fiftycal_default", "Fairview Kalinga .50", 0x29EB_8AE0),
        w!("pistol_military_burst", "Girardi ES18", 0xB46F_4EFE),
        w!("pistol_military_default", "Girardi ES9", 0x362C_337E),
        w!("revolver_civilian_default", "Hawk & Little .38", 0xB094_2FB7),
        w!("pistol_polymer_default", "Klose K17", 0x5875_B5DC),
        w!("pistol_polymer_auto", "Klose K17 MCD", 0x58A6_DAA2),
        w!("pistol_tactical_default", "Schlamm DRX", 0x9FCA_D864),
        w!("revolver_heavy_default", "Scorpio Akulus", 0xA96D_4140),
        w!("pistol_civilian_default", "Scorpio Nipper .38", 0xA0F6_D6A7),
        w!("revolver_compact_default", "Wortham WCR1", 0x40C2_BFB8),
    ]),
    ("Submachine guns", &[
        w!("smg_assault_default", "AdB PD-90", 0x78F7_8BAD),
        w!("smg_heavy_default", "BZI Vatra", 0x5EA6_E528),
        w!("smg_tactical_default", "Deever Tech DSG", 0x3B20_9582),
        w!("smg_combatpdw_default", "Schlamm DW-9", 0x42A2_194A),
        w!("smg_compact_default", "Vom Feuer VF5", 0x9B87_7501),
        w!("smg_compact_short", "Vom Feuer VF5C", 0xEDDA_1BF8),
        w!("smg_micro_default", "Wortham W-10", 0x241C_85A2),
        w!("smg_machine_default", "Zhang Wu Type 9", 0x817F_229B),
    ]),
    ("Shotguns", &[
        w!("shotgun_pumpaction_short", "Fortune & Son Gorse 425", 0x73C0_E6BD),
        w!("shotgun_pumpaction_default", "Fortune & Son Moreland 850", 0xF238_661C),
        w!("shotgun_semiauto_default", "Girardi AZ1200", 0x2E40_179C),
        w!("shotgun_combat_default", "Girardi Super400", 0xA4C5_1AAE),
        w!("shotgun_semiauto_short", "Girardi Verro", 0x218C_BD7D),
        w!("shotgun_assault_default", "Goodwin Comshot 12", 0x8A47_693C),
        w!("shotgun_auto_default", "Kozlov KVGA-12", 0x6231_5124),
        w!("shotgun_double_default", "Mason & Keen Longshot", 0x6EE1_85AC),
        w!("shotgun_double_short", "Mason & Keen Shortstraw", 0xDD26_FA33),
        w!("shotgun_sbs_default", "Shrewsbury Drifter", 0x3A7F_4DE1),
        w!("shotgun_sbs_short", "Shrewsbury Hobo", 0xF6A4_9C8C),
    ]),
    ("Rifles", &[
        w!("autorifle_battle_default", "AdB FRA", 0xD20C_3144),
        w!("autorifle_carbine_default", "Duke 556", 0x298D_4E30),
        w!("tacrifle_carbine_default", "Hawk & Little Mediator", 0xE685_E32F),
        w!("autorifle_bullpup_default", "Hillinger Heathen", 0x1CDD_313E),
        w!("tacrifle_marksman_default", "Hillinger M306", 0xACBF_3E81),
        w!("tacrifle_marksman_adv", "Hillinger M306 TMR", 0xCF33_9C0D),
        w!("autorifle_assault_short", "Kozlov Hind", 0x01B4_2DD9),
        w!("autorifle_assault_default", "Kozlov KZ-59", 0x5DD5_E66D),
        w!("autorifle_special_default", "Vom Feuer VF-G1", 0xB371_B958),
        w!("tacrifle_hunting_default", "Wortham W-14", 0x7708_0F3E),
        w!("tacrifle_sporting_default", "Wortham W-22", 0x5694_B416),
    ]),
    ("Sniper rifles", &[
        w!("sniper_heavy_default", "Fairview FF-50", 0xF6F0_83A9),
        w!("sniper_service_default", "Fairview FF-SR", 0x2F82_4957),
        w!("sniper_country_default", "Fortune & Son Laird 350", 0x13A8_DC79),
        w!("sniper_hunter_default", "Shrewsbury SM-69", 0x3DB0_3763),
        w!("sniper_hunter_adv", "Shrewsbury SMS-01", 0xC4E9_D4ED),
    ]),
    ("Heavy weapons", &[
        w!("heavy_combatmg_default", "AdB M350", 0xD188_2243),
        w!("launched_grenade_default", "Deever Tech GLR40", 0x7115_D13A),
        w!("heavy_gpmg_default", "Goodwin LMG 6", 0xF2FB_85F4),
        w!("launched_rpg_default", "Hauners H-AT", 0x1FEF_3CBD),
        w!("launched_compactgl_default", "Hillinger Boomer", 0x9A60_5B86),
    ]),
    ("Thrown", &[
        w!("thrown_flashbang_default", "Flash Grenade", 0x82AC_E2D4),
        w!("thrown_grenade_default", "Frag Grenade", 0xC24E_18BF),
        w!("thrown_molotov_default", "Molotov", 0x517A_B3F0),
        w!("thrown_bomb_default", "Sticky Bomb", 0x25EA_E03C),
    ]),
];

#[cfg(test)]
mod tests {
    /// The long revolver, which the public pages name among what a paid edition of the title brings: neither the menu nor a
    /// friend gives it.
    #[test]
    fn what_a_paid_edition_brings_is_not_given() {
        assert!(super::find("weapons.give.revolver_long_default").is_none());
        assert!(super::named(0x796A_1F2A).is_none());
        let all: Vec<_> = super::KINDS.iter().flat_map(|(_, weapons)| *weapons).collect();
        assert_eq!(all.len(), 56);
        assert!(all.iter().all(|w| !w.label.contains("Morgan")));
    }
}
