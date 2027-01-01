//! Compiles our own HLSL (`shaders/replace` of an earlier port) for the programs we wrote ourselves, so that a player's PC needs no compiler.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[path = "../../build_support/dxc_path.rs"]
#[allow(dead_code, reason = "Mandy's own build uses all of it")]
mod dxc_path;

#[path = "../../../../build_support/identity.rs"]
mod identity;

fn dxc() -> PathBuf {
    let named = std::env::var_os("DXC").filter(|d| !d.is_empty());
    if let Some(named) = named.as_ref().filter(|n| !dxc_path::is_bare(n)) {
        return named.into();
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let newest = std::fs::read_dir(kits).into_iter().flatten().flatten().map(|v| v.path().join(r"x64\dxc.exe")).filter(|p| p.is_file()).max();
    if let (None, Some(kit)) = (&named, newest) {
        return kit;
    }
    let name = named.unwrap_or_else(|| "dxc".into());
    let (path, ext) = (std::env::var_os("PATH").unwrap_or_default(), std::env::var("PATHEXT").unwrap_or_default());
    dxc_path::on_path(&name, &path, Some(ext.as_str()), Path::is_file).unwrap_or_else(|| name.into())
}

/// Of the program that says which pixels get a ray of the reflections, for its raw form (origin: NOTICE.md):
/// how likely one is stands against a pattern that moves with the frames, and in the raw form only what is certain gets one.
const RAW: (&str, &str, &str) = ("f0c91b4d2578f5bf.compute", "return max(t2, t1) > ign;", "return max(t2, t1) >= 1.0f;");

/// The forms with typed counts, and the header in front of each: every ray as it is, sound rays alone, no ray.
const TYPED: [(&str, &str); 3] = [(".typed", ""), (".sound.typed", "sound_rays.hlsli"), (".no-rays.typed", "no_rays.hlsli")];

/// The forms a source of ours is compiled in.
struct Job<'a> {
    name: String,
    from: &'a Path,
    /// Its views at registers.
    tabled: bool,
    raw: bool,
    /// Without the `fast` flag on any operation (`-Gis`), for a Radeon (`emit::exact_replacements`).
    exact: bool,
    /// The header in front of it, if any: `no_rays.hlsli`, whose rays all miss, for a card that refuses a program that traces, and
    /// `sound_rays.hlsli`, which keeps a ray without a place or a way from the card, for a Radeon and an Intel card. Where the
    /// floats are fast it looks at the ray's ends too (`SOUND_ENDS`): not in an exact build, which stays what the Radeons have.
    behind: &'static str,
    /// With its counts in the title's buffers of a format through typed views (`TYPED_COUNTS`, `heap_atomics.hlsli`), for an Intel card.
    typed: bool,
}

