//! The offline batch: every shader found goes through the translator, and
//! what it cannot handle yet is tallied (decision 0003).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use anyhow::Result;
use leonida_shader::emit::host::{self, Host};
use leonida_shader::emit::{self, validator::Validator};
use leonida_shader::structure::{self, Atom, LaneExit};
use leonida_shader::{
    Container, FourCC, HwStage, NativeProgram, RootType, ShaderError, ir, native_programs,
};
use leonida_shader::{io, resource};
use leonida_time_left::{Pace, Preparation, step};

use crate::out::say;
use crate::shader::{MAX_FILE, Source, sources};
use leonida_hle::modules::d3d12x::shader_replace;

#[derive(Default)]
struct Tally {
    containers: usize,
    duplicates: usize,
    programs: usize,
    translated: usize,
    instructions: usize,
    structured: usize,
    vector: usize,
    guarded: usize,
    /// Guards that read a mask the pass cannot see into.
    opaque: usize,
    lane_branches: usize,
    uniform_branches: usize,
    tracked: usize,
    loaded: usize,
    built: usize,
    constant: usize,
    /// Descriptors and scalar accesses with a computed address term.
    dynamic: usize,
    scalar: usize,
    used: usize,
    /// Used-resource entries whose root parameter no descriptor traces
    /// to, by resource and root type.
    untraced_used: BTreeMap<String, usize>,
    /// Root parameters descriptors trace to that no used entry names.
    unlisted: usize,
    /// Vertex and pixel programs, and those whose I/O was raised.
    io_programs: usize,
    io_raised: usize,
    interpolated: usize,
    vertex_values: usize,
    /// Exports by target kind.
    exports: BTreeMap<&'static str, usize>,
    /// Exports still packed as f16 pairs after the export patch.
    compressed: usize,
    /// Vertex and pixel programs every earlier stage handled, and how far
    /// emission got with them.
    emit_programs: usize,
    emitted: usize,
    validated: usize,
    pipelines: usize,
    /// The same for compute programs.
    cs_programs: usize,
    cs_emitted: usize,
    cs_validated: usize,
    cs_pipelines: usize,
    /// The same for mesh programs.
    ms_programs: usize,
    ms_emitted: usize,
    ms_validated: usize,
    ms_pipelines: usize,
    /// Programs whose code was replaced by our own (`shader_replace`).
    replaced: usize,
    /// Pixel programs emitted whose killed lanes go on with their quad, their kills (a quad
    /// without a live lane leaves there; every lane goes on), and those translated with
    /// killed lanes leaving at the kill, as before (`structure::without_live_quads`).
    live_quads: usize,
    live_quad_kills: [usize; 2],
    live_quads_before: usize,
    /// Compute programs emitted as console waves in two host waves that meet around their LDS
    /// accesses (`emit::HostShader::lds_meetings`), and their meetings made and left out.
    lds_split: usize,
    lds_meetings: [usize; 2],
    /// Reason → programs stopped by it, and the first one.
    failed: BTreeMap<String, (usize, String)>,
    /// What `--strict` fails on, one line each: programs that neither translate nor have a
    /// replacement in use, and ray programs of the sites table whose structure walks were kept.
    broken: Vec<String>,
    /// With `--list`: one line per program and outcome.
    list: bool,
    lines: Vec<String>,
}

impl Tally {
    fn fail(&mut self, reason: String, example: impl FnOnce() -> String) {
        if self.list {
            let e = example();
            self.lines.push(format!("{e}  {reason}"));
            self.failed.entry(reason).or_insert((0, e)).0 += 1;
            return;
        }
        self.failed
            .entry(reason)
            .or_insert_with(|| (0, example()))
            .0 += 1;
    }

    fn merge(&mut self, other: Tally) {
        self.containers += other.containers;
        self.duplicates += other.duplicates;
        self.programs += other.programs;
        self.translated += other.translated;
        self.instructions += other.instructions;
        self.structured += other.structured;
        self.vector += other.vector;
        self.guarded += other.guarded;
        self.opaque += other.opaque;
        self.lane_branches += other.lane_branches;
        self.uniform_branches += other.uniform_branches;
        self.tracked += other.tracked;
        self.loaded += other.loaded;
        self.built += other.built;
        self.constant += other.constant;
        self.dynamic += other.dynamic;
        self.scalar += other.scalar;
        self.used += other.used;
        for (k, n) in other.untraced_used {
            *self.untraced_used.entry(k).or_default() += n;
        }
        self.unlisted += other.unlisted;
        self.io_programs += other.io_programs;
        self.io_raised += other.io_raised;
        self.interpolated += other.interpolated;
        self.vertex_values += other.vertex_values;
        self.compressed += other.compressed;
        self.emit_programs += other.emit_programs;
        self.emitted += other.emitted;
        self.validated += other.validated;
        self.pipelines += other.pipelines;
        self.cs_programs += other.cs_programs;
        self.cs_emitted += other.cs_emitted;
        self.cs_validated += other.cs_validated;
        self.cs_pipelines += other.cs_pipelines;
        self.ms_programs += other.ms_programs;
        self.ms_emitted += other.ms_emitted;
        self.ms_validated += other.ms_validated;
        self.ms_pipelines += other.ms_pipelines;
        self.replaced += other.replaced;
        self.live_quads += other.live_quads;
        self.live_quad_kills[0] += other.live_quad_kills[0];
        self.live_quad_kills[1] += other.live_quad_kills[1];
        self.live_quads_before += other.live_quads_before;
        self.lds_split += other.lds_split;
        self.lds_meetings[0] += other.lds_meetings[0];
        self.lds_meetings[1] += other.lds_meetings[1];
        for (k, n) in other.exports {
            *self.exports.entry(k).or_default() += n;
        }
        self.lines.extend(other.lines);
        self.broken.extend(other.broken);
        for (reason, (n, example)) in other.failed {
            self.failed.entry(reason).or_insert((0, example)).0 += n;
        }
    }
}

