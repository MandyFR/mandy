//! `leonida`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod advisor;
mod agility;
mod census;
mod inspect;
mod leonida;
mod out;
#[cfg(all(windows, feature = "diagnostics"))]
mod native_scan;
#[cfg(all(windows, feature = "diagnostics"))]
mod replay;
#[cfg(windows)]
mod event_detours;
#[cfg(windows)]
mod event_mips;
#[cfg(windows)]
mod event_pieces;
#[cfg(windows)]
mod event_tables;
#[cfg(windows)]
mod game_actions;
#[cfg(windows)]
mod player;
#[cfg(windows)]
mod player_context;
#[cfg(all(windows, feature = "diagnostics"))]
mod player_find;
mod run;
mod shader;
#[cfg(windows)]
mod subrender;
mod translate;
#[cfg(windows)]
mod recipes;
#[cfg(windows)]
mod warm;
#[cfg(windows)]
mod first_start;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};

use crate::out::say;

#[derive(Parser)]
#[command(
    name = "leonida",
    version,
    about = "Run an Xbox Series title natively on Windows",
    after_help = "To play, start Launcher.bat (or scripts\\play-d3d12.ps1, d3d12\\scripts\\play-nvidia.ps1): they \
                  pass `run <title exe> --execute` with the settings. Started with no command, this help ends \
                  the run with exit code 2."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// `leonida pipeline-recipes`.
#[cfg(windows)]
#[derive(Subcommand)]
enum RecipesCommand {
    /// Write the recipes of the pipeline cache folders' books and learned lists, merged, one per key, with the
    /// tags of their `pipeline-tags.txt`: keys, stages, container hashes, masked rows and graphics states only.
    Export {
        /// The file to write (`pipeline-recipes.bin`).
        #[arg(short, long)]
        out: PathBuf,
        /// Pipeline cache folders (`cache-2/pipelines`), one per PC or run.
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
    /// show which ones our runtime covers. Defaults to the configured
    /// game and test-title directories.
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
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<usize>,
        /// Warm the run's shader cache: a file of shader hashes (the 16
        /// hex digits a run's log names a shader by, anywhere in a line);
        /// the containers with those hashes are translated into the
        /// cache and nothing else is done. Set `LEONIDA_HOST_WAVE` and
        /// `LEONIDA_VIEW_LIMIT` to what the run's log says of the host.
        #[arg(long)]
        warm: Option<PathBuf>,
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
    /// NVIDIA's shader heap for the game, through a driver profile of Mandy's own ("Mandy (shader
    /// heap)"): 1 or 2 GiB instead of the driver's 512 MiB, against device losses (0x887A0005) with ray
    /// tracing. Without an option: what applies now (reads only). Writing needs an administrator prompt.
    #[cfg(windows)]
    NvProfile {
        /// Set the heap to this many MiB (1024 or 2048) for leonida.exe and leonida_sm.exe.
        #[arg(long, conflicts_with = "remove")]
        mb: Option<u32>,
        /// Delete Mandy's profile: the driver's own settings apply again.
        #[arg(long)]
        remove: bool,
        /// Only say whether the heap is 1 GiB or more (exit code 0), not (1), or no NVIDIA driver (2).
        #[arg(long, conflicts_with_all = ["mb", "remove"])]
        check: bool,
        /// Only say whether NVIDIA's shader cache size is Unlimited (exit code 0), not (1), or no NVIDIA driver (2).
        #[arg(long, conflicts_with_all = ["mb", "remove", "check"])]
        cache: bool,
        /// More exe names to set or show, besides leonida.exe and leonida_sm.exe.
        #[arg(long = "exe")]
        exes: Vec<String>,
    },
    /// Make the host pipelines of every pipeline the title ever created
    /// (runs write them down unless `LEONIDA_PIPELINE_BOOK=0`), so that the
    /// driver's cache on disk has them before a run needs one: once per change
    /// of the translator or the driver. Goes on where it was stopped.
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
        /// The player's shader archive (`shaders.rpf`) or game folder, where the containers of the pipeline
        /// recipes are found (`LEONIDA_PIPELINE_RECIPES`, off by default).
        #[arg(long)]
        shaders: Vec<PathBuf>,
    },
    /// Pipeline recipes (`pipeline-recipes.bin`): the descriptions of known pipelines, without their shaders.
    #[cfg(windows)]
    #[command(subcommand)]
    PipelineRecipes(RecipesCommand),
    /// Write the shippable list of pipeline keys (`LEONIDA_PIPELINE_TAGS`): the keys of the data folders'
    /// `pipeline-tags.txt`, with their settings, runs, compile times and flags, merged. Keys only: no shader,
    /// no compiled pipeline, no record of the book is read.
    /// The first start with the shipped pipeline list: translates the game's shaders and makes every pipeline of
    /// the list, once per list (`run` does it by itself before the title; this is the same step alone).
    #[cfg(windows)]
    FirstStart {
        /// The title's executable (its folder holds shaders.rpf).
        game: PathBuf,
    },
    #[cfg(windows)]
    PipelineList {
        /// The file to write (`pipeline-list.txt`).
        out: PathBuf,
        /// Pipeline cache folders (`cache-2/pipelines`), one per PC or run.
        #[arg(required = true)]
        dirs: Vec<PathBuf>,
    },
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
        /// The console model the title sees (device type, memory).
        #[arg(long, value_enum, default_value_t = Console::SeriesX)]
        console: Console,
        /// Arguments for the title, after `--` (it reads the whole command
        /// line; a title that relaunches itself passes some).
        #[arg(last = true)]
        title_args: Vec<String>,
    },
    /// Run a captured frame's GPU work again (diagnostics builds; see
    /// docs/replay.md).
    #[cfg(all(windows, feature = "diagnostics"))]
    Replay(Box<replay::Replay>),
    /// Show the resolved configuration and check it.
    Config,
}

