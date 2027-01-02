use std::path::Path;

use anyhow::{Context, Result};

use crate::{Console, Unimplemented};

pub fn run(
    exe: &Path,
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    console: Option<Console>,
    stream_budget: Option<u64>,
    card_budget: Option<u64>,
    title_args: &[String],
) -> Result<()> {
    use std::sync::Arc;
    use leonida_hle::{HleResolver, HostPolicy};
    use leonida_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    // A title that relaunched itself: the old process must be gone first.
    leonida_hle::modules::lifecycle::wait_for_previous();
    let cfg = leonida_core::Config::load()?;
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let prepared = leonida_loader::prepare(&original)?;
    let original_hash = prepared.original_hash.clone();
    let hash = prepared.original_hash.to_hex();
    let build = leonida_game::identify(&hash);
    match build {
        Some(build) => println!("build          {} ({hash})", build.label),
        None => println!("build          unknown ({hash})"),
    }

    let title_dir = exe.parent().unwrap_or(Path::new("."));
    let title = leonida_hle::runtime::Title::beside(title_dir);
    let settings = settings_path(&cfg, title_dir);
    // The trainer menu's favourites and positions, beside the settings.
    if let Err(e) = leonida_menu::shelf::open(&settings.with_file_name("trainer.txt")) {
        tracing::warn!("the trainer's file is left as it is: {e}");
    }
    use_caches(&cfg, &settings)?;
    let images = cfg.cache_subdir("images")?;
    // DirectStorage's decoded results, beside the translations.
    leonida_hle::modules::dstorage::use_cache(cfg.cache_subdir("dstorage")?);
    // Keep an owner in this scope until the watchdog guard has joined its worker.
    let image = Arc::new(leonida_loader::load(&prepared, &images)?);
    // The title's watchdog is fed while a draw or dispatch waits for its
    // pipeline (`leonida_gpu::pipeline`, "wait for every pipeline").
    if let Some(heartbeat) = leonida_loader::watchdog_heartbeat(image.base(), &original_hash) {
        leonida_hle::modules::d3d12x::feed_watchdog_at(heartbeat);
    }

    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: one run's memory map).
    drop(prepared);
    leonida_hle::runtime::set_main_image(image.base());
    leonida_hle::runtime::set_image_path(image.base(), exe);
    // Where the Lua mods' memory scan looks (`LEONIDA_LUA=0`: nothing reads it).
    leonida_lua::set_image(image.base(), image.info().size_of_image as usize);
    // `leonida.teleport` and the player's position for the mods (player.rs).
    crate::player::install(image.base(), image.info().size_of_image as usize);
    leonida_hle::modules::kernel::set_title_args(exe, title_args);
    println!(
        "mapped at      {:#x} (preferred {:#x})",
        image.base(),
        image.info().image_base
    );
    let resolver = HleResolver::new(if strict {
        HostPolicy::none()
    } else {
        HostPolicy::default()
    });
    let wanted = |dll: &str| title_dll(&resolver.host, dll);
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id))?;
    println!(
        "title          {:08X}, storage {} ({} MB)",
        title.id,
        storage.display(),
        title.storage_bytes >> 20
    );
    // The console's fixed drives: the package as `G:`, temporary files `T:`.
    leonida_hle::modules::files::mount_at('G', title_dir);
    let temp = cfg.data_subdir(&format!("{:08X}/temp", title.id))?;
    leonida_hle::modules::files::mount_at('T', &temp);
    leonida_hle::runtime::set_title(leonida_hle::runtime::Title { storage, ..title });
    // The command line's console, else the one chosen in the settings menu
    // (kept beside the settings file), else Series X.
    let chosen = leonida_hle::settings::chosen_console(&leonida_hle::runtime::title().settings_file());
    leonida_hle::settings::console_from_command_line(console.is_some());
    let console = console.unwrap_or(if chosen == Some(true) { Console::SeriesS } else { Console::SeriesX });
    leonida_hle::console::set(match console {
        Console::SeriesX => leonida_hle::console::Console::SeriesX,
        Console::SeriesS => leonida_hle::console::Console::SeriesS,
    });
    println!("console        {}", leonida_hle::console::current().name());
    leonida_hle::cardmem::ask(card_budget.map(|mb| mb << 20));
    let dlls = leonida_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        println!("title dll      {name} at {:#x}", dll.base());
        leonida_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    // The title's Bink exports go through the movie skipper when
    // LEONIDA_SKIP_BINK / LEONIDA_SKIP_INTRO ask for it (bound as before otherwise).
    let with_dlls = leonida_hle::modules::bink::SkipMovies { inner: &with_dlls };
    let show = |name: &str, report: BindReport| {
        println!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            println!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    show(&exe_name, image.bind_imports(&with_dlls, policy)?);
    if !execute {
        println!("not executing (pass --execute to start the title)");
        return Ok(());
    }

    // Native PlayStation button prompts (Cross / Circle / Square / Triangle / L1-R2 / Touchpad)
    // and PC Keyboard key-cap prompts:
    //   LEONIDA_PROMPTS=auto (default), followed as the player goes from one to the other:
    //     LEONIDA_CONTROLS=mnk                      -> keyboard key caps
    //     the last device used                   -> its prompts
    //     none used yet                          -> those of the pad connected, else key caps
    //   LEONIDA_PROMPTS=playstation|ps|dualsense: force PlayStation prompts
    //   LEONIDA_PROMPTS=keys|keycaps|keyboard|kb: force PC keyboard key-cap prompts
    //   LEONIDA_PROMPTS=xbox: keep stock Xbox prompts
    // F1 changes both variables in play: the hook is placed with every look then, and each load of the pictures, and
    // each one on the screen, asks which it is now.
    {
        use leonida_game::prompts::{self, Style};
        use leonida_hle::modules::gameinput;
        let changes = [PROMPTS, "LEONIDA_CONTROLS"].iter().any(|var| leonida_hle::settings::follows(var));
        let may_play = gameinput::mouse::mnk_may_play();
        let plan = prompts_now(may_play);
        if (changes || plan != PromptPlan::Xbox) && may_play {
            prompts::use_bound_keys(gameinput::mouse::bound_keys());
            prompts::use_driving_keys(gameinput::mouse::driving_keys());
            prompts::use_printed_signs(gameinput::mouse::printed_signs());
        }
        let label = match plan {
            PromptPlan::Xbox => "Xbox buttons",
            PromptPlan::Fixed(Style::PlayStation) => "PlayStation symbols",
            PromptPlan::Fixed(Style::KeyCaps) => "Keyboard key caps",
            PromptPlan::Followed | PromptPlan::Pads => "the device in use",
        };
        let chosen: Option<(Vec<Style>, prompts::hook::Pick)> = match plan {
            _ if build.is_none() => None,
            PromptPlan::Fixed(style) if !changes => Some((vec![style], Box::new(move || Some(style)))),
            PromptPlan::Xbox if !changes => None,
            _ => {
                let input = gameinput::auto_prompt_input();
                Some((vec![Style::KeyCaps, Style::PlayStation], Box::new(move || shown(prompts_now(may_play), &input))))
            }
        };
        if let (Some((styles, pick)), Some(b)) = (chosen, build) {
            // SAFETY: the image is mapped and bound, and no title thread runs yet.
            match unsafe { prompts::hook::install(&image, b.key_prompts, styles, pick) } {
                Ok(()) => println!("prompts        {label}: hook placed"),
                Err(refused) => println!("prompts        {label}: {refused}"),
            }
        }
        leonida_hle::modules::gameinput::install_dualsense_triggers(&hash);
    }
    // Reserve a virtual-only cushion below 4 GiB before the host D3D12 device
    // (e.g. AMD `amdxc64.dll`) is created, so the title's 32-bit descriptor
    // heap reservation always fits.
    // `main` reserved its place first of all: this is the second try.
    leonida_hle::modules::xmem::reserve_low4g_cushion().log("before device creation");
    // Release DualSense adaptive triggers and stop pad rumble, and let a save under way be written, if `run`
    // returns normally or unwinds after startup.
    struct PadReleaseGuard;
    impl Drop for PadReleaseGuard {
        fn drop(&mut self) {
            leonida_hle::modules::gameinput::shutdown();
            leonida_hle::modules::xgamesave::settle();
        }
    }
    let _pad_release = PadReleaseGuard;
    // Which processors title threads run on, before anything starts one.
    leonida_hle::modules::placement::start();
    // Before the title makes its window.
    leonida_gpu::no_ghost();
    // Where the window was last, before the settings: the output size left to us is that of the display it opens on.
    leonida_gpu::windowplace::remember_in(leonida_hle::runtime::title().window_file());
    // The settings file before the hooks that read it.
    leonida_hle::settings::load(leonida_hle::runtime::title().settings_file());
    crate::wide::output(&image, &hash, &original, matches!(console, Console::SeriesS))?;
    drop(original);
    crate::folders::try_all(
        &leonida_hle::runtime::title().saves(),
        &[&cfg.cache_dir, &pipelines_dir(&cfg, &settings)?],
    );
    leonida_loader::report_crashes();
    leonida_loader::log_crashes_to(temp.with_file_name("crashes.log"));
    leonida_loader::last_steps::keep_in(temp.with_file_name("last-steps.txt"));
    leonida_hle::modules::kernel::report_host_aborts();
    leonida_hle::runtime::use_console_timers();
    // Every thread's stack when the title stops for good (the stall observer).
    leonida_hle::modules::d3d12x::stacks_at_stall(leonida_loader::dump_stacks);
    script_guard(&hash, image.base());
    script_reads(&hash, image.base());
    fault_guard(&hash, image.base());
    leonida_hle::modules::d3d12x::notices_from(guards_notice);
    #[cfg(feature = "diagnostics")]
    diagnostics();
    // Before any hook: it aims the title's instructions at moved arrays, and a detour's copy of some would not follow.
    let woken_late = crate::subrender::recording_threads(&hash, image.base());
    leonida_gpu::frame::say_steady(woken_late);
    crate::jobpool::install(&hash, image.base());
    crate::pool_take::install(&hash, image.base());
    crate::in_place::install(&hash, image.base());
    crate::crowd_room::install(&hash, image.base());
    crate::native_fixes::install(&hash, image.base());
    crate::draw_records::install(&hash, image.base());
    crate::constant_room::install(&hash, image.base());
    crate::child_guard::install(&hash, image.base());
    crate::late_unsubscribe::install(&hash, image.base());
    crate::slot_pools::install(&hash, image.base());
    crate::list_search::install(&hash, image.base());
    crate::detail_points::install(&hash, image.base());
    crate::spare_jobs::install(&hash, image.base());
    crate::half_done::install(&hash, image.base());
    crate::node_step::install(&hash, image.base());
    crate::gone_job::install(&hash, image.base());
    crate::photo_flash::install(&hash, image.base());
    crate::late_mark::install(&hash, image.base());
    crate::world_clear::install(&hash, image.base());
    crate::texture_room::install(&hash, image.base());
    crate::reset_pass::install(&hash, image.base());
    crate::first_move::install(&hash, image.base());
    crate::drawn_beside::install(&hash, image.base());
    // SAFETY: the title has not run. The build check precedes reading the instruction.
    unsafe {
        keep_timer_fraction(
            image.base() + 0x222_60f7,
            hash.as_str() == "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
            leonida_core::switch::on_by_default("LEONIDA_TIMER_FRACTION"),
        );
    }
    crate::broken_halves::install(&hash, image.base());
    crate::missing_part::install(&hash, image.base());
    crate::wheel_contacts::install(&hash, image.base());
    crate::script_end::install(&hash, image.base());
    crate::cutscene_question::install(&hash, image.base());
    crate::many_doors::install(&hash, image.base());
    crate::no_model::install(&hash, image.base());
    crate::old_page::install(&hash, image.base());
    crate::early_heap::install(&hash, image.base());
    crate::named_room::install(&hash, image.base());
    crate::list_room::install(&hash, image.base());
    crate::tree_reflections::install(&hash, image.base());
    crate::sound_effects::install(&hash, image.base());
    crate::lists_of_returns::install(&hash, image.base());
    crate::vehicle_search::install(&hash, image.base());
    crate::script_rate::install(&hash, image.base());
    crate::record_sets::install(&hash, image.base());
    crate::water_order::install(&hash, image.base());
    crate::water_clock::install(&hash, image.base());
    crate::street_lamps::install(&hash, image.base());
    crate::occlusion_stats::install(&hash, image.base());
    // After it: the functions it times stay the title's.
    // SAFETY: the image is mapped there and none of its code runs yet.
    unsafe { crate::sooner::install(image.base()) };
    crate::weather::install(&hash, image.base());
    bvh_builder(&image, &hash)?;
    crate::hooks::constant_uploads(&hash, image.base());
    crate::hooks::fence_wait(&hash, image.base());
    crate::hooks::wait_pairs(&hash, image.base());
    crate::hooks::audio_mix_unlock(&hash, image.base());
    crate::hooks::spatial_audio_init(&hash, image.base());
    crate::hooks::capacities(&hash, image.base());
    crate::hooks::range_allocator(&hash, image.base());
    crate::pieces::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::stream_pager(&hash, image.base(), stream_budget.map(|mb| mb << 20)).map_err(anyhow::Error::msg)?;
    crate::hooks::stream_park(&hash, image.base());
    crate::mips::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::streamed_final(&hash, image.base());
    crate::hooks::render_phases(&hash, image.base());
    crate::phasesample::start(image.base());
    crate::hooks::render_phases_create(&hash, image.base());
    crate::hooks::reflex(&hash, image.base());
    crate::join_wake::install(&hash, image.base());
    crate::job_look::install(&hash, image.base());
    crate::hooks::global_tables(&hash, image.base());
    crate::hooks::descriptor_tables(&hash, image.base());
    crate::hooks::wcheap_final(&hash, image.base());
    // The game actions (the trainer menu on at the start, read from the settings above, or
    // `LEONIDA_GAME_ACTIONS=1`; game_actions.rs): the title's cheat update, once a frame, goes through
    // the runtime, which runs there what the trainer (and the Lua mods) ask.
    // SAFETY: the image stays mapped, and nothing of it has run yet.
    let _ = unsafe { crate::game_actions::install(image.base(), image.info()) };
    // Where F1's Online tab finds the title once the player hosts or joins; nothing before.
    crate::game_actions::online::provide(&hash, &image);
    dlss(&hash, &image)?;
    if leonida_hle::modules::d3d12x::virtual_hud()
        && let Some(mode) = leonida_game::hooks::hooks(&hash).and_then(|hooks| hooks.upscaler_mode)
        && let Some(&output) = leonida_core::NATIVE_OUTPUT.get()
        && crate::hooks::frame_reset_for_hud(image.base(), &mode)
    {
        crate::hud_virtual::configure_live(image.base(), output);
    }
    crate::hooks::view_pool_free(&hash, image.base());
    crate::hooks::stream_band_choice(&hash, image.base());
    crate::hooks::settings(&hash, image.base());
    crate::hdr_peak::install(&hash, image.base());
    crate::hooks::lod_scale(&hash, image.base());
    crate::hooks::first_person(&hash, image.base());
    crate::first_person_fov::install(&hash, image.base());
    crate::hooks::no_vignette(&hash, image.base());
    crate::hooks::no_letterbox(&hash, image.base());
    crate::hooks::screen_effects();
    crate::stream_speed::install(&hash, image.base());
    crate::hooks::population(&hash, image.base());
    crate::hooks::turn_limit(&hash, image.base());
    crate::hooks::hair_sun_shadows(&hash, image.base());
    crate::hooks::gi_probe_latch(&hash, image.base());
    crate::gi_levels::install(&hash, image.base());
    crate::raw_reflections::install(&hash, image.base());
    crate::world_light::install(&hash, image.base());
    crate::no_rays::install(&hash, image.base());
    // Where the title keeps its clock, for the estimate that stands in for its rays (`leonida_gpu`'s `ambient`).
    if let Some(weather) = leonida_game::hooks::hooks(&hash).and_then(|h| h.weather) {
        // SAFETY: the clock of this exact image (its hash), mapped at that base for the run.
        unsafe { leonida_gpu::title_clock_at(image.base() + weather.schedule.clock) };
    }
    crate::glass_under_water::install(&hash, image.base());
    crate::light_cache::install(&hash, image.base());
    crate::trees::install(&hash, image.base());
    crate::phone_exposure::install(&hash, image.base());
    // SAFETY: the mapped title image; no title thread runs yet.
    unsafe { crate::title_fixes::install(&hash, image.base()) }.map_err(anyhow::Error::msg)?;
    crate::near_detail::install(&hash, image.base());
    if let Some(line) = leonida_shader::emit::reflect::summary() {
        tracing::info!("{line}");
    }
    crate::hooks::rain_height_range(&hash, image.base());
    crate::instance_list::install(&hash, image.base(), image.info().size_of_image as usize);
    // The mouse on the world map (build 1.0.2.1 only), before the title runs.
    // SAFETY: the mapped title image; no title thread runs yet.
    unsafe { leonida_hle::mapmouse::install(image.base()) };
    // And a marker set on it goes where the cursor is.
    // SAFETY: as above.
    unsafe { leonida_hle::mapmark::install_for(&hash, image.base()) };
    crate::copyback::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    #[cfg(feature = "diagnostics")]
    crate::hooks::mip_counts(&hash, image.base());
    #[cfg(feature = "diagnostics")]
    crate::hooks::speech(&hash, image.base());
    crate::hooks::video_planes(&hash, image.base());
    crate::heap_events::heap_events(&hash, image.base());
    // Direct 1:1 mouse camera (`LEONIDA_MOUSE_CAMERA=direct`), before the title runs.
    // SAFETY: the mapped title image; no title thread runs yet.
    unsafe { leonida_hle::mousehook::install(image.base()) };
    // « Save & quit » in the title's own pause menu (`LEONIDA_QUIT_ENTRY`).
    crate::pause_entry::install(&hash, image.base());
    // Keyboard driving and the vehicle camera auto-center switch (both opt-in).
    // SAFETY: the mapped title image; no title thread runs yet.
    unsafe { leonida_hle::vehicle::install(&hash, image.base()) };
    let late = LateDlls {
        host: resolver.host.clone(),
        title_dir: title_dir.to_owned(),
        cache_dir: images,
        policy,
        mapped: std::sync::Mutex::new(dlls.clone()),
        lock: LoaderLock::default(),
    };
    leonida_hle::runtime::set_title_dll_loader(Box::new(move |file| {
        late.load(file, show).map_err(|e| format!("{e:#}"))
    }));
    #[cfg(windows)]
    crate::virage::title_mapped(exe, &image)?;
    // Everything of leonida's own is written into the title: the mods' turn.
    crate::mods::load_after_the_title(image.base(), image.info().size_of_image as usize);
    // Ahead of what the title is going to ask Windows for.
    leonida_gpu::page_file::grow_ahead();
    // Start only after setup succeeds, immediately before title code can run.
    // The guard joins its worker before the mapped image is released.
    let _title_watchdog = quiet_title_watchdog(image.base(), &original_hash);
    // SAFETY: imports are bound; from here on we run title code.
    let main =
        unsafe { image.clone().spawn_main(dlls, leonida_hle::modules::placement::title_thread)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    drop(_title_watchdog);
    println!("title exited with {code}");
    Ok(())
}

/// `LEONIDA_SCRIPT_GUARD` (on): two known places of the title's scripts that read through nothing go on. The handler
/// counts, and the stall observer's thread says it.
fn script_guard(hash: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_SCRIPT_GUARD") {
        tracing::info!("script guard: off (LEONIDA_SCRIPT_GUARD)");
    } else if leonida_loader::enable_script_guard(hash, base) {
        tracing::info!("script guard: on, for two known crashes of the story's missions");
    } else {
        tracing::info!("script guard: none for this build");
    }
}

