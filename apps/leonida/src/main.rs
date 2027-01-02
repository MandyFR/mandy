//! `leonida`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod advisor;
mod agility;
mod allocator;
mod broken_halves;
mod census;
mod child_guard;
mod constant_room;
mod copyback;
mod dark_edges;
mod detail_points;
mod draw_records;
#[cfg(windows)]
mod drawn_beside;
mod drawn_first;
mod fgtools;
#[cfg(windows)]
mod first_start;
mod first_person_fov;
#[cfg(windows)]
mod folders;
mod game_actions;
mod gi_levels;
mod glass_under_water;
mod hdr_peak;
mod header;
mod heap_events;
mod hooks;
mod host_name;
mod hud_virtual;
mod in_place;
mod inspect;
mod instance_list;
mod job_look;
mod jobpool;
mod join_wake;
mod known_build;
mod first_move;
mod late_mark;
mod light_cache;
mod late_unsubscribe;
#[cfg(test)]
mod launcher_contract;
mod list_room;
mod list_search;
mod lists_of_returns;
mod many_doors;
mod mips;
mod missing_part;
mod mod_files;
mod mods;
mod native;
mod native_fixes;
mod near_detail;
mod named_room;
mod early_heap;
mod no_model;
mod old_page;
mod tree_reflections;
mod no_rays;
mod occlusion_stats;
mod out;
mod phasesample;
mod phone_exposure;
mod photo_flash;
mod pool_take;
mod raw_reflections;
mod pause_entry;
mod player;
mod pieces;
#[cfg(windows)]
mod recipes;
mod recommend;
#[cfg(windows)]
mod room;
mod record_sets;
mod run;
mod crowd_room;
mod cutscene_question;
mod script_end;
mod script_rate;
mod shader;
mod slot_pools;
mod sooner;
mod sound_effects;
mod spare_jobs;
mod stream_speed;
mod street_lamps;
mod subrender;
mod reset_pass;
mod texture_room;
mod trees;
mod translate;
#[cfg(windows)]
mod virage;
#[cfg(windows)]
mod warm;
mod water_clock;
mod water_order;
mod weather;
mod wheel_contacts;
mod wide;
mod title_fixes;
mod vehicle_search;
mod world_clear;
mod world_light;
mod ziplogs;

// (Files both engines share call the loader by the name it has in the native one: `native_fixes`.)
extern crate leonida_loader as leonida_native_loader;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
#[cfg(windows)]
use leonida_gpu::nvprofile;

/// The process's allocator: mimalloc v3 (3.7.3, as the `mimalloc` crate
/// bundles it with its default features), told how to behave by
/// [`allocator::settings`], whose per-thread heaps keep the
/// translation workers and the recording threads from queueing on the
/// system heap's locks. It replaces no `malloc`: only what goes through
/// Rust's global allocator comes from mimalloc (ours, and the blocks
/// `XMemAllocDefault` takes with `std::alloc::alloc`), while the title's
/// CRT `malloc`, `XMemVirtualAlloc`, the graphics runtime and the driver
/// keep the system's heaps and `VirtualAlloc`, and no block is freed by an
/// allocator other than its own. Its memory comes from `VirtualAlloc` with
/// no fixed address, only a hint from 2 TiB up that falls back to an
/// address the OS picks when that range is taken, so its blocks normally
/// lie above 2^40 as the system heap's do: the same exposure, not a
/// guarantee. Freed pages are scheduled for decommit once
/// `MIMALLOC_PURGE_DELAY` (1000 ms by default) has passed, and that expiry
/// is checked while the allocator runs or collects, so idle time alone
/// does not promise the memory back.
#[cfg(not(feature = "diagnostics"))]
#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// In diagnostics builds every block of ours is counted on its way to
/// mimalloc (`leonida_gpu` `copystat`'s memory lines). Only this binary's own
/// `diagnostics` feature selects it: other binaries and the tests, and a
/// build that turns on just `leonida-gpu/diagnostics` (feature unification
/// included), leave their allocator uncounted and those counters at zero.
#[cfg(feature = "diagnostics")]
#[global_allocator]
static HEAP: leonida_gpu::Counting<mimalloc::MiMalloc> = leonida_gpu::Counting(mimalloc::MiMalloc);

#[derive(Parser)]
#[command(
    name = "leonida",
    version,
    about = "Run an Xbox Series title natively on Windows"
)]
struct Cli {
    /// Display language (e.g. en, de, fr, es, pl, pt-BR, ru, tr, zh-CN, zh-TW, auto).
    #[arg(long, global = true, value_name = "TAG")]
    lang: Option<String>,
    #[command(subcommand)]
    command: Command,
}

/// `leonida pipeline-recipes`.
#[cfg(windows)]
#[derive(Subcommand)]
enum RecipesCommand {
    /// Write the recipes of the pipeline cache folders' books and learned lists and of earlier recipes files,
    /// merged, one per key (the first met, inputs in order), with the tags of their `pipeline-tags.txt` and the
    /// files' own: keys, stages, container hashes, masked rows and graphics states only.
    Export {
        /// The file to write (`pipeline-recipes.bin`).
        #[arg(short, long)]
        out: PathBuf,
        /// Pipeline cache folders (`cache-2/pipelines`), one per PC or run, or recipes files an earlier export
        /// wrote (the shipped `pipeline-recipes.bin`): a file is read as recipes, a folder as a book.
        #[arg(required = true)]
        dirs: Vec<PathBuf>,
    },
    /// Count the recipes a player's files can describe (as a new player's start would), writing nothing.
    Check {
        /// The recipes file.
        file: PathBuf,
        /// The player's `shaders.rpf` or game folder.
        #[arg(required = true)]
        shaders: Vec<PathBuf>,
    },
}