fn main() {
    println!("cargo:rerun-if-changed=../../../../build_support/identity.rs");
    identity::identity("rustc-link-arg-bins", "make-pack.exe", "Mandy: prepares the game's shaders for this PC's card");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let dxc = dxc();
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-env-changed=DXC");
    // (`<hash>.<stage>.hlsl` alone: `.rooted.hlsl` is for lists behind root views, which this port has not.)
    let mut sources: Vec<(String, PathBuf)> = std::fs::read_dir(&root)
        .expect("shaders/replace")
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.strip_suffix(".hlsl")?.to_owned(), e.path())))
        .filter(|(name, _)| name.split('.').count() == 2)
        .collect();
    sources.sort();
    // One whose `.tabled` file says `alone` is there with its views at registers alone: every form of it is that one, and exact, unless it says `fast` too.
    let says = |name: &str, word: &str| std::fs::read_to_string(root.join(format!("{name}.tabled"))).is_ok_and(|text| text.lines().any(|line| line.trim() == word));
    let alone = |name: &str| says(name, "alone");
    let alone_exact = |name: &str| alone(name) && !says(name, "fast");
    // Each as it is, and those with a `.tabled` file with their views at registers too.
    let mut jobs: Vec<Job> = sources.iter().map(|(name, from)| Job { name: name.clone(), from, tabled: alone(name), raw: false, exact: alone_exact(name), typed: false, behind: "" }).collect();
    jobs.extend(sources.iter().filter(|(name, _)| root.join(format!("{name}.tabled")).is_file()).map(|(name, from)| Job { name: format!("{name}.tabled"), from, tabled: true, raw: false, exact: alone_exact(name), typed: false, behind: "" }));
    // And those that trace once more without, and with sound rays alone.
    let traces = |name: &str| root.join(format!("{name}.views")).is_file();
    for (form, behind) in [("no-rays", "no_rays.hlsli"), ("sound", "sound_rays.hlsli")] {
        jobs.extend(sources.iter().filter(|(name, _)| traces(name)).map(|(name, from)| Job { name: format!("{name}.{form}"), from, tabled: false, raw: false, exact: false, typed: false, behind }));
    }
    // And all of them once more for a Radeon: exact, with sound rays alone where one traces, and those that trace without rays.
    jobs.extend(sources.iter().map(|(name, from)| Job { name: format!("{name}.exact"), from, tabled: alone(name), raw: false, exact: !alone(name) || alone_exact(name), typed: false, behind: if traces(name) { "sound_rays.hlsli" } else { "" } }));
    jobs.extend(sources.iter().filter(|(name, _)| traces(name)).map(|(name, from)| Job { name: format!("{name}.no-rays.exact"), from, tabled: false, raw: false, exact: true, typed: false, behind: "no_rays.hlsli" }));
    // And those that count in the title's buffers of a format, for an Intel card: as they are, with sound rays alone, and without rays.
    let counts = |from: &Path| std::fs::read_to_string(from).expect("a source").contains("#include \"heap_atomics.hlsli\"");
    for (name, from) in sources.iter().filter(|(_, from)| counts(from)) {
        assert!(traces(name) && !root.join(format!("{name}.tabled")).is_file(), "{name}: one that counts and traces nothing, or has its views at registers, wants forms of its own");
        for (form, behind) in TYPED {
            jobs.push(Job { name: format!("{name}{form}"), from, tabled: false, raw: false, exact: false, typed: true, behind });
        }
    }
    let raw: Vec<Job> = jobs.iter().filter(|j| j.name.starts_with(RAW.0) && !j.exact).map(|j| Job { name: format!("{}.raw", j.name), raw: true, ..*j }).collect();
    assert!(!raw.is_empty(), "{} is not there for its raw form", RAW.0);
    jobs.extend(raw);
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(Job { name, from, tabled, raw, exact, behind, typed }) = jobs.get(next.fetch_add(1, Relaxed)) {
                    let profile = match name.split('.').nth(1).expect("two parts") {
                        "compute" => "cs_6_6",
                        "pixel" => "ps_6_6",
                        "vertex" => "vs_6_6",
                        "mesh" => "ms_6_6",
                        other => panic!("{name}: stage {other}"),
                    };
                    let to = out.join(format!("{name}.dxil"));
                    // (What an earlier port's ray programs count for its log: nobody binds a place for that here.)
                    let text = std::fs::read_to_string(from).expect("a source");
                    let kept: String = text.lines().filter(|l| !l.trim_start().starts_with("rt_counts.") && !l.contains("rt_counts : register(u252")).map(|l| l.to_owned() + "\n").collect();
                    let kept = if *raw {
                        assert_eq!(kept.matches(RAW.1).count(), 1, "{name}: the place of its raw form");
                        kept.replace(RAW.1, RAW.2)
                    } else {
                        kept
                    };
                    let kept = if behind.is_empty() { kept } else { format!("#include \"{behind}\"\n{kept}") };
                    let ends = *behind == "sound_rays.hlsli" && !exact;
                    let source = out.join(format!("{name}.hlsl"));
                    std::fs::write(&source, kept).expect("a source without its counts");
                    let run = Command::new(&dxc)
                        .args(["-nologo", "-T", profile, "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", "-DLEONIDA_NATIVE_VIEW_HEAP_SIZE=1000000u"])
                        .args(tabled.then_some("-DLEONIDA_NATIVE_PACK_TABLES"))
                        .args(exact.then_some("-Gis"))
                        .args(ends.then_some("-DSOUND_ENDS"))
                        .args(typed.then_some("-DTYPED_COUNTS"))
                        .arg("-I")
                        .arg(&root)
                        .arg(&source)
                        .arg("-Fo")
                        .arg(&to)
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
    assert!(failed.is_empty(), "our programs:\n{}", failed.join("\n"));
    // All their code as one file, and where each has its own in it. As it is, not deflated: a program of which most is packed is what
    // an antivirus takes for one that hides something, and one took this for it. The archive of a release packs it anyway.
    let mut all: Vec<u8> = Vec::new();
    // (The same code once: a program of one form names it three times.)
    let mut there: std::collections::HashMap<Vec<u8>, String> = std::collections::HashMap::new();
    let mut put = |name: String| {
        let code = std::fs::read(out.join(format!("{name}.dxil"))).expect("a compiled program");
        let place = there.entry(code).or_insert_with_key(|code| {
            all.extend(code);
            format!("&all[{}..{}]", all.len() - code.len(), all.len())
        });
        place.clone()
    };
    let mut list = String::from("fn ours(all: &'static [u8]) -> Vec<Ours> {\n    vec![\n");
    for (name, _) in &sources {
        let (hash, stage) = name.split_once('.').expect("two parts");
        // (The form with its views at registers, where the program has one.)
        let tabled = match root.join(format!("{name}.tabled")).is_file() {
            true => format!("Some({})", put(format!("{name}.tabled"))),
            false => "None".to_owned(),
        };
        let text = |kind: &str| {
            let at = root.join(format!("{name}.{kind}"));
            if at.is_file() { format!("Some(include_str!({at:?}))") } else { "None".to_owned() }
        };
        let mut raw = |form: &str| match name == RAW.0 && jobs.iter().any(|j| j.name == format!("{name}{form}")) {
            true => format!("Some({})", put(format!("{name}{form}"))),
            false => "None".to_owned(),
        };
        let raw = format!("[{}, {}]", raw(".raw"), raw(".tabled.raw"));
        let mut traced = |form: &str| match traces(name) {
            true => format!("Some({})", put(format!("{name}.{form}"))),
            false => "None".to_owned(),
        };
        let (no_rays, sound, no_rays_exact) = (traced("no-rays"), traced("sound"), traced("no-rays.exact"));
        let (code, exact) = (put(name.clone()), put(format!("{name}.exact")));
        let typed = match jobs.iter().any(|j| j.typed && j.name.starts_with(name.as_str())) {
            true => format!("Some([{}])", TYPED.map(|(form, _)| put(format!("{name}{form}"))).join(", ")),
            false => "None".to_owned(),
        };
        list += &format!("        Ours {{ hash: 0x{hash}, stage: {stage:?}, code: {code}, views: {}, interface: {}, tabled: {tabled}, raw: {raw}, no_rays: {no_rays}, sound: {sound}, exact: {exact}, no_rays_exact: {no_rays_exact}, typed: {typed}, registers: {} }},\n", text("views"), text("interface"), text("tabled"));
    }
    list += "    ]\n}\n";
    std::fs::write(out.join("ours.bin"), all).expect("our programs");
    std::fs::write(out.join("ours.rs"), list).expect("the list of our programs");
}