/// `LEONIDA_SCRIPT_READS` (on): what the title's scripts read through nothing is 0.
fn script_reads(hash: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_SCRIPT_READS") {
        tracing::info!("script reads: off (LEONIDA_SCRIPT_READS)");
    } else if leonida_loader::enable_script_reads(hash, base) {
        tracing::info!("script reads: what a script reads through nothing is 0");
    } else {
        tracing::info!("script reads: none for this build");
    }
}

/// `LEONIDA_FAULT_GUARD` (on): places of the title that read through nothing go on with the title's own answer for it.
fn fault_guard(hash: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_FAULT_GUARD") {
        tracing::info!("fault guard: off (LEONIDA_FAULT_GUARD)");
        return;
    }
    let skip = std::env::var("LEONIDA_FAULT_GUARD_SKIP").unwrap_or_default();
    let (on, unknown) = leonida_loader::enable_title_faults(hash, base, &skip);
    if !unknown.is_empty() {
        tracing::warn!("fault guard: LEONIDA_FAULT_GUARD_SKIP names no place {}", unknown.join(", "));
    }
    if on {
        tracing::info!(left_alone = skip, "fault guard: on, for known crashes of the title's own code");
    } else {
        tracing::info!("fault guard: none for this build");
    }
}

/// What the guards have to say; where they act they only count.
fn guards_notice() -> Option<String> {
    crate::title_fixes::script_repairs::say();
    let said = [
        leonida_loader::script_guard_notice(),
        leonida_loader::script_reads_notice(),
        leonida_loader::title_fault_notice(),
        crate::list_search::notice(),
        crate::detail_points::notice(),
        crate::spare_jobs::notice(),
    ];
    let said: Vec<String> = said.into_iter().flatten().collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// The title's caches as the game uses them, set before the title starts:
/// the graphics pipelines' residency, the shader translations and the
/// compiled pipelines' folder, our replacement shaders. The translations'
/// fingerprint and the blobs' names follow them; the precompile's processes
/// set up the same (`first_start` test `the_game_and_the_precompile_have_one_fingerprint`).
pub(crate) fn use_caches(cfg: &leonida_core::Config, settings: &Path) -> Result<()> {
    let keep = leonida_hle::settings::layer_value(settings, "keep_graphics_pipelines");
    let keep_env = std::env::var_os("LEONIDA_KEEP_GRAPHICS_PIPELINES");
    leonida_hle::modules::d3d12x::configure_graphics_pipeline_residency(keep_graphics_pipelines(
        keep_env.as_deref(),
        keep.as_deref(),
    ));
    leonida_hle::modules::d3d12x::use_shader_cache(
        cfg.cache_subdir("shaders")?,
        pipelines_dir(cfg, settings)?,
    );
    // Our replacement shaders (shader-replace beside the exe, or the folder LEONIDA_SHADER_REPLACE names; none with
    // LEONIDA_SHADER_REPLACE=0), before the title starts.
    leonida_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    // The samplers in the shaders are part of the blobs' names too.
    leonida_hle::settings::ask_aniso_16(settings);
    Ok(())
}

/// The title's settings file: `settings.ini` in the data folder's folder of
/// the title's id, from the package's `MicrosoftGame.config` in `title_dir`
/// (the title's own id without one).
pub(crate) fn settings_path(cfg: &leonida_core::Config, title_dir: &Path) -> std::path::PathBuf {
    let title = leonida_hle::runtime::Title::beside(title_dir);
    cfg.data_dir
        .join(format!("{:08X}", title.id))
        .join("settings.ini")
}

/// `LEONIDA_PRECOMPILE_TITLE`: the title's folder the precompile before the
/// title works for, set by `leonida first-start <exe>` (and `leonida warm
/// --shaders <the game's folder>`) for itself and the processes it starts
/// ([`precompile_for`]). Runtime-only: no blob's name follows it.
const PRECOMPILE_TITLE: &str = "LEONIDA_PRECOMPILE_TITLE";

/// The title's folder of `game`: the title's executable or a file beside it
/// (`shaders.rpf`), or the folder itself.
pub(crate) fn title_folder(game: &Path) -> std::path::PathBuf {
    if game.is_dir() {
        game.to_path_buf()
    } else {
        game.parent().map_or_else(|| ".".into(), Path::to_path_buf)
    }
}

/// The title's folder the precompile's pipelines folder follows: the one it
/// was given (`asked`, [`PRECOMPILE_TITLE`]), else `LEONIDA_GAME_DIR`, else
/// the current folder.
fn precompile_title(
    asked: Option<&std::ffi::OsStr>,
    game_dir: Option<&Path>,
) -> std::path::PathBuf {
    asked
        .filter(|asked| !asked.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| game_dir.map(Path::to_path_buf))
        .unwrap_or_else(|| ".".into())
}

/// The precompile works for the title in `title` (its folder), in this
/// process and those it starts ([`PRECOMPILE_TITLE`]).
pub(crate) fn precompile_for(title: &Path) {
    // SAFETY: set before the precompile starts a thread or a process; nothing reads the environment meanwhile.
    unsafe { std::env::set_var(PRECOMPILE_TITLE, title) };
}

/// The folder compiled pipelines are kept in for the precompile's title
/// ([`precompile_title`]), as `run` takes it for that title's executable.
pub(crate) fn pipelines_folder() -> Result<std::path::PathBuf> {
    let cfg = leonida_core::Config::load()?;
    pipelines_dir(&cfg, &precompile_settings(&cfg))
}

/// The settings file of the precompile's title ([`precompile_title`]).
pub(crate) fn precompile_settings(cfg: &leonida_core::Config) -> std::path::PathBuf {
    let title = precompile_title(
        std::env::var_os(PRECOMPILE_TITLE).as_deref(),
        cfg.game_dir.as_deref(),
    );
    settings_path(cfg, &title)
}

/// The folder compiled pipelines are kept in for the title in `title` (its
/// folder), as `run` takes it for its executable there ([`pipelines_dir`]):
/// `LEONIDA_PIPELINE_CACHE_DIR`, else `pipeline_cache_dir` of that title's
/// settings file, else the cache's `pipelines`.
pub(crate) fn pipelines_folder_for(
    cfg: &leonida_core::Config,
    title: &Path,
) -> Result<std::path::PathBuf> {
    pipelines_dir(cfg, &settings_path(cfg, title))
}

/// The folder compiled pipelines are kept in: `LEONIDA_PIPELINE_CACHE_DIR`,
/// else `pipeline_cache_dir` of the title's settings file (read here, before
/// the title starts), else the cache's `pipelines`. A folder asked for that
/// is inside the source tree or cannot be made is said once, and the
/// cache's is used.
pub(crate) fn pipelines_dir(cfg: &leonida_core::Config, settings: &Path) -> Result<std::path::PathBuf> {
    use leonida_core::config::{PipelinesFrom, cache_dir_at, pipelines_override};
    let setting = leonida_hle::settings::layer_value(settings, "pipeline_cache_dir");
    let env = std::env::var_os("LEONIDA_PIPELINE_CACHE_DIR");
    if let Some((dir, from)) = pipelines_override(env.as_deref(), setting.as_deref()) {
        let by = match from {
            PipelinesFrom::Env => "LEONIDA_PIPELINE_CACHE_DIR".to_owned(),
            PipelinesFrom::Settings => format!("pipeline_cache_dir in {}", settings.display()),
        };
        match cache_dir_at(&dir) {
            Ok(dir) => {
                let fixed = from == PipelinesFrom::Env && pipelines_override(None, setting.as_deref()).is_some();
                println!(
                    "pipelines      kept in {} (from {by}){}",
                    dir.display(),
                    if fixed { "; fixed by the environment: pipeline_cache_dir (LEONIDA_PIPELINE_CACHE_DIR)" } else { "" }
                );
                return Ok(dir);
            }
            Err(e) => tracing::warn!(
                "pipeline cache: {} (from {by}) cannot be used ({e:#}); the cache's pipelines folder is used",
                dir.display()
            ),
        }
    }
    cfg.cache_subdir("pipelines")
}

/// Whether warmed graphics pipelines stay resident: `LEONIDA_KEEP_GRAPHICS_PIPELINES`
/// when set, else `keep_graphics_pipelines` in settings.ini. The variable is read
/// trimmed: cmd's `set LEONIDA_KEEP_GRAPHICS_PIPELINES=1 && ...`
/// leaves `1 `, which was read as off with no word. Any value but `0` or `1` is
/// still off, and is now said.
fn keep_graphics_pipelines(env: Option<&std::ffi::OsStr>, setting: Option<&str>) -> bool {
    let Some(value) = env else {
        return setting == Some("on");
    };
    match value.to_str().map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => {
            tracing::warn!(
                value = ?value,
                "LEONIDA_KEEP_GRAPHICS_PIPELINES: not 0 or 1, graphics pipelines are not kept resident"
            );
            false
        }
    }
}

