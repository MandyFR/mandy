//! Exports the two data symbols the D3D12 loader reads to pick the Agility
//! SDK's runtime (`src/agility.rs`), and compiles the replacement shaders.
//!
//! The replacement shaders (`shaders/replace/`, its `README.md`) go to
//! `target/shader-replace/`, compiled; the layer loads that folder from
//! beside the executable (from `target\<profile>\`, one level up) or the
//! one `LEONIDA_SHADER_REPLACE` names. They are compiled
//! here so that no build of the program leaves them out or behind their
//! sources: each `<16 hex>.<stage>.hlsl` into `<16 hex>.<stage>.dxil` when
//! that is missing or older than the source, any include (`*.hlsli`, `*.h`
//! under `shaders/`), or the compiler; and a `.views` or `.interface` file, and
//! the files of a replacement's promoted bindings (`.cbvs`, `.srvs`, `.tsrvs`,
//! `.tuavs`: `crates/leonida-gpu/src/shader_replace.rs`, `Promoted`), beside a
//! source of the same name are copied beside the output. A file that fails,
//! is misnamed, or names no source, and a subdirectory under
//! `shaders/replace`, fails the build. A source that names
//! `LEONIDA_HLSL_COMMITTED_GUARD` (its ray queries' committed hit getters read
//! only on a committed triangle hit) is also compiled with it defined 0 into
//! `committed-unguarded/` (and its `heap-2097152/`): the reads as they were
//! before, which the layer takes with `LEONIDA_HLSL_COMMITTED_GUARD=0`. A source
//! with one of the switches of `crates/leonida-gpu/src/title_forms.rs` likewise,
//! into the folder named there. And every replacement a Radeon runs under Windows
//! is compiled once more with `-Gis` into `exact/` (`EXACT` there), behind `shaders/replace/sound_rays.hlsli` where it traces. One that traces is compiled once more too, for the
//! cards that take no ray query, with rays that all miss (`shaders/replace/no_rays.hlsli`) into `no-rays/` (`NO_RAYS`), and once for
//! an Intel card under Windows and a Radeon under Wine, behind `sound_rays.hlsli` with their fast floats, into `sound-rays/` (`SOUND`).
//! A compiled file of an older source, or of a variant its source no longer
//! has, is taken out of the folder, which a release is made of.
//!
//! A retired replacement's source (`crates/leonida-gpu/src/retired_shaders.rs`,
//! which the loader shares) is kept but not compiled. The folder also gets
//! [`ATLAS_MARK`]: its shadow atlas programs write the layer's layout.
//! [`MADE_LIST`] beside it names every file made: the layer takes no other.
//!
//! The compiler is dxc: the one `DXC` names, else on a Windows host the
//! newest of the Windows Kits, else `dxc` on the path. Flags: `-O3` (dxc's
//! default, stated); validation on, which also writes the container's hash
//! (native D3D12 refuses a container without one outside developer mode);
//! `-Qstrip_reflect` drops the reflection part, which no runtime reads;
//! `-Qstrip_debug` defensively ensures no debug container section is emitted
//! (without `-Zi`/`-Zs`, current SDK 10.0.26100 emits none, keeping `.dxil`
//! outputs byte-for-byte identical).
//!
//! The script runs again when anything under `shaders/` changes, when the
//! resolved dxc.exe does, and when the output folder does: a compiled file
//! taken out of it (to see a fault go with a replacement) is put back by the
//! next build. A build that wrote into that folder is therefore followed by
//! one more run of the script, which writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

