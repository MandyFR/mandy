//! The two translated writers of the local shadow atlas that `by_hash/code.rs` changes keep the
//! layout `value << 2 | class` (the other seven programs: `by_hash::SHADOW_ATLAS_LAYOUT`), and the
//! five traces among the replacements decide each tile once, from all of its pixels.

use std::path::Path;

fn rule_words(fnv: &str) -> Vec<u32> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit/by_hash/code.rs");
    let text = std::fs::read_to_string(path).unwrap();
    let mut words = Vec::new();
    for rule in text.split("Code {").skip(1) {
        if !rule.contains(&format!("fnv: {fnv},")) {
            continue;
        }
        let list = rule.split("words: &[").nth(1).unwrap();
        for line in list.lines().map(|l| l.split("//").next().unwrap().trim()) {
            let (line, end) = match line.split_once(']') {
                Some((line, _)) => (line, true),
                None => (line, false),
            };
            for word in line.split(',').map(str::trim).filter(|w| !w.is_empty()) {
                let hex = word.trim_start_matches("0x").replace('_', "");
                words.push(u32::from_str_radix(&hex, 16).unwrap());
            }
            if end {
                break;
            }
        }
    }
    assert!(!words.is_empty(), "no rule with fnv {fnv}");
    words
}

fn text(words: &[u32]) -> Vec<String> {
    let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    bytes.extend(0xBF81_0000u32.to_le_bytes());
    let insts = leonida_shader::gfx10::decode(&bytes).unwrap();
    insts[..insts.len() - 1]
        .iter()
        .map(|i| i.text(false))
        .collect()
}

#[test]
fn translated_writers_keep_the_visibility_in_the_high_bits() {
    assert_eq!(
        text(&rule_words("0x342a_9848_c7dc_1377")),
        [
            "s_and_b32 s39, s80, exec_lo",
            "s_mov_b32 s36, exec_lo",
            "v_fma_f32 v9, lit(0x427c0000), v9, 0.5",
            "v_cvt_u32_f32 v5, v9",
            "v_lshlrev_b32 v5, 2, v5",
            "v_lshl_or_b32 v6, v6, 2, v7",
        ]
    );
    assert_eq!(
        text(&[0x8700_7E50, 0xBEA4_037E, 0x8727_007E]),
        [
            "s_and_b32 s0, s80, exec_lo",
            "s_mov_b32 s36, exec_lo",
            "s_and_b32 s39, exec_lo, s0",
        ]
    );
    assert_eq!(
        text(&rule_words("0x40c3_10aa_bce1_82f4")),
        [
            "s_mov_b64 s[36:37], exec",
            "v_fma_f32 v5, lit(0x427c0000), v5, 0.5",
            "v_cvt_u32_f32 v5, v5",
            "v_lshlrev_b32 v5, 2, v5",
            "s_mov_b64 exec, s[36:37]",
        ]
    );
}

