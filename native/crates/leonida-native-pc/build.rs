//! Compiles the programs of `shaders/` for the card (HLSL of ours, which `render/` has in it), with Microsoft's compiler: `DXC` names it, else the
//! newest one of the Windows SDK is taken, which signs what it makes.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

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
    ("guides", "guides", "cs_6_0", "main", &[]),
    ("quad_mask", "quad_mask", "ps_6_0", "main", &[]),
    ("rays_triangles", "rays", "cs_6_6", "triangles", &[]),
    ("rays_corners", "rays", "cs_6_6", "corners", &[]),
    ("rays_positions", "rays", "cs_6_6", "positions", &[]),
    ("rays_instances", "rays", "cs_6_6", "instances", &[]),
    ("rectangles", "rectangles", "gs_6_0", "main", &[]),
    ("rectangles_c4_t2", "rectangles", "gs_6_0", "main", &["-DCOLOUR=float4", "-DFIRST=float2"]),
    ("rectangles_t2", "rectangles", "gs_6_0", "main", &["-DFIRST=float2"]),
    ("rectangles_t4", "rectangles", "gs_6_0", "main", &["-DFIRST=float4"]),
    ("rectangles_t4_t4", "rectangles", "gs_6_0", "main", &["-DFIRST=float4", "-DSECOND=float4"]),
    ("rr_energy", "rr_energy", "cs_6_0", "main", &[]),
    ("rr_glass", "rr_glass", "cs_6_0", "main", &[]),
    ("rr_light", "rr_light", "cs_6_0", "main", &[]),
    ("rr_motion", "rr_motion", "cs_6_0", "main", &[]),
    ("rr_objects_take", "rr_objects", "cs_6_0", "take", &[]),
    ("rr_objects_ask", "rr_objects", "cs_6_0", "ask", &[]),
    ("rr_objects_pair", "rr_objects", "cs_6_0", "pair", &[]),
    ("rr_objects_reset", "rr_objects", "cs_6_0", "reset", &[]),
    ("rr_objects_keep", "rr_objects", "cs_6_0", "keep", &[]),
    ("rr_own", "rr_own", "cs_6_0", "main", &[]),
    ("rr_skin", "rr_skin", "cs_6_0", "main", &[]),
    ("rr_water", "rr_water", "cs_6_0", "main", &[]),
    ("sampler_places", "sampler_places", "cs_6_0", "main", &[]),
    ("screen_corner", "screen", "vs_6_6", "corner", &[]),
    ("screen_texel", "screen", "ps_6_6", "texel", &[]),
    ("screen_pane", "screen", "ps_6_6", "pane", &[]),
    ("sheet_range", "sheet", "cs_6_6", "range", &[]),
    ("sheet_tile", "sheet", "cs_6_6", "tile", &[]),
    ("stretch", "stretch", "cs_6_0", "main", &[]),
    ("wake", "wake", "cs_6_0", "main", &[]),
    ("warp_edges", "warp_edges", "cs_6_0", "main", &[]),
    ("warp_field", "warp_field", "cs_6_0", "main", &[]),
    ("0e90505eff274aa4", "programs/0e90505eff274aa4.compute", "cs_6_6", "main", OF_THE_GAME),
    ("0aa7934094794dbf", "programs/0aa7934094794dbf.compute", "cs_6_6", "main", OF_THE_GAME),
];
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

fn programs(out: &Path) {
    println!("cargo:rerun-if-changed=shaders");
    println!("cargo:rerun-if-env-changed=DXC");
    let (dxc, next, failed) = (compiler(), AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some((name, source, kind, begins, more)) = PROGRAMS.get(next.fetch_add(1, Relaxed)) {
                    let run = Command::new(&dxc)
                        .args(["-nologo", "-T", kind, "-E", begins])
                        .args(*more)
                        .args(["-I", "shaders/programs", "-Fo"])
                        .arg(out.join(format!("{name}.dxil")))
                        .arg(format!("shaders/{source}.hlsl"))
                        .output();
                    match run {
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
}

/// `LEONIDA_NATIVE_USUAL=<file>`: the names of what runs usually draw with (`render/usual.rs`, whose tests make the file). Without it there are none.
fn usual(out: &Path) {
    println!("cargo:rerun-if-env-changed=LEONIDA_NATIVE_USUAL");
    let names = match std::env::var_os("LEONIDA_NATIVE_USUAL").filter(|file| !file.is_empty()) {
        Some(file) => {
            println!("cargo:rerun-if-changed={}", Path::new(&file).display());
            std::fs::read(&file).unwrap_or_else(|e| panic!("LEONIDA_NATIVE_USUAL: {}: {e}", Path::new(&file).display()))
        }
        None => Vec::new(),
    };
    assert!(names.len().is_multiple_of(16), "LEONIDA_NATIVE_USUAL is no list of names");
    std::fs::write(out.join("usual.bin"), names).expect("writing usual.bin");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(leonida_native_profile_train)");
    println!("cargo:rerun-if-env-changed=LEONIDA_NATIVE_PROFILE_TRAIN");
    if std::env::var("LEONIDA_NATIVE_PROFILE_TRAIN").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=leonida_native_profile_train");
    }
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    programs(&out);
    usual(&out);
}