/// The optional checks after emission, one set per thread.
struct Checks {
    validator: Option<Validator>,
    host: Option<(Host, emit::HostShader)>,
}

pub fn run(
    paths: Vec<PathBuf>,
    validate: bool,
    pipelines: bool,
    list: bool,
    strict: bool,
    jobs: Option<usize>,
) -> Result<()> {
    let paths = crate::default_paths(paths)?;
    // As the layer does, with our replacements (`shader_replace`).
    shader_replace::open().map_err(anyhow::Error::msg)?;
    // `LEONIDA_HOST_MAX_WAVE=32`: translate as for a host whose waves have
    // at most 32 lanes (as the runtime does on such a card).
    if let Some(n) = host_max_wave_from_env(std::env::var("LEONIDA_HOST_MAX_WAVE").ok().as_deref()) {
        leonida_shader::emit::set_host_max_wave(n);
    }
    let nvidia = std::env::var("LEONIDA_HOST_NVIDIA").ok().is_some_and(|v| {
        let s = v.trim();
        s == "1" || s.eq_ignore_ascii_case("on") || s.eq_ignore_ascii_case("true")
    });
    // `LEONIDA_HOST_GENERATION=ampere`: as on NVIDIA's cards of that generation (`leonida_gpu::by_generation`).
    let nvidia = leonida_gpu::by_generation::as_on() || nvidia;
    leonida_shader::emit::set_host_nvidia(nvidia);
    // `LEONIDA_HOST_AMD=1` (and `LEONIDA_HOST_RDNA2=1` for an RX 6000 card): translate
    // with the AMD forms as an AMD host has them (`leonida_shader::emit::amd`).
    let amd = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_HOST_AMD").ok().as_deref()) == Some(true);
    let rdna2 = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_HOST_RDNA2").ok().as_deref()) == Some(true);
    leonida_shader::emit::set_host_amd(amd);
    leonida_shader::emit::set_host_rdna2(amd && rdna2);
    // `LEONIDA_HOST_RDNA3=1`: an RX 7000 card.
    let rdna3 = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_HOST_RDNA3").ok().as_deref()) == Some(true);
    leonida_shader::emit::set_host_rdna3(amd && rdna3);
    // `LEONIDA_HOST_RX_9000=1`: an AMD card that takes fast maths (`leonida_shader::emit::fast_math_card`).
    let rx_9000 = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_HOST_RX_9000").ok().as_deref()) == Some(true);
    leonida_shader::emit::set_host_rx_9000(amd && rx_9000);
    // `LEONIDA_HOST_INTEL=1`: with the forms of an Intel card under Windows.
    let intel = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_HOST_INTEL").ok().as_deref()) == Some(true);
    leonida_shader::emit::set_host_intel(intel);
    // `LEONIDA_HOST_NATIVE_16BIT=1`: as for a card with 16-bit operations of its own.
    let native16 = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_HOST_NATIVE_16BIT").ok().as_deref());
    leonida_shader::emit::set_host_native_16bit(native16 == Some(true));
    let dll = validate.then(Validator::default_path).flatten();
    if validate {
        Validator::load(dll.as_deref()).map_err(anyhow::Error::msg)?;
        println!(
            "validator    {}",
            dll.as_ref()
                .map_or("dxil.dll".into(), |p| p.display().to_string())
        );
    }
    if pipelines {
        Host::new().map_err(anyhow::Error::msg)?;
    }
    let threads =
        jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    let seen = Mutex::new(HashSet::new());
    let total = Mutex::new(Tally::default());
    for root in &paths {
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() || entry.metadata().map_or(0, |m| m.len()) > MAX_FILE {
                continue;
            }
            let Ok(data) = std::fs::read(entry.path()) else {
                continue;
            };
            let jobs = sources(&data);
            let next = AtomicUsize::new(0);
            let named = AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..threads.min(jobs.len()) {
                    s.spawn(|| {
                        if leonida_tracy::ON {
                            let n = named.fetch_add(1, Ordering::Relaxed);
                            leonida_tracy::thread_name(&format!("leonida-translate-{n}"));
                        }
                        let mut t = Tally {
                            list,
                            ..Tally::default()
                        };
                        let mut checks = Checks {
                            validator: validate
                                .then(|| Validator::load(dll.as_deref()).ok())
                                .flatten(),
                            host: pipelines
                                .then(|| Host::new().ok().map(|h| (h, host::stub_ps())))
                                .flatten(),
                        };
                        while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                            if !list {
                                translate(job, entry.path(), &seen, &mut t, &mut checks);
                                continue;
                            }
                            let ((), placed) = emit::placements_reported(|| {
                                translate(job, entry.path(), &seen, &mut t, &mut checks);
                            });
                            t.lines.extend(placed.iter().map(|(hash, what)| {
                                format!("{hash:016x}  values placed once (LEONIDA_PLACE_VALUES): {what:?}")
                            }));
                        }
                        lock(&total).merge(t);
                    });
                }
            });
        }
    }
    let t = total.into_inner().unwrap_or_else(|e| e.into_inner());
    println!(
        "containers   {} ({} duplicates skipped)",
        t.containers, t.duplicates
    );
    println!(
        "programs     {} translated of {} ({} IR instructions)",
        t.translated, t.programs, t.instructions
    );
    println!(
        "structured   {} of {} ({} vector instructions, {} guarded, {} on opaque masks; \
         branches {} per lane, {} uniform)",
        t.structured,
        t.translated,
        t.vector,
        t.guarded,
        t.opaque,
        t.lane_branches,
        t.uniform_branches
    );
    println!(
        "resources    {} of {} tracked (descriptors {} loaded, {} built, {} constant; \
         {} scalar accesses; {} with a computed term)",
        t.tracked, t.translated, t.loaded, t.built, t.constant, t.scalar, t.dynamic
    );
    println!(
        "  used-resource entries {}: {} not traced {:?}; {} traced parameters not listed",
        t.used,
        t.untraced_used.values().sum::<usize>(),
        t.untraced_used,
        t.unlisted
    );
    println!(
        "I/O          {} of {} vertex and pixel programs raised ({} interpolations, \
         {} vertex values; exports {:?}, {} still f16 pairs)",
        t.io_raised, t.io_programs, t.interpolated, t.vertex_values, t.exports, t.compressed
    );
    println!(
        "DXIL         {} emitted of {} vertex and pixel programs; {} validated, {} pipelines",
        t.emitted, t.emit_programs, t.validated, t.pipelines
    );
    println!(
        "             {} emitted of {} compute programs; {} validated, {} pipelines",
        t.cs_emitted, t.cs_programs, t.cs_validated, t.cs_pipelines
    );
    println!(
        "             {} emitted of {} mesh programs; {} validated, {} pipelines",
        t.ms_emitted, t.ms_programs, t.ms_validated, t.ms_pipelines
    );
    println!(
        "live quads   {} pixel programs whose killed lanes go on with their quad ({} kills a quad \
         without a live lane leaves at, {} every lane goes on past; listed with --list); {} \
         translated with them leaving at the kill, as before",
        t.live_quads, t.live_quad_kills[0], t.live_quad_kills[1], t.live_quads_before
    );
    println!(
        "LDS meetings {} compute programs whose console waves are two host waves meeting around their \
         LDS accesses: {} meetings made, {} left out where no LDS write lies since they met (listed with --list)",
        t.lds_split, t.lds_meetings[0], t.lds_meetings[1]
    );
    let [_, refused, untranslated] = shader_replace::counts();
    println!(
        "replaced     {} programs by our own code; {refused} replacements refused, {untranslated} for programs that do not translate",
        t.replaced
    );
    let mut lines = t.lines;
    lines.sort();
    for l in lines {
        println!("{l}");
    }
    let mut failed: Vec<_> = t.failed.into_iter().collect();
    failed.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for (reason, (n, example)) in failed {
        println!("  {n:>7}  {reason}  (e.g. {example})");
    }
    if let Some(line) = emit::mesh_exact_summary() {
        println!("{line}");
    }
    if strict {
        strict_verdict(t.programs, t.broken)?;
    }
    Ok(())
}

