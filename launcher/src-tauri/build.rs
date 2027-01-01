use std::{env, fs, path::Path};

#[path = "src/place.rs"]
#[allow(dead_code)]
mod place;

/// The launcher's static imports come from System32 alone (`LOAD_LIBRARY_SEARCH_SYSTEM32`), never from its own folder,
/// where a game mod may have left a `winmm.dll` or `dxgi.dll`. Windows applies it before `main`; the loads made later are
/// limited in `main` itself (src/dll_search.rs).
fn imports_from_system32() {
    let cfg = |key: &str| env::var(key).unwrap_or_default();
    if cfg("CARGO_CFG_TARGET_OS") == "windows" && cfg("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo:rustc-link-arg-bin=leonida-launcher=/DEPENDENTLOADFLAG:0x800");
    }
}

/// The places the launcher starts from (src/address_book.rs): the file MANDY_BOOK_PLACES names, which is not in the
/// repository; src/place.rs says what a line is. Without it the launcher works and never finds an update, which is right
/// for a build of anybody and wrong for a release: said aloud. No address is ever printed.
fn places_of_the_book() {
    const NAME: &str = "MANDY_BOOK_PLACES";
    println!("cargo:rerun-if-env-changed={NAME}");
    println!("cargo:rerun-if-changed=src/place.rs");
    let aloud = |lines: &[String]| {
        if env::var("PROFILE").as_deref() == Ok("release") {
            let rule = "=".repeat(66);
            [&rule].into_iter().chain(lines).chain([&rule]).for_each(|line| println!("cargo:warning={line}"));
        }
    };
    let file = env::var(NAME).unwrap_or_default();
    let list = if file.trim().is_empty() {
        aloud(&[
            format!("{NAME} is not set: this launcher knows NO address of Mandy."),
            "It never finds an update, nor a message of the team, and sends no bug report.".to_owned(),
            "Not for a release.".to_owned(),
        ]);
        place::List::default()
    } else {
        println!("cargo:rerun-if-changed={file}");
        let text = fs::read_to_string(&file).unwrap_or_else(|error| panic!("{NAME}: its file cannot be read: {error}"));
        let list = place::List::read(&text).unwrap_or_else(|error| panic!("{NAME}: {error}"));
        assert!(!list.places.is_empty(), "{NAME}: its file has no address");
        if list.keys.is_empty() {
            aloud(&[
                format!("{NAME} has no key: this launcher takes an address book nobody signed,"),
                "as soon as two places say the same one.".to_owned(),
            ]);
        }
        if list.keys.is_empty() && list.voices() < 3 {
            aloud(&[
                format!("{NAME}: its places are {} voice(s).", list.voices()),
                "Two must agree on a book, and three give room to lose one.".to_owned(),
            ]);
        }
        if list.relay.is_none() {
            aloud(&[
                format!("{NAME} has no relay: this launcher counts no game,"),
                "and a bug report can only be saved as a file.".to_owned(),
            ]);
        }
        list
    };
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("book_places.rs"), list.code()).expect("OUT_DIR can be written");
}

fn main() {
    places_of_the_book();
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    imports_from_system32();
    tauri_build::build();
}
