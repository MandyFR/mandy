//! Compiles the programs of `shaders/` for the card (HLSL of ours, which `render/` has in it), with Microsoft's compiler: `DXC` names it, else the
//! newest one of the Windows SDK is taken, which signs what it makes.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The usual engine's filters of the finished picture, as they stand there: for the text of their program ([`filters`]).
#[allow(dead_code)]
#[path = "../../../crates/leonida-gpu/src/color.rs"]
mod color;
#[allow(dead_code)]
#[path = "../../../crates/leonida-gpu/src/finish.rs"]
mod finish;
/// For what the source of a program cannot say ([`mended`]).
#[cfg(windows)]
#[path = "src/render/shorter/assembled.rs"]
mod assembled;
/// The same on a Mac (`docs/macos.md`): the compiler's libraries are Windows' own. So that file is made into a small program for Windows, which does it under the Wine that runs the tests.
#[cfg(not(windows))]
mod assembled {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    const MAIN: &str = r#"
fn main() {
    let of: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let made = std::fs::read_to_string(&of[1]).map_err(|e| e.to_string()).and_then(|text| assembled::assembled(&of[0], &text));
    if let Err(e) = made.and_then(|program| std::fs::write(&of[2], program).map_err(|e| e.to_string())) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
"#;

    /// A file by the name it has under Wine.
    pub fn there(path: &Path) -> String {
        format!("Z:{}", std::path::absolute(path).unwrap_or_else(|_| path.to_owned()).display())
    }

    fn done(run: &mut Command) -> Result<(), String> {
        let said = run.output().map_err(|e| format!("{}: {e}", run.get_program().display()))?;
        if said.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&said.stderr).into_owned()) }
    }

    fn program(out: &Path) -> Result<PathBuf, String> {
        let var = |name: &str| std::env::var(name).map_err(|_| format!("{name} is not said"));
        let (source, made) = (out.join("assemble.rs"), out.join("assemble.exe"));
        let file = std::path::absolute("src/render/shorter/assembled.rs").map_err(|e| e.to_string())?;
        std::fs::write(&source, format!("#[path = {file:?}]\nmod assembled;\n{MAIN}")).map_err(|e| e.to_string())?;
        let mut rustc = Command::new(var("RUSTC")?);
        rustc.args(["--edition", "2024", "--target", &var("TARGET")?]).arg(&source).arg("-o").arg(&made);
        // (As cargo has it for this target.)
        if let Ok(linker) = var("RUSTC_LINKER") {
            rustc.args(["-C", &format!("linker={linker}")]);
        }
        done(&mut rustc).map(|()| made)
    }

    /// `dxc`: what runs the compiler here. The libraries lie beside [`super::compiler_itself`].
    pub fn assembled(dxc: &Path, text: &str) -> Result<Vec<u8>, String> {
        static PROGRAM: OnceLock<Result<PathBuf, String>> = OnceLock::new();
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let out = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not said")?);
        let program = PROGRAM.get_or_init(|| program(&out)).as_ref().map_err(String::clone)?;
        let n = NEXT.fetch_add(1, Relaxed);
        let [listing, made] = ["ll", "dxil"].map(|end| out.join(format!("assembled-{n}.{end}")));
        std::fs::write(&listing, text).map_err(|e| e.to_string())?;
        done(Command::new("../../../tools/macos/wine-run.sh").arg(program).args([&super::compiler_itself(dxc), &listing, &made].map(|path| there(path))))?;
        std::fs::read(&made).map_err(|e| e.to_string())
    }
}
/// What they ask of the rest of that engine, which nobody calls here.
#[allow(dead_code)]
mod hdr {
    pub fn hdr_active() -> bool {
        false
    }
}
extern crate self as leonida_core;
#[allow(dead_code)]
pub mod i18n {
    pub fn format(_: &str, _: &[&str]) -> String {
        String::new()
    }
}