/// `--strict`: an error, which makes the command fail, unless programs were found and none is
/// broken ([`Tally::broken`]).
fn strict_verdict(programs: usize, mut broken: Vec<String>) -> Result<()> {
    anyhow::ensure!(programs > 0, "strict: no shader program was found, nothing was checked");
    broken.sort();
    for line in &broken {
        println!("BROKEN  {line}");
    }
    anyhow::ensure!(broken.is_empty(), "strict: {} of {programs} programs would not run as they should", broken.len());
    println!("strict       {programs} programs, none refused");
    Ok(())
}

/// Every shader found into the cache runs translate from, as the first step of `preparation`.
pub fn precompile(paths: Vec<PathBuf>, jobs: Option<usize>, preparation: &Preparation) -> Result<()> {
    let cfg = leonida_core::Config::load()?;
    // On this base: the cache's translations beside the game's pipelines folder, and the replacement
    // shaders opened before the device the first translation makes (`d3d12x::precompile`): the
    // translations' key follows both, as in the game.
    let kept_in = cfg.cache_subdir("shaders")?;
    leonida_hle::modules::d3d12x::use_shader_cache(kept_in.clone(), crate::run::pipelines_folder()?);
    shader_replace::open().map_err(anyhow::Error::msg)?;
    let paths = crate::default_paths(paths)?;
    let threads =
        jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    let (started, from) = (std::time::Instant::now(), preparation.secs());
    let seen = Mutex::new(HashSet::new());
    let (done, there) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let failed = Mutex::new(BTreeMap::<String, (usize, String)>::new());
    let mut unread = None;
    let no_room = AtomicBool::new(false);
    // The files first, with their sizes: the launcher's bar (`MANDY_LAUNCHER=1`) fills by the kilobytes of them
    // gone through, the shaders' count being known only once all are read. Each file's share moves with its
    // shaders, so one large archive fills the bar as it goes.
    let files: Vec<(PathBuf, usize)> = paths
        .iter()
        .flat_map(|root| walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok))
        .filter_map(|entry| {
            let len = entry.metadata().map_or(0, |m| m.len());
            (entry.file_type().is_file() && len <= MAX_FILE).then(|| (entry.into_path(), (len / 1024) as usize))
        })
        .collect();
    let all_kb = files.iter().map(|f| f.1).sum::<usize>().max(1);
    let for_launcher = crate::warm::for_launcher();
    let pace = Pace::new(preparation.each(step::SHADERS), all_kb as f64, from);
    let clock = Mutex::new(crate::warm::ProgressClock::new("shaders", preparation, Some(pace)));
    let gone_kb = AtomicUsize::new(0);
    // (`work`: the kilobytes gone through as long as they take, for the time left: the bar's count the shaders of a file
    // alike.)
    let tell = |kb: usize, work: f64| {
        if for_launcher
            && let Some(line) =
                lock(&clock).tick_work(kb.min(all_kb), all_kb, work, (all_kb as f64 - work).max(0.0), preparation.secs())
        {
            say!("{line}");
        }
    };
    for (path, file_kb) in &files {
        if no_room.load(Ordering::Relaxed) {
            break;
        }
        let before_kb = gone_kb.load(Ordering::Relaxed);
        {
            let data = match std::fs::read(path) {
                Ok(data) => data,
                Err(e) => {
                    // (One found in a folder may be another program's; one asked for by its name is the shaders.)
                    if paths.contains(path) {
                        unread = Some(anyhow::Error::from(e).context(format!("{} could not be read", path.display())));
                    }
                    gone_kb.store(before_kb + file_kb, Ordering::Relaxed);
                    continue;
                }
            };
            let jobs = sources(&data);
            let weight = jobs.iter().map(Source::weight).sum::<u64>().max(1) as f64;
            let next = AtomicUsize::new(0);
            let (jobs_done, weight_done) = (AtomicUsize::new(0), AtomicU64::new(0));
            let translate = |job: &Source<'_>| {
                let Some(bytes) = job.bytes() else { return };
                let hash = blake3::hash(&bytes);
                if !lock(&seen).insert(hash) {
                    return;
                }
                match leonida_hle::modules::d3d12x::precompile(&bytes) {
                    Ok(was_there) => {
                        there.fetch_add(usize::from(was_there), Ordering::Relaxed);
                        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                        if !for_launcher && n.is_multiple_of(1000) {
                            say!("{n} shaders in the cache, {:.0} s", started.elapsed().as_secs_f64());
                        }
                    }
                    Err(why) => {
                        let mut failed = lock(&failed);
                        failed.entry(why).or_insert_with(|| (0, hash.to_hex()[..16].to_owned())).0 += 1;
                    }
                }
            };
            std::thread::scope(|s| {
                for _ in 0..threads.min(jobs.len()) {
                    s.spawn(|| {
                        loop {
                            let at = next.fetch_add(1, Ordering::Relaxed);
                            let Some(job) = jobs.get(at) else { break };
                            if no_room.load(Ordering::Relaxed) || at % 64 == 63 && leonida_gpu::disk::gone(&kept_in) {
                                no_room.store(true, Ordering::Relaxed);
                                break;
                            }
                            translate(job);
                            // (Counted once it is done: the long ones end after many begun behind them.)
                            let k = jobs_done.fetch_add(1, Ordering::Relaxed) + 1;
                            let gone = weight_done.fetch_add(job.weight(), Ordering::Relaxed) + job.weight();
                            let share = gone as f64 / weight;
                            tell(before_kb + file_kb * k / jobs.len(), before_kb as f64 + *file_kb as f64 * share);
                        }
                    });
                }
            });
        }
        gone_kb.store(before_kb + file_kb, Ordering::Relaxed);
        tell(before_kb + file_kb, (before_kb + file_kb) as f64);
    }
    // The bar full, whatever the last tick said, with the time of what comes after the shaders.
    if for_launcher {
        let left = preparation.say(preparation.secs(), Some(0.0));
        say!("{}", crate::warm::progress_line("shaders", all_kb, all_kb, 0.0, left));
    }
    // (Those that were in the cache already took next to nothing: that is not how long the others take.)
    if !no_room.load(Ordering::Relaxed) && tells_the_pace(there.into_inner(), done.load(Ordering::Relaxed)) {
        preparation.note(&[(step::SHADERS, preparation.secs() - from, all_kb as f64)]);
    }
    let failed = failed.into_inner().unwrap_or_else(|e| e.into_inner());
    let (done, untranslated) = (done.into_inner(), failed.values().map(|f| f.0).sum::<usize>());
    say!("{done} shaders in the cache, {untranslated} do not translate, {:.0} s", started.elapsed().as_secs_f64());
    // Each reason a shader does not translate: in a console as before; from the launcher only in the log, so the
    // Output panel keeps the one line above instead of a screen of the translator's own words.
    for (why, (n, hash)) in failed {
        if for_launcher {
            tracing::info!("{n:>5}  {why}  (e.g. {hash})");
        } else {
            say!("  {n:>5}  {why}  (e.g. {hash})");
        }
    }
    if no_room.into_inner() {
        let left = crate::room::SHADERS.saturating_sub(done as u64);
        return Err(crate::room::stopped(&kept_in, left * crate::room::SHADER).into());
    }
    all_kept(done, untranslated, unread, leonida_gpu::disk::refused())
}

