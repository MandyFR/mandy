//! `leonida-native.exe` says which of Microsoft's Direct3D 12 runtimes it wants, as every program that brings one: by two names it exports.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let gnu = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    for name in ["D3D12SDKVersion", "D3D12SDKPath"] {
        if gnu {
            // (Built on a Mac, docs/macos.md, the linker is LLVM's in MinGW's clothes: the same words, handed through whole, comma and all.)
            println!("cargo:rustc-link-arg-bins=-Xlinker");
            println!("cargo:rustc-link-arg-bins=-Xlink=/EXPORT:{name},DATA");
        } else {
            println!("cargo:rustc-link-arg-bins=/EXPORT:{name},DATA");
        }
    }
}
