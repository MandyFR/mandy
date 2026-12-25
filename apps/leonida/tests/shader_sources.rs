#[path = "../build_support/shader_sources.rs"]
mod shader_sources;

#[test]
fn missing_replacement_sources_are_an_error() {
    let root = std::env::temp_dir().join(format!(
        "leonida-build-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after Unix epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("temporary test directory");
    let missing = root.join("missing-replacement-sources");
    let error = shader_sources::source_files(&missing).unwrap_err();
    let _ = std::fs::remove_dir_all(&root);
    assert!(error.contains("cannot read replacement shader sources"));
    assert!(error.contains(&*missing.to_string_lossy()));
}

#[test]
fn an_error_while_listing_is_an_error() {
    let sources = std::path::Path::new("shaders/replace");
    let entries = vec![
        Ok(sources.join("0123456789abcdef.compute.views")),
        Err(std::io::Error::other("injected read error")),
        Ok(sources.join("fedcba9876543210.pixel.hlsl")),
    ];
    let error = shader_sources::collect_paths(sources, entries.into_iter()).unwrap_err();
    assert!(error.contains("cannot enumerate replacement shader sources"));
    assert!(error.contains("injected read error"));
}

#[test]
fn a_full_listing_keeps_every_path() {
    let sources = std::path::Path::new("shaders/replace");
    let paths = vec![
        sources.join("0123456789abcdef.compute.views"),
        sources.join("fedcba9876543210.pixel.hlsl"),
    ];
    let listed = shader_sources::collect_paths(sources, paths.clone().into_iter().map(Ok)).unwrap();
    assert_eq!(listed, paths);
}

#[test]
fn what_this_build_does_not_make_is_taken_out() {
    let out = std::env::temp_dir().join(format!("leonida-build-prune-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(out.join("heap-2097152")).unwrap();
    let file = |name: &str| {
        let path = out.join(name);
        std::fs::write(&path, "x").unwrap();
        path
    };
    let made = [file("0123456789abcdef.pixel.dxil"), file("heap-2097152/fedcba9876543210.compute.dxil")];
    // The variant its source no longer has, a program without a source, and what is nobody's.
    let old = [file("fedcba9876543210.pixel.dxil"), file("heap-2097152/0123456789abcdef.pixel.dxil")];
    let kept = [file("shadow-atlas-layout"), file("heap-2097152/notes.txt")];
    let ours = |name: &str| name.ends_with(".dxil");
    let mut gone = shader_sources::prune(&out, &made, &ours).unwrap();
    gone.sort();
    let mut expected = old.to_vec();
    expected.sort();
    assert_eq!(gone, expected);
    assert!(made.iter().chain(&kept).all(|p| p.is_file()) && !old.iter().any(|p| p.exists()));
    assert_eq!(shader_sources::prune(&out, &made, &ours), Ok(Vec::new()));
    std::fs::remove_dir_all(&out).unwrap();
}
