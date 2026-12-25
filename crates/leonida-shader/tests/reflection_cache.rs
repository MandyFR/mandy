//! Issue #1474: five of the reflections' temporal resolves keep a cache of reflection
//! texels in LDS that the console's builds index as `x * 8 + y`, which holds what
//! a thread group reads at half resolution only. The rules of `code.rs` make it
//! `x * 16 + y`, filled in three passes, with the samples' positions moved behind
//! the colours, and `lds_bytes.rs` gives each program the LDS that takes.
//!
//! Here, not in `src/`: `emit/by_hash.rs` is among `leonida_shader::sources`, and
//! a test added to it would change the key of every kept translation. The rules
//! are read from the text of the two data files, whose tables are the crate's
//! own. That ties this test to their layout: in `code.rs` each rule starting at
//! `Code {`, its `fnv: 0x..,` on one line and its `words: &[` list closed by
//! `]` outside comments; in `lds_bytes.rs` one entry a line. A reflow of those
//! files that breaks these can fail this test without any regression in the
//! rules.

use std::path::Path;

const OPAQUE: &str = "0x425f_4f8e_ab8c_7578"; // 71883e40620a567a
const ALPHA: &str = "0x4a91_3b36_d8c4_f41d"; // 34992f2b65a789a5
const FIRST_OPAQUE_STATISTICS: &str = "0x7e3c_ed6b_269c_dc97"; // 0ffd3b911e35e7d0
const FIRST_OPAQUE: &str = "0x1b47_fc62_14f0_1eab"; // 6547aeeef562cc81
const FIRST_WATER: &str = "0x9182_a516_b505_e2ab"; // cdaa46da629ca631

fn data(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit/by_hash").join(name);
    std::fs::read_to_string(path).unwrap()
}