/// Whether the time of a run that found `there` of its `done` shaders in the cache tells how long they take: with more
/// than one in ten there it says next to nothing (all of them went by in 14 s, and took 173).
fn tells_the_pace(there: usize, done: usize) -> bool {
    there * 10 < done
}

/// Whether [`precompile`] did all it was asked for: `done` shaders translated and `untranslated` not, a file asked for
/// that could not be read (`unread`), and what the caches could not write (`refused`). An error is not a list made: the
/// first start goes over it again, and what an earlier version made stays until then.
fn all_kept(
    done: usize,
    untranslated: usize,
    unread: Option<anyhow::Error>,
    refused: Option<leonida_gpu::disk::Refused>,
) -> Result<()> {
    if let Some(why) = unread {
        return Err(why);
    }
    let all = done + untranslated;
    anyhow::ensure!(all > 0, "no shader was found in the game's files");
    // (One in a hundred held by an antivirus is translated again when it is asked for.)
    if let Some(refused) = refused.filter(|refused| refused.full || refused.files as usize * 100 > all) {
        return Err(refused.error().into());
    }
    // Some 200 of the game's 26,000 have no translation, the same ones at every try. One in twenty: the fault is not
    // the shaders', something the translation needs is missing here.
    anyhow::ensure!(untranslated * 20 <= all, "{untranslated} of {all} shaders do not translate");
    Ok(())
}