/// The commit the program is built from, for the first line of its log
/// (`src/header.rs`): `LEONIDA_COMMIT` where the build sets it (a source
/// archive has no repository), else what git says of the checkout, with
/// `-dirty` when tracked files differ from it. "unknown" without either.
fn source_commit() {
    println!("cargo:rerun-if-env-changed=LEONIDA_COMMIT");
    println!("cargo:rerun-if-env-changed=LEONIDA_BUILD");
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").args(args).output().ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        (out.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
    };
    // A commit or a checkout moves HEAD's log (a linked worktree has its own).
    for file in ["HEAD", "logs/HEAD"] {
        if let Some(path) = git(&["rev-parse", "--git-path", file]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let commit = std::env::var("LEONIDA_COMMIT").ok().filter(|c| !c.trim().is_empty()).or_else(|| {
        let commit = git(&["rev-parse", "--short=12", "HEAD"])?;
        let dirty = Command::new("git").args(["diff", "--quiet", "HEAD"]).status().is_ok_and(|s| !s.success());
        Some(if dirty { format!("{commit}-dirty") } else { commit })
    });
    let commit = commit.unwrap_or_else(|| "unknown".to_owned());
    let commit: String = commit.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')).collect();
    println!("cargo:rustc-env=LEONIDA_COMMIT_BUILT={commit}");
    // And when that commit was made (seconds since 1970), which tells the shader cache's generations
    // of an older source from a newer one (`leonida_gpu::shader_cache::set_source_time`). `LEONIDA_COMMIT_TIME`
    // where the build sets it, else git's; empty without either (the program's own file time is then taken).
    println!("cargo:rerun-if-env-changed=LEONIDA_COMMIT_TIME");
    let time = std::env::var("LEONIDA_COMMIT_TIME")
        .ok()
        .filter(|t| t.trim().parse::<u64>().is_ok())
        .or_else(|| git(&["log", "-1", "--format=%ct", "HEAD"]).filter(|t| t.parse::<u64>().is_ok()))
        .unwrap_or_default();
    println!("cargo:rustc-env=LEONIDA_COMMIT_TIME_BUILT={}", time.trim());
}

#[path = "build_support/shader_sources.rs"]
mod shader_sources;
use shader_sources::{prune, source_files};

#[path = "../../build_support/identity.rs"]
mod identity;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build_support/identity.rs");
    identity::identity("rustc-link-arg-bins", "leonida.exe", "Mandy: runs the game");
    // The shaders go into this checkout's own folder (`.cargo/config.toml`).
    println!("cargo:rerun-if-env-changed=MANDY_SOURCE_TREE");
    source_commit();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKVersion,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKPath,DATA");
        // A `winmm.dll` proxy beside the program is loaded by `mods::load_all`,
        // not while Windows starts the process: mods that read the host's
        // name then see `LEONIDA_HOST_NAME` (`src/host_name.rs`).
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winmm.dll");
        // Windows reads `D3D12SDKVersion` when `d3d12.dll` is loaded: on
        // its first use, after `agility::choose` set it in `main`.
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:d3d12.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    replacements();
}

include!("../../crates/leonida-gpu/src/retired_shaders.rs");
include!("../../crates/leonida-gpu/src/title_forms.rs");

/// The switch of the committed-read guard, and the folder of the programs compiled without it.
const COMMITTED_GUARD: (&str, &str) = ("LEONIDA_HLSL_COMMITTED_GUARD", "committed-unguarded");

/// The list of the files made here, one path in the folder a line
/// (`crates/leonida-gpu/src/shader_replace.rs`, `MADE_LIST`).
const MADE_LIST: &str = "made-files";

/// The file the loader requires beside the seven programs of the local shadow
/// atlas (`shader_replace::ATLAS_MARK`): their sources write the atlas as the
/// translations do, `round(63 sqrt(v)) << 2 | min(class, 3)`. The folder of an
/// older package, whose files wrote `min(class, 3) << 6 | ...`, has none.
const ATLAS_MARK: &str = "shadow-atlas-layout";

/// The subdirectories of `shaders/replace` compiled, each into the output's subdirectory of the same
/// name: the raw versions of the shadows' programs (`crates/leonida-gpu/src/raw_shadows.rs`), and the
/// mesh programs a switch asks for (`shader_replace.rs`, `MESHES`).
const APART: [&str; 2] = ["raw", "meshes"];

/// Whether the source `<stem>.hlsl` is kept out of the build: retired.
fn not_compiled(stem: &str) -> bool {
    RETIRED.contains(&stem)
}

/// A replacement's stage names and dxc's target profiles.
const STAGES: [(&str, &str); 4] = [("compute", "cs_6_6"), ("pixel", "ps_6_6"), ("vertex", "vs_6_6"), ("mesh", "ms_6_6")];

