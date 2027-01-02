//! The usual engine's fixes of the game stand in its program (`apps/leonida/src`), not in a library, so their files are taken from there as they are, less
//! their tests (which run where they are at home). One source: a fix made there is one here at the next build. What they ask of the rest of that program is
//! in `src/lib.rs`.
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Of `apps/leonida/src`. `src/lib.rs` says of each what it does, and why others are not here.
const TAKEN: [&str; 52] = [
    "advisor",
    "broken_halves",
    "child_guard",
    "crowd_room",
    "cutscene_question",
    "detail_points",
    "drawn_beside",
    "early_heap",
    "first_move",
    "glass_under_water",
    "gone_job",
    "half_done",
    "hdr_peak",
    "host_name",
    "in_place",
    "jobpool",
    "late_mark",
    "late_unsubscribe",
    "light_cache",
    "list_search",
    "lists_of_returns",
    "many_doors",
    "missing_part",
    "mod_files",
    "near_detail",
    "no_model",
    "no_rays",
    "node_step",
    "old_page",
    "pause_entry",
    "photo_flash",
    "player",
    "pool_take",
    "reset_pass",
    "script_end",
    "script_rate",
    "slot_pools",
    "sound_effects",
    "spare_jobs",
    "street_lamps",
    "texture_room",
    "tree_reflections",
    "trees",
    "vehicle_search",
    "water_clock",
    "water_order",
    "weather",
    "weather/ground",
    "weather/rain",
    "weather/schedule",
    "wheel_contacts",
    "world_clear",
];
/// The same, where it is the light.
const OF_THE_LIGHT: [&str; 1] = ["world_light"];
/// Of `title_fixes` there: a module and its parts.
const OF_THE_SCRIPTS: [&str; 3] = ["script_repairs", "script_repairs/rows", "script_repairs/time"];

/// Of `crates/leonida-hle/src`: a file, the module it is here (`src/quit.rs` has the places of those with a path), and whether that is one of `src/lib.rs`.
const OF_THE_SYSTEM: [(&str, &str, bool); 5] = [
    ("mapmark", "mapmark", true), ("leaving", "leaving", true), ("modules/xgamesave/story", "story", false), ("settings/leave", "leave", false),
    ("settings/highlights", "highlights", false),
];
/// Of files there of which the rest is that engine's: items by how their line begins, whoever may see them.
const PARTS: [(&str, &str, &[&str]); 6] = [
    ("../../../apps/leonida/src/hooks", "hair", &["fn hair_sun_shadows("]),
    ("../../../apps/leonida/src/hooks", "jump", &["fn jump_to("]),
    (
        "../../../apps/leonida/src/fgtools",
        "tools",
        &[
            "enum Tool {", "struct Identified {", "const OPTISCALER_NAMES:", "const RSRC_LIMIT:", "fn le16(", "fn le32(", "fn rsrc_range(", "fn rsrc_string(", "fn tool_named(", "fn identify_rsrc(", "fn identify(",
        ],
    ),
    ("../../leonida-gpu/src/photo", "photos", &["fn on(", "fn folder(", "fn pictures("]),
    (
        "mousehook",
        "menus",
        &[
            "const UI_FRONTEND_ACTIVE:", "const USER_PAUSE:", "const MENU_PAUSE:", "const SYS_PAUSE:", "const UI_HUD_MGR:", "const HUD_STD_STATE_VFN:", "const HUD_PAUSE_MENU:",
            "const HUD_PAGES:", "fn ptr_ok(", "unsafe fn hud_comp(", "unsafe fn hud_page_up(", "unsafe fn hud_table(", "fn is_title_menu_open(", "fn is_pause_menu_open(",
            "fn knows_the_menus(", "fn known_image(", "fn is_world_covered(",
        ],
    ),
    (
        "settings/menu",
        "keys",
        &[
            "const UP:", "const DOWN:", "const LEFT:", "const RIGHT:", "const CONFIRM:", "const BACK:", "const TOGGLE:", "const SWALLOW_MAX:", "struct Swallow {", "impl Swallow {",
            "enum MouseAct {",
        ],
    ),
];

