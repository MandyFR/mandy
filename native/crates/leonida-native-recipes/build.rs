//! The tests read the engine's own files that make its pipelines out of the list, and one of them wants the list of those met elsewhere: there are none here.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo names it"));
    std::fs::write(out.join("elsewhere.bin"), []).expect("an empty file");
}