/// The target profile of a file named `<16 hex>.<stage>` (without its
/// extension); `None` for any other name.
fn profile(name: &str) -> Option<&'static str> {
    let (hash, stage) = name.split_once('.')?;
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    STAGES.iter().find(|(s, _)| *s == stage).map(|(_, p)| *p)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Walks `dir` for the shaders' inputs: a rerun line for every file the
/// compile reads (sources, includes, and the `.views`/`.interface` copies),
/// and the newest include's modification time, since every `.hlsl` output
/// depends on any include.
fn shader_inputs(dir: &Path, newest: &mut Option<SystemTime>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            shader_inputs(&path, newest);
            continue;
        }
        let Some(kind) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !matches!(kind, "hlsl" | "hlsli" | "h" | "views" | "interface" | "cbvs" | "srvs" | "tsrvs" | "tuavs") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        if matches!(kind, "hlsli" | "h") {
            *newest = (*newest).max(modified(&path));
        }
    }
}

fn dxc() -> PathBuf {
    if let Some(named) = std::env::var_os("DXC").filter(|d| !d.is_empty()) {
        return named.into();
    }
    #[cfg(windows)]
    {
        let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
            .into_iter()
            .flatten()
            .flatten()
            .map(|version| version.path().join("x64").join("dxc.exe"))
            .filter(|exe| exe.is_file())
            .collect();
        found.sort();
        if let Some(newest) = found.pop() {
            return newest;
        }
    }
    "dxc".into()
}

/// What a program is compiled as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// As its source has it.
    Own,
    /// Without the `fast` flag ([`EXACT`]).
    Exact,
    /// As its source has it, and the card gets sound rays alone ([`SOUND`]).
    Sound,
    /// Without the `fast` flag, and its rays all miss ([`NO_RAYS`]).
    NoRays,
}

/// The header that puts rays which all miss in the place of the card's.
const MISSING_RAYS: &str = "no_rays.hlsli";
/// The one that keeps a ray without a place or a way from the card, ahead of what a Radeon takes ([`EXACT`]) and of what an Intel card does ([`SOUND`]).
const SOUND_RAYS: &str = "sound_rays.hlsli";
/// Its switch for builds with fast floats: the ends of a ray are looked at too. (Not for [`EXACT`]: what those ask of the ends holds, and with it every
/// Radeon would make its programs again.)
const SOUND_ENDS: &str = "-DSOUND_ENDS";

/// Whether the replacement source `source` of the folder `dir` traces, itself or in a header of that folder.
fn traces(source: &str, dir: &Path) -> bool {
    let asks = |text: &str| text.lines().any(|line| !line.trim_start().starts_with("//") && line.contains("RayQuery<"));
    let mut headers = source.lines().filter_map(|line| line.trim_start().strip_prefix("#include")?.trim().strip_prefix('"')?.split('"').next());
    asks(source) || headers.any(|name| std::fs::read_to_string(dir.join(name)).is_ok_and(|text| asks(&text)))
}

