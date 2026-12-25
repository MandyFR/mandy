//! The lighting tiles' lists: the title's programs that make and read them (`by_hash::CODE`) and
//! the replacements of 18 of them (`shaders/replace`) share one word a tile, so they change its layout
//! together. Each changed line of the replacements is given whole: one put back alone would read
//! other tiles, on every screen.

use std::collections::BTreeSet;
use std::path::Path;

/// (program, the line for the title's word, the line for ours)
#[rustfmt::skip]
const LINES: &[(&str, &str, &str)] = &[
    ("1250dc0656b3c091", "_236 = (_225 >> 16u) & 65535u;", "_236 = ((_225 >> 16u) & 65535u) | 1u;"),
    ("1250dc0656b3c091", "_237 = ((_225 >> 8u) & 255u) << 4u;", "_237 = ((_225 >> 9u) & 255u) << 4u;"),
    ("1250dc0656b3c091", "_238 = (_225 & 255u) << 4u;", "_238 = (_225 & 511u) << 4u;"),
    ("17829ac71aab4e8d", "uint _240 = ((_234 & 255u) << 4u) | (12u & (((_91 & 1u) | (6u & _111)) << 2u));", "uint _240 = ((_234 & 511u) << 4u) | (12u & (((_91 & 1u) | (6u & _111)) << 2u));"),
    ("17829ac71aab4e8d", "uint _242 = (((_234 >> 8u) & 255u) << 4u) | (12u & (_91 << 1u));", "uint _242 = (((_234 >> 9u) & 255u) << 4u) | (12u & (_91 << 1u));"),
    ("17829ac71aab4e8d", "uint _334 = _234 >> 16u;", "uint _334 = (_234 >> 16u) | 1u;"),
    ("191ecaed66eea3b1", "tile_x = (tile & 0xffu) << 4u;", "tile_x = (tile & 0x1ffu) << 4u;"),
    ("191ecaed66eea3b1", "tile_y = ((tile >> 8u) & 0xffu) << 4u;", "tile_y = ((tile >> 9u) & 0xffu) << 4u;"),
    ("191ecaed66eea3b1", "tile_flags = tile >> 16u;", "tile_flags = (tile >> 16u) | 1u;"),
    ("221925bf9ed4e06e", "_234 = (_223 >> 16u) & 65535u;", "_234 = ((_223 >> 16u) & 65535u) | 1u;"),
    ("221925bf9ed4e06e", "_235 = ((_223 >> 8u) & 255u) << 4u;", "_235 = ((_223 >> 9u) & 255u) << 4u;"),
    ("221925bf9ed4e06e", "_236 = (_223 & 255u) << 4u;", "_236 = (_223 & 511u) << 4u;"),
    ("22f3f0f74693bff9", "_238 = (_227 >> 16u) & 65535u;", "_238 = ((_227 >> 16u) & 65535u) | 1u;"),
    ("22f3f0f74693bff9", "_239 = (_227 & 255u) << 4u;", "_239 = (_227 & 511u) << 4u;"),
    ("22f3f0f74693bff9", "_240 = ((_227 >> 8u) & 255u) << 4u;", "_240 = ((_227 >> 9u) & 255u) << 4u;"),
    ("534b3645dd344ab2", "_231 = (_220 >> 16u) & 65535u;", "_231 = ((_220 >> 16u) & 65535u) | 1u;"),
    ("534b3645dd344ab2", "_232 = ((_220 >> 8u) & 255u) << 4u;", "_232 = ((_220 >> 9u) & 255u) << 4u;"),
    ("534b3645dd344ab2", "_233 = (_220 & 255u) << 4u;", "_233 = (_220 & 511u) << 4u;"),
    ("693d1d787d4a22eb", "_243 = (_232 >> 16u) & 65535u;", "_243 = ((_232 >> 16u) & 65535u) | 1u;"),
    ("693d1d787d4a22eb", "_244 = (_232 & 255u) << 4u;", "_244 = (_232 & 511u) << 4u;"),
    ("693d1d787d4a22eb", "_245 = ((_232 >> 8u) & 255u) << 4u;", "_245 = ((_232 >> 9u) & 255u) << 4u;"),
    ("7ec122fc9eedf367", "_238 = (_227 >> 16u) & 65535u;", "_238 = ((_227 >> 16u) & 65535u) | 1u;"),
    ("7ec122fc9eedf367", "_239 = ((_227 >> 8u) & 255u) << 4u;", "_239 = ((_227 >> 9u) & 255u) << 4u;"),
    ("7ec122fc9eedf367", "_240 = (_227 & 255u) << 4u;", "_240 = (_227 & 511u) << 4u;"),
    ("813783478ebb80e6", "_231 = (_220 >> 16u) & 65535u;", "_231 = ((_220 >> 16u) & 65535u) | 1u;"),
    ("813783478ebb80e6", "_232 = ((_220 >> 8u) & 255u) << 4u;", "_232 = ((_220 >> 9u) & 255u) << 4u;"),
    ("813783478ebb80e6", "_233 = (_220 & 255u) << 4u;", "_233 = (_220 & 511u) << 4u;"),
    ("a41f0b553a07e79d", "_240 = (_229 >> 16u) & 65535u;", "_240 = ((_229 >> 16u) & 65535u) | 1u;"),
    ("a41f0b553a07e79d", "_241 = ((_229 >> 8u) & 255u) << 4u;", "_241 = ((_229 >> 9u) & 255u) << 4u;"),
    ("a41f0b553a07e79d", "_242 = (_229 & 255u) << 4u;", "_242 = (_229 & 511u) << 4u;"),
    ("afeea48bbb9913ad", "uint _242 = ((_236 & 255u) << 4u) | (12u & (((_91 & 1u) | (6u & _111)) << 2u));", "uint _242 = ((_236 & 511u) << 4u) | (12u & (((_91 & 1u) | (6u & _111)) << 2u));"),
    ("afeea48bbb9913ad", "uint _244 = (((_236 >> 8u) & 255u) << 4u) | (12u & (_91 << 1u));", "uint _244 = (((_236 >> 9u) & 255u) << 4u) | (12u & (_91 << 1u));"),
    ("afeea48bbb9913ad", "uint _338 = _236 >> 16u;", "uint _338 = (_236 >> 16u) | 1u;"),
    ("b8f3f7979d6bbc50", "uint value = (y << 8u) | x | (word << 16u);", "uint value = x | (y << 9u) | ((word << 16u) & 0xfffe0000u);"),
    ("fb515ca95d694c18", "_236 = (_225 >> 16u) & 65535u;", "_236 = ((_225 >> 16u) & 65535u) | 1u;"),
    ("fb515ca95d694c18", "_237 = ((_225 >> 8u) & 255u) << 4u;", "_237 = ((_225 >> 9u) & 255u) << 4u;"),
    ("fb515ca95d694c18", "_238 = (_225 & 255u) << 4u;", "_238 = (_225 & 511u) << 4u;"),
    ("ffd9788ba9fec033", "_245 = (_234 >> 16u) & 65535u;", "_245 = ((_234 >> 16u) & 65535u) | 1u;"),
    ("ffd9788ba9fec033", "_246 = ((_234 >> 8u) & 255u) << 4u;", "_246 = ((_234 >> 9u) & 255u) << 4u;"),
    ("ffd9788ba9fec033", "_247 = (_234 & 255u) << 4u;", "_247 = (_234 & 511u) << 4u;"),
    ("a1b20bc47e3c9597", "uint _237 = (packedTile & 255u) << 4u;", "uint _237 = (packedTile & 511u) << 4u;"),
    ("a1b20bc47e3c9597", "uint _238 = ((packedTile >> 8u) & 255u) << 4u;", "uint _238 = ((packedTile >> 9u) & 255u) << 4u;"),
    ("a1b20bc47e3c9597", "uint _239 = packedTile >> 16u;", "uint _239 = (packedTile >> 16u) | 1u;"),
    ("e8c962358d862e3f", "uint _239 = (packedTile & 255u) << 4u;", "uint _239 = (packedTile & 511u) << 4u;"),
    ("e8c962358d862e3f", "uint _240 = ((packedTile >> 8u) & 255u) << 4u;", "uint _240 = ((packedTile >> 9u) & 255u) << 4u;"),
    ("e8c962358d862e3f", "uint _241 = packedTile >> 16u;", "uint _241 = (packedTile >> 16u) | 1u;"),
    ("be6ce5d849d51127", "s8 = ubfe(s7, 0x00080000u & 31u, (0x00080000u >> 16u) & 0x7fu);", "s8 = ubfe(s7, 0x00090000u & 31u, (0x00090000u >> 16u) & 0x7fu);"),
    ("be6ce5d849d51127", "s10 = ubfe(s7, 0x00080008u & 31u, (0x00080008u >> 16u) & 0x7fu);", "s10 = ubfe(s7, 0x00080009u & 31u, (0x00080009u >> 16u) & 0x7fu);"),
    ("be6ce5d849d51127", "s9 = ubfe(s7, 0x00100010u & 31u, (0x00100010u >> 16u) & 0x7fu);", "s9 = (s7 >> 16u) | 1u;"),
    ("922e1d0ee1e19a85", "s8 = ubfe(s7, 0x00080000u & 31u, (0x00080000u >> 16u) & 0x7fu);", "s8 = ubfe(s7, 0x00090000u & 31u, (0x00090000u >> 16u) & 0x7fu);"),
    ("922e1d0ee1e19a85", "s10 = ubfe(s7, 0x00080008u & 31u, (0x00080008u >> 16u) & 0x7fu);", "s10 = ubfe(s7, 0x00080009u & 31u, (0x00080009u >> 16u) & 0x7fu);"),
    ("922e1d0ee1e19a85", "s9 = ubfe(s7, 0x00100010u & 31u, (0x00100010u >> 16u) & 0x7fu);", "s9 = (s7 >> 16u) | 1u;"),
];