#[derive(Subcommand)]
enum Command {
    /// Summarise one PE image: headers, sections, imports, TLS, build id.
    Inspect {
        file: PathBuf,
        /// List every imported function.
        #[arg(long)]
        imports: bool,
        /// List every exported function.
        #[arg(long)]
        exports: bool,
    },
    /// Aggregate the imports of every PE image under the given paths and
    /// show which ones our runtime covers. Defaults to the game directory
    /// (`LEONIDA_GAME_DIR`).
    Census {
        paths: Vec<PathBuf>,
        /// Do not count host pass-through as covered.
        #[arg(long)]
        strict: bool,
        /// List every missing `dll!function`, most used first.
        #[arg(long)]
        missing: bool,
    },
    /// List the `dll!export` pairs an import library describes.
    LibExports {
        lib: PathBuf,
        /// List every export, not just per-DLL counts.
        #[arg(long)]
        list: bool,
    },
    /// Find shader containers in files or directories (also inside engine
    /// archives, if uncompressed) and report their layout.
    ShaderInfo {
        paths: Vec<PathBuf>,
        /// Print one line per container found.
        #[arg(long)]
        verbose: bool,
        /// Also list the decoded native instructions (implies --verbose).
        #[arg(long)]
        disasm: bool,
    },
    /// Run every shader found (containers, SGD5 files) through the
    /// translator and report what it cannot handle yet.
    Translate {
        paths: Vec<PathBuf>,
        /// Check emitted DXIL with dxil.dll's validator (`LEONIDA_DXIL`,
        /// else the newest Windows SDK's).
        #[arg(long)]
        validate: bool,
        /// Also create a host D3D12 pipeline for each emitted shader.
        #[arg(long)]
        pipelines: bool,
        /// Print one line per program and outcome.
        #[arg(long)]
        list: bool,
        /// Fail if any program neither translates nor has a replacement in use, or is a listed
        /// ray program that kept its structure walks. To run before a release.
        #[arg(long)]
        strict: bool,
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<std::num::NonZeroUsize>,
    },
    /// Pipeline recipes (`pipeline-recipes.bin`): the descriptions of known pipelines, without their shaders.
    #[cfg(windows)]
    #[command(subcommand)]
    PipelineRecipes(RecipesCommand),
    /// Prepare, map and bind a title executable; with --execute, run it.
    Run {
        exe: PathBuf,
        /// What unimplemented imports do when called.
        #[arg(long, value_enum, default_value_t = Unimplemented::Trap)]
        unimplemented: Unimplemented,
        /// Disable host pass-through (everything must be implemented by us).
        #[arg(long)]
        strict: bool,
        /// Actually start the title. Without it, stop after binding.
        #[arg(long)]
        execute: bool,
        /// A script that ran `leonida first-start` itself just before says so: the first start is not run
        /// again before the title.
        #[arg(long)]
        first_start_tried: bool,
        /// The console model the title sees (device type, memory). Without
        /// it, the one chosen in the settings menu, else Series X.
        #[arg(long, value_enum)]
        console: Option<Console>,
        /// The title's budget for streamed memory (texture levels and
        /// geometry) in MB, in place of the one it sets for the console it
        /// sees: for a card with less memory than that console. Lower
        /// only; the title drops levels to fit.
        #[arg(long, value_name = "MB", value_parser = parse_budget_mb)]
        stream_budget: Option<u64>,
        /// The budget of the card's memory the layer goes by, in MB, in
        /// place of the system's where it is lower: for a card other
        /// programs share, or to run as a smaller card.
        #[arg(long, value_name = "MB", value_parser = parse_budget_mb)]
        card_budget: Option<u64>,
        /// Arguments for the title, after `--` (it reads the whole command
        /// line; a title that relaunches itself passes some).
        #[arg(last = true)]
        title_args: Vec<String>,
    },
    /// Translate every shader found (as `translate` finds them) into the
    /// shader cache, so that no run has to: a few minutes, once per change
    /// of the translator.
    Shaders {
        paths: Vec<PathBuf>,
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Make the host pipelines of every pipeline the title ever created
    /// (runs write them down unless `LEONIDA_PIPELINE_BOOK=0`), so that the
    /// driver's cache on disk has them before a run needs one: once per change
    /// of the translator or the driver. Goes on where it was stopped.
    /// (On this base: and their blobs, which the game looks up first.)
    #[cfg(windows)]
    Warm {
        /// Processes at once (default: two thirds of the logical cores).
        #[arg(long)]
        jobs: Option<usize>,
        /// At most this many pipelines.
        #[arg(long)]
        limit: Option<usize>,
        /// Those made before too.
        #[arg(long)]
        again: bool,
        /// Only the pipelines earlier runs drew with.
        #[arg(long)]
        used: bool,
        /// (What the processes it starts are given.)
        #[arg(long, hide = true)]
        these: Option<String>,
        /// (With --these: the process that puts them into the pipeline library.)
        #[arg(long, hide = true)]
        store: bool,
        /// (With --these: the process that makes them from their blobs once, for the driver's own cache.)
        #[arg(long, hide = true)]
        present: bool,
        /// The player's shader archive (`shaders.rpf`) or game folder, where the containers of the pipeline
        /// recipes are found (`LEONIDA_PIPELINE_RECIPES`, off by default).
        /// (On this base: the pipelines folder is the one `run` takes for that game, else `LEONIDA_GAME_DIR`'s.)
        #[arg(long)]
        shaders: Vec<PathBuf>,
    },
    /// The first start with the shipped pipeline list: translates the game's shaders and makes every pipeline of
    /// the list, once per list (`run` does it by itself before the title; this is the same step alone).
    #[cfg(windows)]
    FirstStart {
        /// The title's executable (its folder holds shaders.rpf).
        game: PathBuf,
        /// `run` says so: the title comes behind it. A player who stopped it three times in a row before then gets
        /// into the game without it once.
        #[arg(long)]
        then_game: bool,
    },
    /// Show the paths the environment gives (`LEONIDA_GAME_DIR`,
    /// `LEONIDA_CACHE_DIR`, `LEONIDA_DATA_DIR`) and check them.
    Config,
    /// Show the settings that work best on this PC (graphics card and its memory, system memory, processor,
    /// display) beside what is set now, as JSON, each with its reason. Starts no game and changes nothing unless
    /// `--apply` is given.
    Recommend {
        /// The game's executable or folder (default: `LEONIDA_GAME_DIR`, else the one title of the data folder).
        exe: Option<PathBuf>,
        /// Write the recommended lines to `settings.ini` and the menu's file beside it.
        #[arg(long, conflicts_with = "decline")]
        apply: bool,
        /// Only note that the player declined (the menu's file's `recommend_prompt = never`).
        #[arg(long)]
        decline: bool,
    },
    /// Bundle the latest logs and settings into a ZIP. Review it for personal information before sharing.
    ZipLogs,
    /// The frame generation tools a player installed next to this exe (MFG Unlocker, OptiScaler), found by
    /// their version resource, and what a start with the same environment would do about them
    /// (docs/frame-generation.md). Reads only.
    FgTools {
        /// One line of JSON instead of text (what the launcher reads).
        #[arg(long)]
        json: bool,
    },
    /// The displays `LEONIDA_DISPLAY` can name, as one line of JSON (what the launcher reads on Linux). Reads only.
    Displays,
    /// NVIDIA's shader heap for the game, through a driver profile of Mandy's own ("Mandy (shader
    /// heap)"): 1 or 2 GiB instead of the driver's 512 MiB, against device losses (0x887A0005) with ray
    /// tracing. Without an option: what applies now (reads only). Writing needs an administrator prompt.
    #[cfg(windows)]
    #[command(visible_alias = "nvprofile")]
    NvProfile {
        /// Set the heap to this many MiB (1024 or 2048) for leonida.exe, leonida_sm.exe, the native engine and this exe's
        /// own name.
        #[arg(long, conflicts_with = "remove")]
        mb: Option<u32>,
        /// Delete Mandy's profile (and the one an earlier beta made): the driver's own settings apply
        /// again.
        #[arg(long)]
        remove: bool,
        /// Only say whether the heap is 1 GiB or more for leonida.exe and this exe's own name (exit
        /// code 0), not (1), or no NVIDIA driver (2).
        #[arg(long, conflicts_with_all = ["mb", "remove"])]
        check: bool,
        /// More exe names to set or show, besides leonida.exe, leonida_sm.exe, leonida-native-game.exe and this exe's own name.
        #[arg(long = "exe")]
        exes: Vec<String>,
    },
}

impl Command {
    /// Whether this starts the title: only `run` with `--execute` does.
    fn starts_title(&self) -> bool {
        matches!(self, Command::Run { execute: true, .. })
    }

