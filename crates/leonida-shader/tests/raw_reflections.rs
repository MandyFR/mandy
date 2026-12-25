//! The reflections' second translation and the places counted whole (`emit::raw_reflections`) over
//! the user's own carved shaders (`<work>/shaders/dxbc`, named by `LEONIDA_CORPUS_DIR`), which never
//! enter the repository: ignored by default. Run with
//! `cargo test -p leonida-shader --features host --test raw_reflections -- --ignored --nocapture`: with
//! the feature, the card's driver makes a pipeline of each, the second ones under the root signature of
//! the first.
//!
//! One test, in its order: the places are counted whole from there on, for the whole process.

use std::collections::HashMap;

use leonida_shader::emit::{self, HostShader, raw_reflections, rules_for, translate, validator::Validator, vignette};

/// Parts of the names the carved shaders of the two lists have.
const NAMES: [&str; 5] = ["RayPrePass", "RayBudgeting", "GenerateMaterialMasks", "sr_tracing_", "indirect_diffuse_lighting_"];

/// The containers of the programs of `wanted`, by hash.
fn containers(dir: &std::path::Path, wanted: &[u64]) -> HashMap<u64, Vec<u8>> {
    let mut found = HashMap::new();
    for path in std::fs::read_dir(dir).expect("the corpus folder").flatten().map(|e| e.path()) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !name.ends_with(".dxbc") || !NAMES.iter().any(|n| name.contains(n)) {
            continue;
        }
        let bytes = std::fs::read(&path).expect("a carved shader");
        let hash = u64::from_be_bytes(blake3::hash(&bytes).as_bytes()[..8].try_into().unwrap());
        if wanted.contains(&hash) {
            found.insert(hash, bytes);
        }
    }
    found
}

/// All of a translation but its code: what the host binds for it.
fn bound(shader: &HostShader) -> HostShader {
    HostShader { dxil: Vec::new(), ..shader.clone() }
}

fn valid(validator: &mut Option<Validator>, shader: &HostShader, what: &str) {
    if let Some(v) = validator {
        v.validate(&mut shader.dxil.clone()).unwrap_or_else(|e| panic!("{what}: {e}"));
    }
}

/// Has the card's driver make `other` under the root signature of `first`.
#[cfg(feature = "host")]
fn made(first: &HostShader, other: &HostShader, what: &str) {
    use leonida_shader::emit::host::Host;
    static HOST: std::sync::OnceLock<Option<Host>> = std::sync::OnceLock::new();
    let host = HOST.get_or_init(|| Host::new().map_err(|e| println!("no card: {e}")).ok());
    let Some(host) = host else { return };
    let (root, _) = host.compute_pipeline(first).unwrap_or_else(|e| panic!("{what}, the title's own: {e}"));
    host.compute_pipeline_with(&root, &other.dxil).unwrap_or_else(|e| panic!("{what}: {e}"));
    println!("{what}: a pipeline of the card's");
}

#[cfg(not(feature = "host"))]
fn made(_: &HostShader, _: &HostShader, _: &str) {}

#[test]
#[ignore = "reads the user's carved shaders (LEONIDA_CORPUS_DIR)"]
fn the_second_translation_binds_as_the_first_and_the_places_are_counted_whole() {
    let Some(dir) = std::env::var_os("LEONIDA_CORPUS_DIR") else {
        eprintln!("SKIP: LEONIDA_CORPUS_DIR is not set");
        return;
    };
    // As on a GeForce card.
    emit::set_host_nvidia(true);
    emit::set_host_max_wave(32);
    emit::passes::set_host_native_16bit(true);
    emit::sites::set_host_rt(true, true);
    let programs: Vec<u64> = raw_reflections::PROGRAMS.into_iter().chain(raw_reflections::COUNTING).collect();
    let corpus = containers(dir.as_ref(), &programs);
    let missing: Vec<_> = programs.iter().filter(|h| !corpus.contains_key(h)).map(|h| format!("{h:016x}")).collect();
    assert!(missing.is_empty(), "not in the corpus: {missing:?}");
    let mut validator = Validator::load(Validator::default_path().as_deref()).ok();
    println!("validator: {}", validator.is_some());
    let key = |bytes: &[u8]| vignette::keyed(bytes, rules_for(bytes));

    let first: HashMap<u64, (HostShader, [u8; 32])> = corpus
        .iter()
        .filter_map(|(&hash, bytes)| match translate(bytes) {
            Ok(shader) => Some((hash, (shader, key(bytes)))),
            Err(e) => {
                println!("{hash:016x}: does not translate: {e}");
                None
            }
        })
        .collect();
    for hash in raw_reflections::PROGRAMS {
        let bytes = &corpus[&hash];
        let (stock, stock_key) = &first[&hash];
        let raw = raw_reflections::raw(|| translate(bytes)).unwrap_or_else(|e| panic!("{hash:016x}: {e}"));
        assert_ne!(raw.dxil, stock.dxil, "{hash:016x}: nothing changed");
        assert_eq!(bound(&raw), bound(stock), "{hash:016x}: bound otherwise");
        valid(&mut validator, &raw, &format!("{hash:016x} its second way"));
        made(stock, &raw, &format!("{hash:016x} its second way"));
        assert_ne!(raw_reflections::raw(|| key(bytes)), *stock_key, "{hash:016x}: the first one's key");
        assert_eq!(key(bytes), *stock_key);
        println!("{hash:016x}: {} bytes, {} its second way", stock.dxil.len(), raw.dxil.len());
    }
    for (hash, (shader, _)) in first.iter().filter(|(h, _)| !raw_reflections::PROGRAMS.contains(h)) {
        let raw = raw_reflections::raw(|| translate(&corpus[hash])).expect("as before");
        assert_eq!(raw.dxil, shader.dxil, "{hash:016x} has no second way");
    }

    raw_reflections::count_places_whole();
    for hash in raw_reflections::COUNTING {
        let bytes = &corpus[&hash];
        let Some((stock, stock_key)) = first.get(&hash) else { continue };
        let whole = translate(bytes).unwrap_or_else(|e| panic!("{hash:016x}: {e}"));
        assert_ne!(whole.dxil, stock.dxil, "{hash:016x}: no place found");
        assert_eq!(bound(&whole), bound(stock), "{hash:016x}: bound otherwise");
        assert_ne!(key(bytes), *stock_key, "{hash:016x}: the first one's key");
        valid(&mut validator, &whole, &format!("{hash:016x} counting whole"));
        made(stock, &whole, &format!("{hash:016x} counting whole"));
        println!("{hash:016x}: counts whole");
    }
    let other = raw_reflections::PROGRAMS.into_iter().filter(|h| !raw_reflections::COUNTING.contains(h));
    for hash in other {
        assert_eq!(translate(&corpus[&hash]).expect("as before").dxil, first[&hash].0.dxil, "{hash:016x}");
    }
}