#[cfg(test)]
mod precompile_folder_tests {
    use std::path::Path;

    use super::{pipelines_folder_for, precompile_title, title_folder};

    /// The precompile works for the title it was given (`LEONIDA_PRECOMPILE_TITLE`, set by `leonida first-start
    /// <exe>`), not `LEONIDA_GAME_DIR` nor the current folder; without one given, `LEONIDA_GAME_DIR`.
    #[test]
    fn the_precompile_works_for_the_title_it_was_given() {
        let (given, game_dir) = (Path::new("D:\\games\\title"), Path::new("E:\\other"));
        assert_eq!(
            precompile_title(Some(given.as_os_str()), Some(game_dir)),
            given
        );
        assert_eq!(precompile_title(None, Some(game_dir)), game_dir);
        assert_eq!(
            precompile_title(Some("".as_ref()), Some(game_dir)),
            game_dir
        );
        assert_eq!(precompile_title(None, None), Path::new("."));
        // An executable or `shaders.rpf` names its folder; a folder, itself.
        let dir = std::env::temp_dir();
        assert_eq!(title_folder(&dir.join("title.exe")), dir);
        assert_eq!(title_folder(&dir.join("shaders.rpf")), dir);
        assert_eq!(title_folder(&dir), dir);
    }

    /// The precompile's pipelines folder is the one `run` takes for the same executable: `pipeline_cache_dir`
    /// of that title's settings file, whatever `LEONIDA_GAME_DIR` names.
    #[test]
    fn the_pipelines_folder_follows_the_titles_settings() {
        if std::env::var_os("LEONIDA_PIPELINE_CACHE_DIR").is_some() {
            eprintln!(
                "skipped: LEONIDA_PIPELINE_CACHE_DIR is set, it names the folder before the settings do"
            );
            return;
        }
        let root =
            std::env::temp_dir().join(format!("leonida-precompile-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (title, other, chosen) = (
            root.join("title"),
            root.join("other"),
            root.join("chosen pipelines"),
        );
        for dir in [&title, &other, &root.join("data").join("1234ABCD")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // The title's manifest gives its id: its settings are in `data\1234ABCD`.
        std::fs::write(
            title.join("MicrosoftGame.config"),
            "<Game><TitleId>1234ABCD</TitleId></Game>",
        )
        .unwrap();
        std::fs::write(
            root.join("data").join("1234ABCD").join("settings.ini"),
            format!("[layer]\npipeline_cache_dir = {}\n", chosen.display()),
        )
        .unwrap();
        let cfg = leonida_core::Config {
            game_dir: Some(other.clone()),
            cache_dir: root.join("cache"),
            data_dir: root.join("data"),
        };
        let folder = pipelines_folder_for(&cfg, &title_folder(&title.join("title.exe"))).unwrap();
        assert_eq!(folder, std::path::absolute(&chosen).unwrap());
        assert_ne!(folder, cfg.cache_dir.join("pipelines"));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod pipeline_residency_tests {
    use super::keep_graphics_pipelines;
    use std::ffi::OsStr;

    #[test]
    fn residency_is_opt_in_and_environment_overrides_the_settings_file() {
        assert!(!keep_graphics_pipelines(None, None));
        assert!(!keep_graphics_pipelines(None, Some("default")));
        assert!(!keep_graphics_pipelines(None, Some("off")));
        assert!(keep_graphics_pipelines(None, Some("on")));
        assert!(keep_graphics_pipelines(Some(OsStr::new("1")), Some("off")));
        assert!(!keep_graphics_pipelines(Some(OsStr::new("0")), Some("on")));
        assert!(!keep_graphics_pipelines(Some(OsStr::new("invalid")), Some("on")));
    }

    #[test]
    fn the_environment_value_is_read_trimmed() {
        // cmd's `set NAME=1 && leonida ...` keeps the space before `&&`.
        assert!(keep_graphics_pipelines(Some(OsStr::new("1 ")), None));
        assert!(keep_graphics_pipelines(Some(OsStr::new(" 1\t")), Some("off")));
        assert!(!keep_graphics_pipelines(Some(OsStr::new("0 ")), Some("on")));
        assert!(!keep_graphics_pipelines(Some(OsStr::new("")), Some("on")));
        assert!(!keep_graphics_pipelines(Some(OsStr::new("11")), None));
    }
}

/// The title's calls into the console's ray-tracing structure builder
/// (`XboxBvhBuilder.dll`) go to `leonida_gpu::bvh`, which answers the prebuild with the host's
/// sizes and the build, rehydrate and copy calls with host structures alone (the prebuild with
/// the DLL's own when the host has no ray tracing), and the title's structure memory is the
/// layer's buffers (`crate::hooks::bvh_memory`). Only if all four imports are there and both
/// memory functions are detoured; else no import is touched (a detour placed runs the function
/// as it was), and nothing builds the title's structures.
fn bvh_builder(image: &leonida_loader::LoadedImage, hash: &str) -> Result<()> {
    use leonida_hle::bvh;
    const DLL: &str = "xboxbvhbuilder";
    const PREBUILD: &str = "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@";
    let imports = [
        (PREBUILD, bvh::prebuild as *const () as usize),
        ("?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::build as *const () as usize),
        ("?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::rehydrate as *const () as usize),
        ("?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@", bvh::copy as *const () as usize),
    ];
    // All four first: one missing, or bound to nothing (the prebuild's is called without host
    // ray tracing), leaves every slot as it was.
    let bound = |symbol: &str| image.bound_import(DLL, symbol).is_some_and(|(_, at)| at != 0);
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| !bound(symbol)) {
        tracing::warn!("hook: none for the ray-tracing structure builder: no bound import {missing}");
        return Ok(());
    }
    if !crate::hooks::bvh_memory(hash, image.base()) {
        tracing::warn!("hook: none for the ray-tracing structure builder: its structure memory's functions are not detoured");
        return Ok(());
    }
    let mut console_prebuild = 0;
    for (symbol, entry) in imports {
        let original = image.hook_import(DLL, symbol, entry)?;
        if symbol == PREBUILD {
            console_prebuild = original.unwrap_or(0);
        }
        tracing::debug!("hook: {symbol} (host ray tracing)");
    }
    bvh::now_hooked(console_prebuild);
    Ok(())
}

/// Unless `LEONIDA_UPSCALER=off` (or `0`): the title's FidelityFX upscaler is answered
/// by DLSS, FSR, DittoSR or XeSS (`leonida_gpu::dlss`, `leonida_gpu::fsr`): the four
/// FidelityFX imports go to the layer and the title's upscaler pick is
/// detoured to the FidelityFX path. Everything is checked first (the build's
/// hooks, the imports, NGX, AMD's runtime and DittoSR's on the host device,
/// and Intel's library where XeSS is the one asked for);
/// each one missing is said, and with none the title is left as it is.
fn dlss(hash: &str, image: &leonida_loader::LoadedImage) -> Result<()> {
    use leonida_hle::dlss;
    const DLL: &str = "amd_fidelityfx_loader_xbox";
    let mode = leonida_game::hooks::hooks(hash).and_then(|h| h.upscaler_mode);
    if !dlss::wanted() {
        if let Some(mode) = mode {
            crate::hooks::upscaler_mode_pick_only(image.base(), &mode);
        }
        return Ok(());
    }
    let not_used = |why: &str| {
        println!("dlss           not used: {why}");
        dlss::not_used(why);
        if let Some(mode) = mode {
            crate::hooks::upscaler_mode_pick_only(image.base(), &mode);
        }
    };
    let Some(mode) = mode else {
        println!("dlss           not used: no hooks for this build (the upscaler's pick)");
        dlss::not_used("no hooks for this build (the upscaler's pick)");
        return Ok(());
    };
    let imports = [
        ("ffxCreateContext", dlss::create_context as *const () as usize),
        ("ffxDestroyContext", dlss::destroy_context as *const () as usize),
        ("ffxDispatch", dlss::dispatch as *const () as usize),
        ("ffxQuery", dlss::query as *const () as usize),
    ];
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| image.bound_import(DLL, symbol).is_none()) {
        not_used(&format!("no import {missing}"));
        return Ok(());
    }
    // Each upscaler readied by itself: one missing leaves the other.
    let mut ready = false;
    let (amd, ditto) = (leonida_hle::ffx::Library::Amd, leonida_hle::ffx::Library::Ditto);
    let prepared = [
        (dlss::DLSS, "DLSS", dlss::prepare()),
        (dlss::FSR, "FSR", leonida_hle::fsr::prepare(amd)),
        (dlss::DITTO, "DittoSR", leonida_hle::fsr::prepare(ditto)),
    ];
    let xess = dlss::prepare_xess().map(|prepared| (dlss::XESS, "XeSS", prepared));
    for (upscaler, name, prepared) in prepared.into_iter().chain(xess) {
        match prepared {
            Ok(line) => {
                println!("dlss           {name}: {line}");
                ready = true;
            }
            Err(why) => {
                println!("dlss           {name} not there: {why}");
                dlss::missing(upscaler, &why);
            }
        }
    }
    if !ready {
        not_used("none of DLSS, FSR, DittoSR and XeSS is there");
        // #4191: frame generation goes by the layer's upscaler, and the menu
        // still takes it; said here, with what an UPDATE package alone lacks.
        println!("dlss           no frame generation in this run either: it goes by the layer's upscaler");
        if let Some(hint) = std::env::current_exe().ok().as_deref().and_then(Path::parent).and_then(runtimes_hint) {
            println!("dlss           {hint}");
        }
        return Ok(());
    }
    // The imports first: only the FidelityFX path calls them, and it is not
    // taken until the pick is detoured. The console's FidelityFX code is
    // never called.
    for (symbol, entry) in imports {
        image.hook_import(DLL, symbol, entry)?;
        tracing::debug!("hook: {symbol} (LEONIDA_UPSCALER)");
    }
    if crate::hooks::upscaler_mode(image.base(), &mode) {
        // Frame generation goes by the upscaler dispatch's inputs.
        crate::hooks::camera_source(hash, image.base());
        // Each generator's answer: NGX's where DLSS's prepare made it
        // ready, AMD's where its runtime loads (`leonida_hle::ffx::prepare`).
        for line in leonida_hle::dlssfg::prepare() {
            println!("dlss           {line}");
        }
    }
    Ok(())
}

/// What to say where neither the `fsr` nor the `dlss` folder is in
/// `exe_dir` (leonida.exe's): an UPDATE package extracted into a new folder
/// has neither, and then no upscaler or frame generation of the layer's.
fn runtimes_hint(exe_dir: &Path) -> Option<&'static str> {
    (!exe_dir.join("fsr").is_dir() && !exe_dir.join("dlss").is_dir()).then_some(
        "neither an fsr nor a dlss folder is beside leonida.exe: the FULL package carries both, the UPDATE package neither (it goes over a FULL install)",
    )
}

#[cfg(test)]
mod runtimes_hint_tests {
    /// #4191: the UPDATE package alone has no `fsr` folder.
    #[test]
    fn the_hint_is_given_only_where_both_folders_are_missing() {
        let dir = std::env::temp_dir().join(format!("leonida-runtimes-hint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(super::runtimes_hint(&dir).is_some());
        std::fs::create_dir_all(dir.join("fsr")).unwrap();
        assert!(super::runtimes_hint(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The debugging aids (README): scheduled stack dumps.
#[cfg(feature = "diagnostics")]
fn diagnostics() {
    leonida_loader::dump_stacks_on_schedule();
    leonida_hle::modules::audio::timing_probe();
}

/// DLLs the host or our runtime provide are never taken from the title.
fn title_dll(host: &leonida_hle::HostPolicy, dll: &str) -> bool {
    !host.allows(dll) && !leonida_hle::registry().iter().any(|m| m.serves(dll))
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
struct LateDlls {
    host: leonida_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: leonida_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, leonida_loader::LoadedImage)>>,
    lock: LoaderLock,
}

impl LateDlls {
    /// Every `LoadLibrary` of the title comes here first. Returns a title
    /// image called `file`, mapping it and the title DLLs it needs first,
    /// binding them and running their `DllMain` on the calling thread, as
    /// the Windows loader would; `None` if `file` is no title image.
    fn load(
        &self,
        file: &str,
        show: impl Fn(&str, leonida_loader::BindReport),
    ) -> Result<Option<usize>> {
        use leonida_hle::runtime::{forget_image, image_named, set_image_path};
        // Waits while another thread initialises a DLL; a `DllMain` that
        // loads another DLL re-enters.
        self.lock.hold(|| {
            if let Some(base) = image_named(file) {
                return Ok(Some(base));
            }
            let new = {
                let mut mapped = self.mapped.lock().unwrap_or_else(|e| e.into_inner());
                let wanted = |dll: &str| title_dll(&self.host, dll) && image_named(dll).is_none();
                let new = leonida_loader::load_title_dll(
                    file,
                    &self.title_dir,
                    &self.cache_dir,
                    &wanted,
                )?;
                let hle = leonida_hle::HleResolver::new(self.host.clone());
                let old = leonida_loader::WithTitleDlls {
                    inner: &hle,
                    dlls: &mapped,
                };
                let resolver = leonida_loader::WithTitleDlls {
                    inner: &old,
                    dlls: &new,
                };
                // As at startup: Bink imports of DLLs loaded later too.
                let resolver = leonida_hle::modules::bink::SkipMovies { inner: &resolver };
                for (name, dll) in &new {
                    println!(
                        "title dll      {name} at {:#x} (loaded by the title)",
                        dll.base()
                    );
                    show(name, dll.bind_imports(&resolver, self.policy)?);
                    set_image_path(dll.base(), &self.title_dir.join(name));
                }
                // Visible before their `DllMain`s run, which may load more.
                mapped.extend(new.iter().cloned());
                new
            };
            let failed = new.iter().enumerate().find_map(|(i, (name, dll))| {
                // SAFETY: bound above, dependencies attached first.
                let attached = unsafe { dll.attach() };
                attached
                    .err()
                    .map(|e| (i, e.context(format!("attaching {name}"))))
            });
            let Some((i, error)) = failed else {
                return Ok(new.last().map(|(_, dll)| dll.base()));
            };
            // As `LoadLibrary` does when a `DllMain` fails: detach what this
            // load attached (the failed one too) and unmap all of it.
            let bases: Vec<_> = new.iter().map(|(_, d)| d.base()).collect();
            self.mapped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(_, d)| !bases.contains(&d.base()));
            for (_, done) in new[..=i].iter().rev() {
                // SAFETY: attached (or failing to) on this thread just now.
                unsafe { done.detach() };
            }
            for (_, dll) in new {
                forget_image(dll.base());
                // SAFETY: detached, and no title code holds it yet.
                unsafe { dll.unload() };
            }
            Err(error)
        })
    }
}

/// The Windows loader lock's shape: one thread at a time, re-entered by
/// the thread that holds it.
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

impl LoaderLock {
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let me = std::thread::current().id();
        let lock = || self.owner.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut owner = lock();
            while owner.0.is_some_and(|o| o != me) {
                owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner());
            }
            *owner = (Some(me), owner.1 + 1);
        }
        // Released on every path out of `hold`, including a panicking `f`:
        // otherwise a panic inside a DLL load leaves the count at 1 and the
        // owner at a dead thread, and every later `hold` waits forever.
        struct Release<'a>(&'a LoaderLock);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                let mut owner = self.0.owner.lock().unwrap_or_else(|e| e.into_inner());
                owner.1 -= 1;
                if owner.1 == 0 {
                    owner.0 = None;
                    self.0.free.notify_one();
                }
            }
        }
        let _release = Release(self);
        f()
    }
}

#[cfg(test)]
mod loader_lock_tests {
    use super::LoaderLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    /// A panicking closure inside `hold` must not leak the lock: later
    /// `hold`s from other threads must still get in (pre-fix they hang,
    /// because the owner stays `Some(dead thread)` and the count at 1).
    #[test]
    fn hold_releases_the_lock_when_the_closure_panics() {
        let lock = Arc::new(LoaderLock::default());
        let panicked = {
            let lock = lock.clone();
            // Keep the panic message out of the test log.
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(|_| {}));
            let result = std::thread::spawn(move || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lock.hold(|| panic!("dll load failed"))))
            })
            .join()
            .expect("the worker thread itself must not panic");
            std::panic::set_hook(hook);
            result
        };
        assert!(panicked.is_err(), "the panic must propagate out of hold");

        let counter = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let worker = {
            let lock = lock.clone();
            let counter = counter.clone();
            std::thread::spawn(move || {
                lock.hold(|| {
                    counter.fetch_add(1, Ordering::SeqCst);
                });
                let _ = tx.send(());
            })
        };
        // Fail rather than hang if the lock leaked.
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "hold() deadlocked after a panicking load"
        );
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        let _ = worker.join();
    }
}