    /// Whether this makes shaders and pipelines and never plays.
    #[cfg_attr(not(windows), expect(dead_code))]
    fn only_prepares(&self) -> bool {
        matches!(self, Command::Warm { .. } | Command::FirstStart { .. })
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Unimplemented {
    Trap,
    Zero,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
}

const MAX_BUDGET_MB: u64 = 1_048_576;

fn parse_budget_mb(value: &str) -> Result<u64, String> {
    let mb = value
        .parse::<u64>()
        .map_err(|_| format!("budget must be a positive integer in MB (1..={MAX_BUDGET_MB})"))?;
    if (1..=MAX_BUDGET_MB).contains(&mb) {
        Ok(mb)
    } else {
        Err(format!(
            "budget must be a positive integer in MB (1..={MAX_BUDGET_MB})"
        ))
    }
}

fn main() -> Result<()> {
    allocator::settings();
    let cli = Cli::try_parse();
    // The title's 32-bit graphics heap needs 185 MB in one piece below 4 GB.
    // Keep its place before the log's thread, the mods, the title's images
    // and the drivers can take it. Nothing but a run of the title needs it.
    let low_memory = cli
        .as_ref()
        .is_ok_and(|cli| cli.command.starts_title())
        .then(leonida_hle::modules::xmem::reserve_low4g_cushion);
    agility::choose();
    #[cfg(windows)]
    if cli.as_ref().is_ok_and(|cli| cli.command.only_prepares()) {
        agility::windows_own();
    }
    leonida_core::logging::init();
    if let Some(low_memory) = low_memory {
        low_memory.log("at the start");
    }
    #[cfg(pgo_gen)]
    pgo_dump::start();
    leonida_tracy::thread_name("leonida-main");
    leonida_tracy::wait_for_profiler();
    let cli = cli.unwrap_or_else(|error| error.exit());
    leonida_core::i18n::initialize(cli.lang.as_deref());
    // The preparation of the shaders and its processes have no window, and the game's may be behind another.
    leonida_hle::runtime::keep_full_speed();
    // The age of this source, for the shader cache's clean-up of older translators' folders.
    if let Some(time) = header::commit_time() {
        leonida_gpu::shader_cache::set_source_time(time);
    }
    match cli.command {
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::Census {
            paths,
            strict,
            missing,
        } => census::run(paths, strict, missing),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Translate {
            paths,
            validate,
            pipelines,
            list,
            strict,
            jobs,
        } => {
            // `LEONIDA_VIEW_LIMIT=<null slot>`: translate as on a host whose view heap is capped
            // there, with the end of the title's slots that follows from it.
            if let Some(n) = view_limit_from_env(std::env::var("LEONIDA_VIEW_LIMIT").ok().as_deref()) {
                leonida_hle::translate_as_host(n);
            }
            translate::run(paths, validate, pipelines, list, strict, jobs.map(std::num::NonZeroUsize::get))
        }
        #[cfg(windows)]
        Command::PipelineRecipes(RecipesCommand::Export { out, dirs }) => recipes::export(&out, &dirs),
        #[cfg(windows)]
        Command::PipelineRecipes(RecipesCommand::Check { file, shaders }) => recipes::check(&file, &shaders),
        Command::Run {
            exe,
            unimplemented,
            strict,
            execute,
            first_start_tried,
            console,
            stream_budget,
            card_budget,
            title_args,
        } => {
            // The log's first lines: which leonida this is and what it runs on.
            header::print(&run_options(unimplemented, strict, execute, console, stream_budget, card_budget, title_args.len()));
            // Another build than the one known ends here, before anything is prepared for it.
            if execute {
                known_build::check(&exe)?;
                // Nor is anything prepared for a Windows without Media Foundation.
                leonida_gpu::refusal::require_media();
                // The second engine, if the player asked for it (`LEONIDA_NATIVE=1`): the game has been played then.
                let series_s = console.map(|console| matches!(console, Console::SeriesS));
                if let Some(code) = native::play(&exe, &native::Asked { series_s, stream_budget, card_budget, title_args: &title_args }) {
                    std::process::exit(code);
                }
                #[cfg(windows)]
                native::hold_saves().map_err(anyhow::Error::msg)?;
            }
            // Save the real profile name, then apply the mod alias before
            // querying the driver. Loading `nvapi64.dll` can pull in a
            // `winmm.dll` proxy beside leonida.exe as its own dependency.
            // A proxy or mod reads the process' name once, in its
            // `DllMain`, so `LEONIDA_HOST_NAME` (see `host_name::apply`) has to
            // be in place by then, or a patch gated on that name stays off.
            #[cfg(windows)]
            let own = nvprofile::own_name();
            let host = execute.then(host_name::apply);
            // The cards as they are: a tool may have one given as another from the first library on that brings it in, and
            // `nvapi64.dll`, just below, is one.
            if execute {
                leonida_gpu::real_card::note();
            }
            #[cfg(windows)]
            let heap = nvprofile::query_heap_mb(&own);
            #[cfg(not(windows))]
            let heap = None;
            leonida_hle::settings::shader_heap_is(heap);
            // The start options chosen in the settings menu, where the
            // environment and the command line leave them.
            let (stream_budget, card_budget) = run::menu_choices(&exe, stream_budget, card_budget);
            if let Some(host) = host {
                advisor::check(heap);
                advisor::again_from_the_menu();
                mods::load_all(host);
            }
            #[cfg(windows)]
            if execute {
                virage::load()?;
            }
            // The first start with the shipped pipeline list makes every pipeline of it before the title, whatever
            // started this exe (first_start.rs).
            // (On this base: after the settings menu's choices, which `run` puts in the environment: the first
            // start's processes then name their blobs and manifest as the game does.)
            // (On this base: only when the title really starts, `--execute`.)
            #[cfg(windows)]
            first_start_before_title(&exe, execute, first_start_tried);
            #[cfg(not(windows))]
            let _ = first_start_tried;
            run::run(
                &exe,
                unimplemented,
                strict,
                execute,
                console,
                stream_budget,
                card_budget,
                &title_args,
            )
        }
        // (Whatever files are asked for: they tell nothing of how long the game's own take.)
        Command::Shaders { paths, jobs } => {
            translate::precompile(paths, jobs, &leonida_time_left::Preparation::new(None))
        }
        #[cfg(windows)]
        Command::Warm {
            jobs,
            limit,
            again,
            used,
            these,
            store,
            present,
            shaders,
        } => {
            // Leonida: the driver-blobs step's process (`warm::driver_blobs`).
            if present && let Some(these) = these.as_deref() {
                return warm::present_these(these);
            }
            // On this base: the game's folder given names the pipelines folder as `run` takes it for that
            // game (its processes inherit it).
            if these.is_none()
                && let Some(game) = shaders.first()
            {
                run::precompile_for(&run::title_folder(game));
            }
            warm::run(jobs, limit, again, used, these, store, &shaders, &warm::preparation())
        }
        #[cfg(windows)]
        // On this base: the pipelines folder is the one `run` takes for this executable (`first_start::ensure`).
        // (Of the engine the player chose. `run` starts this for the usual one alone.)
        Command::FirstStart { game, then_game } => known_build::check(&game).and_then(|()| {
            leonida_gpu::refusal::require_media();
            match native::prepare(&game) {
                Some(ended) => ended,
                None => first_start::run(&game, then_game),
            }
        }),
        Command::Config => show_config(),
        Command::Recommend { exe, apply, decline } => {
            #[cfg(windows)]
            let heap = nvprofile::query_heap_mb(&nvprofile::own_name());
            #[cfg(not(windows))]
            let heap = None;
            recommend::run(exe.as_deref(), apply, decline, heap)
        }
        Command::ZipLogs => ziplogs::run(),
        Command::FgTools { json } => mods::fg_tools_report(json),
        Command::Displays => {
            println!("{}", leonida_gpu::windowplace::listed());
            Ok(())
        }
        #[cfg(windows)]
        Command::NvProfile {
            mb,
            remove,
            check,
            exes,
        } => nv_profile(
            &Driver,
            nvprofile::own_name(),
            mb,
            remove,
            check,
            exes,
            |code| std::process::exit(code),
        ),
    }
}

/// `run`'s first start before the title ([`first_start::before_title`]): only when the title really starts
/// (`--execute`), and `--first-start-tried` given on to it. (In a function of its own for its test.)
#[cfg(windows)]
fn first_start_before_title(exe: &std::path::Path, execute: bool, first_start_tried: bool) {
    if execute {
        first_start::before_title(exe, first_start_tried);
    }
}

/// What `leonida nv-profile` asks of NVIDIA's driver settings: Mandy's module ([`Driver`]), or a
/// fake in the tests.
#[cfg(windows)]
trait NvSettings {
    fn status(&self, exes: &[String]) -> Result<()>;
    fn check(&self, exes: &[String]) -> Result<bool>;
    fn install(&self, mb: u32, exes: &[String]) -> Result<()>;
    fn remove(&self) -> Result<()>;
}

/// The driver's own settings, through `leonida_gpu::nvprofile`.
#[cfg(windows)]
struct Driver;

#[cfg(windows)]
impl NvSettings for Driver {
    fn status(&self, exes: &[String]) -> Result<()> {
        nvprofile::status(exes)
    }

    fn check(&self, exes: &[String]) -> Result<bool> {
        nvprofile::check(exes)
    }

    fn install(&self, mb: u32, exes: &[String]) -> Result<()> {
        nvprofile::install(mb, exes)
    }

    fn remove(&self) -> Result<()> {
        nvprofile::remove()
    }
}

/// `leonida nv-profile`, Mandy's dispatch, run as `own` (this exe's file name): `--check` ends the
/// process through `exit` with [`check_code`], reading only the exes this line runs; the others
/// return their result, with Mandy's whole list of exe names.
#[cfg(windows)]
fn nv_profile(
    driver: &impl NvSettings,
    own: String,
    mb: Option<u32>,
    remove: bool,
    check: bool,
    exes: Vec<String>,
    exit: impl FnOnce(i32),
) -> Result<()> {
    let extra = with_own_name(own, exes);
    if check {
        let exes = nvprofile::checked_exe_names(&extra);
        exit(check_code(driver.check(&exes)));
        return Ok(());
    }
    let exes = nvprofile::exe_names(&extra);
    match (mb, remove) {
        (_, true) => driver.remove(),
        (Some(mb), false) => driver.install(mb, &exes),
        (None, false) => driver.status(&exes),
    }
}

/// `nv-profile --check`'s exit code, which the launcher reads: 0 the heap is 1 GiB or more, 1 it is
/// not (the driver's 512 MiB), 2 no answer (no NVIDIA driver, or an error).
#[cfg(windows)]
fn check_code(answer: Result<bool>) -> i32 {
    match answer {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => {
            println!("no answer: {e:#}");
            2
        }
    }
}

/// The names `nv-profile` is given besides `leonida.exe` and `leonida_sm.exe`: this exe's own
/// first, since the start reads the heap by it (`nvprofile::query_heap_mb`), then those of `--exe`.
#[cfg(windows)]
fn with_own_name(own: String, exes: Vec<String>) -> Vec<String> {
    std::iter::once(own).chain(exes).collect()
}

#[cfg(test)]
mod tests {
    use super::{describe_game_dir, parse_budget_mb, Cli};
    use clap::Parser;

    #[test]
    fn budget_parser_accepts_positive_values_without_shift_overflow() {
        assert_eq!(parse_budget_mb("1").unwrap(), 1);
        assert_eq!(parse_budget_mb("1048576").unwrap(), 1_048_576);
        assert!(parse_budget_mb("0").is_err());
        assert!(parse_budget_mb("1048577").is_err());
        assert!(parse_budget_mb("18446744073709551615").is_err());
    }

    #[test]
    fn only_a_run_of_the_title_reserves_low_memory() {
        let starts = |args: &[&str]| {
            Cli::try_parse_from([&["leonida"], args].concat()).is_ok_and(|cli| cli.command.starts_title())
        };
        // As the launcher starts it, and as the title starts itself again.
        assert!(starts(&["run", "game.exe", "--execute"]));
        assert!(starts(&["run", "game.exe", "--execute", "--console", "series-s", "--", "-again"]));
        for other in [
            &["run", "game.exe"][..],
            &["run", "game.exe", "--", "--execute"],
            &["translate", "folder", "--pipelines"],
            &["translate", "folder"],
            &["shader-info", "folder"],
            &["inspect", "game.exe"],
            &["--version"],
            &["--help"],
            &["run", "--execute"],
            &[],
        ] {
            assert!(!starts(other), "{other:?}");
        }
    }

    #[test]
    fn low_memory_is_reserved_before_anything_is_loaded_or_started() {
        let source = include_str!("main.rs");
        let body = &source[source.find("fn main() -> Result<()> {").unwrap()..];
        let at = |text: &str| body.find(text).unwrap_or_else(|| panic!("{text}"));
        let reserved = at("xmem::reserve_low4g_cushion");
        for later in ["agility::choose()", "logging::init()", "wait_for_profiler()", "mods::load_all(", "virage::load()", "run::run("] {
            assert!(reserved < at(later), "{later}");
        }
        // The second try, before the device and its drivers.
        let run = include_str!("run.rs");
        let again = run.find("reserve_low4g_cushion().log(\"before device creation\")").unwrap();
        assert!(again < run.find("dlss::prepare()").unwrap());
    }

    #[test]
    fn the_cards_are_noted_before_anything_that_can_bring_a_tool_in() {
        let source = include_str!("main.rs");
        let run = &source[source.find("            let host = execute.then(host_name::apply);").unwrap()..];
        let at = |text: &str| run.find(text).unwrap_or_else(|| panic!("{text}"));
        let noted = at("leonida_gpu::real_card::note();");
        assert!(noted < at("nvprofile::query_heap_mb(") && noted < at("mods::load_all("));
    }

    #[test]
    fn run_budgets_reject_zero_and_values_above_one_tib() {
        for option in ["--stream-budget", "--card-budget"] {
            for value in ["0", "1048577"] {
                let parsed = Cli::try_parse_from(["leonida", "run", "game.exe", option, value]);
                assert!(parsed.is_err(), "{option} {value} should be rejected");
            }
        }
        assert!(Cli::try_parse_from([
            "leonida",
            "run",
            "game.exe",
            "--stream-budget",
            "1048576",
            "--card-budget",
            "1"
        ])
        .is_ok());
    }

    #[test]
    fn config_distinguishes_a_game_file_from_its_directory() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(describe_game_dir(Some(dir)), dir.display().to_string());
        assert!(describe_game_dir(Some(&dir.join("Cargo.toml"))).contains("expected a directory"));
    }

    /// `run --execute` starts the first start's process before the title, `--first-start-tried` keeps it from
    /// starting, and `run` without `--execute` never starts it: from the command line as it is read, through what
    /// `main` calls. (The process is this test program, which runs no test on `first-start <name>`; the shipped list
    /// is the source tree's `pipeline-recipes.bin`.)
    #[cfg(windows)]
    #[test]
    fn runs_command_line_decides_whether_the_first_start_starts() {
        let started = |options: &[&str]| {
            let args = ["leonida", "run", "no_test_is_named_so"];
            let cli = Cli::try_parse_from(args.iter().chain(options)).unwrap();
            let super::Command::Run {
                exe,
                execute,
                first_start_tried,
                ..
            } = cli.command
            else {
                panic!("{options:?}: not run");
            };
            let _ = crate::warm::tests::started_in_job();
            super::first_start_before_title(&exe, execute, first_start_tried);
            crate::warm::tests::started_in_job().len()
        };
        assert_eq!(started(&["--execute"]), 1, "run --execute");
        let tried = ["--execute", "--first-start-tried"];
        assert_eq!(started(&tried), 0, "--first-start-tried");
        assert_eq!(started(&[]), 0, "without --execute");
    }
}

/// `leonida nv-profile` (also `nvprofile`) as Mandy had it, and the exit codes the launcher reads.
#[cfg(all(test, windows))]
mod nv_profile_tests {
    use super::{Cli, Command, NvSettings, check_code, nv_profile, nvprofile, with_own_name};
    use clap::Parser;
    use clap::error::ErrorKind;
    use std::cell::RefCell;

