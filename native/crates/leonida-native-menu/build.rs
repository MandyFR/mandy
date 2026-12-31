//! The pages of F1, its start options and its keys are the usual engine's (`crates/leonida-hle`): one menu, whichever engine plays. That crate cannot be
//! asked for them here, as the whole of that engine comes with it. So the tables, and the few functions that read the files of keys, are taken out of
//! its source as they stand, into `usual.rs` (`src/usual.rs` has the types they need). One that is not found there ends the build.
use std::fmt::Write;
use std::path::Path;

/// The files, and what is taken from each: constants and functions by their names.
const TAKEN: &[(&str, &[&str])] = &[
    ("settings/look.rs", &["LAYOUT", "FOLDS", "UNTESTED", "IN_CONSOLE_ROW", "NEEDS", "OF_DLSS", "WHY_LATER", "untested_tab"]),
    ("settings/extra.rs", &["OFF_ON", "ON_OFF", "TRIGGER", "COLOUR", "HELD", "PRESSES", "STARTS", "in_mb", "PERFORMANCE_SETTINGS", "PERFORMANCE_BACKUP_MARKER", "performance_backup_key"]),
    ("settings/choices.rs", &["FINEST_FIRST", "names_things", "size_name"]),
    ("settings/menu.rs", &["SEES", "SEE_DEFAULT", "SIZES", "SIZE_DEFAULT", "OPACITIES", "OPACITY_DEFAULT"]),
    ("settings.rs", &["display_choice", "held"]),
    (
        "modules/gameinput/mouse.rs",
        &[
            "CONTROLS", "CHAT_KEY", "ACCEPT_KEY", "CLASSIC_PRESET", "FUNCTION_KEYS", "EYES", "TRAINER", "SETTINGS", "PANEL", "parse_vk", "vk_name", "sign_on_key", "layout_char", "as_printed",
            "normalize_rebind_vk", "parse_ini_text", "decode_controls", "clean_binding", "upsert_ini_key", "remove_ini_keys", "function_place", "of_function_keys", "function_key", "function_keys",
            "default_controls_ini_text", "GAS_RAMP_MAX_MS", "MIN_SENS", "MAX_SENS", "ROWLESS", "is_function_key", "not_on_foot", "lines_on_foot", "keys_named", "placed", "letters_of",
            "PREVIOUS_CLASSIC_FLIGHT", "CLASSIC_FLIGHT_210", "flies", "say_what_flies",
        ],
    ),
];
/// The same for one file alone, which has a module of its own.
const SHARE: &[&str] = &[
    "FILE_NAME", "FORMAT", "VERSION", "MAX_BYTES", "HEADER", "SETTINGS_SECTION", "MENU_SECTION", "CONTROLS_SECTION", "EXCLUDED", "excluded", "looks_like_path", "Entry", "entry", "not_kept",
    "render", "Line", "parse", "last_line_wins", "flag", "absolute_clean", "strip_verbatim", "shorten_tail", "show_in_explorer", "Dialog", "DIALOG", "dialog", "picking", "take_picked",
    "start_picker", "game_window", "pick_file",
];

/// And for what suits a PC.
const RECOMMEND: &[&str] = &[
    "Family", "Tier", "impl Tier {", "family", "tier", "SERIES_X_FROM_MB", "Place", "impl Place {", "Guard", "Line", "Advice", "impl Advice {", "Proposal", "carries_4k", "gtx_16", "RT_OFF_TO_MB", "heap_for",
    "for_a_mac", "propose", "Compared", "impl Compared {", "compare", "changes", "same_value", "hardware_line",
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

/// The constant, the function, the type or the `impl …` called `name` in `source`: from its line on to the one that ends it.
fn taken(source: &str, name: &str) -> Option<String> {
    let begins = [format!("const {name}:"), format!("static {name}:"), format!("fn {name}("), format!("const fn {name}("), format!("struct {name} {{"), format!("enum {name} {{"), name.to_owned()];
    let lines: Vec<&str> = source.lines().collect();
    let first = lines.iter().position(|line| begins.iter().any(|b| plain(line).starts_with(b)))?;
    // (What is written over many lines ends with its bracket at the left edge.)
    let is_fn = !["const ", "static "].iter().any(|one| plain(lines[first]).starts_with(one) && !plain(lines[first]).starts_with("const fn "));
    let derived = lines[..first].iter().rev().take_while(|line| line.starts_with("#[")).filter(|line| line.starts_with("#[derive"));
    let mut open = 0;
    for (last, line) in lines.iter().enumerate().skip(first) {
        open += opens(line);
        if if is_fn { *line == "}" } else { open == 0 && line.trim_end().ends_with(';') } {
            let mut text: String = derived.map(|line| format!("{line}\n")).collect();
            let who = if plain(lines[first]).starts_with("impl ") { "" } else { "pub(crate) " };
            _ = writeln!(text, "{who}{}", plain(lines[first]));
            lines[first + 1..=last].iter().for_each(|line| _ = writeln!(text, "{line}"));
            return Some(text);
        }
    }
    None
}

/// All of `names` in a file of the usual engine's.
fn all_of(file: &str, names: &[&str]) -> String {
    let path = Path::new("../../../crates/leonida-hle/src").join(file);
    println!("cargo:rerun-if-changed={}", path.display());
    let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let one = |name: &&str| taken(&source, name).unwrap_or_else(|| panic!("{} has no `{name}` any more: the native menu takes it from there", path.display()));
    names.iter().map(one).collect()
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = std::env::var_os("OUT_DIR").expect("cargo sets it");
    let write = |name: &str, text: String| std::fs::write(Path::new(&out).join(name), text).unwrap_or_else(|e| panic!("{name}: {e}"));
    // (The usual engine's start options go by another name here: `STARTS` is those and this engine's own, `src/usual.rs`.)
    let usual: String = TAKEN.iter().map(|(file, names)| all_of(file, names)).collect();
    write("usual.rs", usual.replacen("const STARTS:", "const USUAL_STARTS:", 1));
    write("share.rs", all_of("settings.rs", &["LAYER_KEYS"]) + &all_of("settings/share.rs", SHARE));
    write("recommend.rs", all_of("settings/recommend.rs", RECOMMEND));
}
