//! The rules of `by_hash/code.rs` that have the normal maps of the bridges' concrete read through the twin of the
//! title's sampler (`leonida-gpu` `descriptor/host.rs`, `SAMPLER_TWINS`).
//!
//! Here, not in `src/`: `emit/by_hash.rs` is among `leonida_shader::sources`, and a test there would have every
//! translation made again.

use std::path::Path;

/// The title's sampler, how many places on its twin is, and a sampler's bytes in its heap.
const SAMPLER: u32 = 75;
const TWINS: u32 = 1024;
const BYTES: u32 = 16;

/// (from, to, words) of each stretch of the program.
fn stretches() -> Vec<(u32, u32, Vec<u32>)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit/by_hash/code.rs");
    let text = std::fs::read_to_string(path).unwrap();
    let number = |s: &str| {
        let s = s.trim().replace('_', "");
        s.strip_prefix("0x").map_or_else(|| s.parse(), |h| u32::from_str_radix(h, 16)).unwrap()
    };
    let field = |rule: &str, name: &str| number(rule.split(&format!("{name}: ")).nth(1).unwrap().split(',').next().unwrap());
    text.split("Code {")
        .filter(|rule| rule.contains("fnv: 0x3941_67a7_0942_6e5b,"))
        .map(|rule| {
            let words = rule.split("words: &[").nth(1).unwrap().split(']').next().unwrap();
            (field(rule, "from"), field(rule, "to"), words.split(',').filter(|w| !w.trim().is_empty()).map(number).collect())
        })
        .collect()
}

#[test]
fn the_four_reads_take_the_twin_and_nothing_else_changes() {
    let stretches = stretches();
    let twin = 0xFA00_0000 | (SAMPLER + TWINS) * BYTES;
    // The three that load the sampler for themselves: its place, one word.
    for (at, from) in [0x48e4, 0x4f30, 0x5580].into_iter().enumerate() {
        assert_eq!(stretches[at], (from, from + 4, vec![twin]));
    }
    let [load, after] = &stretches[3..] else { panic!("{stretches:x?}") };
    let text = |words: &[u32]| -> Vec<String> {
        let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        bytes.extend(0xBF81_0000u32.to_le_bytes());
        let insts = leonida_shader::gfx10::decode(&bytes).unwrap();
        insts[..insts.len() - 1].iter().map(|i| i.text(false)).collect()
    };
    // The fourth loads it on the spot, into the registers the read takes it from; every stretch is as long as before.
    assert_eq!(text(&load.2), ["s_load_dwordx4 s[28:31], s[16:17], 0x0044b0"]);
    assert_eq!(text(&after.2).len(), 3);
    for (from, to, words) in &stretches {
        assert_eq!(to - from, 4 * words.len() as u32);
    }
}