    /// The options `args` (after `leonida`) parse to: `--mb`, `--remove`, `--check`, `--exe`.
    fn parsed(args: &[&str]) -> Result<(Option<u32>, bool, bool, Vec<String>), ErrorKind> {
        let cli = Cli::try_parse_from(std::iter::once("leonida").chain(args.iter().copied()))
            .map_err(|e| e.kind())?;
        match cli.command {
            Command::NvProfile {
                mb,
                remove,
                check,
                exes,
            } => Ok((mb, remove, check, exes)),
            _ => panic!("{args:?} is not nv-profile"),
        }
    }

    #[test]
    fn without_an_option_it_shows_what_applies_under_both_names() {
        for name in ["nv-profile", "nvprofile"] {
            assert_eq!(parsed(&[name]), Ok((None, false, false, vec![])), "{name}");
        }
    }

    #[test]
    fn the_launchers_command_lines_parse_under_both_names() {
        // launcher/src-tauri/src/process.rs: `--check` before PLAY, then `--mb` elevated on its answer 1.
        for name in ["nv-profile", "nvprofile"] {
            assert_eq!(parsed(&[name, "--check"]), Ok((None, false, true, vec![])));
            assert_eq!(
                parsed(&[name, "--mb", "1024"]),
                Ok((Some(1024), false, false, vec![]))
            );
            assert_eq!(
                parsed(&[name, "--mb", "2048"]),
                Ok((Some(2048), false, false, vec![]))
            );
            assert_eq!(parsed(&[name, "--remove"]), Ok((None, true, false, vec![])));
        }
    }