/// Files of the usual engine that are parts of this one too, without their tests, which are of that engine. `src/classic.rs` has them in by their names.
/// Of some only what stands before a line is taken: what comes after is about how that engine records, and `src/classic/` has the end this one needs.
const CLASSIC: &[(&str, Option<&str>)] = &[
    ("color.rs", None),
    ("finish.rs", None),
    ("frame/pacer.rs", None),
    ("frame/steady/control.rs", None),
    ("mvfg.rs", None),
    ("mvfg.hlsl", None),
    ("xess.rs", Some("/// The XeSS side of a context the title made.")),
    ("overlay/advisor.rs", Some("/// `notice` as the overlay draws it")),
    ("xefg.rs", None),
    ("mfg.rs", None),
    ("dlss/by_mode.rs", None),
    ("dlssnr.rs", None),
    ("dlssnr/apart.rs", None),
    ("dlssnr/backoff.rs", None),
    ("dlssnr/caller.rs", None),
    ("dlssnr/digest.rs", None),
    ("dlssnr/direct.rs", None),
    ("firefly/temporal.rs", Some("static GIVEN_UP: OnceLock<String>")),
    ("subrender/wakes.rs", None),
    ("list/notes/tape.rs", None),
];
/// Those of them that are not of `leonida-gpu`: the folder their names go from.
const OF_ANOTHER: &[(&str, &str)] = &[("subrender/wakes.rs", "../../../apps/leonida/src")];
/// What is another thing here: where the program is, beside which some libraries lie.
const INSTEAD: &[(&str, &str, &str)] = &[
    (
        "dlssnr.rs",
        "pub(crate) mod apart;\nmod backoff;\nmod caller;\nmod digest;\nmod direct;\n",
        "#[path = \"dlssnr/apart.rs\"]\npub(crate) mod apart;\n#[path = \"dlssnr/backoff.rs\"]\nmod backoff;\n#[path = \"dlssnr/caller.rs\"]\nmod caller;\n#[path = \"dlssnr/digest.rs\"]\nmod digest;\n#[path = \"dlssnr/direct.rs\"]\nmod direct;\n",
    ),
    ("dlssnr.rs", "    let _direct = list.list.section();\n", ""),
    // (Where a lost card stood is noted by `render/stood.rs` here.)
    ("dlssnr.rs", "/// What a lost card's report calls its work (`crate::standing`).\npub(crate) const CARD: &str = \"layer: DLSS 5\";\n", ""),
    ("dlssnr.rs", "            // (For a lost card's report: whether it stood in this.)\n            let noted = l.upscales(CARD);\n", ""),
    ("dlssnr.rs", "            l.upscaled(noted);\n", ""),
    ("xess.rs", "std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf))", "crate::folder_with(\"xess\", LIBRARY)"),
    (
        "xefg.rs",
        "    let exe = std::env::current_exe().map_err(|e| format!(\"the exe's folder is not known ({e})\"))?;\n    let parent = exe.parent().ok_or(\"the exe has no folder\")?;\n",
        "    let parent = crate::folder_with(\"xess\", FG_DLL).ok_or(\"the exe has no folder\")?;\n",
    ),
    // (Its switch has a name of this engine's, and its wait goes on through what measures there.)
    ("subrender/wakes.rs", "leonida_gpu::frame::comes_with_steady(\"LEONIDA_PHASES_WAKE_LATE\")", "crate::recording::wakes_late()"),
    ("subrender/wakes.rs", "wait: base + w.wait.target,", "wait: crate::recording::waits_through(base + w.wait.target),"),
    ("subrender/wakes.rs", "leonida_loader::", "leonida_native_loader::"),
    ("subrender/wakes.rs", "LEONIDA_PHASES_WAKE_LATE", "LEONIDA_NATIVE_PHASES_WAKE_LATE"),
    ("subrender/wakes.rs", "pub(super) fn", "pub fn"),
    ("list/notes/tape.rs", "use crate::object::This;", "pub type This = *const std::ffi::c_void;"),
    ("list/notes/tape.rs", "pub(super) ", "pub "),
    ("overlay/advisor.rs", "leonida_menu::input::function_name(MENU_KEY.load(Ordering::Relaxed))", "Some(format!(\"F{}\", MENU_KEY.load(Ordering::Relaxed).wrapping_sub(0x6F)))"),
];