/// A line without who may see what it says.
fn plain(line: &str) -> &str {
    ["pub(super) ", "pub(crate) ", "pub "].iter().find_map(|who| line.strip_prefix(who)).unwrap_or(line)
}

/// The item of `source` whose line begins with `name`, to the line that ends it.
fn item(source: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = source.lines().collect();
    let first = lines.iter().position(|line| plain(line).starts_with(name))?;
    let ends = |line: &&str| if name.starts_with("const ") { line.split(" //").next().is_some_and(|code| code.trim_end().ends_with(';')) } else { *line == "}" };
    let last = first + lines[first..].iter().position(ends)?;
    // (The enum's derived traits stand before it.)
    let derives = if name.starts_with("enum ") { "#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n" } else { "" };
    // (The keys' bits are asked for by the panels.)
    let who = if name.starts_with("impl ") { "" } else if name.starts_with("struct ") || name.contains("SWALLOW") { "pub(crate) " } else { "pub " };
    Some(format!("{derives}{who}{}\n{}\n", plain(lines[first]), lines[first + 1..=last].join("\n")))
}

/// A file without its tests: they stand at its end in all of these, and name more of that program.
fn without_tests(source: &str) -> &str {
    let end = ["\n#[cfg(test)]\nmod tests {", "\r\n#[cfg(test)]\r\nmod tests {"].iter().find_map(|mark| source.find(mark));
    end.map_or(source, |end| &source[..end + 1])
}

fn copy(from: &Path, to: &Path) {
    println!("cargo:rerun-if-changed={}", from.display());
    let source = std::fs::read_to_string(from).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
    std::fs::create_dir_all(to.parent().expect("a folder")).expect("a folder for the copies");
    // (What is said to whoever has a console is this engine's log's.)
    std::fs::write(to, without_tests(&source).replace("eprintln!(", "tracing::warn!(")).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let home = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    let mut modules = String::new();
    let mut take = |from: PathBuf, name: &str, public: bool| {
        // (A module in a folder is named after it: its parts are found beside it then.)
        let to = out.join(if matches!(name, "weather" | "script_repairs") { format!("{name}/mod.rs") } else { format!("{name}.rs") });
        copy(&from, &to);
        if !name.contains('/') {
            let at = to.display().to_string().replace('\\', "/");
            let _ = writeln!(modules, "#[path = \"{at}\"]\n{}mod {name};", if public { "pub " } else { "" });
        }
    };
    for name in TAKEN.iter().chain(&OF_THE_LIGHT) {
        take(home.join(format!("../../../apps/leonida/src/{name}.rs")), name, false);
    }
    for name in OF_THE_SCRIPTS {
        take(home.join(format!("../../../apps/leonida/src/title_fixes/{name}.rs")), name, false);
    }
    let system = home.join("../../../crates/leonida-hle/src");
    for (file, name, here) in OF_THE_SYSTEM {
        let from = system.join(format!("{file}.rs"));
        if here {
            take(from, name, name == "leaving");
        } else {
            copy(&from, &out.join(format!("{name}.rs")));
        }
    }
    for (file, name, items) in PARTS {
        let path = system.join(format!("{file}.rs"));
        println!("cargo:rerun-if-changed={}", path.display());
        let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let all: String = items.iter().map(|name| item(&source, name).unwrap_or_else(|| panic!("{} has no `{name}` any more, which is taken from there", path.display()))).collect();
        std::fs::write(out.join(format!("{name}.rs")), all).expect("writing the parts");
    }
    // (A module's file is named by a literal: one for each that `src/quit.rs` has a place for.)
    let at = |name: &str| out.join(name).display().to_string().replace('\\', "/");
    std::fs::write(out.join("story_mod.rs"), format!("#[path = \"{}\"]\npub mod story;\n", at("story.rs"))).expect("writing story_mod.rs");
    std::fs::write(out.join("highlights_mod.rs"), format!("#[path = \"{}\"]\npub mod highlights;\n", at("highlights.rs"))).expect("writing highlights_mod.rs");
    std::fs::write(out.join("leave_mod.rs"), format!("#[path = \"{}\"]\npub mod leave;\n", at("leave.rs"))).expect("writing leave_mod.rs");
    std::fs::write(out.join("modules.rs"), modules).expect("writing modules.rs");
}