    #[test]
    fn beta_s_other_callers_parse() {
        // The menu's `set_heap` (leonida-hle settings/extra.rs), the advisor and the .bat launcher.
        assert_eq!(
            parsed(&[
                "nv-profile",
                "--mb",
                "2048",
                "--exe",
                "game_scarlett_master.exe"
            ]),
            Ok((
                Some(2048),
                false,
                false,
                vec!["game_scarlett_master.exe".to_owned()]
            ))
        );
        assert_eq!(
            parsed(&["nv-profile", "--exe", "a.exe", "--exe", "b"]),
            Ok((None, false, false, vec!["a.exe".to_owned(), "b".to_owned()]))
        );
    }

    #[test]
    fn check_and_writes_do_not_go_together() {
        for args in [
            &["nv-profile", "--check", "--mb", "1024"][..],
            &["nv-profile", "--check", "--remove"],
            &["nv-profile", "--mb", "1024", "--remove"],
        ] {
            assert_eq!(parsed(args), Err(ErrorKind::ArgumentConflict), "{args:?}");
        }
    }

    /// `--cache` (the driver's shader disk cache size) is deliberately not ported: with full pipeline
    /// blobs, our own blobs serve and the driver's disk cache does not matter.
    #[test]
    fn there_is_no_cache_option() {
        assert_eq!(
            parsed(&["nv-profile", "--cache"]),
            Err(ErrorKind::UnknownArgument)
        );
    }

