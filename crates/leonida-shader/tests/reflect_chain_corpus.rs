//! `emit::reflect_chain` over the user's own carved shaders (`<work>/shaders/dxbc`, named by
//! `LEONIDA_CORPUS_DIR`): ignored by default, it needs the game's files, which never enter the
//! repository. It counts the programs the change applies to and translates each with its switch
//! on. Run with
//! `cargo test -p leonida-shader --test reflect_chain_corpus -- --ignored --nocapture`.
//! In a test binary of its own: the switch is process-wide.

use leonida_shader::emit::{self, reflect_chain};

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
    let (mut programs, mut fill) = (0usize, Vec::new());
    for path in paths {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        programs += 1;
        let f = reflect_chain::found(&bytes);
        if f > 0 {
            fill.push((path.file_name().unwrap().to_string_lossy().into_owned(), f, bytes));
        }
    }
    println!("programs {programs}, fill changed {}", fill.len());
    let rules = [0u8; 32];
    for (name, sites, bytes) in &fill {
        reflect_chain::set(false);
        let off = emit::translate(bytes).map(|s| s.dxil);
        reflect_chain::set(true);
        let on = emit::translate(bytes).map(|s| s.dxil);
        let key = reflect_chain::keyed(bytes, rules);
        reflect_chain::set(false);
        let differs = matches!((&off, &on), (Ok(a), Ok(b)) if a != b);
        println!(
            "  fill {name}: sites {sites}, off {}, on {}, DXIL differs {differs}, key differs {}",
            if off.is_ok() { "translated" } else { "refused" },
            match &on {
                Ok(_) => "translated".to_string(),
                Err(e) => format!("refused ({e})"),
            },
            key != rules
        );
        assert!(on.is_ok(), "{name}: the changed program translates");
        assert!(differs, "{name}: the change reaches the DXIL");
        assert_ne!(key, rules, "{name}: a key of its own");
    }
}
