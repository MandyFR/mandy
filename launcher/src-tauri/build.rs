use std::env;

/// The launcher's static imports come from System32 alone (`LOAD_LIBRARY_SEARCH_SYSTEM32`), never from its own folder,
/// where a game mod may have left a `winmm.dll` or `dxgi.dll`. Windows applies it before `main`; the loads made later are
/// limited in `main` itself (src/dll_search.rs).
fn imports_from_system32() {
    let cfg = |key: &str| env::var(key).unwrap_or_default();
    if cfg("CARGO_CFG_TARGET_OS") == "windows" && cfg("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo:rustc-link-arg-bin=leonida-launcher=/DEPENDENTLOADFLAG:0x800");
    }
}

fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    imports_from_system32();
    tauri_build::build();
}
