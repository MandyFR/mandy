//! What our programs of the fog's march say of their registers, held against each other. A register swapped for another, a wrong line in a `.tabled` file
//! or a wrong kind of tile still compiles; the first and the last draw a wrong fog, and the second leaves the translation in our program's place without a word.
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The kinds of tiles the title's list has, and the program it runs over each: what the title says, not what our sources do.
const KINDS: [(u64, u32); 17] = [
    (0xc7fe_ccae_4e01_e454, 0),
    (0xbc6c_a78d_5425_c179, 1),
    (0x8bbc_bda6_008e_aa37, 2),
    (0x915e_d81e_a580_a276, 3),
    (0x2862_e80a_e0bf_bd1f, 5),
    (0xdf3a_ef23_e6df_0b24, 6),
    (0x90f6_6a7c_e8cd_6085, 7),
    (0xce30_cb33_0ef3_4306, 10),
    (0x919b_afe0_17d5_9512, 11),
    (0x84ea_fa50_504b_c9ef, 16),
    (0x8a7b_6807_6089_f7a8, 17),
    (0x776d_835d_a5ff_a646, 18),
    (0x87df_9971_1607_dd60, 19),
    (0x85f8_e9ab_a7fd_e2a6, 20),
    (0xdb18_772f_ff8e_2c62, 21),
    (0x481d_8caa_494c_661c, 22),
    (0xa764_02b7_1586_13cf, 23),
];

/// The names a kind has beyond those all have, by its bits.
const MORE: [(u32, &[&str]); 3] =
    [(1, &["clusters", "lightColours", "rayRange"]), (2, &["cloudAmbient", "coverage"]), (4, &["cloudMap", "cloudMapTop"])];

fn text(hash: u64, ending: &str) -> String {
    let of = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace").join(format!("{hash:016x}.compute.{ending}"));
    std::fs::read_to_string(&of).unwrap_or_else(|e| panic!("{}: {e}", of.display()))
}

/// The registers a source gives its names: `#define AT_name t12`.
fn names(source: &str) -> BTreeMap<String, String> {
    let lines = source.lines().filter_map(|l| l.strip_prefix("#define AT_")?.split_once(' '));
    lines.map(|(name, register)| (name.to_owned(), register.trim().to_owned())).collect()
}

/// What each register shows, by a `.tabled` file: the kind of the line, the table, the entry, and what else the place is known by.
fn places(tabled: &str) -> BTreeMap<String, String> {
    let lines = tabled.lines().map(|l| l.split('#').next().unwrap_or_default().split_whitespace().collect::<Vec<_>>());
    lines
        .filter_map(|line| {
            let (letter, known_by) = match *line.first()? {
                "constants" => ('b', 4),
                // (A fifth word says how far ours reads, each its own way.)
                "raw" => ('t', 4),
                "view" => ('t', 5),
                "unordered" => ('u', 5),
                _ => return None,
            };
            Some((format!("{letter}{}", line[1]), format!("{} {}", line[0], line[2..known_by].join(" "))))
        })
        .collect()
}

#[test]
fn every_name_shows_the_same_place_in_all_of_the_fogs_programs() {
    let mut shown: BTreeMap<String, (String, u64)> = BTreeMap::new();
    let mut wrong = Vec::new();
    for (hash, _) in KINDS {
        let (names, mut places) = (names(&text(hash, "hlsl")), places(&text(hash, "tabled")));
        for (name, register) in names {
            let Some(place) = places.remove(&register) else {
                wrong.push(format!("{hash:016x}: {name} is at {register}, of which its .tabled file says nothing"));
                continue;
            };
            let (first, of) = shown.entry(name.clone()).or_insert_with(|| (place.clone(), hash));
            if *first != place {
                wrong.push(format!("{hash:016x}: {name} ({register}) shows `{place}`, and `{first}` in {of:016x}"));
            }
        }
        wrong.extend(places.into_iter().map(|(register, place)| format!("{hash:016x}: nothing is called {register} (`{place}`)")));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(shown.len(), 55);
}

#[test]
fn every_fog_program_is_for_the_tiles_the_title_runs_it_over() {
    let all = names(&text(KINDS[0].0, "hlsl"));
    for (hash, kind) in KINDS {
        let source = text(hash, "hlsl");
        let said = source.lines().find_map(|l| l.strip_prefix("#define FOG_CLASS ")).map(|n| n.trim().parse::<u32>().unwrap());
        assert_eq!(said, Some(kind), "{hash:016x}");
        // And it has what that kind reads, no more: what is never read would go unseen.
        let more: Vec<String> = names(&source).into_keys().filter(|n| !all.contains_key(n)).collect();
        let mut of_kind: Vec<&str> = MORE.iter().filter(|(bit, _)| kind & bit != 0).flat_map(|(_, names)| *names).copied().collect();
        of_kind.sort_unstable();
        assert_eq!(more, of_kind, "{hash:016x}, kind {kind}");
    }
}
