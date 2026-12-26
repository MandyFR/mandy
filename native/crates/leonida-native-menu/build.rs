//! The pages of F1, its start options and its keys are the usual engine's (`crates/leonida-hle`): one menu, whichever engine plays. That crate cannot be
//! asked for them here, as the whole of that engine comes with it. So the tables, and the few functions that read the files of keys, are taken out of
//! its source as they stand, into `usual.rs` (`src/usual.rs` has the types they need). One that is not found there ends the build.
use std::fmt::Write;
use std::path::Path;

/// The files, and what is taken from each: constants and functions by their names.
const TAKEN: &[(&str, &[&str])] = &[
    ("settings/look.rs", &["LAYOUT", "FOLDS", "UNTESTED", "IN_CONSOLE_ROW", "NEEDS", "OF_DLSS", "WHY_LATER", "untested_tab"]),
    ("settings/extra.rs", &["OFF_ON", "ON_OFF", "TRIGGER", "COLOUR", "HELD", "PRESSES", "STARTS", "in_mb"]),
    ("settings/choices.rs", &["FINEST_FIRST", "names_things"]),
    ("settings/menu.rs", &["SEES", "SEE_DEFAULT", "SIZES", "SIZE_DEFAULT", "OPACITIES", "OPACITY_DEFAULT"]),
    ("settings.rs", &["display_choice", "held"]),
    (
        "modules/gameinput/mouse.rs",
        &[
            "CONTROLS", "CHAT_KEY", "ACCEPT_KEY", "CLASSIC_PRESET", "FUNCTION_KEYS", "EYES", "TRAINER", "SETTINGS", "PANEL", "parse_vk", "vk_name", "sign_on_key", "layout_char", "as_printed",
            "normalize_rebind_vk", "parse_ini_text", "decode_controls", "clean_binding", "upsert_ini_key", "remove_ini_keys", "function_place", "of_function_keys", "function_key", "function_keys",
            "default_controls_ini_text",
        ],
    ),
];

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

/// The constant or the function `name` of `source`: from its line on to the one that ends it.
fn taken(source: &str, name: &str) -> Option<String> {
    let begins = [format!("const {name}:"), format!("fn {name}(")];
    let lines: Vec<&str> = source.lines().collect();
    let first = lines.iter().position(|line| begins.iter().any(|b| plain(line).starts_with(b)))?;
    let is_fn = plain(lines[first]).starts_with("fn ");
    let mut open = 0;
    for (last, line) in lines.iter().enumerate().skip(first) {
        open += opens(line);
        if if is_fn { *line == "}" } else { open == 0 && line.trim_end().ends_with(';') } {
            let mut text = format!("pub(crate) {}\n", plain(lines[first]));
            lines[first + 1..=last].iter().for_each(|line| _ = writeln!(text, "{line}"));
            return Some(text);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let from = Path::new("../../../crates/leonida-hle/src");
    let mut all = String::new();
    for (file, names) in TAKEN {
        let path = from.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for name in *names {
            all += &taken(&source, name).unwrap_or_else(|| panic!("{} has no `{name}` any more: the native menu takes it from there", path.display()));
        }
    }
    let out = std::env::var_os("OUT_DIR").expect("cargo sets it");
    std::fs::write(Path::new(&out).join("usual.rs"), all).expect("writing usual.rs");
}