    #[test]
    fn check_answers_with_mandys_exit_codes() {
        assert_eq!(check_code(Ok(true)), 0, "raised");
        assert_eq!(check_code(Ok(false)), 1, "the driver's 512 MiB");
        assert_eq!(
            check_code(Err(anyhow::anyhow!("no nvapi64.dll"))),
            2,
            "no answer"
        );
    }

    /// A runtime that does not know the command (or an option) ends with clap's usage error, 2: the
    /// launcher reads it as no answer, never as a heap to raise.
    #[test]
    fn a_usage_error_reads_as_no_answer() {
        let err = Cli::try_parse_from(["leonida", "nv-profile", "--no-such-option"])
            .err()
            .unwrap();
        assert_eq!(err.exit_code(), check_code(Err(anyhow::anyhow!("usage"))));
    }

    #[test]
    fn the_exe_names_take_this_exes_own_name() {
        let names = |own: &str, extra: &[&str]| {
            let extra = extra.iter().map(|s| (*s).to_owned()).collect();
            nvprofile::exe_names(&with_own_name(own.to_owned(), extra))
        };
        assert_eq!(names("leonida.exe", &[]), ["leonida.exe", "leonida_sm.exe", "leonida-native-game.exe"]);
        assert_eq!(
            names("leonida.exe", &["game_scarlett_master.exe"]),
            ["leonida.exe", "leonida_sm.exe", "leonida-native-game.exe", "game_scarlett_master.exe"]
        );
        // A renamed runtime: the start reads the heap by this exe's own name (`query_heap_mb`).
        assert_eq!(
            names("leonida-diag.exe", &["other"]),
            [
                "leonida.exe",
                "leonida_sm.exe",
                "leonida-native-game.exe",
                "leonida-diag.exe",
                "other.exe"
            ]
        );
    }