fn translate(
    source: &Source,
    path: &Path,
    seen: &Mutex<HashSet<blake3::Hash>>,
    t: &mut Tally,
    checks: &mut Checks,
) {
    let example = || format!("{}{}", path.display(), source.label());
    let Some(bytes) = source.bytes() else {
        return t.fail("corrupt record".into(), example);
    };
    // The hash a run's log names the shader by (`hash=` in "first bind",
    // "shader does not translate", "host pipeline refused").
    let hash = blake3::hash(&bytes).to_hex()[..16].to_owned();
    let _zone = leonida_tracy::zone!("translate (offline)", "{hash}");
    let example = || format!("{}{} #{hash}", path.display(), source.label());
    t.containers += 1;
    let Ok(container) = Container::parse(&bytes) else {
        return t.fail("no DXIL part (SM5 or older)".into(), example);
    };
    let Some(dxil) = container.part(FourCC::DXIL).map(|p| p.data) else {
        return t.fail("no DXIL part (SM5 or older)".into(), example);
    };
    // `~`: the hash of the code alone; containers that differ only around
    // it are translated once, the others listed as duplicates of it.
    let code = blake3::hash(dxil);
    let code8 = code.to_hex()[..8].to_owned();
    let example = || format!("{} ~{code8}", example());
    if !lock(seen).insert(code) {
        t.duplicates += 1;
        if t.list {
            t.lines.push(format!("{}  duplicate", example()));
        }
        return;
    }
    let programs = match native_programs(dxil) {
        Ok(p) => p,
        Err(e) => return t.fail(e.to_string(), example),
    };
    translate_programs(&container, &hash, programs, &example, t, checks);
}

fn translate_programs(
    container: &Container,
    hash: &str,
    programs: Vec<NativeProgram>,
    example: &dyn Fn() -> String,
    t: &mut Tally,
    checks: &mut Checks,
) {
    for p in programs {
        // A pixel program whose killed lanes go on with their quad and does not translate so:
        // once more with them leaving at the kill, as `emit::translate` does
        // (`structure::without_live_quads`).
        let mut first = Tally { list: t.list, ..Tally::default() };
        let emitted = translate_program(container, hash, &p, example, &mut first, checks);
        let quads = || {
            leonida_shader::spill::build(&p).is_ok_and(|q| !structure::live_quad_sources(&q).is_empty())
        };
        if emitted || !quads() {
            t.merge(first);
            continue;
        }
        let mut again = Tally { list: t.list, ..Tally::default() };
        if structure::without_live_quads(|| translate_program(container, hash, &p, example, &mut again, checks)) {
            again.live_quads_before += 1;
            if again.list {
                // (the reason, and where: the example's offset)
                let why = first.failed.iter().next().map_or(String::new(), |(why, (_, e))| {
                    format!("{why}{}", e.rfind(" at 0x").map_or("", |at| &e[at..]))
                });
                again.lines.push(format!(
                    "{} {:?}  killed lanes leave at the kill, as before (going on with their quad: {why})",
                    example(),
                    p.stage
                ));
            }
        }
        t.merge(again);
    }
}

