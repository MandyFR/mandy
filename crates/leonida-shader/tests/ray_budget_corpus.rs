//! `emit::ray_budget` over the user's own carved shaders (`<work>/shaders/dxbc`, named by
//! `LEONIDA_CORPUS_DIR`): ignored by default, it needs the game's files, which never enter the
//! repository. It counts the programs the change applies to (the ray budget's cull alone) and
//! translates each with the switch on. Run with
//! `cargo test -p leonida-shader --test ray_budget_corpus -- --ignored --nocapture`.
//! In a test binary of its own: the switch is process-wide.

use leonida_shader::emit::{self, ray_budget};

#[test]
#[ignore = "reads the user's carved shaders (LEONIDA_CORPUS_DIR)"]
fn count_over_the_corpus() {
    let Some(dir) = std::env::var_os("LEONIDA_CORPUS_DIR") else {
        eprintln!("SKIP: LEONIDA_CORPUS_DIR is not set");
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("the corpus folder")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "dxbc"))
        .collect();
    paths.sort();
    let (mut programs, mut found) = (0usize, Vec::new());
    for path in paths {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        programs += 1;
        if ray_budget::found(&bytes) {
            found.push((
                path.file_name().unwrap().to_string_lossy().into_owned(),
                bytes,
            ));
        }
    }
    println!("programs {programs}, changed {}", found.len());
    assert_eq!(
        found.len(),
        1,
        "the ray budget's cull alone (one build in the title)"
    );
    let rules = [0u8; 32];
    for (name, bytes) in &found {
        let off = emit::translate(bytes).map(|s| s.dxil);
        ray_budget::set_full(true);
        let on = emit::translate(bytes).map(|s| s.dxil);
        let key = ray_budget::keyed(bytes, rules);
        ray_budget::set_full(false);
        println!(
            "  {name}: off {}, on {}, DXIL differs {}, key differs {}",
            if off.is_ok() { "translated" } else { "refused" },
            match &on {
                Ok(_) => "translated".to_string(),
                Err(e) => format!("refused ({e})"),
            },
            matches!((&off, &on), (Ok(a), Ok(b)) if a != b),
            key != rules
        );
        assert!(on.is_ok(), "{name}: the changed program translates");
        assert!(
            matches!((&off, &on), (Ok(a), Ok(b)) if a != b),
            "{name}: the change reaches the DXIL"
        );
    }
}
