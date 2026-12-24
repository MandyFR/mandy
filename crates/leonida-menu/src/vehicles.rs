//! Every vehicle model of the title the Spawn pages offer, sorted into categories (cars, boats,
//! helicopters...) and, where a category is large, sub-categories (sports, SUVs...), each list in
//! alphabetical order of the shown name without its year.
//!
//! The models and their keys (the title's hash of the model's name, `model_key` in the app) come
//! from `nativedb/db/1794606036/names/vehicles.tsv` of modpapi/scripthook-vi's native database
//! (CC BY 4.0; "GTA VI NativeDB from ScriptHook VI"), build 1.0.2.1.
//! Left out: the entries of that table that are not vehicles (animations, clothes, voice lines)
//! and the damaged and broken models of the bus. So are the six ([`SOLD`]) the public pages name among what a paid edition of
//! the title, or an order ahead of its release, brings: whether the title has one of its own beside them is not known, and
//! nothing here gives what is sold. Where the table's name is a stray text (a line of
//! dialogue, a user name) the name here is the model's own.

/// The models no page offers, for they are sold or were a gift for an order ahead.
#[cfg(test)]
const SOLD: [&str; 6] = ["cheetah2", "dominatorbuggy", "stanier55", "squalo", "enduro", "kayak"];

/// One model: the menu item's id, the model's name, the label shown, and the model's key.
pub struct Vehicle {
    pub id: &'static str,
    pub model: &'static str,
    pub label: &'static str,
    pub key: u64,
}

/// A sub-category: the id of the item that opens it, its title, the help of its vehicles.
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub vehicles: &'static [Vehicle],
}

/// A category. With one group its page lists the vehicles at once; with more, it lists the groups.
pub struct Category {
    pub id: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub groups: &'static [Group],
}

macro_rules! v {
    ($model:literal, $label:literal, $key:literal) => {
        Vehicle { id: concat!("spawn.v.", $model), model: $model, label: $label, key: $key }
    };
}

/// Every model, category by category.
pub fn all() -> impl Iterator<Item = &'static Vehicle> {
    CATEGORIES.iter().flat_map(|c| c.groups).flat_map(|g| g.vehicles)
}

/// The vehicles whose name (or model) holds every word of `query`, case and accents ignored, with their group:
/// names with a word starting as the query does first, then alphabetical. Nothing for an empty query.
pub fn search(query: &str) -> Vec<(&'static Vehicle, &'static Group)> {
    let query = sort_key(query.trim());
    let words: Vec<&str> = query.split_whitespace().collect();
    let Some(first) = words.first().copied() else {
        return Vec::new();
    };
    let mut found: Vec<(bool, String, &'static Vehicle, &'static Group)> = CATEGORIES
        .iter()
        .flat_map(|c| c.groups)
        .flat_map(|g| g.vehicles.iter().map(move |v| (v, g)))
        .filter_map(|(v, g)| {
            let name = sort_key(v.label);
            let model = v.model.to_lowercase();
            let all = words.iter().all(|w| name.contains(w) || model.contains(w));
            let starts = name.split(' ').any(|n| n.starts_with(first));
            all.then_some((!starts, name, v, g))
        })
        .collect();
    found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    found.into_iter().map(|(_, _, v, g)| (v, g)).collect()
}

/// The model behind a menu item's id.
pub fn find(id: &str) -> Option<&'static Vehicle> {
    if !id.starts_with("spawn.v.") {
        return None;
    }
    all().find(|v| v.id == id)
}

/// How far ahead of the player the middle of a vehicle is stood once spawned, in metres, by the start of its
/// category's or group's id (the first that fits): half its length, and room to walk around it. Boats and trains
/// are in none: they keep the place the title's spawn gives, water and rails being the title's to find.
const ROOM: [(&str, f32); 13] = [
    ("go.spawn.bicycles", 4.0),
    ("go.spawn.motorcycles", 4.0),
    ("go.spawn.cars.motorhomes", 7.0),
    ("go.spawn.cars", 4.0),
    ("go.spawn.utility", 4.0),
    ("go.spawn.emergency", 8.0),
    ("go.spawn.military", 8.0),
    ("go.spawn.buses", 10.0),
    ("go.spawn.trucks", 10.0),
    ("go.spawn.trailers", 10.0),
    ("go.spawn.helicopters.drones", 4.0),
    ("go.spawn.helicopters", 11.0),
    ("go.spawn.planes", 14.0),
];

/// The models unlike the others of their group: long vans (a camper, a box van, a food van), and those that keep
/// the title's place (a boat among the emergency vehicles, the two airliners, some 70 m long).
const ROOM_OF_MODEL: [(&str, Option<f32>); 6] = [
    ("journey", Some(7.0)),
    ("boxville", Some(7.0)),
    ("taco", Some(7.0)),
    ("coastguard", None),
    ("jet", None),
    ("jet2", None),
];

/// How far ahead of the player the vehicle behind a menu item's id is stood once spawned, in metres; `None` to
/// leave it where the title puts it.
pub fn room(id: &str) -> Option<f32> {
    let (group, vehicle) = CATEGORIES
        .iter()
        .flat_map(|c| c.groups)
        .find_map(|g| Some((g.id, g.vehicles.iter().find(|v| v.id == id)?)))?;
    match ROOM_OF_MODEL.iter().find(|(model, _)| *model == vehicle.model) {
        Some((_, room)) => *room,
        None => ROOM.iter().find(|(start, _)| group.starts_with(start)).map(|(_, room)| *room),
    }
}

/// The pages the categories take in the menu: one each, and one a group where there are several.
pub const PAGES: usize = {
    let mut n = 0;
    let mut i = 0;
    while i < CATEGORIES.len() {
        n += 1;
        if CATEGORIES[i].groups.len() > 1 {
            n += CATEGORIES[i].groups.len();
        }
        i += 1;
    }
    n
};