fn replacement(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace").join(name);
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

/// The full rate trace runs the 64 pixels of a tile as two waves of 32. What a tile is judged by is put together from
/// both, past a barrier, and the tile's flags are read once by each and written once, by the lane that decides: either
/// half once cleared them while the other had still to read them.
#[test]
fn a_full_rate_tile_is_judged_whole_and_its_flags_are_written_once() {
    let text = replacement("07c93bfb77fecebb.compute.hlsl");
    assert!(text.contains("[WaveSize(32)]") && text.contains("[numthreads(64, 1, 1)]"));
    let flags = "[uint2(_274, _275)]";
    // The view of the flags: read as `_276`, then written as `_13697`, from the same entry of the table.
    let entry = |name: &str| {
        let line = text.lines().find(|l| l.contains(name)).unwrap();
        assert!(line.contains("_54.Load<uint>((_254 >> 2u) * 4 + 0)"), "{line}");
    };
    entry("float4 _276 = ");
    entry("uint _13697 = ");
    assert_eq!(text.matches("(_254 >> 2u)").count(), 2, "nothing else looks at the flags");
    assert_eq!(text.matches("heap_rwtex2d_float(_13697)").count(), 1);
    let (before, after) = text.split_once(&format!("heap_rwtex2d_float(_13697){flags} = asfloat(tile_flags);")).unwrap();
    let (_, decided) = before.split_once("if (0u == ((_115 << 3u) + _110))").unwrap();
    assert!(decided.contains("uint tile_flags = (_315 & 16u) | (_13684 ? 2u : 0u);") && decided.contains("tile_flags |= 1u;"));
    assert!(after.contains("GroupMemoryBarrierWithGroupSync();"));
    // Each figure of the halves is stored, then waited for, then read.
    for figure in 0..9 {
        let slot = format!("[{figure}]");
        let at = |start: usize, what: &str| text[start..].find(what).map(|at| start + at);
        let stored = text
            .match_indices(&format!("{slot} = "))
            .find(|(at, _)| text[..*at].ends_with("_wave_pair[h]") || text[..*at].ends_with("_wave_pair[0]") || text[..*at].ends_with("0u]"))
            .unwrap()
            .0;
        let waited = at(stored, "GroupMemoryBarrierWithGroupSync();").unwrap();
        let read = at(stored + slot.len() + 3, &format!("_wave_pair[0]{slot}")).unwrap();
        assert!(stored < waited && waited < read, "figure {figure}");
    }
}

/// The four other traces run a group as one wave. A tile's lanes take its place in the atlas from the lane that made
/// it, and not from group shared memory, which nothing had them wait for.
#[test]
fn a_tiles_lanes_take_its_place_from_the_lane_that_made_it() {
    let helper = replacement("trace_shadow_rays.hlsli");
    assert!(helper.contains("WaveActiveBallot(true).x & (1u << leader)"));
    assert!(helper.contains("WaveReadLaneAt(entry, live ? leader : WaveGetLaneIndex())"));
    for (hash, tiles, leader) in [
        ("002e93a6cc2aa355", 1u32, "0u"),
        ("dbdbf36298727135", 1, "0u"),
        ("0e64f14fae060d04", 2, "_261 << 3u"),
        ("96ccb14ef981fd85", 4, "_237 << 3u"),
    ] {
        let text = replacement(&format!("{hash}.compute.hlsl"));
        assert!(text.contains("[WaveSize(32)]") && text.contains("[numthreads(32, 1, 1)]"), "{hash}");
        assert_eq!(text.matches("tile_entry = ").count(), 2, "{hash}: none, then the one made");
        // The figures of the two with several tiles are of that many: two ranges and the sums.
        let figures = leader.strip_suffix(" << 3u").map(|tile| format!(", {tile}, {tiles}u);"));
        assert_eq!(figures.map_or(0, |last| text.matches(&last).count()), if tiles > 1 { 3 } else { 0 }, "{hash}");
        let (made, used) = text.split_once(&format!("uint atlas_entry = shadow_rays_tile_entry(tile_entry, {leader});")).unwrap();
        assert!(made.contains("uint tile_entry = 0u;") && !made.contains("atlas_entry"), "{hash}");
        assert!(used.contains("255u < atlas_entry") && used.contains("4294967040u + atlas_entry"), "{hash}");
        // The lane of each tile that decides, by the programs' own order of the lanes, is the one named.
        let mut deciders = vec![Vec::new(); tiles as usize];
        for lane in 0..32u32 {
            let (x, y) = (lane % 8, lane / 8);
            let (column, row) = (((y << 2) & 4 | x & 1) + (x >> 1 & 2), x >> 1 & 1);
            let (tile, decides) = match tiles {
                1 => (0, lane == 0),
                2 => (column >> 2, (column & 3 | (y & 2 | row) << 2) == 0),
                _ => ((column >> 2) + (y & 2), (column & 3 | row << 2) == 0),
            };
            if decides {
                deciders[tile as usize].push(lane);
            }
        }
        for (tile, lanes) in deciders.iter().enumerate() {
            assert_eq!(lanes, &[tile as u32 * 8], "{hash}, tile {tile}");
        }
    }
}