/// The words of every rule of `code.rs` whose `fnv` is `fnv`, in table order.
fn rule_words(fnv: &str) -> Vec<u32> {
    let text = data("code.rs");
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

/// `words` in SP3 syntax (the programs are of 64-lane waves).
fn text(words: &[u32]) -> Vec<String> {
    let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    bytes.extend(0xBF81_0000u32.to_le_bytes()); // s_endpgm, so the decoder ends there
    let insts = leonida_shader::gfx10::decode(&bytes).unwrap();
    insts[..insts.len() - 1].iter().map(|i| i.text(true)).collect()
}

/// The LDS `lds_bytes.rs` gives the program whose code has `fnv`.
fn lds_bytes(fnv: &str) -> u32 {
    let text = data("lds_bytes.rs");
    let line = text
        .lines()
        .map(|l| l.split("//").next().unwrap())
        .find(|l| l.contains(fnv))
        .unwrap_or_else(|| panic!("no LDS for fnv {fnv}"));
    let fields: Vec<&str> = line.split(',').map(|f| f.trim().trim_matches(['(', ')'])).collect();
    fields[2].parse().unwrap()
}

#[test]
fn the_cache_has_sixteen_entries_a_column() {
    // 71883e40620a567a: the fill's (x, y) and entry, the position's store and the
    // test of three passes, then the reads (the pixel's own entry, a column's, and
    // the five positions).
    assert_eq!(
        text(&rule_words(OPAQUE)),
        [
            "v_and_b32 v11, 15, v7",
            "v_lshrrev_b32 v12, 4, v7",
            "v_lshl_add_u32 v11, v11, 4, v12",
            "ds_write_b32 v19, v12 offset:3332",
            "v_cmpx_le_u32 exec, lit(0x00000080), v7",
            "v_lshl_add_u32 v6, v12, 4, v11",
            "v_add_lshl_u32 v39, s12, v12, 4",
            "ds_read_b32 v43, v43 offset:3332",
            "ds_read_b32 v43, v43 offset:3332",
            "ds_read_b32 v43, v43 offset:3332",
            "ds_read_b32 v43, v43 offset:3332",
            "ds_read_b32 v42, v42 offset:3332",
        ]
    );
    // The words they replace: the title's 8 entries a column, positions at 4, one pass.
    assert_eq!(
        text(&[
            0x3616_0E87, 0x2C18_0E83, 0xD746_000B, 0x0431_070B, 0xD834_0004, 0x0000_0C13,
            0x7DA8_0EFF, 0xFFFF_FFC0,
        ]),
        [
            "v_and_b32 v11, 7, v7",
            "v_lshrrev_b32 v12, 3, v7",
            "v_lshl_add_u32 v11, v11, 3, v12",
            "ds_write_b32 v19, v12 offset:4",
            "v_cmpx_gt_u32 exec, lit(0xffffffc0), v7",
        ]
    );
    // 34992f2b65a789a5: the same, with its nine `<< 3` of an x.
    assert_eq!(
        text(&rule_words(ALPHA)),
        [
            "v_and_b32 v14, 15, v6",
            "v_lshrrev_b32 v15, 4, v6",
            "v_lshl_add_u32 v14, v14, 4, v15",
            "ds_write_b32 v21, v15 offset:3332",
            "v_cmpx_le_u32 exec, lit(0x00000080), v6",
            "v_lshl_add_u32 v9, v7, 4, v8",
            "v_add_lshl_u32 v27, v27, v7, 4",
            "ds_read_b32 v30, v30 offset:3332",
            "v_lshl_add_u32 v30, v27, 4, v8",
            "ds_read_b32 v30, v30 offset:3332",
            "v_add_lshl_u32 v28, v28, v7, 4",
            "ds_read_b32 v30, v30 offset:3332",
            "v_lshlrev_b32 v26, 4, v23",
            "v_lshlrev_b32 v25, 4, v24",
            "v_lshlrev_b32 v31, 4, v31",
            "ds_read_b32 v27, v27 offset:3332",
            "v_lshlrev_b32 v31, 4, v31",
            "ds_read_b32 v27, v27 offset:3332",
        ]
    );
}

/// The three others: the same words but for the registers. (A pixel reads five rows of a column in the
/// opaque ones; the water's reads three, and the body of its loop is there twice.)
#[test]
fn the_other_resolves_have_the_same_cache() {
    for (fnv, [x, y, index, position], own, column, reads) in [
        (FIRST_OPAQUE_STATISTICS, ["v11", "v12", "v1", "v12"], "v1, v12, 4, v13", "v25, s7, v12", [30, 30, 30, 30, 32]),
        (FIRST_OPAQUE, ["v11", "v12", "v8", "v12"], "v8, v6, 4, v7", "v29, s7, v6", [33, 33, 33, 33, 32]),
    ] {
        let mut wanted = fill(x, y, index, position);
        wanted.extend([format!("v_lshl_add_u32 {own}"), format!("v_add_lshl_u32 {column}, 4")]);
        wanted.extend(reads.map(read));
        assert_eq!(text(&rule_words(fnv)), wanted, "{fnv}");
    }
    let mut wanted = fill("v12", "v13", "v9", "v13");
    wanted.push("v_lshl_add_u32 v6, v8, 4, v9".to_owned());
    for _ in 0..2 {
        wanted.push("v_add_lshl_u32 v29, s7, v8, 4".to_owned());
        wanted.extend([33, 33, 32].map(read));
    }
    assert_eq!(text(&rule_words(FIRST_WATER)), wanted);
}

/// The fill: the texel's (x, y) from the index, its entry, the position's store and the test of three passes.
fn fill(x: &str, y: &str, index: &str, position: &str) -> Vec<String> {
    vec![
        format!("v_and_b32 {x}, 15, {index}"),
        format!("v_lshrrev_b32 {y}, 4, {index}"),
        format!("v_lshl_add_u32 {x}, {x}, 4, {y}"),
        format!("ds_write_b32 v19, {position} offset:3332"),
        format!("v_cmpx_le_u32 exec, lit(0x00000080), {index}"),
    ]
}

fn read(register: u32) -> String {
    format!("ds_read_b32 v{register}, v{register} offset:3332")
}

/// On the full grid a group of 8 x 8 pixels reads the texels 0..=11 of its cache along each axis: with 16 entries a
/// column each is one of the 192 filled, at a place of its own; with the title's 8, some are not and some share one.
#[test]
fn every_texel_a_group_reads_has_an_entry_of_its_own() {
    let entries = |a_column: u32| -> std::collections::HashSet<u32> {
        (0..12 * 12).map(|i| (i % 12) * a_column + i / 12).collect()
    };
    let filled: std::collections::HashSet<u32> = (0..192u32).map(|i| (i & 15) * 16 + (i >> 4)).collect();
    assert_eq!(filled.len(), 192);
    assert_eq!(entries(16).len(), 144);
    assert!(entries(16).is_subset(&filled));
    assert!(entries(8).len() < 144 && entries(8).iter().any(|e| *e >= 64), "the defect");
}

/// The positions start behind the colours of entries 0..255 (three dwords each from
/// byte 260 or 256, which the rules leave where they are) and end inside the program's LDS.
#[test]
fn the_cache_fits_its_lds() {
    for (fnv, accesses) in [(OPAQUE, 6), (ALPHA, 6), (FIRST_OPAQUE_STATISTICS, 6), (FIRST_OPAQUE, 6), (FIRST_WATER, 7)] {
        let offsets: Vec<u32> = text(&rule_words(fnv))
            .iter()
            .filter(|t| t.starts_with("ds_"))
            .map(|t| t.rsplit("offset:").next().unwrap().parse().unwrap())
            .collect();
        let positions = offsets[0];
        assert_eq!(offsets.len(), accesses, "{fnv}: one store of a position, and its reads");
        assert!(offsets.iter().all(|&o| o == positions), "{fnv}: {offsets:?}");
        assert!(
            positions.is_multiple_of(4) && positions >= 260 + 12 * 256,
            "{fnv}: positions at {positions}"
        );
        assert!(positions + 4 * 256 <= lds_bytes(fnv), "{fnv}: {} bytes of LDS", lds_bytes(fnv));
    }
}