const SPAWN_HELP: &str = "Spawns it where you stand, facing your way (the vehicle spawned before is removed).";

pub const CATEGORIES: &[Category] = &[
    Category {
        id: "go.spawn.bicycles",
        title: "Bicycles",
        help: "BMX, road and city bikes.",
        groups: &[Group {
            id: "go.spawn.bicycles.all",
            title: "Bicycles",
            help: SPAWN_HELP,
            vehicles: &[
                v!("erode", "Del Perro Erode", 0x80E3E11FE143AFD4),
                v!("scorcher", "Del Perro Scorcher", 0xB8A9409BD69C586C),
                v!("tribike", "Endurex Aerobike", 0xC6886898E7AAE4AF),
                v!("eboost", "Shift-E FAN-E", 0x8EA8FC103C513F9A),
                v!("bmx", "Tuff BMX", 0x70D54E4D43616BCB),
                v!("cruiser", "Walter Cruiser", 0xC90B5928E300DA7F),
                v!("crusher", "Walter Crusher", 0x475005FA83394E3E),
                v!("lombike", "Walter Lombike", 0x51FE21298AB08763),
            ],
        }],
    },
    Category {
        id: "go.spawn.boats",
        title: "Boats",
        help: "Speedboats, yachts, jet skis and more. Spawn them near water.",
        groups: &[
            Group {
                id: "go.spawn.boats.airboats",
                title: "Airboats",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("airgator", "Airgator Airboat 09", 0x10880FEC5B245C35),
                ],
            },
            Group {
                id: "go.spawn.boats.small",
                title: "Fishing and small boats",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("dinghy", "Dingus Como", 0xCA0D7CD291657C2A),
                    v!("pontoon", "Hulls Pontoon", 0x786497C08FD081F8),
                    v!("seacab", "Hulls Seacab", 0x00408EADCA42BEF4),
                    v!("skivvy", "Lure Predator L20S", 0xAF87F68524660D3C),
                    v!("lurepredator", "Lure Predator L35P", 0x4788466D317AC90C),
                    v!("nepa", "Nepa", 0x32C29D59D28ACF7A),
                ],
            },
            Group {
                id: "go.spawn.boats.inflatables",
                title: "Inflatables",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("inflatableflamingo", "Inflatable Flamingo", 0x3B2B126772B99471),
                    v!("inflatabletowring", "Inflatable Towring", 0xB65A13C589DAA389),
                ],
            },
            Group {
                id: "go.spawn.boats.jetskis",
                title: "Jet skis",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("seashark", "Hydroblast", 0x22E9AE3CD4DC5EFF),
                    v!("azure", "Seashark Azure", 0x56A1339AB42CC155),
                    v!("sedna", "Seashark Sedna", 0x5C11A6E01395A464),
                ],
            },
            Group {
                id: "go.spawn.boats.speedboats",
                title: "Speedboats",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("blade500", "Blade 500", 0x0AF5430C4343839E),
                    v!("bombora", "Bombora S23 CCS", 0xC82C4ABAAC7897A2),
                    v!("clarion", "Clarion", 0xE8C66FF6F335D9C2),
                    v!("tao", "Nagasaki Tao", 0xFA7E8F53297907DC),
                    v!("cretacean", "Rugger Cretacean", 0xEB823EA1DAEE0460),
                    v!("fortune", "Rugger Fortune", 0x14B868D41CBF2B96),
                    v!("hemming", "Rugger Hemming", 0x743D62FABE07D567),
                    v!("rhode", "Rugger Rhode", 0x9B5FFA9D722EF2D7),
                    v!("speeder700gt", "Speeder 700 GT", 0xEED924E131E0F119),
                ],
            },
            Group {
                id: "go.spawn.boats.work",
                title: "Work boats",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("flatdeck", "Flatdeck", 0xC5BD523449A93C6F),
                ],
            },
            Group {
                id: "go.spawn.boats.yachts",
                title: "Yachts and sailboats",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("dibnah", "Calder Dibnah", 0x253F459366E7DC59),
                    v!("marquis", "Calder Marquis", 0xBACEFD457E065833),
                    v!("shasa", "Calder Shasa", 0x59428F74A4FF74E6),
                    v!("calder", "Calder Vela Rota", 0x7929BE798B1D0469),
                    v!("yakuruna", "Calder Yakuruna", 0x13BE53D008CE965F),
                    v!("seaenchantress", "Sea Enchantress", 0x1D607A69053F1E1D),
                    v!("torlan", "Torlan", 0x132AA45AE110FEDB),
                ],
            },
        ],
    },
    Category {
        id: "go.spawn.buses",
        title: "Buses",
        help: "City buses and coaches.",
        groups: &[Group {
            id: "go.spawn.buses.all",
            title: "Buses",
            help: SPAWN_HELP,
            vehicles: &[
                v!("rentalbus", "Brute Rental Bus", 0x8FDCF2BD589C7CA0),
                v!("bus2", "City Bus", 0x684A6B97B6B0AC27),
                v!("coach", "Coach", 0x49BCB0CD2D5CEE43),
                v!("shuttle", "Progen Emerus (Waxman Island)", 0xC38702A78B32861B),
                v!("airbus", "Whiffler Airport Bus", 0xEEBAE6AD3830E800),
            ],
        }],
    },
    Category {
        id: "go.spawn.cars",
        title: "Cars",
        help: "Sports, super, muscle, SUVs, pickups, vans...",
        groups: &[
            Group {
                id: "go.spawn.cars.classics",
                title: "Classics",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("devanity", "'59 Albany Devanity", 0xE0E74980BEB45423),
                    v!("hermes", "'50 Albany Hermes", 0xD15B07BA93B816BD),
                    v!("manana", "'77 Albany Manana", 0x3FF96578A9E94CCE),
                    v!("elegy", "'90 Annis Elegy", 0xD3A19CECE719C563),
                    v!("mambagt", "'64 Declasse Mamba GT", 0x7BC49229355A3150),
                    v!("parkland", "'71 Declasse Parkland", 0xB0BE6E84D970FC62),
                    v!("coquette2", "'64 Invetero Coquette", 0xD71B36A1BD18A62C),
                    v!("futo", "'85 Karin Futo", 0x4C4015FEB328AF2C),
                    v!("cometretro", "'88 Pfister Comet", 0xD13C87879EDBAE35),
                    v!("wymankitcar", "Reynolds Kit Car", 0x4D7D198C1208432D),
                    v!("sungrazer", "'61 Sirius Sungrazer", 0x4491DD0C59FF2889),
                    v!("sentinelclassic2", "'85 Übermacht Sentinel", 0x4956E53AFB9AE09A),
                    v!("ganado", "'70 Vapid Ganado", 0x65A46D35B8A9CFAD),
                    v!("hustler", "'32 Vapid Hustler", 0x2F81C06CC0A606B0),
                ],
            },
            Group {
                id: "go.spawn.cars.compacts",
                title: "Compacts",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("greta", "BF Greta", 0x1A57DBC37E9F7092),
                    v!("blista2", "'85 Dinka Blista", 0x2C2AED8CDC208C27),
                    v!("chavosxs", "Dinka Chavos XS", 0x08B52B6B0C6D8F2C),
                ],
            },
            Group {
                id: "go.spawn.cars.motorhomes",
                title: "Motorhomes",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("moocher", "'83 Willard Moocher", 0x071F190F26C024CC),
                    v!("trotter", "'95 Willard Trotter", 0x2559BA9E0E35B891),
                ],
            },
            Group {
                id: "go.spawn.cars.muscle",
                title: "Muscle",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("buccaneer", "'65 Albany Buccaneer", 0x5E9E7A5F19DC7A1A),
                    v!("animus", "Animus", 0xDA58F0E6EFC40711),
                    v!("bogan", "Bravado Bogan", 0xF2AE22B4FF884488),
                    v!("gauntlet4", "Bravado Gauntlet", 0x1E4C5B339626C217),
                    v!("gauntlet5", "'69 Bravado Gauntlet Custom", 0x89A0FB6C8537830E),
                    v!("stallion", "'68 Classique Stallion", 0x48AE8B3AD2BCF538),
                    v!("meritlx", "'20 Declasse Impaler", 0xD955DFF62D34D472),
                    v!("impaler6", "'80 Declasse Impaler", 0x263BED25BE0A4AFA),
                    v!("impaler5", "'95 Declasse Impaler SZ", 0xA8F68CE7E46E0D83),
                    v!("tulip", "'72 Declasse Tulip", 0x3D45E1E69EC09232),
                    v!("tulip2", "'78 Declasse Tulip M-100", 0x606B327520962239),
                    v!("vamos", "'74 Declasse Vamos", 0x4D2A4F546914F0A4),
                    v!("vigero3", "Declasse Vigero ZX Convertible", 0x30034415462A23E1),
                    v!("chino", "'65 Dundreary Chino", 0x6B51DDE796318472),
                    v!("slamvan", "Glitterbomb APOC", 0xC5101D817A676095),
                    v!("phoenix", "'77 Imponte Phoenix", 0x7D409A35DAD5745B),
                    v!("ruiner", "'82 Imponte Ruiner", 0xFD7543F31248CA3A),
                    v!("deviant", "'72 Schyster Deviant", 0xA6476A758597B199),
                    v!("transgressor", "'67 Transgressor", 0x72439F02BA1A9AC3),
                    v!("dominatorclassic", "'65 Vapid Dominator", 0x5C47104599AA0B25),
                    v!("dominator", "Vapid Dominator", 0x01A1AE9AB2380F78),
                    v!("dominator7", "Vapid Dominator ASP", 0xC9B18CF6B7CCF553),
                    v!("dominator9", "Vapid Dominator GT", 0x72D7BF7ED381CA0C),
                    v!("lowline", "Vapid Lowline", 0xE72C86983FEF4C16),
                ],
            },
            Group {
                id: "go.spawn.cars.offroad",
                title: "Off-road",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("hellion", "'95 Annis Hellion", 0xFDF0D712CD97F52C),
                    v!("bandito", "'77 BF Bandito", 0xAE4C6DB4025AB2FE),
                    v!("bfinjection4", "'73 BF Injection", 0xE1548070616D0EAA),
                    v!("crawler", "'82 Canis Crawler", 0xAEBBE86DFF3FAC68),
                    v!("kamacho", "Canis Kamacho", 0x42DC813EB4C33611),
                    v!("mesa", "Canis Mesa", 0xBFB1B6CF400D352A),
                    v!("marshall", "Cheval Marshall", 0x218ED6596DF2B209),
                    v!("wastelander", "HVY Wastelander", 0x37BBC46694970469),
                    v!("outlaw", "Mer-Can Outlaw", 0x047F7E807B407545),
                    v!("swamp", "Swamp Airboat", 0x1064EA864C37F874),
                    v!("riataclassic", "'70 Vapid Riata", 0xFD9FB6022CD2E727),
                    v!("riata", "Vapid Riata", 0x1798B68C10F9C5D6),
                    v!("sandking_4dr", "Vapid Sandking XL", 0x5414B212485DF7C9),
                    v!("sandkingxt", "Vapid Sandking XT", 0x0BC314DB3E5FF14F),
                ],
            },
            Group {
                id: "go.spawn.cars.pickups",
                title: "Pickups",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("bison", "Bravado Bison", 0x81BDC927EE9C8D03),
                    v!("bison1800", "Bravado Bison 1800", 0x090032E09079F6FE),
                    v!("bison3800", "Bravado Bison 3800", 0x8F3AF4A6D6096AE5),
                    v!("bison900", "'95 Bravado Bison 900", 0x9F29DF31FB88898F),
                    v!("bison4", "Bravado Bison Turkey Creek", 0x6034E585C058FD02),
                    v!("picador", "Cheval Picador", 0x0BF60E4074345147),
                    v!("declasse500", "'55 Declasse Bobcat 500", 0xB9B9435DF4F32CE5),
                    v!("bobcatxl", "'84 Declasse Bobcat XL", 0x5003005B5D442414),
                    v!("walton", "'81 Declasse Walton", 0xB74B3DC9EF39491E),
                    v!("yosemite", "'67 Declasse Yosemite", 0x3A3B70BC9FAEDEE9),
                    v!("yosemite1500", "Declasse Yosemite 1500", 0x896C98E9E590C2EB),
                    v!("rebel", "'84 Karin Rebel", 0xE6D023B848F1A02C),
                    v!("caracara4x4", "Vapid Caracara 4x4", 0x72FF33CB56CBAFCB),
                    v!("contender", "Vapid Contender", 0xDEAC79748CD8CB2C),
                    v!("montagnepu", "Vapid Montagne Pickup", 0xF8725D4D916C3935),
                    v!("reclaimer", "Vapid Reclaimer", 0x2C53994D504CB073),
                    v!("reclaimerclassic", "Vapid Reclaimer Classic", 0x272CFEA2B47C0A26),
                ],
            },
            Group {
                id: "go.spawn.cars.sedans",
                title: "Sedans",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("emperor", "'85 Albany Emperor", 0x8DB3B5E206EACA67),
                    v!("primo", "Albany Primo", 0x334A71C4C0F2E29E),
                    v!("schafters", "Benefactor Schafter S", 0xFC18BB001EEEAB2F),
                    v!("schafter3", "Benefactor Schafter V12", 0x503D4B6178ED53FF),
                    v!("schutzen", "Benefactor Schutzen", 0x2334AD44ED971FF4),
                    v!("akane", "Declasse Akane", 0x81C17FD1616D25F4),
                    v!("arcturus", "'93 Dundreary Arcturus", 0x6CA96923A869BA29),
                    v!("asterope2", "Karin Asterope GZ", 0x3E06C57806FDECD2),
                    v!("feroci", "'98 Karin Feroci", 0x096412BE222F408B),
                    v!("intruder", "Karin Intruder", 0xF859BABFBA9680C7),
                    v!("tailgater2", "Obey Tailgater S", 0x973E6181F0D879DD),
                    v!("pmp700", "Schyster PMP 700", 0x3907B800D6180FB1),
                    v!("woodland", "'85 Schyster Woodland", 0x78BDE0055076A5DE),
                    v!("stanier", "'98 Vapid Stanier", 0x72373068D9E0599E),
                    v!("stanierg2", "Vapid Stanier G2", 0xBF0A70C52349C98F),
                    v!("grouse", "'92 Willard Grouse", 0xD9B8ECE077B55D68),
                    v!("lasso", "'90 Willard Lasso", 0xEBFC100021CE01E2),
                    v!("willard", "Willard Transient", 0xB30F87FE30CA5AC0),
                ],
            },
            Group {
                id: "go.spawn.cars.sports",
                title: "Sports",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("vstr", "Albany V-STR", 0xFD47A5EC186F2E11),
                    v!("paragon", "Ascot Paragon", 0xD97CB42A0C5CC67D),
                    v!("banshee", "Bravado Banshee", 0x4892BE1F9E76DE37),
                    v!("buffalo", "'07 Bravado Buffalo", 0x4A107770FE63D53A),
                    v!("buffalo6", "'19 Bravado Buffalo", 0x006FB8715D528CAE),
                    v!("raiden", "Coil Raiden", 0xF2126B1FE8E6E83C),
                    v!("sugoi", "Dinka Sugoi", 0x370BE17E0B6B7ED5),
                    v!("sultan", "Emperor Sultan", 0x17E47FD641C94862),
                    v!("vectre", "Emperor Vectre", 0xCAD62DB35E82D608),
                    v!("windsor2", "Enus Windsor Drop", 0xE35F4C932B2E9C3F),
                    v!("fr36", "Fathom FR36", 0xD8AD81C94214C243),
                    v!("carbonizzare", "Grotti Carbonizzare", 0xAB50F48174204E80),
                    v!("coquette", "Invetero Coquette", 0xEAAF21F38026627D),
                    v!("coquette4", "Invetero Coquette D10", 0x96F79E5E3405B7E9),
                    v!("allander", "Karin Allander", 0xF6A2671DB763F034),
                    v!("penumbra", "Maibatsu Penumbra", 0xF213540D1A44A7F7),
                    v!("penumbraff", "'97 Maibatsu Penumbra FF", 0xAB82B7E169E2278E),
                    v!("drafter", "Obey 8F Drafter", 0x23C17EE8ED35894A),
                    v!("jugular", "Ocelot Jugular", 0x910B1F8191B0BE04),
                    v!("vitello", "Pegassi Vitello", 0xB6D4DCD1E5ACCBE0),
                    v!("cypher", "Pegassi Vitello (Dante's)", 0x321B763D05866BAD),
                    v!("comet7", "Pfister Comet S2", 0xF061C09618DF81F2),
                    v!("growler", "Pfister Growler", 0x45F41128D3E3CCE2),
                    v!("neon", "Pfister Neon", 0xE37CF089BDAFE9F0),
                    v!("zion2", "Übermacht APOC", 0x460AE9E4BC7992D1),
                ],
            },
            Group {
                id: "go.spawn.cars.super",
                title: "Super",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("zorrusso", "Granforma Zorrusso", 0xE2DB600C92AC9F01),
                    v!("italirsx", "Grotti Itali RSX", 0xFC18EF4CCE88602D),
                    v!("infernus2", "'96 Pegassi Infernus", 0x541613F9417C82BA),
                    v!("tempesta", "Pegassi Tempesta", 0xC5DFEB180225A12A),
                    v!("furia", "Piccia Furia", 0x53A3F4AE497E0C3B),
                    v!("emerus", "Progen Emerus", 0x9132B1FA6B156C7C),
                    v!("thrax", "Truffade Thrax", 0x98616824B640027A),
                ],
            },
            Group {
                id: "go.spawn.cars.suvs",
                title: "SUVs",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("cavalcade3", "Albany Cavalcade XL", 0xE10EC77986103679),
                    v!("dubsta", "Ambergris Torlan", 0x2E0B7176D1978A5C),
                    v!("xls", "Benefactor XLS", 0x4BAA0F622BBAB2AD),
                    v!("gresleyxt", "Bravado Gresley XT", 0x879E06ECBD2569E2),
                    v!("granger", "Declasse Granger", 0x1226EFAFEE3CCE80),
                    v!("granger3600lx", "Declasse Granger 3600LX", 0xEAA63C6E490A96D5),
                    v!("rancher", "'86 Declasse Rancher", 0xFDC2384703533C75),
                    v!("landstalker2", "Dundreary Landstalker XL", 0x0969E976D376E60B),
                    v!("jubilee", "Enus Jubilee", 0xDFEDAFE6AF0544CA),
                    v!("baller2", "Gallivanter Baller", 0xAC66DA55BED1EB5F),
                    v!("baller8", "Gallivanter Baller ST-D", 0x40992EE4E6B8203D),
                    v!("dorado", "HVY Dorado", 0x109C27150483CB0F),
                    v!("patriot3", "'92 Mammoth Patriot", 0x4F973E5E23201EB3),
                    v!("toros", "Pegassi Toros", 0xA01897A6CC17886A),
                    v!("astron", "Pfister Astron", 0x233129AD7F008CCF),
                    v!("reblagts", "Übermacht Rebla GTS", 0x98DF87F7F6F8963D),
                    v!("aleutian", "Vapid Aleutian", 0x96CED66C211414ED),
                    v!("montagne", "Vapid Montagne", 0xAB8A9425D879B1C4),
                    v!("montagnexl", "Vapid Montagne XL", 0xA50F1E0137DD851F),
                ],
            },
            Group {
                id: "go.spawn.cars.vans",
                title: "Vans",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("spritz", "Benefactor Spritz", 0xCECE28CC3ED61D3E),
                    v!("minivan", "Bravado Sojourn", 0xAFB9906D03F76A66),
                    v!("youga2", "'74 Bravado Youga", 0x9694FFEC76339500),
                    v!("yougaxl", "'79 Bravado Youga XL", 0x96E180FBD7265F71),
                    v!("boxville", "Brute Boxville", 0xEFBDE46D13A6E565),
                    v!("taco", "Brute Taco Van", 0x17CBD2686317A450),
                    v!("burrito", "Declasse Burrito", 0x6D2E53BDC0867BE1),
                    v!("vivanite", "Karin Vivanite", 0xBCAF15C845737BDD),
                    v!("journey", "'78 Osprey Journey", 0x21D5061307A28EDC),
                    v!("rumpo", "Vapid Rumpo", 0xF1F7FF01F23FE089),
                    v!("shifter", "Vapid Shifter", 0x72B512241F9BB986),
                    v!("speedo", "Vapid Speedo", 0xFBE64412FD712CE6),
                ],
            },
        ],
    },
    Category {
        id: "go.spawn.emergency",
        title: "Emergency",
        help: "Ambulances, fire truck, police riot van, coast guard.",
        groups: &[Group {
            id: "go.spawn.emergency.all",
            title: "Emergency",
            help: SPAWN_HELP,
            vehicles: &[
                v!("riot", "Brute Police Riot", 0x0BB9FDEFC4BDE3DB),
                v!("ambulance", "Declasse Ambulance", 0x3B0670BEA7102573),
                v!("ambulance2", "Declasse Ambulance II", 0x4987C27AFC041E6D),
                v!("coastguard", "Dingus Garda (coast guard boat)", 0x12AD0BECCB5DE87C),
                v!("brigade", "Hauners Brigade", 0x813B4B530E463889),
                v!("firetruk2", "MTL Pumper (fire truck)", 0x9F174535F0776A5B),
            ],
        }],
    },
    Category {
        id: "go.spawn.helicopters",
        title: "Helicopters",
        help: "Civil, police and military helicopters.",
        groups: &[
            Group {
                id: "go.spawn.helicopters.civil",
                title: "Civil",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("maverick", "Buckingham Maverick", 0x7261F9EAA39B720E),
                    v!("supervolito", "Buckingham SuperVolito", 0x1B71D2901009EB57),
                    v!("swift", "Buckingham Swift", 0x82DB2B6C2C21A79A),
                    v!("volatus", "Buckingham Volatus", 0xD1AC77F0E14DBC67),
                    v!("seasparrow", "Nagasaki Sea Sparrow", 0xA71A14DE62ABC578),
                ],
            },
            Group {
                id: "go.spawn.helicopters.drones",
                title: "Drones",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("dzy200", "DZY 200", 0xA63BAA8E11CBBCFF),
                    v!("dzy80", "DZY 80", 0x82626DC593D0A997),
                ],
            },
            Group {
                id: "go.spawn.helicopters.service",
                title: "Police, cargo and military",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("buzzard", "Bottcher Buzzard", 0x964E35F77D2E6F77),
                    v!("valkyrie", "Buckingham Valkyrie", 0x8BE72B3190F3264E),
                    v!("crake", "Decker Crake", 0x785D0AEFE4DFABBB),
                    v!("cargobob", "Hauners Cargobob", 0x27169B29EB40B641),
                    v!("polmav", "Police Maverick", 0x58FC7079F9A30ABA),
                ],
            },
        ],
    },
    Category {
        id: "go.spawn.military",
        title: "Military",
        help: "Tank and armoured vehicles.",
        groups: &[Group {
            id: "go.spawn.military.all",
            title: "Military",
            help: SPAWN_HELP,
            vehicles: &[
                v!("apc", "Hauners APC", 0x3E44C05A19E2EBBD),
                v!("rhino", "Hauners Rhino Tank", 0x833F7939ECB6A4E3),
                v!("ridgway", "Hauners Ridgway", 0x4F0A932DE35A0E73),
            ],
        }],
    },
    Category {
        id: "go.spawn.motorcycles",
        title: "Motorcycles",
        help: "Cruisers, dirt bikes, quads, scooters and street bikes.",
        groups: &[
            Group {
                id: "go.spawn.motorcycles.choppers",
                title: "Cruisers",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("avarus", "LCC Avarus", 0x94A0AD092C470C9D),
                    v!("cliffhanger", "'72 Western Cliffhanger", 0x0664E3ECEF2012C2),
                    v!("nightblade2", "Western Nightblade", 0xA31EFFE428B7274C),
                    v!("sovereign107", "Western Sovereign", 0x9E726DFFC8D22DEC),
                    v!("zombieb", "Western Zombie Bobber", 0xABC6A0AF403D7B74),
                ],
            },
            Group {
                id: "go.spawn.motorcycles.dirt",
                title: "Dirt bikes",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("manchez", "Maibatsu Manchez", 0x502184DCCEADEC47),
                    v!("sanchez", "Maibatsu Sanchez", 0x10D323D555AC74DB),
                ],
            },
            Group {
                id: "go.spawn.motorcycles.quads",
                title: "Quads",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("verus", "Dinka Verus", 0x4B82320CC5293143),
                    v!("blast", "Mer-Can Blast", 0xFDA9BEA1D416F987),
                    v!("blazer4", "Nagasaki Street Blazer", 0xF72D33977C9E3BBB),
                ],
            },
            Group {
                id: "go.spawn.motorcycles.scooters",
                title: "Scooters",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("aphid", "Bravado Aphid", 0x64C00B97DCD65192),
                    v!("nimbe", "Nagasaki Nimbe", 0xA4E829B7E368EF47),
                ],
            },
            Group {
                id: "go.spawn.motorcycles.street",
                title: "Street",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("alvinov1", "Alvino V1", 0x303FCE14BF767611),
                    v!("double", "Dinka Double-T", 0xBBE573F0B7DA49A8),
                    v!("carbonrs", "Nagasaki Carbon RS", 0x736D06980A834213),
                    v!("sfb1000", "Nagasaki SFB 1000", 0x074C429DDE950BC5),
                    v!("esskey", "Principe Esskey", 0x87B6C9B709DD0B2F),
                    v!("lectro", "Principe Lectro", 0x3E6C5CF47EB6609D),
                    v!("pulsebike", "Pulsebike", 0x036FE6FD0A3959A0),
                    v!("ragno", "Taci Ragno", 0x5CC62112F58B4E42),
                    v!("fcr", "Übermacht FCR 1000", 0xC7F646CD87F9A2F4),
                ],
            },
        ],
    },
    Category {
        id: "go.spawn.planes",
        title: "Planes",
        help: "Jets and propeller planes. Spawn them on open ground.",
        groups: &[
            Group {
                id: "go.spawn.planes.jets",
                title: "Jets",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("jet2", "Bottcher 015A", 0xC4B9356855245200),
                    v!("jet", "Bottcher 020", 0x719E595BD68E4625),
                    v!("nimbus", "Buckingham Nimbus", 0xE083106878133705),
                    v!("shamal", "Buckingham Shamal", 0xA12D0ADFB58E0BC1),
                    v!("lazer", "Hauners P-996 LAZER", 0x6C0088BE0B1440A1),
                ],
            },
            Group {
                id: "go.spawn.planes.propeller",
                title: "Propeller",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("duster", "Bottcher Duster", 0xA44599A225B944EE),
                    v!("duster2", "Lapwing 300-H", 0x01707A893E970344),
                    v!("mallard", "Lapwing Mallard", 0xF9C61F0E90752BED),
                    v!("mammatus", "Lapwing Mammatus", 0x67A1CBFE0ADDFD54),
                    v!("dodo", "Mammoth Dodo", 0xAFBE251620DAF34D),
                    v!("216cstreamer", "Streamer 216-C", 0xA10BB1F7EDA7D841),
                ],
            },
        ],
    },
    Category {
        id: "go.spawn.trailers",
        title: "Trailers",
        help: "Trailers to tow behind a truck or a car.",
        groups: &[Group {
            id: "go.spawn.trailers.all",
            title: "Trailers",
            help: SPAWN_HELP,
            vehicles: &[
                v!("traileradvert", "Advert Trailer", 0x812159B63354BDF5),
                v!("trailerbaggage1", "Baggage Trailer 1", 0x95419D130DB9CFC8),
                v!("trailerbaggage2", "Baggage Trailer 2", 0x5206C866C9A12887),
                v!("baletrailer", "Bale Trailer", 0x36A5593334CF0B3A),
                v!("trailerboats1", "Boat Trailer 1", 0xC6046E50D9AAB079),
                v!("trailerboats2", "Boat Trailer 2", 0xB237161F01B3A9AD),
                v!("trailerboats3", "Boat Trailer 3", 0x3D4C96A3B2BD14FE),
                v!("trailerboats4", "Boat Trailer 4", 0x5E5E5958D4AD69D2),
                v!("trailerboats5", "Boat Trailer 5", 0xE9C20F736C4ECA84),
                v!("trailerbox", "Box Trailer", 0x8AB3B730A31FA764),
                v!("trailercar", "Car Trailer", 0x1AE7FB9402B19C09),
                v!("trailerfood", "Food Trailer", 0xC7D11853C8F8DDBD),
                v!("freighttrailer", "Freight Trailer", 0x1D8B67FC5923E749),
                v!("trailerfuel", "Fuel Trailer", 0x4B07DB8965F39AB4),
                v!("trailergenerator", "Generator Trailer", 0x482842F930E9CB85),
                v!("trailergooseneck", "Gooseneck Trailer", 0x524EE43F28963650),
                v!("graintrailer", "Grain Trailer", 0xE629C6719A92536F),
                v!("trailerjetfuel", "Jet Fuel Trailer", 0xDB8CB92A4CBA3353),
                v!("trailerlivestock", "Livestock Trailer", 0x590D9A862B150F3B),
                v!("trailermotorbike", "Motorbike Trailer", 0xDDAEB6DEB3F0CBDA),
                v!("quadtrailer", "Quad Trailer", 0x2E6077A8514A5F6C),
                v!("trailers", "Semi Trailer", 0xFE29572E616C25AD),
                v!("trailersmall", "Small Trailer", 0x7D26ACDBD3BCB481),
                v!("trailersmoker", "Smoker Trailer", 0xFD51227D82ADB62F),
                v!("trailertip", "Tipper Trailer", 0x8FFF5E427EB5B1CE),
                v!("traileruld1", "ULD Trailer 1", 0x8970C692A0DAE75C),
                v!("traileruld2", "ULD Trailer 2", 0x15A062E3FD993486),
                v!("voyager", "Voyager Travel Trailer", 0x2D3AD15FD56BCBC0),
                v!("trailerwyman", "Wyman Trailer", 0x7B4E1D9F1CB85552),
            ],
        }],
    },
    Category {
        id: "go.spawn.trains",
        title: "Trains",
        help: "Locomotives and wagons. Experimental: off the rails a train may not move.",
        groups: &[Group {
            id: "go.spawn.trains.all",
            title: "Trains",
            help: "Experimental: spawns it in front of you; off the rails it may not move.",
            vehicles: &[
                v!("airmule", "Airmule", 0x36D5B35F2DB4DECF),
                v!("train", "AML 205", 0xB93E52D4DD9036FF),
                v!("traincar2", "AML C2", 0x2B33B0680B745963),
                v!("freight", "Freight '86", 0x9C1EF98E53D915CF),
                v!("freightcar", "Freight Car", 0x9D6CE81487AAFE39),
                v!("freightgrain", "Freight Grain", 0x64784D26585B4C19),
                v!("metromule", "Metromule", 0xFC6D3606FCE5C4B4),
                v!("metrotrain2", "Metrotrain", 0x0D9CA116D9C1B64A),
                v!("tankercar", "Tanker Car", 0xDDED95FD84DEC483),
            ],
        }],
    },
    Category {
        id: "go.spawn.trucks",
        title: "Trucks",
        help: "Construction, delivery, farm, semi and service trucks.",
        groups: &[
            Group {
                id: "go.spawn.trucks.construction",
                title: "Construction",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("digger", "B3000 Excavator", 0xC5D7B9CD1CA9D5DE),
                    v!("tiptruck", "Brute Tipper", 0x81641535832FBD74),
                    v!("biff", "HVY Biff", 0xDDEF8843112B2F92),
                    v!("bulldozer", "HVY Bulldozer", 0xDB4399E43A1C19DE),
                    v!("dump", "HVY Dump", 0x14A504B2366C4081),
                    v!("rubble", "JoBuilt Rubble", 0xA8E5B3B75595F855),
                    v!("crane", "MTL CR5013", 0xF93024C990FA5BEE),
                    v!("telehandler", "TH42 Telehandler", 0xE335F1738A073FEB),
                ],
            },
            Group {
                id: "go.spawn.trucks.delivery",
                title: "Delivery",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("mb210", "JoBuilt MB2-10", 0x449A8943A9DA8B26),
                    v!("mule", "Maibatsu Mule", 0x2E5F37F8732E594F),
                    v!("benson", "Vapid Benson", 0xB1AABBE379E6C06B),
                ],
            },
            Group {
                id: "go.spawn.trucks.farm",
                title: "Farm",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("furrowtc2350", "Furrow TC 2350", 0xEF09B242B682B9A9),
                    v!("tractor2", "'99 Jack Sheepe Fieldmaster", 0x384976E3228FB145),
                    v!("muckspreader", "Mucker", 0xF3482F1C2BBA4F6F),
                    v!("sprayer", "Sprayer", 0x87B4C6DC5B0F23AE),
                    v!("spreader", "Spreader", 0x93081C85322F5E40),
                ],
            },
            Group {
                id: "go.spawn.trucks.semi",
                title: "Semi trucks",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("phantom3", "Burnished Alvino", 0xEFA16C1FC306C197),
                    v!("hauler", "Cartright Hauler", 0xA2D98D0BFF75BABB),
                    v!("packer", "MTL Packer", 0xD9DFB2A33DCC6CD0),
                ],
            },
            Group {
                id: "go.spawn.trucks.service",
                title: "Service",
                help: SPAWN_HELP,
                vehicles: &[
                    v!("guardiantx2", "Guardian TX2", 0xA3BA78A119B73731),
                    v!("stockade", "'99 Interstate Stockade", 0xBD6121AD56729DC4),
                    v!("towtruck", "'80 Interstate Yankee (tow truck)", 0x3F0D910B190DB6FC),
                ],
            },
        ],
    },
    Category {
        id: "go.spawn.utility",
        title: "Utility",
        help: "Golf carts, forklift, airport tugs, wheelchair...",
        groups: &[Group {
            id: "go.spawn.utility.all",
            title: "Utility",
            help: SPAWN_HELP,
            vehicles: &[
                v!("mobilityscooter", "Boomazoom", 0x3CBD42C50F146E14),
                v!("ripley", "Brute Ripley", 0x61E7A0A5901B7F5C),
                v!("airtug", "HVY Airtug", 0xF5CCDB992CA0BFD0),
                v!("forklift", "Lifta Forklift", 0x1E24E10BAA8F013A),
                v!("caddy2", "'82 Maibatsu Caddy", 0xB961DE72C18EDF77),
                v!("caddy", "Maibatsu Caddy", 0x7859CDC26928CE2D),
                v!("iota", "Maibatsu Iota", 0x585D8E38D55ED8B4),
                v!("golfcarthotrod", "'32 Vapid Golfer", 0xB59FFDA014CF5C1A),
                v!("wheelchair", "Wheelchair", 0x7F6580222551992E),
            ],
        }],
    },
];

