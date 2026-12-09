#![cfg(feature = "vodka")]
//! The rules by hash's data entries (`src/emit/by_hash/*.rs`): each is data only, included from a
//! table in `src/emit/by_hash.rs`, and every one exactly once.
//!
//! The earlier port's `tests/sources.rs` is not ported as it stands: it checks that port's
//! `sources()`, the list its translator fingerprints. This crate has no such list;
//! `leonida-gpu/build.rs` lists every file under `src/` itself, so an entry edited here changes
//! the translator's fingerprint too (which that test's `DATA_ENTRIES` rule avoided). What is
//! worth checking without that list is that no data entry is forgotten or included twice.

use std::collections::HashMap;
use std::path::Path;

/// First line of a data-entries file.
const DATA_ENTRIES: &str = "// The entries of ";

/// The `by_hash/<name>` files `include!`d by `src/emit/by_hash.rs`, with how many times each.
fn included(text: &str) -> HashMap<String, usize> {
    const AT: &str = "include!(\"by_hash/";
    let mut seen = HashMap::new();
    for line in text.lines() {
        let Some(at) = line.find(AT) else { continue };
        let rest = &line[at + AT.len()..];
        let Some(end) = rest.find("\")") else { continue };
        *seen.entry(rest[..end].to_owned()).or_insert(0) += 1;
    }
    seen
}

#[test]
fn every_data_file_is_included_once() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit");
    let text = std::fs::read_to_string(src.join("by_hash.rs")).unwrap();
    let seen = included(&text);
    assert!(!seen.is_empty(), "no data entry is included");
    for (name, count) in &seen {
        assert_eq!(*count, 1, "by_hash/{name} is included {count} times");
        let path = src.join("by_hash").join(name);
        assert!(path.is_file(), "by_hash/{name} is included but missing");
        let data = std::fs::read_to_string(&path).unwrap();
        assert!(
            data.starts_with(DATA_ENTRIES),
            "by_hash/{name} does not say it is a data entry"
        );
    }
    let mut files: Vec<String> = std::fs::read_dir(src.join("by_hash"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".rs"))
        .collect();
    files.sort();
    let mut listed: Vec<String> = seen.keys().cloned().collect();
    listed.sort();
    assert_eq!(listed, files, "by_hash/ holds a file no table includes");
}

#[test]
fn a_program_without_a_rule_has_no_rules() {
    // Not a container: no `DXIL` part, no program.
    assert_eq!(leonida_shader::emit::rules_for(b"not a DXBC container"), [0; 32]);
    let empty = leonida_shader::dxbc::build(&[]);
    assert_eq!(leonida_shader::emit::rules_for(&empty), [0; 32]);
}

#[test]
fn a_code_key_is_the_fnv1a_of_its_bytes() {
    // FNV-1a 64-bit's offset basis, which the table's `fnv` values are in.
    assert_eq!(leonida_shader::emit::code_key(b""), 0xcbf2_9ce4_8422_2325);
    // One byte: the basis xor b, times the prime.
    assert_eq!(
        leonida_shader::emit::code_key(b"\x61"),
        (0xcbf2_9ce4_8422_2325 ^ 0x61u64).wrapping_mul(0x0000_0100_0000_01b3)
    );
}