/// [`translate_programs`] of one program: whether it was emitted.
fn translate_program(
    container: &Container,
    hash: &str,
    p: &NativeProgram,
    example: &dyn Fn() -> String,
    t: &mut Tally,
    checks: &mut Checks,
) -> bool {
    let _zone = leonida_tracy::zone!("translate program", "{:?}", p.stage);
    t.programs += 1;
    let mut emitted = false;
    match leonida_shader::spill::build(p) {
        Ok(program) => {
            emit::sites::report_offline(container, p, &program);
            // Listed structure walks as host ray queries, as the layer translates them.
            let program = emit::sites::substituted(container, p, &program).unwrap_or_else(|| {
                if emit::sites::host_ray_queries() && u64::from_str_radix(hash, 16).is_ok_and(emit::sites::listed) {
                    t.broken.push(format!("{} {:?}  listed ray program kept its structure walks", example(), p.stage));
                }
                program
            });
            t.translated += 1;
            t.instructions += program.blocks.iter().map(|b| b.insts.len()).sum::<usize>();
            // Per-lane descriptors are traced on the per-lane form; its
            // failure is listed after the resources' and I/O's.
            let structured = structure::structure(&program);
            let lanes = structured.as_ref().ok();
            let res = match resource::track(&program, &p.layout, p.stage, lanes) {
                Ok(r) => {
                    tally_resources(p, &r, t);
                    Some(r)
                }
                Err(ShaderError::Unsupported { offset, what }) => {
                    t.fail(format!("resources: {what}"), || {
                        format!("{} {:?} at {offset:#x}", example(), p.stage)
                    });
                    None
                }
                Err(e) => {
                    t.fail(e.to_string(), || format!("{} {:?}", example(), p.stage));
                    None
                }
            };
            let graphics = matches!(p.stage, HwStage::Vs | HwStage::Ps);
            let compute = p.stage == HwStage::Cs;
            let mut raised = None;
            if graphics || compute || p.stage == HwStage::Ms {
                t.io_programs += usize::from(graphics);
                match io::raise(&program, p) {
                    Ok(r) => {
                        if graphics {
                            tally_io(&r, t);
                        }
                        raised = Some(r);
                    }
                    Err(ShaderError::Unsupported { offset, what }) => t
                        .fail(format!("I/O: {what}"), || {
                            format!("{} {:?} at {offset:#x}", example(), p.stage)
                        }),
                    Err(e) => t.fail(e.to_string(), || format!("{} {:?}", example(), p.stage)),
                }
            }
            let structured = match structured {
                Ok(s) => {
                    tally_structured(&program, &s, t);
                    Some(s)
                }
                Err(e) => {
                    let reason = match e {
                        ShaderError::Unsupported { what, .. } => format!("structure: {what}"),
                        ShaderError::Isa { reason, .. } => format!("structure: {reason}"),
                        e => e.to_string(),
                    };
                    t.fail(reason, || format!("{} {:?}", example(), p.stage));
                    None
                }
            };
            if let (Some(r), Some(i), Some(s)) = (res, raised, structured) {
                let label = || format!("{} {:?}", example(), p.stage);
                *counter(t, p.stage, 0) += 1;
                match emit::emit(container, p, &program, &s, &i, &r) {
                    Ok(mut shader) => {
                        *counter(t, p.stage, 1) += 1;
                        emitted = true;
                        // Kills whose killed lanes go on with their quad.
                        let [by_quad, on] = emit::live_quads_lowered();
                        if by_quad + on > 0 {
                            t.live_quads += 1;
                            t.live_quad_kills[0] += by_quad as usize;
                            t.live_quad_kills[1] += on as usize;
                            if t.list {
                                t.lines.push(format!(
                                    "{}  killed lanes go on with their quad: {by_quad} kills a quad without a live lane leaves at, {on} every lane goes on past",
                                    label()
                                ));
                            }
                        }
                        let [made, left] = shader.lds_meetings;
                        if made + left > 0 {
                            t.lds_split += 1;
                            t.lds_meetings[0] += made as usize;
                            t.lds_meetings[1] += left as usize;
                            if t.list {
                                t.lines.push(format!("{}  LDS meetings: {made} made, {left} left out", label()));
                            }
                        }
                        // As the layer does, our own code in place of
                        // the translation's; the checks below are then of it.
                        let replaced = shader_replace::stage_name(shader.stage)
                            .and_then(|stage| shader_replace::apply(hash, stage, &mut shader));
                        if let Some(file) = replaced {
                            t.replaced += 1;
                            if t.list {
                                t.lines.push(format!("{}  replaced by {}", label(), file.display()));
                            }
                        }
                        check(shader, t, checks, label);
                    }
                    Err(ShaderError::Unsupported { offset, what }) => t
                        .fail(format!("emit: {what}"), || {
                            format!("{} at {offset:#x}", label())
                        }),
                    Err(e) => t.fail(format!("emit: {e}"), label),
                }
            }
        }
        Err(e) => {
            let reason = match e {
                ShaderError::Unsupported { what, .. } => format!("unsupported: {what}"),
                e => e.to_string(),
            };
            t.fail(reason, || format!("{} {:?}", example(), p.stage));
        }
    }
    // A compute program refused on an AMD host is tried again as the layer does it, with the forms
    // of a 32-lane host (`emit::amd::WAVE32_RETRY`).
    if !emitted
        && p.stage == HwStage::Cs
        && !emit::host_uses_wave32()
        && let Ok(shader) = emit::translate(container.raw)
    {
        emitted = true;
        *counter(t, p.stage, 1) += 1;
        let label = || format!("{} {:?}", example(), p.stage);
        if t.list {
            t.lines.push(format!("{}  translated with the forms of a 32-lane host", label()));
        }
        check(shader, t, checks, label);
    }
    if !emitted && let Some(stage) = shader_replace::stage_name(p.stage) {
        // As the layer does: a replacement with an interface of its own made from the layout.
        let replaced = shader_replace::without_translation(hash, stage, p).and_then(|mut shader| {
            shader_replace::apply(hash, stage, &mut shader).map(|file| (shader, file))
        });
        match replaced {
            Some((shader, file)) => {
                t.replaced += 1;
                let label = || format!("{} {:?}", example(), p.stage);
                if t.list {
                    t.lines.push(format!("{}  replaced without a translation by {}", label(), file.display()));
                }
                check(shader, t, checks, label);
            }
            None => {
                shader_replace::untranslated(hash, stage);
                t.broken.push(format!("{} {:?}  does not translate and has no replacement", example(), p.stage));
            }
        }
    }
    emitted
}