/// Their modules, which are those of the usual engine; `<...>` is where the files are, `[...]` this crate's own `src/classic`. (A path of a module may be
/// made of nothing.)
const CLASSIC_MODULES: &str = r##"
#[path = "<color.rs>"]
pub mod color;
#[path = "<finish.rs>"]
pub mod finish;
pub mod frame {
    pub fn current() -> u64 {
        crate::render::frames::now()
    }
    #[path = "<frame/pacer.rs>"]
    pub mod pacer;
    pub mod steady {
        #[path = "<frame/steady/control.rs>"]
        mod control;
        include!("[steady.rs]");
    }
}
#[path = "<mvfg.rs>"]
pub mod mvfg;
#[path = "<xess.rs>"]
pub mod xess;
#[path = "<xefg.rs>"]
pub mod xefg;
#[path = "<mfg.rs>"]
pub mod mfg;
#[path = "<dlss/by_mode.rs>"]
pub mod by_mode;
#[path = "<dlssnr.rs>"]
pub mod dlssnr;
#[path = "<overlay/advisor.rs>"]
pub mod advisor;
pub mod firefly {
    #[path = "<firefly/temporal.rs>"]
    pub mod temporal;
}
#[path = "<subrender/wakes.rs>"]
pub mod wakes;
#[path = "<list/notes/tape.rs>"]
pub mod tape;
"##;

/// Puts them beside what else is made here. What they say of their own crate is of [`src/classic.rs`] here.
fn classic(out: &Path) {
    let from = Path::new("../../../crates/leonida-gpu/src");
    let to = out.join("classic");
    let slashes = |path: &Path| path.display().to_string().replace('\\', "/");
    let own = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it")).join("src/classic");
    for &(file, before) in CLASSIC {
        let path = OF_ANOTHER.iter().find(|(of, _)| *of == file).map_or(from, |(_, folder)| Path::new(folder)).join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let mut source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).replace('\r', "");
        for (_, there, here) in INSTEAD.iter().filter(|(of, ..)| *of == file) {
            assert!(source.contains(there), "{} has no `{there}` any more", path.display());
            source = source.replace(there, here);
        }
        if let Some(line) = before {
            let end = source.find(line).unwrap_or_else(|| panic!("{} has no `{line}` any more", path.display()));
            source.truncate(end);
            let name = Path::new(file).file_name().expect("a file").to_string_lossy();
            source += &format!("include!(\"{}/{name}\");\n", slashes(&own));
        }
        let tests = source.rfind("\n#[cfg(test)]\nmod tests").unwrap_or(source.len());
        let to = to.join(file);
        std::fs::create_dir_all(to.parent().expect("a folder")).expect("a folder for the usual engine's files");
        std::fs::write(to, source[..tests].replace("crate::", "crate::classic::")).expect("a file of the usual engine's");
    }
    let modules = CLASSIC_MODULES.replace("\"<", &format!("\"{}/", slashes(&to))).replace("\"[", &format!("\"{}/", slashes(&own))).replace(">\"", "\"").replace("]\")", "\")");
    std::fs::write(to.join("modules.rs"), modules).expect("writing modules.rs");
}

/// The text of the filters' program, for `shaders/finished.hlsl`.
fn filters(out: &Path) {
    std::fs::write(out.join("filters.hlsl"), format!("{}{}", color::HLSL, finish::hlsl())).expect("writing filters.hlsl");
}