/// The one that makes a list: one line; a reader has three (column, row, flags).
const WRITER: &str = "b8f3f7979d6bbc50";

fn lines(program: &str) -> Vec<String> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../shaders/replace")
        .join(format!("{program}.compute.hlsl"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{program}: {e}"));
    text.lines().map(|line| line.trim().to_owned()).collect()
}

#[test]
fn every_replacement_reads_and_writes_the_wide_word_and_none_the_titles() {
    let programs: BTreeSet<&str> = LINES.iter().map(|line| line.0).collect();
    assert_eq!(programs.len(), 18);
    for program in programs {
        let text = lines(program);
        let changed: Vec<_> = LINES.iter().filter(|line| line.0 == program).collect();
        assert_eq!(
            changed.len(),
            if program == WRITER { 1 } else { 3 },
            "{program}"
        );
        for (_, was, is) in changed {
            assert!(
                !text.iter().any(|line| line == was),
                "{program} still has {was}"
            );
            assert_eq!(
                text.iter().filter(|line| line == is).count(),
                1,
                "{program}: {is}"
            );
        }
    }
}

/// Every source of a replacement, the raw versions of three of the sun's readers and the files they share included:
/// none takes a tile's corner out of a word as the title does (its row from bit 8, times 16). One written since, for
/// another of the 34 programs, would.
#[test]
fn no_source_reads_a_tile_as_the_title_does() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    let sources = |dir: &Path| {
        let files = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
        files.filter(|f| f.extension().is_some_and(|e| e == "hlsl" || e == "hlsli")).collect::<Vec<_>>()
    };
    let (mut looked, mut wide) = (0, 0);
    for file in sources(&folder).into_iter().chain(sources(&folder.join("raw"))) {
        let text = std::fs::read_to_string(&file).unwrap();
        looked += 1;
        for line in text.lines() {
            // (Whatever the spaces, the suffixes of the numbers and how 255 is written.)
            let plain: String = line.chars().filter(|c| !c.is_whitespace() && *c != 'u').collect();
            let row = |shift| ["255", "0xff"].iter().any(|mask| plain.contains(&format!(">>{shift})&{mask})<<4")));
            assert!(!row(8) && !plain.contains("bfe(s7,0x00080008"), "{}: {}", file.display(), line.trim());
            wide += usize::from(row(9));
        }
    }
    // The 15 readers that say it so, and the raw sun traces' one line.
    assert!(looked > 100 && wide >= 16, "{looked} sources, {wide} rows of nine bits on");
}