/// What `LEONIDA_PROMPTS` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptsAsked {
    /// `auto`, and unset, empty or unknown: chosen at start.
    Auto,
    /// `xbox`: the title's own prompts.
    Xbox,
    /// `playstation` (`ps`, `dualsense`) or `keys` (`keycaps`, `keyboard`, `kb`).
    Forced(leonida_game::prompts::Style),
}

/// `LEONIDA_PROMPTS`, as [`leonida_core::switch::word`] reads it.
fn prompts_asked(value: Option<&std::ffi::OsStr>) -> PromptsAsked {
    use leonida_game::prompts::Style;
    let words = [
        "auto",
        "playstation",
        "ps",
        "dualsense",
        "keys",
        "keycaps",
        "keyboard",
        "kb",
        "xbox",
    ];
    match leonida_core::switch::word_in("LEONIDA_PROMPTS", value, &words) {
        Some("xbox") => PromptsAsked::Xbox,
        Some("playstation" | "ps" | "dualsense") => PromptsAsked::Forced(Style::PlayStation),
        Some("keys" | "keycaps" | "keyboard" | "kb") => PromptsAsked::Forced(Style::KeyCaps),
        _ => PromptsAsked::Auto,
    }
}

/// What the prompts show ([`prompt_plan`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptPlan {
    /// The device in use, as the player goes from one to the other
    /// (`gameinput::auto_prompt_input`).
    Followed,
    /// The pad in use, whatever is pressed on the keyboard: a gamepad alone was chosen in F1.
    Pads,
    /// One style, whatever is used.
    Fixed(leonida_game::prompts::Style),
    /// The title's own prompts: no hook.
    Xbox,
}