/// Each program: its name, its source, the kind, where it begins, and what else it is compiled with.
const PROGRAMS: &[(&str, &str, &str, &str, &[&str])] = &[
    ("cas", "cas", "cs_6_0", "main", &[]),
    ("cas_hdr", "cas", "cs_6_0", "main", &["-DCAS_HDR=1"]),
    ("rcas", "rcas", "cs_6_0", "main", &[]),
    ("rcas_hdr", "rcas", "cs_6_0", "main", &["-DRCAS_HDR=1"]),
    ("nis", "nis", "cs_6_0", "main", &["-HV", "2018", "-DNIS_HDR_MODE=0", "-DNIS_CLAMP_OUTPUT=1"]),
    ("nis_hdr", "nis", "cs_6_0", "main", &["-HV", "2018", "-DNIS_HDR_MODE=1", "-DNIS_CLAMP_OUTPUT=0"]),
    ("estimate_keep", "estimate", "cs_6_6", "keep", &["-HV", "2018"]),
    ("estimate_mean", "estimate", "cs_6_6", "mean", &["-HV", "2018"]),
    ("estimate_place", "estimate", "cs_6_6", "place", &["-HV", "2018"]),
    ("estimate_gather", "estimate", "cs_6_6", "gather", &["-HV", "2018"]),
    ("estimate_gather_more", "estimate", "cs_6_6", "gather_more", &["-HV", "2018"]),
    ("estimate_raise", "estimate", "cs_6_6", "raise", &["-HV", "2018"]),
    ("estimate_clear_air", "estimate", "cs_6_6", "clear_air", &["-HV", "2018"]),
    ("estimate_reflect_light", "estimate", "cs_6_6", "reflect_light", &["-HV", "2018"]),
    ("estimate_bound_light", "estimate", "cs_6_6", "bound_light", &["-HV", "2018"]),
    ("estimate_neutral", "estimate", "cs_6_6", "neutral", &["-HV", "2018"]),
    ("estimate_nothing", "estimate", "cs_6_6", "nothing", &["-HV", "2018"]),
    ("estimate_measured", "estimate", "cs_6_6", "measured", &["-HV", "2018"]),
    ("estimate_corner", "estimate", "vs_6_6", "corner", &["-HV", "2018"]),
    ("estimate_mirror", "estimate", "ps_6_6", "mirror", &["-HV", "2018"]),
    ("glass_panes_look", "glass_panes", "cs_6_0", "main", &["-DLOOK"]),
    ("glass_panes_even", "glass_panes", "cs_6_0", "main", &[]),
    ("guides", "guides", "cs_6_0", "main", &[]),
    ("quad_mask", "quad_mask", "ps_6_0", "main", &[]),
    ("regeneration_split", "regeneration_split", "cs_6_0", "main", &[]),
    ("regeneration_compose", "regeneration_compose", "cs_6_0", "main", &[]),
    ("rays_triangles", "rays", "cs_6_6", "triangles", &[]),
    ("rays_corners", "rays", "cs_6_6", "corners", &[]),
    ("rays_positions", "rays", "cs_6_6", "positions", &[]),
    ("rays_instances", "rays", "cs_6_6", "instances", &[]),
    ("rays_places", "rays", "cs_6_6", "places", &[]),
    ("alike_corner", "alike", "vs_6_6", "corner", &[]),
    ("alike_surface", "alike", "vs_6_6", "surface", &[]),
    ("rectangles", "rectangles", "gs_6_0", "main", &[]),
    ("rectangles_c4_t2", "rectangles", "gs_6_0", "main", &["-DCOLOUR=float4", "-DFIRST=float2"]),
    ("noughts", "noughts", "cs_6_6", "main", &[]),
    ("exposure_by_day", "exposure_by_day", "cs_6_0", "main", &[]),
    ("hits", "hits", "cs_6_0", "main", &[]),
    ("hits_counted", "hits_counted", "cs_6_0", "main", &[]),
    ("rectangles_t2", "rectangles", "gs_6_0", "main", &["-DFIRST=float2"]),
    ("rectangles_t4", "rectangles", "gs_6_0", "main", &["-DFIRST=float4"]),
    ("rectangles_t4_t4", "rectangles", "gs_6_0", "main", &["-DFIRST=float4", "-DSECOND=float4"]),
    ("rr_energy", "rr_energy", "cs_6_0", "main", &[]),
    ("rr_energy_grain", "rr_energy", "cs_6_0", "main", &["-DGRAIN"]),
    ("rr_energy_wider", "rr_energy", "cs_6_0", "wider", &["-DGRAIN"]),
    ("rr_glass", "rr_glass", "cs_6_0", "main", &[]),
    ("rr_light", "rr_light", "cs_6_0", "main", &[]),
    ("clean", "clean", "cs_6_0", "main", &[]),
    ("drops", "drops", "cs_6_0", "main", &[]),
    ("rr_motion", "rr_motion", "cs_6_0", "main", &[]),
    ("rr_objects_take", "rr_objects", "cs_6_0", "take", &[]),
    ("rr_objects_ask", "rr_objects", "cs_6_0", "ask", &[]),
    ("rr_objects_pair", "rr_objects", "cs_6_0", "pair", &[]),
    ("rr_objects_reset", "rr_objects", "cs_6_0", "reset", &[]),
    ("rr_objects_keep", "rr_objects", "cs_6_0", "keep", &[]),
    ("rr_own", "rr_own", "cs_6_0", "main", &[]),
    ("rr_water", "rr_water", "cs_6_0", "main", &[]),
    ("sampler_places", "sampler_places", "cs_6_0", "main", &[]),
    ("screen_corner", "screen", "vs_6_6", "corner", &[]),
    ("screen_texel", "screen", "ps_6_6", "texel", &[]),
    ("screen_pane", "screen", "ps_6_6", "pane", &[]),
    ("screen_finished", "finished", "ps_6_6", "finished_texel", &["-HV", "2018"]),
    ("sheet_range", "sheet", "cs_6_6", "range", &[]),
    ("sheet_tile", "sheet", "cs_6_6", "tile", &[]),
    ("stretch", "stretch", "cs_6_0", "main", &[]),
    ("wake", "wake", "cs_6_0", "main", &[]),
    ("warp_edges", "warp_edges", "cs_6_0", "main", &[]),
    ("warp_field", "warp_field", "cs_6_0", "main", &[]),
    ("fgcar-0", "fgcar", "cs_6_0", "main", &["-DPASS=0"]),
    ("fgcar-1", "fgcar", "cs_6_0", "main", &["-DPASS=1"]),
    ("fgcar-2", "fgcar", "cs_6_0", "main", &["-DPASS=2"]),
    ("fgcar-3", "fgcar", "cs_6_0", "main", &["-DPASS=3"]),
    ("fgcar-4", "fgcar", "cs_6_0", "main", &["-DPASS=4"]),
    ("fgcar-5", "fgcar", "cs_6_0", "main", &["-DPASS=5"]),
    ("fgcar-6", "fgcar", "cs_6_0", "main", &["-DPASS=6"]),
    ("earlier_depth", "earlier_depth", "cs_6_0", "main", &[]),
    // (Exact: it asks for light that is no number.)
    ("fog_dots", "fog_dots", "cs_6_0", "main", &["-Gis"]),
    ("fog_even", "fog_even", "cs_6_0", "main", &[]),
    ("water_gather", "water_gather", "cs_6_0", "main", &[]),
    ("path_tracing_sun", "path_tracing/sun_shadow", "cs_6_6", "main", TRACED),
    ("path_tracing_contact", "path_tracing/contact", "cs_6_6", "main", TRACED),
    ("path_tracing_guide", "path_tracing/guide_fill", "cs_6_6", "main", TRACED),
    ("path_tracing_bounce", "path_tracing/bounce", "cs_6_6", "main", TRACED),
    ("0e90505eff274aa4", "programs/0e90505eff274aa4.compute", "cs_6_6", "main", OF_THE_GAME),
    ("0aa7934094794dbf", "programs/0aa7934094794dbf.compute", "cs_6_6", "main", OF_THE_GAME),
];
/// Those that trace rays for the light (`render/path_tracing`).
const TRACED: &[&str] = &["-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug"];
/// Those that stand in the place of one of the pack's (`render/renewed.rs`), as the pack's are made.
const OF_THE_GAME: &[&str] = &["-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", "-DLEONIDA_NATIVE_VIEW_HEAP_SIZE=1000000u"];

