//! The trainer's actions are the usual engine's (`apps/leonida/src/game_actions`): they go through the game's own functions, which are the same whichever
//! engine draws. They stand in that program, not in a library, so their files are taken from there as they are; what they ask of the rest of that program
//! is in `src/lib.rs`. Two of them are left out, those of a session with other players, which this engine does not have yet.
use std::path::{Path, PathBuf};

/// With `src/` beside it: what a session needs of the game's update.
const OF_A_SESSION: [&str; 2] = ["online.rs", "together.rs"];

fn copy(from: &Path, to: &Path) {
    println!("cargo:rerun-if-changed={}", from.display());
    std::fs::copy(from, to).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let home = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let from = home.join("../../../apps/leonida/src");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    let to = out.join("game_actions");
    std::fs::create_dir_all(&to).expect("a folder for the actions");
    // (A module in a folder is named after it: its parts are found beside it then.)
    copy(&from.join("game_actions.rs"), &to.join("mod.rs"));
    copy(&from.join("player.rs"), &out.join("player.rs"));
    let folder = from.join("game_actions");
    println!("cargo:rerun-if-changed={}", folder.display());
    for file in std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())).flatten().map(|file| file.path()) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let own = OF_A_SESSION.contains(&name.as_str()).then(|| home.join("src/session").join(&name));
        copy(own.as_deref().unwrap_or(&file), &to.join(&name));
    }
    let at = |path: PathBuf| path.display().to_string().replace('\\', "/");
    let modules = format!("#[path = \"{}\"]\npub mod game_actions;\n#[path = \"{}\"]\nmod player;\n", at(to.join("mod.rs")), at(out.join("player.rs")));
    std::fs::write(out.join("modules.rs"), modules).expect("writing modules.rs");
}