    /// The driver's settings as the dispatch asks them, faked: `--check`'s answer (`None`: no NVIDIA
    /// driver, and then every call fails), and the calls made with their exe names.
    struct FakeDriver {
        answer: Option<bool>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeDriver {
        fn call(&self, what: String) -> anyhow::Result<()> {
            self.calls.borrow_mut().push(what);
            self.answer
                .map(|_| ())
                .ok_or_else(|| anyhow::anyhow!("no nvapi64.dll"))
        }
    }

    impl NvSettings for FakeDriver {
        fn status(&self, exes: &[String]) -> anyhow::Result<()> {
            self.call(format!("status {}", exes.join(",")))
        }

        fn check(&self, exes: &[String]) -> anyhow::Result<bool> {
            self.call(format!("check {}", exes.join(",")))?;
            Ok(self.answer.unwrap_or_default())
        }

        fn install(&self, mb: u32, exes: &[String]) -> anyhow::Result<()> {
            self.call(format!("install {mb} {}", exes.join(",")))
        }

        fn remove(&self) -> anyhow::Result<()> {
            self.call("remove".to_owned())
        }
    }

    /// `leonida nv-profile <args>` through clap and the dispatch, run as `own`: the calls made, the exit
    /// code it ended with (`--check`), and whether it returned `Ok`.
    fn dispatch(
        answer: Option<bool>,
        own: &str,
        args: &[&str],
    ) -> (Vec<String>, Option<i32>, bool) {
        let args: Vec<&str> = std::iter::once("nv-profile")
            .chain(args.iter().copied())
            .collect();
        let (mb, remove, check, exes) = parsed(&args).expect("nv-profile parses");
        let driver = FakeDriver {
            answer,
            calls: RefCell::default(),
        };
        let mut code = None;
        let done = nv_profile(&driver, own.to_owned(), mb, remove, check, exes, |c| {
            code = Some(c)
        });
        (driver.calls.into_inner(), code, done.is_ok())
    }

    fn calls(calls: &[&str]) -> Vec<String> {
        calls.iter().map(|c| (*c).to_owned()).collect()
    }

    /// What the launcher reads before PLAY: the process ends with `--check`'s code, 0, 1 or 2.
    #[test]
    fn check_ends_the_process_with_mandys_codes() {
        let check = calls(&["check leonida.exe"]);
        assert_eq!(
            dispatch(Some(true), "leonida.exe", &["--check"]),
            (check.clone(), Some(0), true)
        );
        assert_eq!(
            dispatch(Some(false), "leonida.exe", &["--check"]),
            (check.clone(), Some(1), true)
        );
        assert_eq!(
            dispatch(None, "leonida.exe", &["--check"]),
            (check, Some(2), true)
        );
    }

    /// `--check` reads the exes this line runs: leonida.exe and this exe's own name (and any `--exe`),
    /// not leonida_sm.exe, which nothing on it starts.
    #[test]
    fn check_reads_leonida_and_the_own_name_only() {
        assert_eq!(
            dispatch(Some(true), "leonida-diag.exe", &["--check"]).0,
            calls(&["check leonida.exe,leonida-diag.exe"])
        );
        assert_eq!(
            dispatch(Some(true), "leonida.exe", &["--check", "--exe", "x"]).0,
            calls(&["check leonida.exe,x.exe"])
        );
    }

    /// `--mb` writes Mandy's whole list, with this exe's own name and those of `--exe`.
    #[test]
    fn mb_writes_mandys_list_and_the_own_name() {
        assert_eq!(
            dispatch(Some(true), "leonida-diag.exe", &["--mb", "1024"]),
            (
                calls(&["install 1024 leonida.exe,leonida_sm.exe,leonida-native-game.exe,leonida-diag.exe"]),
                None,
                true
            )
        );
        assert_eq!(
            dispatch(
                Some(true),
                "leonida.exe",
                &["--mb", "2048", "--exe", "title.exe"]
            )
            .0,
            calls(&["install 2048 leonida.exe,leonida_sm.exe,leonida-native-game.exe,title.exe"])
        );
    }

    #[test]
    fn remove_removes_and_does_nothing_else() {
        let remove = (calls(&["remove"]), None, true);
        assert_eq!(dispatch(Some(true), "leonida.exe", &["--remove"]), remove);
        assert_eq!(
            dispatch(Some(true), "leonida.exe", &["--remove", "--exe", "x"]),
            remove
        );
    }

    #[test]
    fn without_an_option_it_shows_mandys_list() {
        assert_eq!(
            dispatch(Some(true), "leonida-diag.exe", &[]),
            (
                calls(&["status leonida.exe,leonida_sm.exe,leonida-native-game.exe,leonida-diag.exe"]),
                None,
                true
            )
        );
    }