/// One file compiled; written beside the output and renamed, so a reader
/// never sees half a file, and on failure the old output stays.
#[allow(clippy::too_many_arguments)]
fn compile(
    dxc: &Path,
    from: &Path,
    to: &Path,
    profile: &str,
    heap_size: Option<u32>,
    opt_flag: &str,
    off: Option<&str>,
    form: Form,
) -> Result<(), String> {
    let part = to.with_extension("dxil.part");
    // (dxc has no switch for a header ahead of the source: a file of two lines names both, beside the output.)
    let ahead = to.with_extension("hlsl.part");
    let header = match form {
        Form::Own => None,
        Form::Exact => std::fs::read_to_string(from).is_ok_and(|text| traces(&text, from.parent().unwrap_or(Path::new(".")))).then_some(SOUND_RAYS),
        Form::Sound => Some(SOUND_RAYS),
        Form::NoRays => Some(MISSING_RAYS),
    };
    if let Some(header) = header {
        let folder = from.parent().unwrap_or(Path::new(".")).to_string_lossy().replace('\\', "/");
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let text = format!("#include \"{folder}/{header}\"\n#include \"{folder}/{name}\"\n");
        std::fs::write(&ahead, text).map_err(|e| format!("{}: {e}", ahead.display()))?;
    }
    let mut command = Command::new(dxc);
    command.args(["-nologo", "-T", profile, "-E", "main", "-HV", "2021", opt_flag, "-Qstrip_reflect", "-Qstrip_debug"]);
    if let Some(size) = heap_size {
        // No -validator-version pin: dxc 1.8 (the current Windows SDK) rejects
        // 1.9, and the DXIL it emits is what every existing replacement uses.
        command.arg(format!("-DLEONIDA_VIEW_HEAP_SIZE={size}u"));
    }
    if let Some(switch) = off {
        command.arg(format!("-D{switch}=0"));
    }
    if form == Form::Sound {
        command.arg(SOUND_ENDS);
    }
    if matches!(form, Form::Exact | Form::NoRays) {
        // IEEE strictness: no `fast` flag on any operation.
        command.arg("-Gis");
    }
    let run = command
        .arg(if header.is_some() { &ahead } else { from })
        .arg("-Fo")
        .arg(&part)
        .output()
        .map_err(|e| format!("dxc ({}) did not start: {e}; name the compiler in DXC", dxc.display()))?;
    if header.is_some() {
        let _ = std::fs::remove_file(&ahead);
    }
    if !run.status.success() {
        return Err(format!("{}:\n{}", from.display(), String::from_utf8_lossy(&run.stderr)));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// Whether a replacement source has the switch `switch` (`#ifndef <switch>`): it is compiled a second time with the
/// switch 0, for a folder of its own.
fn has_switch(source: &str, switch: &str) -> bool {
    source.lines().any(|line| line.trim().strip_prefix("#ifndef ") == Some(switch))
}

/// How many dxc runs go at once. Large sources need no serial pass: dxc peaks
/// near 260 MB on the largest (3 MiB) source and near 110 MB on
/// `191ecaed66eea3b1`, so the default four workers stay near 1 GB. (#249 is the
/// driver's compiler at runtime, not dxc.)
fn parallel_jobs() -> usize {
    if let Ok(val) = std::env::var("LEONIDA_DXC_JOBS")
        && let Ok(n) = val.trim().parse::<usize>()
    {
        return n.clamp(1, 16);
    }
    std::thread::available_parallelism().map_or(2, |n| n.get().min(4))
}

fn replacements() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let shaders = repo.join("shaders");
    let sources = shaders.join("replace");
    let out = repo.join("target").join("shader-replace");
    println!("cargo:rerun-if-changed={}", shaders.display());
    println!("cargo:rerun-if-changed={}", out.display());
    println!("cargo:rerun-if-env-changed=DXC");
    println!("cargo:rerun-if-env-changed=LEONIDA_DXC_JOBS");
    // The compiler is an input too: a newer dxc can emit different DXIL, and
    // an output kept from the old one would never be rebuilt. A resolved
    // compiler file is watched; `DXC` itself is watched above, and a bare
    // `dxc` from PATH cannot be watched by cargo.
    let compiler = dxc();
    if compiler.is_file() {
        println!("cargo:rerun-if-changed={}", compiler.display());
    }
    let mut files = source_files(&sources).unwrap_or_else(|e| {
        panic!(
            "{e}; include `shaders/replace` (also in sparse checkouts); refusing incomplete build"
        )
    });
    // `source_files` lists one directory: a subdirectory under it would be
    // skipped without a word, so refuse it instead of building a smaller set.
    // ... but for those of [`APART`].
    files.retain(|path| !APART.iter().any(|name| *path == sources.join(name)));
    for path in &files {
        if path.is_dir() {
            panic!(
                "{}: subdirectories under shaders/replace other than {} are not compiled; move its files up",
                path.display(),
                APART.join(" and ")
            );
        }
    }
    files.sort();
    // Of each its files, where they are and where they go.
    let mut apart: Vec<(Vec<PathBuf>, PathBuf, PathBuf)> = Vec::new();
    for name in APART {
        let dir = sources.join(name);
        let mut of = if dir.is_dir() { source_files(&dir).unwrap_or_else(|e| panic!("{e}")) } else { Vec::new() };
        if let Some(dir) = of.iter().find(|p| p.is_dir()) {
            panic!("{}: subdirectories under shaders/replace/{name} are not compiled", dir.display());
        }
        of.sort();
        apart.push((of, dir, out.join(name)));
    }
    std::fs::create_dir_all(&out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    let mut include = None;
    shader_inputs(&shaders, &mut include);
    // The compiler is an input like an include: an output older than the
    // compiler is rebuilt, so a dxc update does not keep stale DXIL.
    if compiler.is_file() {
        include = include.max(modified(&compiler));
    }
    let mut failed: Vec<String> = Vec::new();
    #[allow(clippy::type_complexity)]
    let mut jobs: Vec<(&Path, PathBuf, &'static str, Option<u32>, &'static str, Option<&str>, Form)> = Vec::new();
    // Every file of a replacement this build makes, made again now or not.
    let mut made: Vec<PathBuf> = Vec::new();
    let whole = sources.clone();
    let in_place = files.iter().map(|p| (p, &sources, &out));
    let base = &out;
    for (path, sources, out) in in_place.chain(apart.iter().flat_map(|(files, from, to)| files.iter().map(move |p| (p, from, to)))) {
        let (Some(name), Some(kind)) =
            (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str()))
        else {
            continue;
        };
        if !matches!(kind, "hlsl" | "views" | "interface" | "cbvs" | "srvs" | "tsrvs" | "tuavs") {
            continue;
        }
        let Some(profile) = profile(name) else {
            failed.push(format!("{}: not named <16 hex digits>.<compute|pixel|vertex|mesh>.{kind}", path.display()));
            continue;
        };
        // (A retired one of the folder itself: a program of [`APART`] under the same name is another.)
        if *sources == whole && not_compiled(name) {
            continue;
        }
        let from = modified(path);
        if kind != "hlsl" {
            // A `.views`/`.interface` (or a promoted binding's file) is data
            // for the `.hlsl` of the same name (the stem): one without it
            // would be copied for nothing.
            let source = sources.join(format!("{name}.hlsl"));
            if !source.is_file() {
                failed.push(format!(
                    "{}: no source named {}",
                    path.display(),
                    source.display()
                ));
                continue;
            }
            let to = out.join(format!("{name}.{kind}"));
            if modified(&to) < from
                && let Err(e) = std::fs::copy(path, &to)
            {
                failed.push(format!("{}: {e}", to.display()));
            }
            made.push(to);
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let uses_layout = source.lines().any(|line| {
            line.trim_start().starts_with("#include") && line.contains("view_heap_layout.hlsli")
        });
        let needs_nvidia_od = name == "191ecaed66eea3b1.compute";
        let mut variants: Vec<(PathBuf, Option<u32>, &str, Option<&str>, Form)> = Vec::new();
        let switched = std::iter::once(&COMMITTED_GUARD).chain(TITLE_FORMS).chain(ASKED_FORMS).filter(|(switch, _)| has_switch(&source, switch));
        for (dir, off) in
            std::iter::once((out.clone(), None)).chain(switched.map(|&(switch, dir)| (out.join(dir), Some(switch))))
        {
            for (dir, opt_flag) in
                [(dir.clone(), "-O3")].into_iter().chain(needs_nvidia_od.then(|| (dir.join("nvidia-od"), "-Od")))
            {
                variants.push((dir.clone(), uses_layout.then_some(1_000_000), opt_flag, off, Form::Own));
                if uses_layout {
                    variants.push((dir.join("heap-2097152"), Some(2_097_152), opt_flag, off, Form::Own));
                }
            }
        }
        // (The raw versions of the shadows' programs are for Ray Reconstruction, which no Radeon has.)
        if out == base && !NOT_ON_A_RADEON.contains(&name) {
            let forms = TITLE_FORMS.iter().filter(|(switch, _)| *switch != RAW_ATOMICS && has_switch(&source, switch));
            let own = std::iter::once((out.join(EXACT), None));
            for (dir, off) in own.chain(forms.map(|&(switch, dir)| (out.join(EXACT).join(dir), Some(switch)))) {
                variants.push((dir, uses_layout.then_some(1_000_000), "-O3", off, Form::Exact));
            }
        }
        if out == base && traces(&source, sources) {
            // (An Intel card takes the typed atomics' build where there is one, and holds the large view heap; a Radeon under
            // Wine takes the other, for the portable one alone.)
            let typed = TITLE_FORMS.iter().find(|(switch, _)| *switch == RAW_ATOMICS && has_switch(&source, switch));
            for (dir, off) in std::iter::once((out.join(SOUND), None)).chain(typed.map(|&(switch, dir)| (out.join(SOUND).join(dir), Some(switch)))) {
                variants.push((dir.clone(), uses_layout.then_some(1_000_000), "-O3", off, Form::Sound));
                if uses_layout && off.is_some() == typed.is_some() {
                    variants.push((dir.join("heap-2097152"), Some(2_097_152), "-O3", off, Form::Sound));
                }
            }
            variants.push((out.join(NO_RAYS), uses_layout.then_some(1_000_000), "-O3", None, Form::NoRays));
            if uses_layout {
                variants.push((out.join(NO_RAYS).join("heap-2097152"), Some(2_097_152), "-O3", None, Form::NoRays));
            }
        }
        for (dir, heap_size, opt_flag, off, form) in variants {
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            let to = dir.join(format!("{name}.dxil"));
            made.push(to.clone());
            if modified(&to).is_some_and(|made| Some(made) >= from && Some(made) >= include) {
                continue;
            }
            jobs.push((path.as_path(), to, profile, heap_size, opt_flag, off, form));
        }
    }
    if !jobs.is_empty() {
        // Every job runs in the pool (see `parallel_jobs`), largest first, so
        // the longest compiles never start last and run alone.
        jobs.sort_by_cached_key(|(from, ..)| std::cmp::Reverse(std::fs::metadata(from).map_or(0, |m| m.len())));
        let workers = parallel_jobs().min(jobs.len());
        let next = AtomicUsize::new(0);
        let compile_failed = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(from, ref to, profile, heap_size, opt_flag, off, form)) = jobs.get(index) else {
                            break;
                        };
                        if let Err(e) = compile(&compiler, from, to, profile, heap_size, opt_flag, off, form) {
                            compile_failed.lock().unwrap().push((index, e));
                        }
                    }
                });
            }
        });
        let mut compile_failed = compile_failed.into_inner().unwrap();
        compile_failed.sort_by_key(|(index, _)| *index);
        failed.extend(compile_failed.into_iter().map(|(_, e)| e));
    }
    let is_ours = |file: &str| {
        file.rsplit_once('.').is_some_and(|(name, kind)| {
            let kinds = ["dxil", "views", "interface", "cbvs", "srvs", "tsrvs", "tuavs"];
            kinds.contains(&kind) && profile(name).is_some()
        })
    };
    match prune(&out, &made, &is_ours) {
        Ok(gone) => {
            for path in gone {
                println!("cargo:warning={}: no source makes it any more, taken out", path.display());
            }
        }
        Err(e) => failed.push(e),
    }
    let mark = out.join(ATLAS_MARK);
    let said = "the local shadow atlas: round(63 sqrt(v)) << 2 | min(class, 3)\n";
    if std::fs::read_to_string(&mark).ok().as_deref() != Some(said)
        && let Err(e) = std::fs::write(&mark, said)
    {
        failed.push(format!("{}: {e}", mark.display()));
    }
    // The list of what is made here: an update of the game's folder leaves the files of older
    // packages in it, and the game takes those of this list alone.
    let mut list: Vec<String> = made
        .iter()
        .filter_map(|path| Some(path.strip_prefix(&out).ok()?.to_str()?.replace('\\', "/") + "\n"))
        .collect();
    list.sort();
    list.dedup();
    let (at, list) = (out.join(MADE_LIST), list.concat());
    if std::fs::read_to_string(&at).ok().as_deref() != Some(&list)
        && let Err(e) = std::fs::write(&at, &list)
    {
        failed.push(format!("{}: {e}", at.display()));
    }
    assert!(failed.is_empty(), "replacement shaders:\n{}", failed.join("\n"));
}