/// Validates an emitted shader if asked to.
fn check(
    mut shader: emit::HostShader,
    t: &mut Tally,
    checks: &mut Checks,
    label: impl Fn() -> String,
) {
    if t.list && !shader.half_views.is_empty() {
        t.lines.push(format!(
            "{}  moves halves as unsigned integers through table places {:?} ({} accesses)",
            label(),
            shader.half_views,
            shader.half_accesses
        ));
    }
    if t.list && !shader.slot_views.is_empty() {
        t.lines.push(format!(
            "{}  takes as a view's slot alone the table entries (table, entry) {:?}",
            label(),
            shader.slot_views
        ));
    }
    if t.list && shader.root_srvs.contains(&emit::SLOT_SHIFTS) {
        t.lines.push(format!("{}  adds raw view shifts (t253)", label()));
    }
    // `LEONIDA_EMIT_DUMP` with `--list`: every emitted shader as a file.
    if t.list
        && let Ok(dir) = std::env::var("LEONIDA_EMIT_DUMP")
    {
        let name: String = label()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let _ = std::fs::write(
            format!("{dir}/{}.dxil", &name[name.len().saturating_sub(100)..]),
            &shader.dxil,
        );
    }
    if let Some((h, stub_ps)) = &checks.host {
        let made = match shader.stage {
            HwStage::Vs => h.pipeline(&shader, stub_ps).map(drop),
            HwStage::Cs => h.compute_pipeline(&shader).map(drop),
            HwStage::Ms => h.mesh_pipeline(&shader, stub_ps).map(drop),
            _ => host::stub_vs(&shader).and_then(|vs| h.pipeline(&vs, &shader).map(drop)),
        };
        match made {
            Ok(()) => {
                *counter(t, shader.stage, 3) += 1;
                if t.list {
                    t.lines.push(format!("{}  pipeline created", label()));
                }
            }
            Err(e) => t.fail(format!("pipeline: {e}"), &label),
        }
    }
    let Some(v) = checks.validator.as_mut() else {
        return;
    };
    match v.validate(&mut shader.dxil) {
        Ok(()) => {
            *counter(t, shader.stage, 2) += 1;
            if t.list {
                t.lines.push(format!("{}  validated", label()));
            }
        }
        Err(text) => {
            let first = text
                .lines()
                .find(|l| l.contains("error"))
                .unwrap_or(text.lines().next().unwrap_or(""))
                .to_owned();
            if let Ok(dir) = std::env::var("LEONIDA_EMIT_DUMP") {
                let n = t
                    .failed
                    .get(&format!("validator: {first}"))
                    .map_or(0, |f| f.0);
                if n < 3 {
                    let name = format!(
                        "{dir}/{}_{n}",
                        first
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .take(40)
                            .collect::<String>()
                    );
                    let _ = std::fs::write(format!("{name}.dxil"), &shader.dxil);
                    let _ = std::fs::write(format!("{name}.txt"), format!("{}\n{text}", label()));
                }
            }
            t.fail(format!("validator: {first}"), label);
        }
    }
}

/// Emission counts of `stage`'s kind: 0 programs, 1 emitted, 2 validated,
/// 3 pipelines.
fn counter(t: &mut Tally, stage: HwStage, k: usize) -> &mut usize {
    let [a, b, c, d] = match stage {
        HwStage::Cs => [
            &mut t.cs_programs,
            &mut t.cs_emitted,
            &mut t.cs_validated,
            &mut t.cs_pipelines,
        ],
        HwStage::Ms => [
            &mut t.ms_programs,
            &mut t.ms_emitted,
            &mut t.ms_validated,
            &mut t.ms_pipelines,
        ],
        _ => [
            &mut t.emit_programs,
            &mut t.emitted,
            &mut t.validated,
            &mut t.pipelines,
        ],
    };
    [a, b, c, d].into_iter().nth(k).expect("0 to 3")
}

fn tally_io(r: &io::Io, t: &mut Tally) {
    t.io_raised += 1;
    for (_, i) in &r.interps {
        match i {
            io::Interp::Interpolated { .. } => t.interpolated += 1,
            io::Interp::Vertex { .. } => t.vertex_values += 1,
            io::Interp::Weighted { .. } => t.interpolated += 1,
        }
    }
    for e in &r.exports {
        let kind = match e.target {
            io::Target::Color(_) => "color",
            io::Target::Depth => "depth",
            io::Target::Null => "null",
            io::Target::Position(_) => "position",
            io::Target::Param { .. } => "param",
            io::Target::Unread => "unread param",
            io::Target::Primitive => "primitive",
            io::Target::PrimitiveParam { .. } => "primitive param",
        };
        *t.exports.entry(kind).or_default() += 1;
        t.compressed += usize::from(e.compressed);
    }
}

fn tally_resources(p: &NativeProgram, r: &resource::Resources, t: &mut Tally) {
    t.tracked += 1;
    t.scalar += r.scalar.len();
    t.dynamic += r.scalar.iter().filter(|s| s.1.dynamic.is_some()).count();
    let address = |load| r.scalar.iter().find(|s| s.0 == load).map(|s| s.1);
    let mut traced = HashSet::new();
    for leaf in r.descriptors.iter().flat_map(|d| d.source.leaves()) {
        let a = match *leaf {
            resource::Source::Loaded { load, .. } | resource::Source::Fetched { load, .. } => {
                t.loaded += 1;
                address(load)
            }
            resource::Source::Built { address, .. } => {
                t.built += 1;
                t.dynamic += usize::from(address.dynamic.is_some());
                Some(address)
            }
            resource::Source::Constant(_) => {
                t.constant += 1;
                None
            }
            resource::Source::Phi { .. }
            | resource::Source::Select { .. }
            | resource::Source::Lanes { .. }
            | resource::Source::LanePhi { .. } => {
                unreachable!("leaves are no phis, selects or per-lane choices")
            }
        };
        // Heaps hold dynamic resources, which no used entry lists; code
        // tables are no root parameter.
        if let Some(a) = a
            && a.param != resource::CODE
            && !matches!(
                p.layout[a.param].root,
                RootType::ResourceHeap | RootType::SamplerHeap
            )
        {
            traced.insert(p.layout[a.param].user_data);
        }
    }
    // Root constants are listed as a CBV, read straight from the SGPRs.
    traced.extend(
        r.params
            .iter()
            .map(|&(_, param, _)| &p.layout[param])
            .filter(|l| l.root == RootType::Constants)
            .map(|l| l.user_data),
    );
    let listed: HashSet<u8> = p.used.iter().map(|u| u.user_data).collect();
    t.used += p.used.len();
    // Immediate samplers are literals in the code: the distinct sampler
    // values (decoded) are matched against the listed entries, which do not
    // say which value is whose.
    let mut values: Vec<emit::StaticSampler> = Vec::new();
    for d in r
        .descriptors
        .iter()
        .filter(|d| d.role == resource::Role::Sampler)
    {
        for leaf in d.source.leaves() {
            if let resource::Source::Constant(words) = leaf
                && let Ok(w) = <[u32; 4]>::try_from(&words[..words.len().min(4)])
            {
                let s = emit::StaticSampler::from_words(w);
                if !values.contains(&s) {
                    values.push(s);
                }
            }
        }
    }
    // Engines often declare equal samplers at several registers, so equal
    // values may stand for several entries, but never more values than
    // entries.
    let immediate = p
        .used
        .iter()
        .filter(|u| u.root == RootType::ImmediateSampler)
        .count();
    let samplers_match = !values.is_empty() && values.len() <= immediate;
    let matched = |u: &&leonida_shader::UsedResource| {
        if u.root == RootType::ImmediateSampler {
            samplers_match
        } else {
            traced.contains(&u.user_data)
        }
    };
    for u in p.used.iter().filter(|u| !matched(u)) {
        *t.untraced_used
            .entry(format!("{:?} via {:?}", u.kind, u.root))
            .or_default() += 1;
    }
    t.unlisted += traced.difference(&listed).count();
}

