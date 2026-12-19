//! The count of the programs `emit::reflect` changes, over the user's own carved shaders
//! (`<work>/shaders/dxbc`, named by `LEONIDA_CORPUS_DIR`): ignored by default, it needs the
//! game's files, which never enter the repository. Run with
//! `cargo test -p leonida-shader --test reflect_corpus -- --ignored --nocapture`.

use leonida_shader::emit::reflect;

#[test]
#[ignore = "reads the user's carved shaders (LEONIDA_CORPUS_DIR)"]
fn count_over_the_corpus() {
    let Some(dir) = std::env::var_os("LEONIDA_CORPUS_DIR") else {
        eprintln!("SKIP: LEONIDA_CORPUS_DIR is not set");
        return;
    };
    let (mut programs, mut texels, mut denom) = (0usize, Vec::new(), Vec::new());
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("the corpus folder")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "dxbc"))
        .collect();
    paths.sort();
    for path in paths {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        programs += 1;
        let (t, d) = reflect::found(&bytes);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if t {
            texels.push(name.clone());
        }
        if d {
            denom.push(name);
        }
    }
    println!("programs {programs}");
    println!("fallback's test: {}", texels.len());
    for n in &texels {
        println!("  T {n}");
    }
    println!("denominator: {}", denom.len());
    for n in &denom {
        println!("  D {n}");
    }
}