/// A label as it sorts: without its year ("'85 ") and case.
pub fn sort_key(label: &str) -> String {
    let rest = match label.strip_prefix('\'') {
        Some(r) => r.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start(),
        None => label,
    };
    rest.replace('Ü', "U").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a paid edition or an order ahead brings: no page has it, no search finds it, no id makes it.
    #[test]
    fn what_is_sold_is_not_offered() {
        for model in SOLD {
            assert!(all().all(|v| v.model != model), "{model}");
            assert!(find(&format!("spawn.v.{model}")).is_none(), "{model}");
        }
        for name in ["Dominator Buggy", "Squalo", "Enduro", "Kayak"] {
            assert!(search(name).is_empty(), "{name}");
        }
    }

    #[test]
    fn every_list_is_in_alphabetical_order() {
        let sorted = |keys: Vec<String>, what: &str| {
            for pair in keys.windows(2) {
                assert!(pair[0] <= pair[1], "{what}: {} before {}", pair[0], pair[1]);
            }
        };
        sorted(CATEGORIES.iter().map(|c| sort_key(c.title)).collect(), "categories");
        for c in CATEGORIES {
            sorted(c.groups.iter().map(|g| sort_key(g.title)).collect(), c.title);
            for g in c.groups {
                assert!(!g.vehicles.is_empty(), "{}", g.title);
                sorted(g.vehicles.iter().map(|v| sort_key(v.label)).collect(), g.title);
            }
        }
    }

    #[test]
    fn models_ids_and_keys_are_unique_and_found() {
        let mut models = std::collections::HashSet::new();
        let mut keys = std::collections::HashSet::new();
        for v in all() {
            assert!(models.insert(v.model), "{} twice", v.model);
            assert!(keys.insert(v.key), "{:#x} twice", v.key);
            assert_eq!(v.id, format!("spawn.v.{}", v.model));
            assert!(!v.label.is_empty() && v.label.chars().count() <= 40, "{}", v.label);
            assert_eq!(find(v.id).map(|f| f.key), Some(v.key));
        }
        assert!(models.len() > 300, "{}", models.len());
        assert!(find("spawn.v.nothing").is_none() && find("player.god").is_none());
    }

    #[test]
    fn what_is_not_a_vehicle_is_left_out() {
        for v in all() {
            for not in ["@", "char_", "head_", "tshirt", "core_", "_dmg", "_frag"] {
                assert!(!v.model.contains(not), "{}", v.model);
            }
        }
    }

    #[test]
    fn years_do_not_count_in_the_order() {
        assert_eq!(sort_key("'85 Dinka Blista"), "dinka blista");
        assert_eq!(sort_key("Übermacht APOC"), "ubermacht apoc");
        assert_eq!(sort_key("Freight '86"), "freight '86");
    }

    #[test]
    fn search_finds_by_every_word_and_puts_word_starts_first() {
        assert!(search("").is_empty() && search("   ").is_empty());
        let found: Vec<&str> = search("BLISTA").iter().map(|(v, _)| v.label).collect();
        assert!(found.contains(&"'85 Dinka Blista"), "{found:?}");
        assert!(found.iter().all(|l| l.to_lowercase().contains("blista")), "{found:?}");
        assert!(search("zzzzqq").is_empty());
        for (v, _) in search("dinka glam") {
            let l = v.label.to_lowercase();
            assert!(l.contains("dinka") && l.contains("glam"), "{l}");
        }
        // "bus" starts a word in a bus's name: before the names that only hold it ("Airbus").
        let buses = search("bus");
        let starts = |l: &str| sort_key(l).split(' ').any(|w| w.starts_with("bus"));
        assert!(buses.first().is_some_and(|(v, _)| starts(v.label)), "a name starting with bus comes first");
        let first_inside = buses.iter().position(|(v, _)| !starts(v.label)).unwrap_or(buses.len());
        assert!(buses[first_inside..].iter().all(|(v, _)| !starts(v.label)));
    }

    #[test]
    fn every_vehicle_is_stood_but_those_the_title_finds_a_place_for() {
        for c in CATEGORIES {
            for v in c.groups.iter().flat_map(|g| g.vehicles) {
                let own = ["go.spawn.boats", "go.spawn.trains"].contains(&c.id) || ["coastguard", "jet", "jet2"].contains(&v.model);
                assert_eq!(room(v.id).is_none(), own, "{}", v.id);
            }
        }
        for (id, metres) in [("devanity", 4.0), ("speedo", 4.0), ("journey", 7.0), ("coach", 10.0), ("rhino", 8.0), ("dzy80", 4.0), ("cargobob", 11.0), ("lazer", 14.0)] {
            assert_eq!(room(&format!("spawn.v.{id}")), Some(metres), "{id}");
        }
        assert!(room("spawn.v.nothing").is_none() && room("go.spawn.cars").is_none());
        for (start, _) in ROOM {
            assert!(CATEGORIES.iter().flat_map(|c| c.groups).any(|g| g.id.starts_with(start)), "{start}");
        }
        for (model, _) in ROOM_OF_MODEL {
            assert!(all().any(|v| v.model == model), "{model} is a model of the menu");
        }
    }
}