fn tally_structured(program: &ir::Program, s: &structure::Structured, t: &mut Tally) {
    t.structured += 1;
    for (block, guards) in program.blocks.iter().zip(&s.guards) {
        t.vector += block
            .insts
            .iter()
            .filter(|i| i.read(ir::Reg::S(ir::EXEC)).is_some())
            .count();
        for &g in guards.iter().flatten() {
            t.guarded += 1;
            let support = s.bools.support(g);
            t.opaque += usize::from(support.iter().any(|a| matches!(a, Atom::Opaque(..))));
        }
    }
    for exit in &s.exits {
        if let LaneExit::Branch { when, .. } = *exit {
            if s.bools
                .support(when)
                .iter()
                .all(|a| matches!(a, Atom::Uniform(_)))
            {
                t.uniform_branches += 1;
            } else {
                t.lane_branches += 1;
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Parses the `LEONIDA_HOST_MAX_WAVE` override. Trim shell-added whitespace,
/// as other LEONIDA switches do.
fn host_max_wave_from_env(value: Option<&str>) -> Option<u32> {
    value.and_then(|value| value.trim().parse().ok())
}

#[cfg(test)]
mod strict_tests {
    use super::strict_verdict;

    #[test]
    fn strict_fails_on_any_broken_program_and_on_an_empty_corpus() {
        assert!(strict_verdict(2, Vec::new()).is_ok());
        assert!(strict_verdict(0, Vec::new()).is_err());
        assert!(strict_verdict(2, vec!["a Cs  does not translate and has no replacement".into()]).is_err());
    }
}

#[cfg(test)]
mod host_max_wave_tests {
    use super::host_max_wave_from_env;

    #[test]
    fn host_max_wave_accepts_shell_whitespace() {
        assert_eq!(host_max_wave_from_env(Some("32 ")), Some(32));
        assert_eq!(host_max_wave_from_env(Some(" 64\n")), Some(64));
        assert_eq!(host_max_wave_from_env(Some("\t32\r\n")), Some(32));
    }

    #[test]
    fn host_max_wave_ignores_missing_or_invalid_values() {
        for value in [None, Some(""), Some("   "), Some("abc"), Some("4294967296")] {
            assert_eq!(host_max_wave_from_env(value), None, "{value:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_gpu::disk::{Refused, is_full};

    /// Shaders that were in the cache do not tell how long the others take.
    #[test]
    fn a_run_that_found_its_shaders_in_the_cache_tells_no_pace() {
        let told = [(0, 25_694), (2_000, 25_694), (2_570, 25_694), (13_000, 25_694), (25_694, 25_694), (0, 0)];
        assert_eq!(told.map(|(there, done)| tells_the_pace(there, done)), [true, true, false, false, false, false]);
    }

    fn refused(files: u64, full: bool) -> Option<Refused> {
        Some(Refused { files, full, drive: "C:".into(), why: "no".into() })
    }

    /// The preparation went on to say its list made whatever had failed: with the disk full, or the archive not read,
    /// no later start made what was missing, and what the version before had made was removed.
    #[test]
    fn a_preparation_that_lost_something_is_not_whole() {
        assert!(all_kept(25_694, 195, None, None).is_ok(), "the game's own that have no translation");
        let full = all_kept(25_694, 195, None, refused(1, true)).unwrap_err();
        assert!(full.downcast_ref::<std::io::Error>().is_some_and(is_full), "{full:#}");
        assert!(all_kept(25_694, 195, None, refused(12, false)).is_ok(), "a few held by another program");
        let denied = all_kept(25_694, 195, None, refused(25_694, false)).unwrap_err();
        assert!(!denied.downcast_ref::<std::io::Error>().is_some_and(is_full), "{denied:#}");
        assert!(all_kept(0, 25_889, None, None).is_err(), "nothing translates on this PC");
        assert!(all_kept(0, 0, None, None).is_err(), "nothing was there to translate");
        assert!(all_kept(25_694, 195, Some(anyhow::anyhow!("held")), None).is_err());
    }
}