fn compiler() -> PathBuf {
    if let Some(named) = std::env::var_os("DXC").filter(|d| !d.is_empty()) {
        return named.into();
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let newest = std::fs::read_dir(kits).into_iter().flatten().flatten().map(|v| v.path().join(r"x64\dxc.exe")).filter(|p| p.is_file()).max();
    newest.unwrap_or_else(|| "dxc".into())
}

/// The compiler, beside which its libraries lie. On a Mac `DXC` names a script, and `DXC_EXE` what that runs (`tools/macos/dxc-wine.sh`).
fn compiler_itself(dxc: &Path) -> PathBuf {
    if cfg!(windows) {
        return dxc.to_owned();
    }
    std::env::var_os("DXC_EXE").filter(|d| !d.is_empty()).map_or_else(|| "../../../target/dxc/bin/x64/dxc.exe".into(), Into::into)
}

/// What is made of a source: its name, source, profile, where it begins, what else the compiler is told.
type Made = (&'static str, &'static str, &'static str, &'static str, &'static [&'static str]);

macro_rules! shorter {
    ($(($hash:literal, $stage:ident, $binds:literal, $nvidia:literal, $name:literal, $profile:literal, $source:literal, [$($more:literal),*] $(, [$($says:tt)*])?)),* $(,)?) => {
        &[$((concat!("shorter-", $name), concat!("shorter/", $source), $profile, "main", &["-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", $($more),*])),*]
    };
}

