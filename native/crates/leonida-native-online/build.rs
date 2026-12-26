//! A session is the usual engine's, whichever engine draws: one source, or two players would not see the same game. It stands in that engine's crates, which
//! cannot be asked for it here, as the whole of that engine comes with them. So its files are taken from there as they are: the session
//! (`crates/leonida-hle/src/online*`), its page of F1 (`settings/online.rs`), and what it has the game do, with the trainer's actions
//! (`apps/leonida/src/game_actions*`). What they ask of the rest of that engine is in `src/`; a few functions and constants of it are read out of its
//! source by their names. What is not found there ends the build.
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// The files of which something is read, and what: items by how their line begins, whoever may see them.
const TAKEN: &[(&str, &str, &[&str])] = &[
    (
        "keys",
        "modules/gameinput/mouse.rs",
        &[
            "const CHAT_KEY:", "const ACCEPT_KEY:", "fn parse_vk(", "fn vk_name(", "fn sign_on_key(", "fn layout_char(", "fn as_printed(", "fn key_name(", "fn parse_ini_text(",
            "fn any_held(", "fn side_of(",
        ],
    ),
    (
        "menus",
        "mousehook.rs",
        &[
            "const UI_FRONTEND_ACTIVE:", "const USER_PAUSE:", "const MENU_PAUSE:", "const SYS_PAUSE:", "const UI_HUD_MGR:", "const HUD_STD_STATE_VFN:", "const HUD_PAUSE_MENU:",
            "const HUD_PAGES:", "fn ptr_ok(", "unsafe fn hud_comp(", "unsafe fn hud_page_up(", "unsafe fn hud_table(", "fn is_title_menu_open(", "fn is_world_covered(",
        ],
    ),
    (
        "f1",
        "settings/menu.rs",
        &["const LEFT:", "const RIGHT:", "const CONFIRM:", "const BACK:", "const TOGGLE:", "const SWALLOW_MAX:", "struct Swallow {", "impl Swallow {", "fn trainer_key_text(", "fn naming_trainer("],
    ),
    ("cards", "settings/cards.rs", &["fn menu_scale(", "fn menu_width(", "fn scale_at(", "fn font_source("]),
    ("file", "settings.rs", &["fn save("]),
    ("compared", "../../leonida-gpu/src/dlssfg.rs", &["enum Compared {", "impl Compared {"]),
];

/// The game's functions are looked for in its program as it is mapped: `src/image.rs` has that here.
const THE_IMAGE: (&str, &str) = ("use leonida_loader::LoadedImage;", "use crate::image::LoadedImage;");

/// A line without who may see what it says.
fn plain(line: &str) -> &str {
    ["pub(super) ", "pub(crate) ", "pub "].iter().find_map(|who| line.strip_prefix(who)).unwrap_or(line)
}

/// How many brackets more are open after the line than before it, but for those in a text or a comment.
fn opens(line: &str) -> i32 {
    let (mut open, mut quoted, mut before) = (0, false, ' ');
    for c in line.chars() {
        match c {
            '"' if before != '\\' => quoted = !quoted,
            '/' if !quoted && before == '/' => break,
            '[' | '(' | '{' if !quoted => open += 1,
            ']' | ')' | '}' if !quoted => open -= 1,
            _ => {}
        }
        before = c;
    }
    open
}

/// The item of `source` whose line begins with `name`: from there on to the line that ends it.
fn taken(source: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = source.lines().collect();
    let first = lines.iter().position(|line| plain(line).starts_with(name))?;
    let constant = name.starts_with("const ");
    let mut open = 0;
    for (last, line) in lines.iter().enumerate().skip(first) {
        open += opens(line);
        // (A remark may stand behind it.)
        let code = line.split(" //").next().unwrap_or(line).trim_end();
        if if constant { open == 0 && code.ends_with(';') } else { *line == "}" } {
            let who = if name.starts_with("impl ") { "" } else { "pub(crate) " };
            let derives = if name.starts_with("enum ") { "#[derive(Clone, Copy, Debug, PartialEq)]\n" } else { "" };
            let mut text = format!("{derives}{who}{}\n", plain(lines[first]));
            lines[first + 1..=last].iter().for_each(|line| _ = writeln!(text, "{line}"));
            return Some(text);
        }
    }
    None
}

fn read(path: &Path) -> String {
    println!("cargo:rerun-if-changed={}", path.display());
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// (Its tests run where it is at home and name more of that program: `any()` is never so.)
fn copy(from: &Path, to: &Path) {
    write(to, &read(from).replace("#[cfg(test)]", "#[cfg(any())]"));
}

/// The module `file` with the parts in the folder of its name, which are found beside it once it is `mod.rs`.
fn module(from: &Path, name: &str, out: &Path) {
    let to = out.join(name);
    std::fs::create_dir_all(&to).expect("a folder for a module");
    copy(&from.join(format!("{name}.rs")), &to.join("mod.rs"));
    let folder = from.join(name);
    println!("cargo:rerun-if-changed={}", folder.display());
    for file in std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())).flatten().map(|file| file.path()) {
        copy(&file, &to.join(file.file_name().unwrap_or_default()));
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let home = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    let (session, program) = (home.join("../../../crates/leonida-hle/src"), home.join("../../../apps/leonida/src"));
    module(&session, "online", &out);
    module(&session, "online_hud", &out);
    module(&program, "game_actions", &out);
    copy(&session.join("settings/online.rs"), &out.join("page.rs"));
    copy(&program.join("player.rs"), &out.join("player.rs"));
    let update = out.join("game_actions/online.rs");
    let text = std::fs::read_to_string(&update).expect("just written");
    assert!(text.contains(THE_IMAGE.0), "apps/leonida/src/game_actions/online.rs names the program's image another way now");
    write(&update, &text.replace(THE_IMAGE.0, THE_IMAGE.1));
    let at = |path: &str| out.join(path).display().to_string().replace('\\', "/");
    let there = |who: &str, name: &str, path: &str| format!("#[path = \"{}\"]\n{who}mod {name};\n", at(path));
    let modules = there("pub ", "online", "online/mod.rs")
        + &there("", "online_hud", "online_hud/mod.rs")
        + &there("pub ", "game_actions", "game_actions/mod.rs")
        + &there("", "player", "player.rs");
    write(&out.join("modules.rs"), &modules);
    write(&out.join("page_mod.rs"), &there("pub(crate) ", "online", "page.rs"));
    for (name, file, items) in TAKEN {
        let path = session.join(file);
        let source = read(&path);
        let all: String = items.iter().map(|item| taken(&source, item).unwrap_or_else(|| panic!("{} has no `{item}` any more: online play of the native engine takes it from there", path.display()))).collect();
        write(&out.join(format!("{name}.rs")), &all);
    }
}
