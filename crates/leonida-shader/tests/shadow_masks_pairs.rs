//! `LEONIDA_SHADOW_MASKS_PAIRS` over the user's own carved shaders (`<work>/shaders/dxbc`,
//! named by `LEONIDA_CORPUS_DIR`): ignored by default, it needs the game's files, which never
//! enter the repository. For each `CS_GenerateShadowMasks*` program it prints the size of its
//! translation for an NVIDIA host of 32-lane waves with ray queries, its key and, with
//! `LEONIDA_TEST_VALIDATE=1`, whether `dxil.dll` takes it; `LEONIDA_TEST_OUT` keeps the DXIL.
//! Run once with the switch off and once on, and compare:
//! `cargo test -p leonida-shader --test shadow_masks_pairs -- --ignored --nocapture`.
//! (A test binary of its own: the switch is read once a process.)

use leonida_shader::emit;

#[test]
#[ignore = "reads the user's carved shaders (LEONIDA_CORPUS_DIR)"]
fn shadow_masks_over_the_corpus() {
    let Some(dir) = std::env::var_os("LEONIDA_CORPUS_DIR") else {
        eprintln!("SKIP: LEONIDA_CORPUS_DIR is not set");
        return;
    };
    let out = std::env::var_os("LEONIDA_TEST_OUT").map(std::path::PathBuf::from);
    let mut validator = std::env::var("LEONIDA_TEST_VALIDATE").is_ok_and(|v| v == "1").then(|| {
        let path = emit::validator::Validator::default_path();
        emit::validator::Validator::load(path.as_deref()).expect("dxil.dll (LEONIDA_DXIL)")
    });
    emit::set_host_nvidia(true);
    emit::set_host_max_wave(32);
    emit::sites::set_host_rt(true, false);
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("the corpus folder")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "dxbc")
                && p.file_name().is_some_and(|n| n.to_string_lossy().contains("CS_GenerateShadowMasks"))
        })
        .collect();
    paths.sort();
    for path in paths {
        let bytes = std::fs::read(&path).expect("a program");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let key = emit::rules_for(&bytes);
        let key: String = key[..6].iter().map(|b| format!("{b:02x}")).collect();
        match emit::translate(&bytes) {
            Ok(shader) => {
                let valid = validator.as_mut().map(|v| v.validate(&mut shader.dxil.clone()));
                println!("{name}\tkey {key}\tdxil {} bytes\tvalid {valid:?}", shader.dxil.len());
                if let Some(out) = &out {
                    std::fs::create_dir_all(out).expect("the output folder");
                    std::fs::write(out.join(format!("{name}.dxil")), &shader.dxil).expect("written");
                }
            }
            Err(e) => println!("{name}\tkey {key}\terror: {e}"),
        }
    }
}