#[derive(Clone, Copy, ValueEnum)]
enum Unimplemented {
    Trap,
    Zero,
}

#[derive(Clone, Copy, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
}

/// Hides the console Windows made for this process alone: started from Explorer, a shortcut, or a
/// parent without a console, leonida.exe (a console program) gets an empty black window beside the
/// game. Its lines still go to the run's .log file. Left as it is when the console is shared (a
/// terminal, a script's console: more than one process attached) or when stdout is a pipe or a
/// file (play-nvidia.ps1, the launcher), so the command line works as before.
/// `LEONIDA_SHOW_CONSOLE=1` keeps the console window shown.
#[cfg(windows)]
fn hide_own_console() {
    if std::env::var_os("LEONIDA_SHOW_CONSOLE").is_some_and(|v| !v.is_empty() && v != "0") {
        return;
    }
    unsafe extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
        fn GetConsoleWindow() -> isize;
        fn GetStdHandle(which: u32) -> isize;
        fn GetConsoleMode(handle: isize, mode: *mut u32) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindow(window: isize, show: i32) -> i32;
    }
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const SW_HIDE: i32 = 0;
    let mut list = [0u32; 2];
    let mut mode = 0u32;
    // SAFETY: plain queries on this process's own console; a null window is skipped.
    unsafe {
        let window = GetConsoleWindow();
        let alone = GetConsoleProcessList(list.as_mut_ptr(), list.len() as u32) == 1;
        let console_out = GetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), &mut mode) != 0;
        if window != 0 && alone && console_out {
            ShowWindow(window, SW_HIDE);
        }
    }
}