/// The programs of the lamps' shadow atlas, whose sources are the pack's: the five that trace, and the two filters.
const LAMPS: ([&str; 5], [&str; 2]) =
    (["96ccb14ef981fd85", "0e64f14fae060d04", "002e93a6cc2aa355", "dbdbf36298727135", "07c93bfb77fecebb"], ["b1eb5db361c10621", "c07823591d4c66c0"]);
const REPLACE: &str = "../../pack/shaders/replace";

/// Those as `render/renewed.rs` has them (`shadow_atlas_byte.hlsli`), each in the forms a pack may have it in: one that traces as it is, with every ray
/// a miss and, for AMD's and Intel's cards, with sound rays alone (`sound_rays.hlsli`), a filter with its views at registers and in the heap. What an AMD
/// card takes is there without the `fast` flag too (`-exact`); with it the rays' ends are looked at as well (`SOUND_ENDS`), as in the pack.
fn lamps(dxc: &Path, out: &Path) {
    println!("cargo:rerun-if-changed={REPLACE}");
    let traced = LAMPS.0.iter().flat_map(|hash| [(hash, "", "", ""), (hash, "-no-rays", "#include \"no_rays.hlsli\"\n", ""), (hash, "-sound", "#include \"sound_rays.hlsli\"\n", "-DSOUND_ENDS"),
        (hash, "-no-rays-exact", "#include \"no_rays.hlsli\"\n", "-Gis"), (hash, "-sound-exact", "#include \"sound_rays.hlsli\"\n", "-Gis")]);
    let filters = LAMPS.1.iter().flat_map(|hash| [(hash, "-tabled", "", "-DLEONIDA_NATIVE_PACK_TABLES"), (hash, "", "", ""), (hash, "-exact", "", "-Gis")]);
    for (hash, form, before, more) in traced.chain(filters) {
        let name = format!("lamps-{hash}{form}");
        let source = out.join(format!("{name}.hlsl"));
        std::fs::write(&source, format!("{before}#include \"{hash}.compute.hlsl\"\n")).expect("a source of the lamps' shadows");
        let run = Command::new(dxc)
            .args(["-nologo", "-T", "cs_6_6", "-E", "main"])
            .args(OF_THE_GAME)
            .arg("-DLEONIDA_NATIVE_PLAIN_LAMPS")
            .args(Some(more).filter(|more| !more.is_empty()))
            .args(["-I", REPLACE])
            .arg(&source)
            .arg("-Fo")
            .arg(out.join(format!("{name}.dxil")))
            .output()
            .unwrap_or_else(|e| panic!("{}: {e}; name the compiler in DXC", dxc.display()));
        assert!(run.status.success(), "{name}: {}", String::from_utf8_lossy(&run.stderr));
    }
}

/// The sun's ray traced shadows of the tiles whose leaves `LEONIDA_NATIVE_SUN_LEAVES` is about, and its forms of them (`render/renewed.rs`).
const SUN: [&str; 3] = ["7ec122fc9eedf367", "693d1d787d4a22eb", "ffd9788ba9fec033"];
const SUN_FORMS: [(&str, &str); 2] = [("checked", "SUN_LEAVES_CHECKED"), ("solid", "SUN_LEAVES_SOLID")];

/// Those: the pack's sources, compiled as an AMD card's pack has them (`-Gis`, sound rays alone), with `shaders/sun_leaves.hlsli` in the place of the test
/// they include. They are long: all at once.
fn sun_leaves(dxc: &Path, out: &Path) {
    const TEST: &str = "#include \"sun_uv_alpha.hlsli\"\n";
    println!("cargo:rerun-if-changed=shaders/sun_leaves.hlsli");
    std::thread::scope(|all| {
        for hash in SUN {
            let text = std::fs::read_to_string(format!("{REPLACE}/{hash}.compute.hlsl")).expect("the pack's source").replace('\r', "");
            assert_eq!(text.matches(TEST).count(), 1, "{hash}: the test of the leaves is not where it was");
            for (form, define) in SUN_FORMS {
                let text = text.replace(TEST, "#include \"sun_leaves.hlsli\"\n");
                all.spawn(move || {
                    let name = format!("sun-{hash}-{form}");
                    let source = out.join(format!("{name}.hlsl"));
                    std::fs::write(&source, format!("#define {define}\n#include \"sound_rays.hlsli\"\n{text}")).expect("a source of the sun's shadows");
                    let run = Command::new(dxc)
                        .args(["-nologo", "-T", "cs_6_6", "-E", "main"])
                        .args(OF_THE_GAME)
                        .args(["-Gis", "-I", REPLACE, "-I", "shaders"])
                        .arg(&source)
                        .arg("-Fo")
                        .arg(out.join(format!("{name}.dxil")))
                        .output()
                        .unwrap_or_else(|e| panic!("{}: {e}; name the compiler in DXC", dxc.display()));
                    assert!(run.status.success(), "{name}: {}", String::from_utf8_lossy(&run.stderr));
                });
            }
        }
    });
}

