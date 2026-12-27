//! The programs a fix of the picture names, over the user's own carved shaders (`<work>/shaders/dxbc`, named by
//! `LEONIDA_CORPUS_DIR`), which never enter the repository: ignored by default. Run with
//! `cargo test -p leonida-shader --features host --test picture_fixes -- --ignored --nocapture`: with the feature, the
//! card's driver makes a pipeline of each.

use leonida_shader::emit::{HostShader, rules_for, set_host_max_wave, set_host_nvidia, translate, validator::Validator};

/// The variable of a fix (none: it has no way back), a part of its program's name, the program.
const FIXES: &[(&str, &str, u64)] = &[
    ("LEONIDA_ALL_TILE_LIGHTS", "TileClassificationNormalCones", 0x2620_6188_6907_2a85),
    ("", "ScreenProbes_TemporalResolve_ReflectiveCaustics", 0x34fb_51b8_a031_2e82),
];

/// Its translation and its key, as a digest, in this process.
fn made(part: &str, program: u64) -> (HostShader, [u8; 32], [u8; 32]) {
    set_host_nvidia(true);
    set_host_max_wave(32);
    let dir = std::env::var_os("LEONIDA_CORPUS_DIR").expect("asked for by the caller");
    let bytes = std::fs::read_dir(dir)
        .expect("the corpus folder")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(part))
        .map(|e| std::fs::read(e.path()).expect("a carved shader"))
        .find(|bytes| blake3::hash(bytes).as_bytes()[..8] == program.to_be_bytes())
        .unwrap_or_else(|| panic!("{program:016x} is not in the corpus"));
    let shader = translate(&bytes).unwrap_or_else(|e| panic!("{program:016x}: {e}"));
    let digest = *blake3::hash(&shader.dxil).as_bytes();
    (shader, digest, rules_for(&bytes))
}

/// With its variable at 0 a fix changes nothing, and without it the program is another one, with a key of its own, that
/// Direct3D and the driver take.
#[test]
#[ignore = "reads the user's carved shaders (LEONIDA_CORPUS_DIR)"]
fn each_fix_changes_its_program_and_its_key() {
    if std::env::var_os("LEONIDA_CORPUS_DIR").is_none() {
        eprintln!("SKIP: LEONIDA_CORPUS_DIR is not set");
        return;
    }
    const CHILD: &str = "LEONIDA_PICTURE_FIX";
    if let Ok(name) = std::env::var(CHILD) {
        let &(_, part, program) = FIXES.iter().find(|f| f.0 == name).unwrap();
        let (_, code, key) = made(part, program);
        println!("\nmade {code:02x?} {key:02x?}");
        return;
    }
    let mut validator = Validator::load(Validator::default_path().as_deref()).ok();
    for &(name, part, program) in FIXES {
        let (shader, code, key) = made(part, program);
        if let Some(v) = &mut validator {
            v.validate(&mut shader.dxil.clone()).unwrap_or_else(|e| panic!("{program:016x}: {e}"));
        }
        #[cfg(feature = "host")]
        match leonida_shader::emit::host::Host::new() {
            Ok(host) => drop(host.compute_pipeline(&shader).unwrap_or_else(|e| panic!("{program:016x}: {e}"))),
            Err(e) => println!("no card: {e}"),
        }
        if name.is_empty() {
            println!("{program:016x}: {} bytes, validated {}", shader.dxil.len(), validator.is_some());
            continue;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "each_fix_changes_its_program_and_its_key", "--ignored", "--nocapture"])
            .env(CHILD, name)
            .env(name, "0")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{said}{}", String::from_utf8_lossy(&out.stderr));
        let line = said.lines().find(|l| l.starts_with("made ")).expect("what it made");
        assert!(!line.contains(&format!("{code:02x?}")), "{name}: nothing changed");
        assert!(!line.contains(&format!("{key:02x?}")), "{name}: the same key");
        println!("{program:016x}: {} bytes, validated {}, {name}", shader.dxil.len(), validator.is_some());
    }
}
