//! The translation cache's key on a host where no AMD form is on (`leonida_shader::emit::amd`)
//! is the key of an earlier build: the sources `shader_cache::build` hashes are those of the
//! git ref `LEONIDA_KEY_BASE` names (a release tag, `origin/main`), byte for byte, hashed as
//! `build` hashes them (each source's length and bytes, `leonida_shader::sources` then
//! `shader_cache.rs`). The rest of the key (the loop limit, the view heap's slots, the host's
//! waves, float and vendor, the translator's switches, the clean-up passes) is the same code
//! reading the same host; this test checks the part the AMD forms touch.
//!
//! Prints SKIP without `LEONIDA_KEY_BASE` (a translator change after that ref changes the key,
//! as it should), or with an AMD form switched on where it runs.

use std::path::Path;
use std::process::Command;

/// The file `path` (from the workspace's root) at the git ref `base`.
fn at_base(root: &Path, base: &str, path: &str) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{base}:{path}")])
        .output()
        .expect("git");
    assert!(out.status.success(), "git show {base}:{path}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).expect("utf-8 source")
}

/// The files `sources()` lists in a `lib.rs`, in its order.
fn listed(lib_rs: &str) -> Vec<String> {
    let start = lib_rs.find("pub fn sources() -> &'static [&'static str] {").expect("sources() in lib.rs");
    let body = &lib_rs[start..];
    let body = &body[..body.find("\n}\n").expect("the end of sources()")];
    body.lines()
        .filter_map(|line| line.trim().strip_prefix("include_str!(\"")?.strip_suffix("\"),").map(str::to_owned))
        .collect()
}

/// The sources' part of `shader_cache::build`'s hash.
fn key<'a>(sources: impl Iterator<Item = &'a str>) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    for source in sources {
        hash.update(&(source.len() as u64).to_le_bytes());
        hash.update(source.as_bytes());
    }
    *hash.finalize().as_bytes()
}

#[test]
fn a_host_without_amd_forms_keeps_the_translation_key_of_the_base() {
    let Ok(base) = std::env::var("LEONIDA_KEY_BASE") else {
        println!("SKIP: LEONIDA_KEY_BASE (a git ref) unset");
        return;
    };
    if leonida_shader::emit::host_amd() || leonida_shader::emit::amd::forms().iter().any(|f| f.on()) {
        println!("SKIP: an AMD form is on where the tests run");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cache_rs = "crates/leonida-gpu/src/shader_cache.rs";
    let paths = listed(&at_base(&root, &base, "crates/leonida-shader/src/lib.rs"));
    let mut then: Vec<String> =
        paths.iter().map(|p| at_base(&root, &base, &format!("crates/leonida-shader/src/{p}"))).collect();
    then.push(at_base(&root, &base, cache_rs));
    let now_cache = std::fs::read_to_string(root.join(cache_rs)).unwrap();
    let mut now: Vec<&str> = leonida_shader::sources().to_vec();
    now.push(&now_cache);

    assert_eq!(now.len(), then.len(), "as many sources as at {base}");
    for ((path, then), now) in paths.iter().map(String::as_str).chain(["shader_cache.rs"]).zip(&then).zip(&now) {
        assert!(then == now, "{path}: not the text it had at {base}");
    }
    let (then_key, now_key) = (key(then.iter().map(String::as_str)), key(now.iter().copied()));
    println!(
        "key of the sources at {base}: {}\nkey of the sources now, no AMD form: {}",
        blake3::Hash::from(then_key).to_hex(),
        blake3::Hash::from(now_key).to_hex()
    );
    assert_eq!(then_key, now_key);
}