/// The variable of "Button icons" in F1.
const PROMPTS: &str = "LEONIDA_PROMPTS";

/// What the prompts show now: `LEONIDA_PROMPTS` and `LEONIDA_CONTROLS` as F1 has them (`leonida_core::live`).
/// Asked for each picture; `may_play` as [`prompt_plan`] has it, the same for the whole run.
fn prompts_now(may_play: bool) -> PromptPlan {
    use leonida_game::prompts::Style;
    use leonida_hle::modules::gameinput::mouse;
    const XBOX: u32 = 1;
    const PLAYSTATION: u32 = 2;
    const KEYS: u32 = 3;
    static ASKED: leonida_core::live::Live =
        leonida_core::live::Live::new(|| match prompts_asked(std::env::var_os(PROMPTS).as_deref()) {
            PromptsAsked::Auto => 0,
            PromptsAsked::Xbox => XBOX,
            PromptsAsked::Forced(Style::PlayStation) => PLAYSTATION,
            PromptsAsked::Forced(Style::KeyCaps) => KEYS,
        });
    let asked = match ASKED.get() {
        XBOX => PromptsAsked::Xbox,
        PLAYSTATION => PromptsAsked::Forced(Style::PlayStation),
        KEYS => PromptsAsked::Forced(Style::KeyCaps),
        _ => PromptsAsked::Auto,
    };
    prompt_plan(asked, mouse::controls_mode(), may_play)
}