/// The game's programs in a shorter form (`render/shorter.rs`).
const SHORTER: &[Made] = include!("src/render/shorter/list.rs");
const SHORTER_PACKED: &[Made] = include!("src/render/shorter/packed.rs");

/// Stands among what the compiler is told of a program whose products and sums are to come out as they stand in its source (`-Gis`) and whose `mad`s may be
/// done in one step, as the game's are. The compiler knows all or nothing of that: `-Gis` marks the `mad`s too, and NVIDIA's cards then take two steps.
const FUSED: &str = "@fused";

/// Begins what says where the outputs of a mesh program go, one behind the other as its source has them: `@at 0.0 1.0 3.1`, register and first component. The
/// compiler leaves no gaps; the pack's packed forms have them, and both sides of a pipeline have to agree on the registers.
const PLACED: &str = "@at ";

/// Does to the program what [`FUSED`] and [`PLACED`] ask for, by its listing.
fn mended(dxc: &Path, program: &Path, more: &[&str]) -> Result<(), String> {
    let said = Command::new(dxc).arg("-dumpbin").arg(program).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&said.stdout).replace('\r', "");
    let fuse = more.contains(&FUSED);
    let mut places: Vec<(&str, &str)> = more.iter().filter_map(|m| m.strip_prefix(PLACED)).flat_map(str::split_whitespace).filter_map(|p| p.split_once('.')).collect();
    places.reverse();
    let (mut out, mut many) = (String::with_capacity(text.len()), 0);
    for line in text.lines() {
        // An output: `!n = !{i32 number, !"NAME", i8 type, i8 meaning, !indices, i8 how, i32 rows, i8 components, i32 register, i8 first component, ...}`.
        // (They stand in the listing in the order of their numbers.)
        let of_it: Vec<&str> = line.split(", ").collect();
        if let [_, name, kind, _, _, _, _, _, register, first, ..] = of_it[..] && line.starts_with('!') && name.starts_with("!\"") && kind.starts_with("i8 ") && !places.is_empty() {
            let (to, at) = places.pop().unwrap();
            let (to, at) = (format!("i32 {to}"), format!("i8 {at}"));
            if !(register.starts_with("i32 ") && first.starts_with("i8 ")) {
                return Err(format!("what is this output? {line}"));
            }
            let mut of_it = of_it;
            (of_it[8], of_it[9]) = (&to, &at);
            out += &of_it.join(", ");
            out.push('\n');
            continue;
        }
        match line.split_once(", !dx.precise !").filter(|_| fuse && line.contains("@dx.op.tertiary.f32(i32 46,")) {
            Some((before, behind)) => {
                many += 1;
                out.extend([before, behind.trim_start_matches(|c: char| c.is_ascii_digit())]);
            }
            None => out += line,
        }
        out.push('\n');
    }
    if fuse && many == 0 {
        return Err("no `mad` of it was marked".to_owned());
    }
    if !places.is_empty() {
        return Err(format!("{} places for outputs are left over", places.len()));
    }
    std::fs::write(program, assembled::assembled(dxc, &out)?).map_err(|e| e.to_string())
}

