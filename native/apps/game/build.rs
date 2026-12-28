//! `leonida-native.exe` says which of Microsoft's Direct3D 12 runtimes it wants, as every program that brings one: by two names it exports.
#[path = "../../../build_support/identity.rs"]
mod identity;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../../build_support/identity.rs");
    identity::identity("rustc-link-arg-bins", "leonida-native.exe", "Mandy: starts the native engine");
    identity::identity("rustc-link-arg-cdylib", "leonida_native.dll", "Mandy: the native engine");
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