/// `LEONIDA_PROMPTS=auto` follows the device in use, but with the mouse and
/// keyboard asked for (`LEONIDA_CONTROLS=mnk`), which shows key caps, and with a
/// gamepad alone where F1 may let the mouse and keyboard in (`may_play`): the key
/// caps are those of the mouse and keyboard then, not of the keyboard that stands
/// in for a pad, so they are not shown before.
fn prompt_plan(
    asked: PromptsAsked,
    mode: leonida_hle::modules::gameinput::mouse::ControlsMode,
    may_play: bool,
) -> PromptPlan {
    use leonida_hle::modules::gameinput::mouse::ControlsMode;
    match asked {
        PromptsAsked::Auto if mode == ControlsMode::Mnk => PromptPlan::Fixed(leonida_game::prompts::Style::KeyCaps),
        PromptsAsked::Auto if mode == ControlsMode::Pad && may_play => PromptPlan::Pads,
        PromptsAsked::Auto => PromptPlan::Followed,
        PromptsAsked::Xbox => PromptPlan::Xbox,
        PromptsAsked::Forced(style) => PromptPlan::Fixed(style),
    }
}

/// The look of `plan`: none for the title's own Xbox pictures. `input` says the device in use, of the pads alone if
/// it is given true.
fn shown(
    plan: PromptPlan,
    input: &dyn Fn(bool) -> leonida_hle::modules::gameinput::LastInput,
) -> Option<leonida_game::prompts::Style> {
    use leonida_game::prompts::Style;
    use leonida_hle::modules::gameinput::LastInput;
    match plan {
        PromptPlan::Xbox => None,
        PromptPlan::Fixed(style) => Some(style),
        PromptPlan::Followed | PromptPlan::Pads => match input(plan == PromptPlan::Pads) {
            LastInput::KeyboardMouse => Some(Style::KeyCaps),
            LastInput::PlayStationPad => Some(Style::PlayStation),
            LastInput::Pad => None,
        },
    }
}

