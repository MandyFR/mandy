//! What translations kept on disk are told apart by (`leonida_native_shader::revision`).

use leonida_native_shader::revision;

#[test]
fn the_named_programs_read_back() {
    assert!(revision::parse(include_str!("../kept/programs.txt")).is_some());
}

/// A table left out would change translations under a mark that says nothing did.
#[test]
fn every_table_of_rules_counts() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit");
    let tables = std::fs::read_dir(src.join("by_hash")).unwrap().map(|e| e.unwrap().path());
    for path in tables.chain([src.join("sites/table.rs")]) {
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(revision::RULES.contains(&text.as_str()), "{}: not in revision::RULES", path.display());
    }
}