/// The word as the title makes and reads it, and as the layer does.
fn old_word(x: u32, y: u32, flags: u32) -> u32 {
    (y << 8) | x | (flags << 16)
}
fn old_fields(word: u32) -> [u32; 3] {
    [word & 0xFF, (word >> 8) & 0xFF, word >> 16]
}
fn word(x: u32, y: u32, flags: u32) -> u32 {
    x | (y << 9) | ((flags << 16) & 0xFFFE_0000)
}
fn fields(word: u32) -> [u32; 3] {
    [word & 0x1FF, (word >> 9) & 0xFF, (word >> 16) | 1]
}

#[test]
fn the_wide_word_reads_as_the_titles_below_256_and_whole_up_to_511() {
    // Flags of listed tiles: bit 0 is set.
    let flags = [
        0x0001, 0x0003, 0x0011, 0x0101, 0x2005, 0x4001, 0x8001, 0xAAAB, 0x7FFF, 0xFFFF,
    ];
    for y in 0..256 {
        for x in 0..512 {
            for f in flags {
                assert_eq!(fields(word(x, y, f)), [x, y, f]);
                if x < 256 {
                    assert_eq!(old_fields(old_word(x, y, f)), [x, y, f]);
                }
            }
        }
    }
    // What was wrong: column 263 came back as column 7 of the next row.
    assert_eq!(old_fields(old_word(256 + 7, 4, 1)), [7, 5, 1]);
}

/// The entries' keys and lengths. (That the 34 are all the programs that make or read a list was looked for by the
/// form of the code in every program of the title.)
#[test]
fn the_rules_are_in_the_table_for_every_program() {
    let table = include_str!("../src/emit/by_hash/code.rs");
    let ours = table
        .split("// The lighting tiles' lists")
        .nth(1)
        .and_then(|after| after.split("// (The lighting tiles' lists end here.)").next())
        .expect("the entries");
    let entries: Vec<&str> = ours.split("    Code { len: ").skip(1).collect();
    assert_eq!(entries.len(), 36, "two programs have two stretches");
    let key = |entry: &str| entry.split(", every_host").next().map(str::to_owned);
    assert_eq!(
        entries
            .iter()
            .map(|e| key(e))
            .collect::<BTreeSet<_>>()
            .len(),
        34
    );
    assert_eq!(
        entries
            .iter()
            .filter(|e| e.contains("// makes the list"))
            .count(),
        2
    );
    for entry in entries {
        // As many words as the stretch holds: nothing of it is left to `s_nop`.
        let number = |name: &str| {
            let at = entry.split(name).nth(1).expect(name);
            usize::from_str_radix(at.trim_start_matches("0x").split(',').next().unwrap(), 16)
                .unwrap()
        };
        let words = entry
            .split("&[")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .split(", ")
            .count();
        assert_eq!(number("to: ") - number("from: "), words * 4, "{entry}");
    }
}
