//! Compiles D3D12 Memory Allocator and the layer's two C functions over it (`d3d12ma/`), for
//! `src/texheap.rs`. Only a Windows target has D3D12.

fn main() {
    // `.cargo/config.toml` says why.
    println!("cargo:rerun-if-env-changed=MANDY_SOURCE_TREE");
    println!("cargo:rerun-if-changed=d3d12ma");
    // The directory line covers files added or removed; these name the files
    // compiled below and the header both of them include, so an edit of one
    // reruns the build even where a directory timestamp would not.
    println!("cargo:rerun-if-changed=d3d12ma/D3D12MemAlloc.cpp");
    println!("cargo:rerun-if-changed=d3d12ma/D3D12MemAlloc.h");
    println!("cargo:rerun-if-changed=d3d12ma/shim.cpp");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .include("d3d12ma")
        .file("d3d12ma/D3D12MemAlloc.cpp")
        .file("d3d12ma/shim.cpp")
        .warnings(false)
        .compile("leonida_d3d12ma");
    // One pipeline creation under structured exception handling (`src/pipeline/compiler_guard.rs`).
    println!("cargo:rerun-if-changed=src/pipeline/compiler_guard.c");
    let mut guard = cc::Build::new();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        // Clang knows `__try` for this target too, once asked for Microsoft's extensions.
        guard.flag("-fms-extensions");
    }
    guard.file("src/pipeline/compiler_guard.c").compile("leonida_compiler_guard");
}