fn programs(out: &Path) {
    println!("cargo:rerun-if-changed=shaders");
    println!("cargo:rerun-if-changed=../../../crates/leonida-gpu/src/fgcar.hlsl");
    println!("cargo:rerun-if-changed=src/render/shorter/list.rs");
    println!("cargo:rerun-if-changed=src/render/shorter/packed.rs");
    println!("cargo:rerun-if-env-changed=DXC");
    let (dxc, next, failed) = (compiler(), AtomicUsize::new(0), Mutex::new(Vec::new()));
    // (For tests alone, which ask it what stands in a program: `render/shorter/listing.rs`.)
    println!("cargo:rustc-env=LEONIDA_NATIVE_DXC={}", dxc.display());
    println!("cargo:rerun-if-env-changed=DXC_EXE");
    let itself = compiler_itself(&dxc);
    #[cfg(not(windows))]
    let itself = PathBuf::from(assembled::there(&itself));
    println!("cargo:rustc-env=LEONIDA_NATIVE_DXC_ITSELF={}", itself.display());
    // (Without its switch a form for the quad mask is the plain one: it leaves no pixel out, and reads its words at other rows.)
    for (name, .., more) in SHORTER {
        assert_eq!(name.contains("quad-mask"), more.iter().any(|m| m.starts_with("-DQUAD")), "{name}: a form for the quad mask has its switch, and no other form has");
    }
    // (One of them may stand in several programs of the game: it is made once.)
    let mut all: Vec<&Made> = PROGRAMS.iter().chain(SHORTER).chain(SHORTER_PACKED).collect();
    all.sort_by_key(|made| made.0);
    all.dedup_by(|made, before| {
        assert!(made.0 != before.0 || *made == *before, "{}: two programs of one name", made.0);
        made.0 == before.0
    });
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some((name, source, kind, begins, more)) = all.get(next.fetch_add(1, Relaxed)) {
                    let run = Command::new(&dxc)
                        .args(["-nologo", "-T", kind, "-E", begins])
                        .args(more.iter().filter(|m| !m.starts_with('@')))
                        .args(["-I", "shaders/programs", "-I"])
                        .arg(out)
                        .arg("-Fo")
                        .arg(out.join(format!("{name}.dxil")))
                        .arg(format!("shaders/{}.hlsl", source.trim_end_matches(".hlsl")))
                        .output();
                    match run {
                        Ok(run) if run.status.success() && more.iter().any(|m| m.starts_with('@')) => {
                            if let Err(e) = mended(&dxc, &out.join(format!("{name}.dxil")), more) {
                                failed.lock().unwrap().push(format!("{name}: {e}"));
                            }
                        }
                        Ok(run) if run.status.success() => {}
                        Ok(run) => failed.lock().unwrap().push(format!("{name}: {}", String::from_utf8_lossy(&run.stderr))),
                        Err(e) => failed.lock().unwrap().push(format!("{}: {e}; name the compiler in DXC", dxc.display())),
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "programs for the card:\n{}", failed.join("\n"));
    lamps(&dxc, out);
    sun_leaves(&dxc, out);
}

/// Lists that are handed in when it is built, for they are not kept in the source: `LEONIDA_NATIVE_USUAL=<file>`, the names of what runs usually draw
/// with (`render/usual.rs`, whose tests make the file), and `LEONIDA_NATIVE_ELSEWHERE=<file>`, pipelines met on other PCs (`render/created.rs`). Without
/// them there are none.
fn handed_in(out: &Path) {
    let given = |variable: &str, to: &str| {
        println!("cargo:rerun-if-env-changed={variable}");
        let list = match std::env::var_os(variable).filter(|file| !file.is_empty()) {
            Some(file) => {
                println!("cargo:rerun-if-changed={}", Path::new(&file).display());
                std::fs::read(&file).unwrap_or_else(|e| panic!("{variable}: {}: {e}", Path::new(&file).display()))
            }
            None => Vec::new(),
        };
        std::fs::write(out.join(to), &list).unwrap_or_else(|e| panic!("writing {to}: {e}"));
        list
    };
    assert!(given("LEONIDA_NATIVE_USUAL", "usual.bin").len().is_multiple_of(16), "LEONIDA_NATIVE_USUAL is no list of names");
    let elsewhere = given("LEONIDA_NATIVE_ELSEWHERE", "elsewhere.bin");
    assert!(elsewhere.is_empty() || elsewhere.starts_with(b"LNPSOS01"), "LEONIDA_NATIVE_ELSEWHERE is no list of pipelines");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(leonida_native_profile_train)");
    println!("cargo:rerun-if-env-changed=LEONIDA_NATIVE_PROFILE_TRAIN");
    if std::env::var("LEONIDA_NATIVE_PROFILE_TRAIN").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=leonida_native_profile_train");
    }
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    classic(&out);
    filters(&out);
    programs(&out);
    handed_in(&out);
}