    /// A refused write ends `leonida` with an error (exit code 1): the launcher's elevated `--mb` reads
    /// only 0 as done.
    #[test]
    fn a_failed_write_or_read_is_an_error() {
        for args in [&["--mb", "1024"][..], &["--remove"], &[]] {
            let (_, code, ok) = dispatch(None, "leonida.exe", args);
            assert_eq!((code, ok), (None, false), "{args:?}");
        }
    }
}

/// `leonida run`'s options in words, for the log's `launch` line: the ones
/// given, without the title's path or its arguments' text.
fn run_options(
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    console: Option<Console>,
    stream_budget: Option<u64>,
    card_budget: Option<u64>,
    title_args: usize,
) -> String {
    let mut options = Vec::new();
    match console {
        Some(Console::SeriesX) => options.push("--console series-x".to_owned()),
        Some(Console::SeriesS) => options.push("--console series-s".to_owned()),
        None => options.push("no --console (the settings menu's choice, else Series X)".to_owned()),
    }
    if execute {
        options.push("--execute".to_owned());
    }
    if strict {
        options.push("--strict".to_owned());
    }
    if matches!(unimplemented, Unimplemented::Zero) {
        options.push("--unimplemented zero".to_owned());
    }
    if let Some(mb) = stream_budget {
        options.push(format!("--stream-budget {mb}"));
    }
    if let Some(mb) = card_budget {
        options.push(format!("--card-budget {mb}"));
    }
    if title_args > 0 {
        options.push(format!("{title_args} arguments for the title"));
    }
    options.join(" ")
}

#[cfg(test)]
#[test]
fn run_options_are_said_without_the_titles_path() {
    assert_eq!(
        run_options(Unimplemented::Trap, false, true, Some(Console::SeriesS), None, Some(6144), 0),
        "--console series-s --execute --card-budget 6144"
    );
    assert_eq!(
        run_options(Unimplemented::Zero, true, false, None, Some(2500), None, 2),
        "no --console (the settings menu's choice, else Series X) --strict --unimplemented zero --stream-budget 2500 2 arguments for the title"
    );
}

fn describe_game_dir(path: Option<&std::path::Path>) -> String {
    match path {
        Some(p) if p.is_dir() => p.display().to_string(),
        Some(p) if p.is_file() => format!("{}  (expected a directory, got a file)", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    }
}

fn show_config() -> Result<()> {
    let cfg = leonida_core::Config::load()?;
    let game = describe_game_dir(cfg.game_dir.as_deref());
    let tag = leonida_core::i18n::language();
    let lang_name = leonida_core::i18n::language_name(tag).unwrap_or(tag);
    println!("language    : {tag} ({lang_name})");
    println!("game_dir    : {game}");
    println!("cache_dir   : {}", cfg.cache_dir.display());
    println!("data_dir    : {}", cfg.data_dir.display());
    for p in cfg.game_dir.iter().chain([&cfg.cache_dir, &cfg.data_dir]) {
        if let Err(e) = leonida_core::ensure_outside_repo(p) {
            println!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn translate_requires_a_positive_worker_count() {
    let zero = Cli::try_parse_from(["leonida", "translate", "--jobs", "0"]);
    assert_eq!(zero.err().unwrap().kind(), clap::error::ErrorKind::ValueValidation);
    assert!(Cli::try_parse_from(["leonida", "translate", "--jobs", "1"]).is_ok());
    assert!(Cli::try_parse_from(["leonida", "translate"]).is_ok());
}

/// Paths given on the command line, or the game directory (`LEONIDA_GAME_DIR`).
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    use anyhow::Context;

    let paths = if paths.is_empty() {
        vec![leonida_core::Config::load()?.game_dir.context("no paths given and LEONIDA_GAME_DIR is not set")?]
    } else {
        paths
    };
    for root in &paths {
        std::fs::metadata(root).with_context(|| format!("opening scan root {}", root.display()))?;
    }
    Ok(paths)
}

#[cfg(test)]
#[test]
fn scans_report_a_missing_root_even_when_another_exists() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let missing = file.join("missing");
    assert!(default_paths(vec![file.clone()]).is_ok());
    let err = default_paths(vec![file, missing.clone()]).unwrap_err();
    assert!(err.to_string().contains(&*missing.to_string_lossy()));
}

/// Parses the diagnostic null-slot override. Trim shell-added whitespace, as other LEONIDA switches do.
fn view_limit_from_env(value: Option<&str>) -> Option<u32> {
    value.and_then(|value| value.trim().parse().ok())
}

#[cfg(test)]
mod view_limit_tests {
    use super::view_limit_from_env;

    #[test]
    fn view_limit_accepts_shell_whitespace() {
        assert_eq!(view_limit_from_env(Some(" 1024 ")), Some(1024));
        assert_eq!(view_limit_from_env(Some("1024 ")), Some(1024));
        assert_eq!(view_limit_from_env(Some("\t1024\n")), Some(1024));
    }

    #[test]
    fn view_limit_ignores_missing_or_invalid_values() {
        for value in [None, Some(""), Some("   "), Some("abc"), Some("4294967296")] {
            assert_eq!(view_limit_from_env(value), None, "{value:?}");
        }
    }
}

/// The instrumented build of `scripts/build_dist_pgo.ps1`: the profile
/// runtime writes its counters only at a normal exit, and the bench ends the
/// game by force, so a thread writes them every 30 s (each write replaces the
/// file with the counts so far; `LLVM_PROFILE_FILE` names it). A `--cfg` of
/// that script, not a feature: a feature changes the names of every function
/// of this crate, and the final build then finds no profile for them.
#[cfg(pgo_gen)]
mod pgo_dump {
    unsafe extern "C" {
        fn __llvm_profile_get_filename() -> *const std::ffi::c_char;
        fn __llvm_profile_write_file() -> i32;
    }

    pub(crate) fn start() {
        let _ = std::thread::Builder::new().name("leonida-pgo".into()).spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_secs(30));
            // SAFETY: provided by the profile runtime that `-Cprofile-generate` links; the name is a C string it
            // leaves to the caller (a few bytes each time, never freed).
            let name = unsafe { __llvm_profile_get_filename() };
            // SAFETY: as above.
            let file = (!name.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned());
            // The runtime appends to the file it wrote before, and merging adds every copy up: the loading, written
            // before the counters start from zero, would come back in, and the first minutes count many times. Only
            // the last state is kept; the one before it stays as `.previous` for a game stopped while writing.
            if let Some(file) = &file {
                let _ = std::fs::rename(file, format!("{file}.previous"));
            }
            // SAFETY: as above.
            let written = unsafe { __llvm_profile_write_file() };
            tracing::info!(written, file, "pgo: profile counters written");
        });
    }
}
