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

/// A source as the key takes it where no AMD form is on (`emit::amd::key_sources`): without its
/// `amd-only` parts, its `amd-key` lines as the lines they name. One from before the AMD forms
/// has neither, and stays as it is. Written again here: the base's own rule cannot be called,
/// and a change to this tree's would change AMD hosts' key.
fn plain(source: &str) -> String {
    let source = &without_options(source);
    let mut inside = false;
    let mut text = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        let code = line.trim_start_matches(' ');
        match line.trim() {
            "// amd-only: begin" => {
                assert!(!inside, "an AMD part opened inside another");
                inside = true;
            }
            "// amd-only: end" => {
                assert!(inside, "an AMD part closed that was not open");
                inside = false;
            }
            _ if inside => {}
            _ => match code.strip_prefix("// amd-key: ") {
                Some(named) => {
                    text.push_str(&line[..line.len() - code.len()]);
                    text.push_str(named);
                }
                None => text.push_str(line),
            },
        }
    }
    assert!(!inside, "an AMD part left open");
    text
}

/// A source as every host's key takes it (`emit::amd::key_sources`): without its `option-only` parts.
fn without_options(source: &str) -> String {
    let mut inside = false;
    let mut text = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        match line.trim() {
            "// option-only: begin" => inside = true,
            "// option-only: end" => inside = false,
            _ if inside => {}
            _ => text.push_str(line),
        }
    }
    text
}

/// The files `sources()` lists in a [`plain`] `lib.rs`, in its order.
fn listed(lib_rs: &str) -> Vec<String> {
    let start = lib_rs.find("pub fn sources() -> &'static [&'static str] {").expect("sources() in lib.rs");
    let body = &lib_rs[start..];
    let body = &body[..body.find("\n}\n").expect("the end of sources()")];
    body.lines()
        .filter_map(|line| line.trim().strip_prefix("include_str!(\"")?.strip_suffix("\"),").map(str::to_owned))
        .collect()
}

/// [`plain`] and [`listed`] make of this tree's files what the key is hashed from: a change of
/// their form is seen here, not at the next check against a base.
#[test]
fn the_sources_read_from_the_files_are_those_the_key_takes() {
    if leonida_shader::emit::host_amd() || leonida_shader::emit::amd::forms().iter().any(|f| f.on()) {
        println!("SKIP: an AMD form is on where the tests run");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../leonida-shader/src");
    let read = |file: &str| plain(&std::fs::read_to_string(root.join(file)).expect(file));
    let files = listed(&read("lib.rs").replace("\r\n", "\n"));
    assert_eq!(files.len(), leonida_shader::sources().len(), "{files:?}");
    for (file, source) in files.iter().zip(leonida_shader::sources()) {
        assert!(read(file) == *source, "{file}");
    }
}

/// What an AMD host's key takes of the sources, every one whole but its options' parts, is what it took at the base:
/// an option of the player's costs no card its translations.
#[test]
fn an_amd_host_keeps_the_sources_of_the_base_too() {
    let Ok(base) = std::env::var("LEONIDA_KEY_BASE") else {
        println!("SKIP: LEONIDA_KEY_BASE (a git ref) unset");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lib = at_base(&root, &base, "crates/leonida-shader/src/lib.rs").replace("pub fn all_sources()", "pub fn sources()");
    let start = lib.rfind("pub fn sources() -> &'static [&'static str] {\n").expect("all_sources() in lib.rs");
    let paths = listed(&lib[start..]);
    assert_eq!(paths.len(), leonida_shader::all_sources().len());
    for (path, now) in paths.iter().zip(leonida_shader::all_sources()) {
        let then = at_base(&root, &base, &format!("crates/leonida-shader/src/{path}"));
        assert!(without_options(&then) == without_options(now), "{path}: not the text it had at {base}");
    }
}

/// The programs that trace take the text of what makes a console walk a ray query into their own keys, on every card (`emit::rules_for`): it is
/// the one it was at the base, so none of them is translated again but where a form says so for a card of its own (`emit::amd::keyed`).
#[test]
fn the_programs_that_trace_keep_their_part_of_the_base() {
    let Ok(base) = std::env::var("LEONIDA_KEY_BASE") else {
        println!("SKIP: LEONIDA_KEY_BASE (a git ref) unset");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let within = "crates/leonida-shader/src/emit";
    let table = std::fs::read_dir(root.join(within).join("sites/table")).expect("the table of sites").flatten();
    let table: Vec<String> = table.map(|file| format!("sites/table/{}", file.file_name().to_string_lossy())).collect();
    assert_eq!(table.len(), 64);
    for file in table.iter().map(String::as_str).chain(["rayquery.rs", "sites/derive.rs", "sites/table.rs"]) {
        let path = format!("{within}/{file}");
        let now = std::fs::read_to_string(root.join(&path)).expect(&path).replace("\r\n", "\n");
        assert!(at_base(&root, &base, &path).replace("\r\n", "\n") == now, "{path}: not the text it had at {base}");
    }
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
    let paths = listed(&plain(&at_base(&root, &base, "crates/leonida-shader/src/lib.rs")));
    let mut then: Vec<String> =
        paths.iter().map(|p| plain(&at_base(&root, &base, &format!("crates/leonida-shader/src/{p}")))).collect();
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