#[cfg(test)]
mod prompt_style_tests {
    use super::{PromptPlan, PromptsAsked, prompt_plan, prompts_asked, shown};
    use leonida_game::prompts::Style;
    use leonida_hle::modules::gameinput::{LastInput, mouse::ControlsMode};
    use std::ffi::OsStr;

    /// What F1 has now picks each look: the device in use is asked only where it counts.
    #[test]
    fn the_look_goes_by_what_f1_has_now() {
        let never = |_| -> LastInput { panic!("the device in use does not count") };
        assert_eq!(shown(PromptPlan::Xbox, &never), None);
        assert_eq!(shown(PromptPlan::Fixed(Style::PlayStation), &never), Some(Style::PlayStation));
        let keys = |pads_alone| if pads_alone { LastInput::PlayStationPad } else { LastInput::KeyboardMouse };
        assert_eq!(shown(PromptPlan::Followed, &keys), Some(Style::KeyCaps));
        assert_eq!(shown(PromptPlan::Pads, &keys), Some(Style::PlayStation), "a key pressed changes nothing");
        assert_eq!(shown(PromptPlan::Pads, &|_| LastInput::Pad), None);
    }

    #[test]
    fn prompts_variable_maps_each_word_to_its_style() {
        let asked = |v: &str| prompts_asked(Some(OsStr::new(v)));
        assert_eq!(prompts_asked(None), PromptsAsked::Auto, "unset");
        assert_eq!(asked("auto"), PromptsAsked::Auto);
        assert_eq!(asked("xbox"), PromptsAsked::Xbox);
        for v in ["playstation", "ps", "dualsense", " PS "] {
            assert_eq!(asked(v), PromptsAsked::Forced(Style::PlayStation), "{v:?}");
        }
        for v in ["keys", "keycaps", "keyboard", "kb", "Keys\r"] {
            assert_eq!(asked(v), PromptsAsked::Forced(Style::KeyCaps), "{v:?}");
        }
    }

    #[test]
    fn prompts_variable_reads_empty_and_unknown_as_auto() {
        for v in ["", "key", "playstation5", "1"] {
            let asked = prompts_asked(Some(OsStr::new(v)));
            assert_eq!(asked, PromptsAsked::Auto, "{v:?}");
        }
    }

    #[test]
    fn mouse_and_keyboard_asked_for_shows_key_caps_even_with_pads() {
        for may_play in [false, true] {
            let plan = prompt_plan(PromptsAsked::Auto, ControlsMode::Mnk, may_play);
            assert_eq!(plan, PromptPlan::Fixed(Style::KeyCaps));
        }
    }