fn main() -> Result<()> {
    #[cfg(windows)]
    hide_own_console();
    // Which Direct3D 12 runtime Windows loads (the Agility SDK beside the exe, or its own),
    // before anything uses Direct3D 12: it reads the version then.
    #[cfg(windows)]
    agility::match_d3d12_core();
    // Leonida's settings names (LEONIDA_X for LEONIDA_X), before any thread starts.
    let renamed = leonida::apply_settings_names();
    leonida_core::logging::init("info");
    // With the `tracy` feature, the profiler client (nothing without it).
    leonida_tracy::start();
    leonida_tracy::thread_name("leonida: main");
    // The audio recorder `run` starts for `LEONIDA_AUDIO_CAPTURE`.
    #[cfg(all(windows, feature = "diagnostics"))]
    if leonida_hle::modules::audio::capture::child() {
        return Ok(());
    }
    let cli = Cli::parse();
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
            jobs,
            warm,
        } => {
            // `LEONIDA_VIEW_LIMIT=<null slot>`: translate as on a host whose view heap is capped
            if let Some(n) = std::env::var("LEONIDA_VIEW_LIMIT").ok().and_then(|v| v.parse().ok()) {
                leonida_shader::emit::set_view_heap_limit(n);
            }
            // `LEONIDA_HOST_WAVE=32`: translate as for a GPU whose waves are at most 32 lanes
            if let Some(n) = std::env::var("LEONIDA_HOST_WAVE").ok().and_then(|v| v.parse().ok()) {
                leonida_shader::emit::set_host_max_wave(n);
            }
            if let Some(file) = warm {
                return translate::warm(paths, &file, jobs);
            }
            translate::run(paths, validate, pipelines, list, jobs)
        }
        Command::Shaders { paths, jobs } => translate::precompile(paths, jobs),
        #[cfg(windows)]
        Command::Warm { jobs, limit, again, used, these, store, shaders } => {
            warm::run(jobs, limit, again, used, these, store, &shaders)
        }
        #[cfg(windows)]
        Command::PipelineRecipes(RecipesCommand::Export { out, dirs }) => recipes::export(&out, &dirs),
        #[cfg(windows)]
        Command::PipelineRecipes(RecipesCommand::Check { file, shaders }) => recipes::check(&file, &shaders),
        #[cfg(windows)]
        Command::FirstStart { game } => first_start::run(&game),
        #[cfg(windows)]
        Command::PipelineList { out, dirs } => {
            let dirs: Vec<&std::path::Path> = dirs.iter().map(PathBuf::as_path).collect();
            let n = leonida_hle::pipeline_tags::export(&dirs, &out).map_err(|e| anyhow::anyhow!("writing {}: {e}", out.display()))?;
            println!("{n} pipeline keys written to {} (keys and their numbers only)", out.display());
            Ok(())
        }
        #[cfg(windows)]
        Command::NvProfile { mb, remove, check, cache, exes } => {
            use leonida_gpu::nvprofile;
            let exes = nvprofile::exe_names(&exes);
            if cache {
                std::process::exit(match nvprofile::cache(true) {
                    Ok(true) => 0,
                    Ok(false) => 1,
                    Err(e) => {
                        println!("no answer: {e:#}");
                        2
                    }
                });
            }
            if check {
                std::process::exit(match nvprofile::check(&exes) {
                    Ok(true) => 0,
                    Ok(false) => 1,
                    Err(e) => {
                        println!("no answer: {e:#}");
                        2
                    }
                });
            }
            match (mb, remove) {
                (_, true) => nvprofile::remove(),
                (Some(mb), false) => nvprofile::install(mb, &exes),
                (None, false) => nvprofile::status(&exes),
            }
        }
        Command::Run {
            exe,
            unimplemented,
            strict,
            execute,
            console,
            title_args,
        } => {
            // The first start with the shipped pipeline list makes every pipeline of it before the title, whatever
            // started this exe (first_start.rs).
            #[cfg(windows)]
            first_start::before_title(&exe);
            // The addresses translated shaders reach, held for the title's memory before a
            // library in the process takes them (`LEONIDA_TITLE_RANGE`).
            #[cfg(windows)]
            leonida_gpu::title_range::keep();
            // Early write-watched arena space in [2^37, 2^40) (`LEONIDA_LOW_EARLY_MB`) and
            // low-window upload pool fallback when `title_range` is not holding the range.
            #[cfg(windows)]
            leonida_hle::reserve_upload_space();
            leonida_hle::runtime::set_title_args(title_args);
            // What this run was started with, in its log.
            leonida_hle::runtime::log_settings(&leonida::settings_line(std::env::vars(), &renamed));
            run::run(&exe, unimplemented, strict, execute, console)
        }
        #[cfg(all(windows, feature = "diagnostics"))]
        Command::Replay(options) => replay::run(*options),
        Command::Config => show_config(),
    }
}

fn show_config() -> Result<()> {
    let cfg = leonida_core::Config::load()?;
    let status = |p: &Option<PathBuf>| match p {
        Some(p) if p.exists() => format!("{}", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    };
    say!(
        "config file : {}",
        cfg.source
            .as_ref()
            .map_or("(none)".into(), |p| p.display().to_string())
    );
    say!("game_dir    : {}", status(&cfg.game_dir));
    say!("cache_dir   : {}", cfg.cache_dir.display());
    say!("data_dir    : {}", cfg.data_dir.display());
    for t in &cfg.test_titles {
        say!("test_title  : {}", status(&Some(t.clone())));
    }
    for p in cfg
        .game_dir
        .iter()
        .chain(&cfg.test_titles)
        .chain([&cfg.cache_dir, &cfg.data_dir])
    {
        if let Err(e) = leonida_core::ensure_outside_repo(p) {
            say!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

/// Paths given on the command line, or the configured game + test titles.
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    if !paths.is_empty() {
        return Ok(paths);
    }
    let cfg = leonida_core::Config::load()?;
    let all: Vec<PathBuf> = cfg.game_dir.into_iter().chain(cfg.test_titles).collect();
    anyhow::ensure!(
        !all.is_empty(),
        "no paths given and none configured (see leonida.example.toml)"
    );
    Ok(all)
}

#[cfg(test)]
mod cli_tests {
    use clap::CommandFactory;

    #[test]
    fn the_help_says_how_to_play_since_a_wrapper_that_passes_no_command_ends_on_it() {
        // Two players' launcher reports ended on this help and exit code 2 (#3223, #2838): nothing in it said
        // what starts the game.
        let help = super::Cli::command().render_help().to_string();
        assert!(help.contains("Launcher.bat"), "{help}");
        assert!(help.contains("run <title exe> --execute"), "{help}");
    }

    #[test]
    fn no_command_is_a_usage_error_with_exit_code_2() {
        use clap::Parser;
        let err = super::Cli::try_parse_from(["leonida"]).err().expect("a command is required");
        assert_eq!(err.exit_code(), 2);
    }
}