    #[test]
    fn auto_follows_the_device_in_use_and_a_style_asked_for_stays() {
        assert_eq!(prompt_plan(PromptsAsked::Auto, ControlsMode::Auto, true), PromptPlan::Followed);
        // A gamepad alone: the keyboard that stands in for one has its own key caps where nothing lets the mouse in.
        assert_eq!(prompt_plan(PromptsAsked::Auto, ControlsMode::Pad, false), PromptPlan::Followed);
        assert_eq!(prompt_plan(PromptsAsked::Auto, ControlsMode::Pad, true), PromptPlan::Pads);
        for mode in [ControlsMode::Auto, ControlsMode::Pad, ControlsMode::Mnk] {
            assert_eq!(prompt_plan(PromptsAsked::Xbox, mode, true), PromptPlan::Xbox);
            assert_eq!(
                prompt_plan(PromptsAsked::Forced(Style::PlayStation), mode, true),
                PromptPlan::Fixed(Style::PlayStation)
            );
        }
    }
}

#[cfg(test)]
#[test]
fn no_shader_is_made_again_for_a_start_option_of_the_menu() {
    for (_, var, _) in leonida_hle::settings::VARIABLES {
        assert!(!leonida_shader::SWITCHES.contains(var), "{var}");
    }
}

/// The start options chosen in the settings menu (its own file beside the
/// title's settings file, `leonida_hle::settings`): each variable the
/// environment does not set is set from it, each budget the command line
/// does not give is taken from it. Run before the advisor, mods and title.
pub fn menu_choices(exe: &Path, stream: Option<u64>, card: Option<u64>) -> (Option<u64>, Option<u64>) {
    let Ok(cfg) = leonida_core::Config::load() else { return (stream, card) };
    let title_dir = exe.parent().unwrap_or(Path::new("."));
    let title = leonida_hle::runtime::Title::beside(title_dir);
    let Ok(storage) = cfg.data_subdir(&format!("{:08X}/storage", title.id)) else { return (stream, card) };
    let settings = storage.with_file_name("settings.ini");
    let value = |key: &str| leonida_hle::settings::menu_value(&settings, key);
    for &(key, var, to) in leonida_hle::settings::VARIABLES {
        // An empty variable counts as unset, as for the menu (`settings::extra`'s `fixed`).
        if std::env::var_os(var).is_some_and(|v| !v.is_empty()) {
            continue;
        }
        if let Some(to) = value(key).as_deref().and_then(to) {
            // SAFETY: at the start, before any thread of ours reads the environment.
            unsafe { std::env::set_var(var, to) };
            leonida_hle::settings::set_by_menu(var);
            println!("settings       menu: {var}={to}");
        }
    }
    let budget = |key: &str| value(key).and_then(|v| crate::parse_budget_mb(&v).ok());
    (stream.or_else(|| budget("stream_budget")), card.or_else(|| budget("card_budget")))
}
/// Keep the fractional millisecond carry by storing EAX instead of EDX.
///
/// # Safety
/// For the supported build, `at` is the mapped timer instruction and the title has not run.
unsafe fn keep_timer_fraction(at: usize, known_build: bool, enabled: bool) {
    // This hash matches exactly one three-byte sequence: mov [rcx+0x10], edx.
    const STORE: leonida_core::title_code::Code =
        leonida_core::title_code::Code::new(3, 0x6a0d_451b_01de_e28d);

    if !enabled {
        tracing::info!("game timers: fractional carry fix disabled (LEONIDA_TIMER_FRACTION)");
        return;
    }
    if !known_build {
        tracing::warn!("game timers: fractional carry fix is for build 1.0.2.1");
        return;
    }
    // SAFETY: the caller's promise. The patch checks the whole instruction.
    let patched = unsafe { leonida_loader::patch_part(at, &STORE, 1, &[0x41]) };
    match patched {
        Ok(()) => tracing::info!("game timers: fractional carry kept"),
        Err(e) => tracing::warn!("game timers: fractional carry fix left unapplied: {e}"),
    }
}

#[cfg(test)]
#[test]
fn game_timers_keep_fraction_only_at_expected_instruction() {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    // Assemble the test instructions from the MOV opcode, ModR/M and displacement.
    let store = |register: u8, displacement| [0x89, 0x41 | (register << 3), displacement];
    let expected = store(2, 0x10);
    let replacement = store(0, 0x10);
    // SAFETY: this test owns the page and never executes it.
    unsafe {
        let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        assert!(!page.is_null());
        let instruction = page.cast::<[u8; 3]>();
        for (original, known_build, enabled, wanted) in [
            (expected, true, true, replacement),
            ([0x8b, expected[1], expected[2]], true, true, [0x8b, expected[1], expected[2]]),
            (store(1, 0x10), true, true, store(1, 0x10)),
            (store(2, 0x11), true, true, store(2, 0x11)),
            (expected, true, false, expected),
            (expected, false, true, expected),
        ] {
            instruction.write(original);
            keep_timer_fraction(instruction as usize, known_build, enabled);
            assert_eq!(instruction.read(), wanted);
        }
        assert_ne!(VirtualFree(page, 0, MEM_RELEASE), 0);
    }
}

/// `LEONIDA_TITLE_WATCHDOG=0`: the title's watchdog is told to quit. It ends
/// the process when its heartbeat has not changed for 30 one-second ticks,
/// by writing to address 0 (`+0x23cf683`, which reads as a crash); leonida
/// feeds the heartbeat while a draw waits for its pipeline, but a stall
/// elsewhere (stream-in, a long driver call) still trips it. In
/// VIctory-NVIDIA every run on an RTX 5060 Laptop that ended at
/// `+0x23cf683` had stood 30 s with its frames stopped first. The flag is
/// set again every half second, as the title may clear it while it starts.
/// Off by default: with it a real hang stays a hang instead of ending.
struct QuietTitleWatchdog {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for QuietTitleWatchdog {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(worker) = self.worker.take() {
            // Wake the worker immediately; joining guarantees it can no longer
            // touch the mapped image when run returns and drops it.
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn quiet_title_watchdog(base: usize, hash: &blake3::Hash) -> Option<QuietTitleWatchdog> {
    if !std::env::var("LEONIDA_TITLE_WATCHDOG").is_ok_and(|v| v.trim() == "0") {
        return None;
    }
    let Some(flag) = leonida_loader::watchdog_quit_flag(base, hash) else {
        eprintln!(
            "LEONIDA_TITLE_WATCHDOG=0: the title's watchdog is not where it is in 1.0.2.1; left alone"
        );
        return None;
    };
    eprintln!("LEONIDA_TITLE_WATCHDOG=0: the title's 30 s watchdog is told to quit");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker_stop = std::sync::Arc::clone(&stop);
    let worker = std::thread::Builder::new()
        .name("leonida-watchdog-off".to_owned())
        .spawn(move || {
            // SAFETY: the guard joins this worker before the mapped image is
            // dropped, so this writable byte remains valid for the worker's life.
            let byte = unsafe { &*(flag as *const std::sync::atomic::AtomicU8) };
            while !worker_stop.load(std::sync::atomic::Ordering::Acquire) {
                byte.fetch_or(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::park_timeout(std::time::Duration::from_millis(500));
            }
        });
    match worker {
        Ok(worker) => Some(QuietTitleWatchdog {
            stop,
            worker: Some(worker),
        }),
        Err(error) => {
            eprintln!(
                "LEONIDA_TITLE_WATCHDOG=0: the title's watchdog could not be told to quit: {error}"
            );
            None
        }
    }
}

#[cfg(test)]
mod quiet_title_watchdog_tests {
    use super::QuietTitleWatchdog;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn dropping_the_guard_stops_and_joins_its_worker() {
        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker_finished = Arc::clone(&finished);
        let worker = std::thread::spawn(move || {
            while !worker_stop.load(Ordering::Acquire) {
                std::thread::park();
            }
            worker_finished.store(true, Ordering::Release);
        });

        drop(QuietTitleWatchdog {
            stop,
            worker: Some(worker),
        });
        assert!(finished.load(Ordering::Acquire));
    }
}
