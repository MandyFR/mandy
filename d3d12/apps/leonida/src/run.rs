use std::path::Path;

use anyhow::{Context, Result};

#[cfg(windows)]
use crate::out::say;
#[cfg(all(windows, any(feature = "diagnostics", test)))]
use crate::out::say_err;
use crate::{Console, Unimplemented};

#[cfg(any(windows, test))]
const SKIP_CPU_CHECK_ENV: &str = "LEONIDA_SKIP_CPU_CHECK";

#[cfg(any(windows, test))]
fn skip_cpu_check(value: Option<&str>) -> bool {
    value == Some("1")
}

#[cfg(any(windows, test))]
fn check_cpu_features_with(has_avx2: bool, skip_env: Option<&str>) -> Result<()> {
    if has_avx2 || skip_cpu_check(skip_env) {
        return Ok(());
    }
    anyhow::bail!(
        "this CPU does not support AVX2, which Xbox Series titles require; \
         set {SKIP_CPU_CHECK_ENV}=1 to bypass this check (for example under CPU emulation such as Intel SDE)"
    );
}

/// Leonida: `LEONIDA_RESOLUTION=<width>x<height>` (`leonida_loader::resolution`), the title's output size on either
/// console and with any upscaler, `LEONIDA_SERIES_S_OUTPUT=1440|2160` its older alias; said either way. Unset or `auto`:
/// the size of the screen the title's window opens on (read here, before the loader writes the size and before the
/// title makes its window), as the closest size the loader can write (`resolution::for_screen`); `native`: the
/// console's own. An older output switch set by hand (`LEONIDA_OUTPUT`, `LEONIDA_OUTPUT_1440`, `LEONIDA_OUTPUT_ASPECT`)
/// keeps its own recipe over auto.
/// Whether `LEONIDA_PREFER_HW_RT=1` turns `LEONIDA_HW_RT=1` on: asked (`prefer`), the title's own ray tracing asked
/// for (`builder`: `LEONIDA_BVH_BUILDER=1`), `LEONIDA_HW_RT` not given either way (`hw_rt_set`), and the card running
/// DXR 1.1 (`card`, asked only when the rest holds). Pure, for testing. (Idea after TrustNo1/Darner 75577da4
/// `prefer_hardware_rt`, GPL-3.0: on an RTX 5080 at native 1440p with ray tracing, 16.3 and 12.1 fps with the
/// shaders' own walk against 28.3 and 27.7 fps on the cores, Darner's numbers, not measured here.)
fn prefers_hardware_rt(prefer: bool, builder: bool, hw_rt_set: bool, card: impl FnOnce() -> bool) -> bool {
    prefer && builder && !hw_rt_set && card()
}

/// [`prefers_hardware_rt`] on this process's environment, set before the title starts. Off by default
/// (`LEONIDA_PREFER_HW_RT` unset or any value but `1`): nothing is asked of the card and nothing set.
#[cfg(windows)]
fn prefer_hardware_rt_env() {
    let prefer = std::env::var_os("LEONIDA_PREFER_HW_RT").is_some_and(|v| v == "1");
    let builder = std::env::var_os("LEONIDA_BVH_BUILDER").is_some_and(|v| v == "1");
    let hw_rt_set = std::env::var_os("LEONIDA_HW_RT").is_some();
    if prefers_hardware_rt(prefer, builder, hw_rt_set, leonida_gpu::chosen_card_has_hardware_rt) {
        // SAFETY: set before the title's threads start (as `resolution` sets its own).
        unsafe { std::env::set_var("LEONIDA_HW_RT", "1") };
        say!("LEONIDA_PREFER_HW_RT=1: the card runs DXR 1.1, ray tracing on its cores (LEONIDA_HW_RT=1)");
    }
}

#[cfg(windows)]
fn resolution(console: Console) {
    use leonida_loader::resolution::{AUTO_CAP_ENV, AUTO_ENV, Asked, ENV, Plan, ask, asked_size, for_screen_on, plan, whole_gb};
    let var = |name: &str| std::env::var(name).ok();
    let dlss = cfg!(feature = "dlss") && var("LEONIDA_UPSCALE").as_deref() == Some("dlss");
    let own = var("LEONIDA_OWN_UPSCALER").is_some_and(|v| v != "0");
    let alias = var(leonida_loader::series_s_output::ENV);
    let series_s = matches!(console, Console::SeriesS);
    let screen = leonida_hle::modules::lifecycle::screen_size();
    // The card the host device will be made on: auto is capped at 1440 lines on 8 GB or less (unknown: no cap).
    let card_memory = leonida_gpu::chosen_card_memory();
    // What auto comes to on this PC, for the F1 menu's Auto choice and the mip bias, whatever is asked this start.
    match screen.map(|s| for_screen_on(s, card_memory)) {
        Some(((w, h), capped)) => {
            // SAFETY: set before the title's threads start (as `output_aspect_size` sets its own).
            unsafe { std::env::set_var(AUTO_ENV, format!("{w}x{h}")) };
            match card_memory.filter(|_| capped) {
                // SAFETY: as above.
                Some(memory) => unsafe { std::env::set_var(AUTO_CAP_ENV, whole_gb(memory).to_string()) },
                // SAFETY: as above.
                None => unsafe { std::env::remove_var(AUTO_CAP_ENV) },
            }
        }
        None => {
            // SAFETY: as above.
            unsafe {
                std::env::remove_var(AUTO_ENV);
                std::env::remove_var(AUTO_CAP_ENV);
            }
        }
    }
    let set = |name: &'static str| var(name).filter(|v| !v.trim().is_empty() && v.trim() != "0").map(|_| name);
    let older = set("LEONIDA_OUTPUT")
        .or_else(|| set("LEONIDA_OUTPUT_1440"))
        .or_else(|| set(leonida_loader::output_aspect::ENV));
    let asked = asked_size(var(ENV).as_deref(), alias.as_deref(), older, screen, card_memory);
    match &asked {
        Asked::Auto { size: (w, h), screen: (sw, sh), capped } => {
            let cap = match card_memory.filter(|_| *capped) {
                Some(memory) => format!(", capped for a {} GB card", whole_gb(memory)),
                None => String::new(),
            };
            println!("display        your screen {sw}x{sh}: output {w}x{h}{cap} ({ENV} unset or auto; F1 > Output resolution changes it)")
        }
        Asked::Older(name) => println!("display        {name} is set: it decides the output, not your screen's size ({ENV} auto)"),
        Asked::Unset => println!("display        your screen's size was not read: the console's own output ({ENV} auto)"),
        _ => {}
    }
    match plan(&asked, series_s, dlss, own, var("LEONIDA_RENDER_SCALE").as_deref()) {
        Plan::Off => {}
        Plan::Native((w, h)) => println!("display        {ENV}: {w}x{h} is this console's own output; nothing changed"),
        Plan::Refused(why) => println!("display        {why}"),
        Plan::On(output) => {
            let scene = match output.scale {
                Some(scale) => {
                    let at = |v: u32| (v as f32 * scale).round() as u32;
                    format!("a {}x{} scene through DLSS", at(output.width), at(output.height))
                }
                None => "the render scale asked for, or the game's own".to_owned(),
            };
            println!(
                "display        output {}x{} on {} from {scene} ({ENV}, experimental)",
                output.width,
                output.height,
                if series_s { "Series S" } else { "Series X" }
            );
            if output.larger_budgets {
                println!(
                    "display        Series S above its own scene: the title gets the Series X render-target pool and                      heap; 3840x2160 peaked at 5.6 GB of video memory in one run, so a card under 10 GB may run short"
                );
            }
            ask(output);
        }
    }
}

/// Leonida: `LEONIDA_OUTPUT_ASPECT=16:9|16:10|21:9|32:9|4:3` (`leonida_loader::output_aspect`): on the Series X
/// profile, the output at 1440 lines in that shape, which the loader writes into the title; refused on Series S. After
/// Darner (TrustNo1/Darner, GPL-3.0-or-later) #143.
#[cfg(windows)]
fn output_aspect(console: Console) {
    use leonida_loader::output_aspect::{ENV, Plan, ask, plan, scene};
    match plan(std::env::var(ENV).ok().as_deref(), matches!(console, Console::SeriesS)) {
        Plan::Off => {}
        Plan::Refused(why) => println!("display        {why}"),
        Plan::On(output) => {
            let (w, h) = scene(output);
            // The loader logs what wins over what (the older output switches, a render scale asked for).
            println!(
                "display        Series X output {}x{} from a {w}x{h} scene unless a render scale is asked for ({ENV}, \
                 experimental; it wins over the older LEONIDA_OUTPUT switches)",
                output.0, output.1
            );
            ask(output);
        }
    }
}

/// Leonida: with `LEONIDA_OUTPUT_ASPECT` written into the title, an output the title does not list (any shape but
/// 16:9) is the display mode the console reports (`DISPLAY_MODE_ENV`, read when the title first asks), so its
/// window, UI targets and upscaler are the output's size (Darner #143's `display_mode`). Before the title runs.
#[cfg(windows)]
fn output_aspect_display_mode() {
    use leonida_loader::output_aspect::{DISPLAY_MODE_ENV, applied, display_mode};
    let Some((w, h)) = applied().and_then(display_mode) else {
        return;
    };
    let mode = format!("{w}x{h}");
    if let Some(was) = std::env::var(DISPLAY_MODE_ENV).ok().filter(|v| !v.trim().eq_ignore_ascii_case(&mode)) {
        println!("display        {DISPLAY_MODE_ENV}={was} left out: the output aspect reports its output");
    }
    // SAFETY: the title's code has not run yet, and nothing else reads the environment meanwhile.
    unsafe { std::env::set_var(DISPLAY_MODE_ENV, &mode) };
    println!("display        mode {mode} listed for the title in place of 3840x2160 and reported as the display mode");
}

/// Leonida: the output size `LEONIDA_OUTPUT_ASPECT` wrote into the title, for leonida-gpu's composer, which centres
/// the title's 16:9 interface in an output of another shape (`OUTPUT_SIZE_ENV`; after Darner (TrustNo1/Darner,
/// GPL-3.0-or-later) #143, its `DARNER_NATIVE_OUTPUT`). Taken away when the aspect was not written, so a value left
/// in the environment centres nothing. Before the title runs.
#[cfg(windows)]
fn output_aspect_size() {
    use leonida_loader::output_aspect::{OUTPUT_SIZE_ENV, applied};
    match applied() {
        Some((w, h)) => {
            // SAFETY: the title's code has not run yet, and nothing else reads the environment meanwhile.
            unsafe { std::env::set_var(OUTPUT_SIZE_ENV, format!("{w}x{h}")) };
        }
        None if std::env::var_os(OUTPUT_SIZE_ENV).is_some() => {
            println!(
                "display        {OUTPUT_SIZE_ENV} left out: it is set here only when LEONIDA_OUTPUT_ASPECT is written"
            );
            // SAFETY: as above.
            unsafe { std::env::remove_var(OUTPUT_SIZE_ENV) };
        }
        None => {}
    }
}

/// Pre-flight check before executing title code: Xbox Series binaries are
/// compiled for Zen 2 and require AVX2.
#[cfg(windows)]
fn check_cpu_features() -> Result<()> {
    #[cfg(target_arch = "x86_64")]
    let has_avx2 = std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    let has_avx2 = true;
    let skip = std::env::var(SKIP_CPU_CHECK_ENV).ok();
    check_cpu_features_with(has_avx2, skip.as_deref())
}

#[cfg(windows)]
pub fn run(
    exe: &Path,
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    console: Console,
) -> Result<()> {
    use std::sync::Arc;
    use leonida_hle::{HleResolver, HostPolicy};
    use leonida_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    if execute {
        check_cpu_features()?;
        // Leonida: the start's advice in the log (NVIDIA shader heap, memory below its rating); read-only,
        // `LEONIDA_NO_ADVISOR=1` skips it.
        crate::advisor::check();
    }
    // A title that relaunched itself: the old process must be gone first.
    leonida_hle::modules::lifecycle::wait_for_previous();
    let cfg = leonida_core::Config::load()?;
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let prepared = leonida_loader::prepare(&original)?;
    let hash = prepared.original_hash.to_hex();
    match leonida_game::identify(&hash) {
        Some(build) => say!("build          {} ({hash})", build.label),
        None => say!("build          unknown ({hash})"),
    }

    let images = cfg.cache_subdir("images")?;
    leonida_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    // Leonida: the Series S profile's output at 1440p or 4K (`LEONIDA_SERIES_S_OUTPUT`, after Darner), decided here
    // where the console and the DLSS build are known, before the loader patches the image. Refused without DLSS.
    // Leonida: the output size (`LEONIDA_RESOLUTION`, or the older `LEONIDA_SERIES_S_OUTPUT` as its alias): it wins
    // over the older output switches in the loader.
    resolution(console);
    // Leonida: `LEONIDA_PREFER_HW_RT=1` (off): the title's ray tracing on the card's ray-tracing cores where it has
    // them, before anything reads `LEONIDA_HW_RT` (the HLE modules, the translator).
    prefer_hardware_rt_env();
    // Leonida: the Series X output's shape (`LEONIDA_OUTPUT_ASPECT`, after Darner #143), decided the same way; the
    // display mode follows it once the loader has written it, and so does the interface's place in the picture.
    output_aspect(console);
    // Leonida: `LEONIDA_SUBRENDER_WORKERS` (6 to 8; unset or 5 keeps the title's five recording threads): moves
    // the title's per-thread arrays, which must be done before any hook copies or compares the code that
    // addresses them, so the loader runs it right after the image is mapped.
    leonida_loader::before_hooks(crate::subrender::recording_threads);
    // The texture block's two front ends, which the loader places with the streaming pager at the image's load, together or
    // not at all (`LEONIDA_EVENT_MEMORY`).
    #[cfg(windows)]
    leonida_loader::event_textures::set_front(leonida_loader::event_textures::Front {
        check: |base, hash| crate::event_pieces::check(base).and_then(|()| crate::event_mips::check(base, &hash.to_hex())),
        place_pieces: |base| unsafe { crate::event_pieces::place(base) },
        place_mips: |base| unsafe { crate::event_mips::place(base) },
    });
    // Series X keeps its settings and a 4K interface canvas at 1080p and 1440p
    // (`LEONIDA_OUTPUT`, after `native_sdr`); Series S loads as it did.
    let image = match console {
        Console::SeriesX => leonida_loader::load_series_x(&prepared, &images),
        Console::SeriesS => leonida_loader::load(&prepared, &images),
    }?;
    // `LEONIDA_EVENT_MEMORY`: the write-combined heap's allocator entries for the GPU layer's books of that heap, the
    // heap's size and the alias pool's size and page table, and (diagnostics builds) mip streaming's decisions for the
    // mip counts; the loader's detours of those entries and its enlarging of the pool are not placed under the switch.
    #[cfg(windows)]
    crate::event_detours::capacities(&hash, image.base());
    // The title's range allocator: its slot ensure under the allocator's lock and its free-node check made to reject
    // -1, for every run (a thread of the title spinning for good on a cycle in a free list otherwise).
    #[cfg(windows)]
    crate::event_detours::range_allocator(&hash, image.base());
    #[cfg(all(windows, feature = "diagnostics"))]
    crate::event_detours::mip_counts(&hash, image.base());
    // Leonida: texture events, phase 0 (`LEONIDA_TEX_EVENTS=check`): the title's counts beside the layer's reads.
    if leonida_loader::mip_counts::on() {
        leonida_gpu::texcheck::set_title_counts(leonida_loader::mip_counts::counts);
    }
    output_aspect_display_mode();
    output_aspect_size();
    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: run 65's memory map).
    let image_name = prepared.file_name();
    drop(prepared);
    drop(original);
    leonida_hle::runtime::set_main_image(image.base());
    // Where the Lua mods' memory scan looks (`LEONIDA_LUA=0`: nothing reads it).
    leonida_lua::set_image(image.base(), image.info().size_of_image as usize);
    leonida_hle::runtime::set_image_path(image.base(), exe);
    // The Teleport page and `leonida.teleport` (player.rs).
    crate::player::install(image.base(), image.info().size_of_image as usize);
    say!(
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
    let title_dir = package_dir(exe);
    let title_dir = title_dir.as_path();
    // A missing manifest leaves id 0 and no storage quota.
    let manifest =
        std::fs::read_to_string(title_dir.join("MicrosoftGame.config")).unwrap_or_default();
    let title = leonida_hle::runtime::Title::from_manifest(&manifest);
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id))?;
    say!(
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
    leonida_hle::console::set(match console {
        Console::SeriesX => leonida_hle::console::Console::SeriesX,
        Console::SeriesS => leonida_hle::console::Console::SeriesS,
    });
    say!("console        {}", leonida_hle::console::current().name());
    // The card's budget the launch asks for (`LEONIDA_CARD_BUDGET_MB`), and the texture detail the loader's
    // replacement of the title's band choice takes off (`LEONIDA_TEXTURE_DETAIL`), for the card's memory.
    let card_budget = std::env::var("LEONIDA_CARD_BUDGET_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|&mb| mb > 0);
    leonida_gpu::cardmem::ask(card_budget.map(|mb| mb << 20));
    if leonida_loader::texture_detail::placed() {
        leonida_gpu::cardmem::texture_drop_placed();
    }
    leonida_gpu::cardmem::ask_texture_drop(leonida_loader::texture_detail::current());
    let dlls = leonida_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        if name.eq_ignore_ascii_case(leonida_hle::modules::ffx::LOADER)
            && let Some(real) = dll.export("ffxDispatch")
        {
            leonida_hle::modules::ffx::set_real_dispatch(real);
        }
        if name.eq_ignore_ascii_case(leonida_hle::modules::ffx::LOADER)
            && let Some(real) = dll.export("ffxCreateContext")
        {
            leonida_hle::modules::ffx::set_real_create(real);
        }
        if name.eq_ignore_ascii_case(leonida_hle::modules::ffx::LOADER) {
            if let Some(real) = dll.export("ffxQuery") {
                leonida_hle::modules::ffx::set_real_query(real);
            }
            if let Some(real) = dll.export("ffxDestroyContext") {
                leonida_hle::modules::ffx::set_real_destroy(real);
            }
            if let Some(real) = dll.export("ffxConfigure") {
                leonida_hle::modules::ffx::set_real_configure(real);
            }
        }
        say!("title dll      {name} at {:#x}", dll.base());
        leonida_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
    }
    let imported: Vec<&str> = image
        .info()
        .imports
        .iter()
        .map(|m| m.dll.as_str())
        .collect();
    let mapped: Vec<&str> = dlls.iter().map(|(name, _)| name.as_str()).collect();
    let absent = absent_title_dlls(&imported, &mapped, &wanted);
    if !absent.is_empty() {
        let message = format!(
            "{} not in {}, and neither the host nor Leonida provides {}: the package is \
             incomplete; copy every file of the package next to the executable",
            absent.join(", "),
            title_dir.display(),
            if absent.len() == 1 { "it" } else { "them" },
        );
        say!("missing dlls   {message}");
        // None of their imports can be bound, so the title stops at its first
        // call into one (Grand Theft Auto VI 1.0.2.1 at +0x2237178 during
        // System Init, #930) with nothing saying why. Stubs only if asked for.
        if execute && matches!(unimplemented, Unimplemented::Trap) {
            anyhow::bail!(
                "the title's own DLLs are missing: {message} (`--unimplemented zero` runs it anyway)"
            );
        }
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    // `LEONIDA_SKIP_BINK=1|all`: the title's Bink exports go through the
    // movie skipper (`leonida_hle::modules::bink`); unset, they are bound as
    // before. Beneath `TakeDispatch`, which only looks at the FidelityFX DLL.
    let with_dlls = leonida_hle::modules::bink::SkipMovies { inner: &with_dlls };
    let show = |name: &str, report: BindReport| {
        say!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            say!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    // `LEONIDA_UPSCALE=stretch|dlss|fsr4`: the upscale dispatch is ours
    // (`leonida_hle::modules::ffx`: DLSS, AMD's PC FSR 4 on AMD cards, or a plain stretch) instead of the title's
    // own FidelityFX passes, which are slow translated on 32-lane hosts; the
    // rest of that DLL stays the title's. Unset: the title's own, as before.
    // The title upscales with FidelityFX on Series S, and on the other consoles
    // when the loader makes it (`LEONIDA_FSR_UPSCALER=1`, leonida-loader's hooks.rs).
    struct TakeDispatch<'a>(&'a dyn leonida_loader::ImportResolver, bool, bool);
    impl leonida_loader::ImportResolver for TakeDispatch<'_> {
        fn resolve(&self, dll: &str, symbol: &leonida_pe::ImportSymbol) -> leonida_loader::Resolution {
            let named = |wanted: &str| {
                dll.eq_ignore_ascii_case(leonida_hle::modules::ffx::LOADER)
                    && matches!(symbol, leonida_pe::ImportSymbol::Name { name, .. } if name == wanted)
            };
            if self.1 && named("ffxDispatch") {
                return leonida_loader::Resolution::Found {
                    address: leonida_hle::modules::ffx::dispatch_address(),
                    provenance: leonida_loader::Provenance::Hle,
                };
            }
            // With the dispatch ours, the context is only asked its queries: made of the sizes
            // the title's upscaler ships (`ffx::create`).
            if self.1 && self.2 && named("ffxCreateContext") {
                return leonida_loader::Resolution::Found {
                    address: leonida_hle::modules::ffx::create_address(),
                    provenance: leonida_loader::Provenance::Hle,
                };
            }
            // The calls on that context answer for a stand-in one (`ffx::create`): its jitter
            // phase count is never 0 (`LEONIDA_FFX_SAFE_JITTER=0` gives the title's own back).
            if self.1 && self.2 && leonida_hle::modules::ffx::safe_jitter() {
                let ours: [(&str, fn() -> usize); 3] = [
                    ("ffxQuery", leonida_hle::modules::ffx::query_address),
                    ("ffxDestroyContext", leonida_hle::modules::ffx::destroy_address),
                    ("ffxConfigure", leonida_hle::modules::ffx::configure_address),
                ];
                for (wanted, address) in ours {
                    if named(wanted) {
                        return leonida_loader::Resolution::Found {
                            address: address(),
                            provenance: leonida_loader::Provenance::Hle,
                        };
                    }
                }
            }
            self.0.resolve(dll, symbol)
        }
    }
    let fsr_asked = std::env::var_os("LEONIDA_FSR_UPSCALER").is_some_and(|v| v == "1")
        && std::env::var_os("LEONIDA_OWN_UPSCALER").is_none_or(|v| v == "0");
    let take = (leonida_hle::console::current() == leonida_hle::console::Console::SeriesS || fsr_asked)
        && std::env::var_os("LEONIDA_UPSCALE").is_some_and(|v| v == "stretch" || v == "dlss" || v == "fsr4");
    if take {
        say!("upscale        the title's ffxDispatch is ours (LEONIDA_UPSCALE=stretch|dlss|fsr4)");
    }
    let has_create = dlls.iter().any(|(name, dll)| {
        name.eq_ignore_ascii_case(leonida_hle::modules::ffx::LOADER) && dll.export("ffxCreateContext").is_some()
    });
    show(&exe_name, image.bind_imports(&TakeDispatch(&with_dlls, take, has_create), policy)?);
    if execute {
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, and nothing of it has run yet.
        unsafe { leonida_loader::write_sites::apply_asked(&image_name, image.base(), size) };
    }
    // The trainer menu's game actions (`LEONIDA_GAME_ACTIONS=1`, game_actions.rs): the title's cheat update,
    // once a frame, goes through the runtime, which does there what the menu asks.
    // What the player is in, for the keyboard and mouse layout (player_context.rs): read only, with or without
    // the game actions.
    if execute {
        // SAFETY: the image stays mapped, and nothing of it has run yet.
        let found = unsafe { crate::game_actions::install(image.base(), image.info()) };
        // SAFETY: as above.
        unsafe { crate::player_context::install(image.base(), image.info(), found.as_ref()) };
    }
    // Renderer port #2 (LEONIDA_PORT_DESCRIPTORS=1): the title's stores of descriptor records tell the layer their
    // slots. Only the 1.0.2.1 executable, each store's bytes checked as well.
    #[cfg(windows)]
    if execute && leonida_gpu::port_descriptors::wanted() {
        use leonida_loader::descriptor_sites::{Hooked, SITES, apply};
        if image.is_build_1_0_2_1() {
            let size = image.info().size_of_image as usize;
            // SAFETY: the image stays mapped, nothing of it has run yet, and the marks are a static.
            let done = unsafe { apply(image.base(), size, leonida_gpu::port_descriptors::marks_address(), &SITES) };
            let patched = done.iter().filter(|d| **d == Hooked::Done).count();
            say!("renderer port 2: {patched} of {} descriptor record stores of the title patched", SITES.len());
            // A store left unpatched is a writer nothing tells of: then the page route stays, as before.
            if patched == SITES.len() {
                leonida_gpu::port_descriptors::hooked(image.base(), size, patched);
            } else {
                say!("renderer port 2: not every store was patched; the heap's changed pages are looked at as before");
            }
        } else {
            say!("renderer port 2: not the 1.0.2.1 executable; no descriptor record store patched");
        }
    }
    if !execute {
        say!("not executing (pass --execute to start the title)");
        return Ok(());
    }
    leonida_loader::report_crashes();
    let crash_log = crash_log_file(&temp);
    // Named in the session's own output: a report that keeps only its last lines (a crash reporter's upload refused,
    // an exit code) still says where the crash and the title's last debug output were written (#3008, #3147, #2909).
    say!("crash log      {}", crash_log.display());
    leonida_loader::log_crashes_to(crash_log);
    leonida_hle::runtime::use_console_timers();
    #[cfg(feature = "diagnostics")]
    diagnostics(&image, &cfg);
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
    // Experimental: native mod DLLs (a script hook, say) are told where the title is mapped, before
    // any title code runs.
    load_native_mods(image.base(), image.info().size_of_image as u64, exe);
    // SAFETY: imports are bound; from here on we run title code.
    let main = unsafe { Arc::new(image).spawn_main(dlls)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    say!("title exited with {code}");
    Ok(())
}

/// The folder native mod DLLs are loaded from: the one `LEONIDA_NATIVE_MODS` names, else
/// `%LOCALAPPDATA%\leonida\native-mods`, else none. The title's own folder is never a default: its
/// DLLs are the title's, not mods. That is why this is given no path to the exe.
#[cfg(any(windows, test))]
fn native_mods_dir(
    from_env: Option<std::ffi::OsString>,
    local_app_data: Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    from_env.map(std::path::PathBuf::from).or_else(|| {
        local_app_data.map(|d| std::path::PathBuf::from(d).join("leonida").join("native-mods"))
    })
}

/// Whether a path is named like a native mod: a `.dll`, in any case.
#[cfg(any(windows, test))]
fn is_native_mod_dll(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))
}

/// The mod DLLs of `dir` (files only, not its sub-folders), in name order. No folder, or one that
/// cannot be read, is no mods.
#[cfg(any(windows, test))]
fn native_mod_paths(dir: Option<&Path>) -> Vec<std::path::PathBuf> {
    let mut dlls: Vec<std::path::PathBuf> = dir
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_native_mod_dll(path))
        .collect();
    dlls.sort();
    dlls
}

/// Experimental, may change between releases. Loads every `.dll` of
/// `%LOCALAPPDATA%\leonida\native-mods` (or of the folder `LEONIDA_NATIVE_MODS` names), by name,
/// and calls `victory_on_title_mapped(&TitleInfo)` in each one that exports it, once the title is
/// mapped and before any title code runs. A DLL that does not load is logged and left out. One that
/// loads but has no such export stays loaded (its `DllMain` has run) and is not called; one whose
/// callback returns nonzero stays loaded too, with the value logged. The title runs on in every
/// case. A mod runs inside the process with full access: only put DLLs there that you trust, and
/// say so when you report a crash.
#[cfg(windows)]
fn load_native_mods(base: usize, size: u64, exe: &Path) {
    use std::os::windows::ffi::OsStrExt;

    /// Experimental: this struct and the callback may change between releases.
    #[repr(C)]
    struct TitleInfo {
        struct_size: u32,
        version: u32,
        image_base: *mut core::ffi::c_void,
        image_size: u64,
        exe_path: *const u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut core::ffi::c_void;
        fn GetProcAddress(module: *mut core::ffi::c_void, name: *const u8) -> *mut core::ffi::c_void;
    }
    let dir = native_mods_dir(
        std::env::var_os("LEONIDA_NATIVE_MODS"),
        std::env::var_os("LOCALAPPDATA"),
    );
    let dlls = native_mod_paths(dir.as_deref());
    // An absolute path, so a mod can find files beside the title's exe. Kept for the whole run.
    let exe_abs = std::path::absolute(exe).unwrap_or_else(|_| exe.to_path_buf());
    let exe_w: &'static [u16] = Vec::leak(exe_abs.as_os_str().encode_wide().chain([0]).collect());
    let mut report = Vec::new();
    let mut loaded = Vec::new();
    for dll in dlls {
        let name = dll.file_name().map_or_else(
            || dll.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let path_w: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
        // The mod itself is found by its full path; what it imports is found by the standard search
        // order (the runtime's own folder, the system folders, the current folder, PATH), not in the
        // mod's folder. docs/native-mods.md says so.
        // SAFETY: a NUL-terminated path that outlives the call.
        let module = unsafe { LoadLibraryW(path_w.as_ptr()) };
        if module.is_null() {
            let why = std::io::Error::last_os_error();
            report.push(format!("Mod {name} did not load ({why}): running without it."));
            continue;
        }
        loaded.push(name.clone());
        // SAFETY: a NUL-terminated name and a loaded module.
        let entry = unsafe { GetProcAddress(module, c"victory_on_title_mapped".as_ptr().cast()) };
        if entry.is_null() {
            report.push(format!(
                "Mod {name} loaded; it has no victory_on_title_mapped export, so it was not called."
            ));
            continue;
        }
        let info = TitleInfo {
            struct_size: size_of::<TitleInfo>() as u32,
            version: 1,
            image_base: base as *mut _,
            image_size: size,
            exe_path: exe_w.as_ptr(),
        };
        // SAFETY: the export's documented signature; `info` outlives the call.
        let entry: unsafe extern "C" fn(*const TitleInfo) -> i32 =
            unsafe { std::mem::transmute(entry) };
        let rc = unsafe { entry(&info) };
        report.push(format!("Mod {name} loaded, told of the mapped title: returned {rc}."));
    }
    // Reports from a modded run have to say so.
    println!(
        "Mods: {}",
        if loaded.is_empty() { "none".to_owned() } else { loaded.join(", ") }
    );
    for line in report {
        println!("{line}");
    }
}

/// The debugging aids (README): scheduled stack dumps, watched values and
/// memory saved on a crash.
#[cfg(all(windows, feature = "diagnostics"))]
fn diagnostics(image: &leonida_loader::LoadedImage, cfg: &leonida_core::Config) {
    leonida_loader::dump_stacks_on_schedule();
    leonida_loader::profile_on_schedule(leonida_hle::frame_phase);
    leonida_hle::modules::audio::capture::start();
    watch(image.base(), image.info().size_of_image as usize);
    // `LEONIDA_NATIVE_SCAN=<seconds>`: looks for the script engine's handler tables (docs/mod-menu.md).
    crate::native_scan::start(image.base(), image.info());
    // `LEONIDA_FIND_PLAYER=<start s>,<seconds>`: finds the player's position in memory (player_find.rs).
    crate::player_find::start(image.base(), image.info());
    poke(image.base(), image.info().size_of_image as usize);
    // Debugging aid: `LEONIDA_CRASH_SAVE=<rva>:<len>,...` (hex) writes those
    // title ranges to `crash-<rva>.bin` in the cache dir on a crash.
    let size = image.info().size_of_image as usize;
    let ranges = std::env::var("LEONIDA_CRASH_SAVE").unwrap_or_default();
    let hex = |s: &str| usize::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    leonida_loader::save_on_crash(
        ranges
            .split(',')
            .filter_map(|r| r.split_once(':'))
            .filter_map(|(rva, len)| Some((hex(rva)?, hex(len)?)))
            .filter(|&(rva, len)| rva.checked_add(len).is_some_and(|end| end <= size))
            .map(|(rva, len)| {
                let file = cfg.cache_dir.join(format!("crash-{rva:x}.bin"));
                (image.base() + rva, len, file)
            })
            .collect(),
    );
}

/// Debugging aid: `LEONIDA_WATCH=<rva>,...` (hex) logs the u32 at each
/// title+rva whenever it changes, polled every 5 ms (an engine's state, say).
#[cfg(all(windows, feature = "diagnostics"))]
fn watch(base: usize, size: usize) {
    let Ok(list) = std::env::var("LEONIDA_WATCH") else {
        return;
    };
    let rvas: Vec<usize> = list
        .split(',')
        .filter_map(|r| usize::from_str_radix(r.trim().trim_start_matches("0x"), 16).ok())
        .filter(|&rva| rva + 4 <= size)
        .collect();
    std::thread::spawn(move || {
        let mut seen = vec![None; rvas.len()];
        loop {
            for (&rva, seen) in rvas.iter().zip(&mut seen) {
                // SAFETY: four bytes inside the mapped image, checked above.
                let value = unsafe { ((base + rva) as *const u32).read_volatile() };
                if *seen != Some(value) {
                    report_watch(rva, value);
                    *seen = Some(value);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
}

/// Writes a watched-value change to stderr without panicking if stderr fails
/// (e.g. a closed pipe at shutdown on this detached polling thread); failed
/// writes are silently dropped.
#[cfg(all(windows, any(feature = "diagnostics", test)))]
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
fn report_watch(rva: usize, value: u32) {
    say_err!("Leonida: title+{rva:#x} = {value:#x}");
}

/// Debugging aid: `LEONIDA_POKE=<rva>:<byte>,...` (hex) writes the byte at
/// each title+rva twice a second. A title that ends itself when its main
/// loop has not ticked for a while (Grand Theft Auto VI: 30 s) runs on
/// through slower frames with its tick flag poked. The address must be
/// writable title data.
#[cfg(all(windows, feature = "diagnostics"))]
fn poke(base: usize, size: usize) {
    let Ok(list) = std::env::var("LEONIDA_POKE") else {
        return;
    };
    let hex = |s: &str| usize::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    let pokes: Vec<(usize, u8)> = list
        .split(',')
        .filter_map(|p| p.split_once(':'))
        .filter_map(|(rva, byte)| Some((hex(rva)?, u8::try_from(hex(byte)?).ok()?)))
        .filter(|&(rva, _)| rva < size)
        .collect();
    std::thread::spawn(move || {
        loop {
            for &(rva, byte) in &pokes {
                // SAFETY: a byte inside the mapped image, checked above.
                unsafe { ((base + rva) as *mut u8).write_volatile(byte) };
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

/// Where crashes and host GPU failures are appended, with the title's last debug output: beside the title's
/// `temp` folder, `<data>\<title id>\crashes.log`.
#[cfg(any(windows, test))]
fn crash_log_file(temp: &Path) -> std::path::PathBuf {
    temp.with_file_name("crashes.log")
}

/// The folder the title's files are looked for in: the executable's own, whole. `Path::parent` of a bare
/// `game.exe` is `Some("")`, not `None`, which stayed empty here and made the report of a missing DLL read
/// "not in ," (#2971: no folder named, nothing to check).
#[cfg(any(windows, test))]
fn package_dir(exe: &Path) -> std::path::PathBuf {
    let dir = exe.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// DLLs the host or our runtime provide are never taken from the title.
#[cfg(windows)]
fn title_dll(host: &leonida_hle::HostPolicy, dll: &str) -> bool {
    !host.allows(dll) && !leonida_hle::registry().iter().any(|m| m.serves(dll))
}

/// The DLLs among `imported` (the main image's static imports) that must
/// come from the title's folder (`wanted`) but were not mapped from it:
/// none of their imports can be bound. Each named once, case ignored.
#[cfg(any(windows, test))]
fn absent_title_dlls(
    imported: &[&str],
    mapped: &[&str],
    wanted: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut absent: Vec<String> = Vec::new();
    for &dll in imported {
        let known = |list: &[&str]| list.iter().any(|m| m.eq_ignore_ascii_case(dll));
        if wanted(dll) && !known(mapped) && !absent.iter().any(|a| a.eq_ignore_ascii_case(dll)) {
            absent.push(dll.to_owned());
        }
    }
    absent
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
#[cfg(windows)]
struct LateDlls {
    host: leonida_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: leonida_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, leonida_loader::LoadedImage)>>,
    lock: LoaderLock,
}

#[cfg(windows)]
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
                // As at startup: the Bink imports of DLLs loaded later go
                // through the movie skipper too (`LEONIDA_SKIP_BINK`).
                let resolver = leonida_hle::modules::bink::SkipMovies { inner: &resolver };
                for (name, dll) in &new {
                    say!(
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
#[cfg(windows)]
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

#[cfg(windows)]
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
        let result = f();
        let mut owner = lock();
        owner.1 -= 1;
        if owner.1 == 0 {
            owner.0 = None;
            self.free.notify_one();
        }
        result
    }
}

#[cfg(test)]
mod native_mod_tests {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use super::{is_native_mod_dll, native_mod_paths, native_mods_dir};

    fn os(s: &str) -> Option<OsString> {
        Some(OsString::from(s))
    }

    /// A scratch folder that goes away with the test, even a failing one.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("leonida-native-mods-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_default_folder_is_leonida_native_mods_under_local_app_data() {
        let expected = PathBuf::from("LOCAL").join("leonida").join("native-mods");
        assert_eq!(native_mods_dir(None, os("LOCAL")), Some(expected));
    }

    #[test]
    fn the_environment_override_wins_over_the_default() {
        assert_eq!(
            native_mods_dir(os("elsewhere"), os("LOCAL")),
            Some(PathBuf::from("elsewhere"))
        );
        // Without a LOCALAPPDATA to fall back on, the override still names the folder.
        assert_eq!(native_mods_dir(os("elsewhere"), None), Some(PathBuf::from("elsewhere")));
    }

    #[test]
    fn no_override_and_no_local_app_data_is_no_folder() {
        assert_eq!(native_mods_dir(None, None), None);
    }

    #[test]
    fn the_titles_folder_is_never_the_default() {
        // The helper is given no path to the exe, so the title's folder cannot be a fallback: a change
        // that wants one has to change this signature, and with it these tests. What it can return is
        // what the environment names, or the folder under LOCALAPPDATA, and nothing for neither.
        let title_dir = PathBuf::from("C:/Games/Title");
        for (from_env, local) in [(None, None), (None, os("C:/Users/me/AppData/Local"))] {
            let dir = native_mods_dir(from_env, local);
            assert!(
                dir.as_deref().is_none_or(|d| !d.starts_with(&title_dir)),
                "{dir:?}"
            );
        }
        assert_eq!(native_mods_dir(None, None), None);
    }

    #[test]
    fn only_dll_names_count_in_any_case() {
        for yes in ["a.dll", "A.DLL", "mod.Dll", "dir/with.dots.dll"] {
            assert!(is_native_mod_dll(Path::new(yes)), "{yes}");
        }
        for no in ["a.exe", "a.dll.bak", "a.dll.txt", "dll", ".dll", "a.dl", "a"] {
            assert!(!is_native_mod_dll(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn an_absent_folder_or_none_is_no_mods() {
        assert!(native_mod_paths(None).is_empty());
        let scratch = Scratch::new("absent");
        assert!(native_mod_paths(Some(&scratch.0.join("not-there"))).is_empty());
        // A path that is a file, not a folder, cannot be listed either.
        let file = scratch.0.join("file.dll");
        std::fs::write(&file, b"").unwrap();
        assert!(native_mod_paths(Some(&file)).is_empty());
    }

    #[test]
    fn the_folder_lists_its_dlls_by_name_and_nothing_else() {
        let scratch = Scratch::new("listing");
        for name in ["b.dll", "a.dll", "notes.txt", "c.exe", "d.dll.bak"] {
            std::fs::write(scratch.0.join(name), b"").unwrap();
        }
        // A folder named like a DLL is not one, and a DLL below the folder is not looked at.
        std::fs::create_dir(scratch.0.join("folder.dll")).unwrap();
        std::fs::write(scratch.0.join("folder.dll").join("inner.dll"), b"").unwrap();
        let names: Vec<_> = native_mod_paths(Some(&scratch.0))
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.dll", "b.dll"]);
    }
}

#[cfg(test)]
mod absent_tests {
    use super::{absent_title_dlls, crash_log_file, package_dir};
    use std::path::Path;

    #[test]
    fn the_crash_log_sits_beside_the_title_temp_folder() {
        let temp = Path::new("data").join("0000ABCD").join("temp");
        assert_eq!(crash_log_file(&temp), Path::new("data").join("0000ABCD").join("crashes.log"));
    }

    #[test]
    fn the_package_folder_of_a_bare_file_name_is_the_current_folder_whole() {
        // The premise: the parent of a bare name is an empty path, not None, so `unwrap_or(".")` never applied.
        assert_eq!(Path::new("game.exe").parent(), Some(Path::new("")));
        let here = std::env::current_dir().unwrap();
        assert_eq!(package_dir(Path::new("game.exe")), here);
        assert_eq!(package_dir(Path::new("./game.exe")), here);
        assert!(package_dir(Path::new("game.exe")).is_absolute());
        let elsewhere = here.join("pkg").join("game.exe");
        assert_eq!(package_dir(&elsewhere), here.join("pkg"));
    }

    #[test]
    fn title_dlls_missing_from_the_folder_are_named_once() {
        // The host provides kernel32, our runtime d3d12_xs; the rest are the
        // title's own (#930: the four DLLs beside the executable missing).
        let wanted = |dll: &str| {
            !["KERNEL32.dll", "d3d12_xs.dll"]
                .iter()
                .any(|h| h.eq_ignore_ascii_case(dll))
        };
        let imported = [
            "KERNEL32.dll",
            "d3d12_xs.dll",
            "XboxBvhBuilder.dll",
            "MSVCP140.dll",
            "Bink2Scarlett.dll",
            "xboxbvhbuilder.dll",
        ];
        let mapped = ["msvcp140.dll"];
        assert_eq!(
            absent_title_dlls(&imported, &mapped, &wanted),
            ["XboxBvhBuilder.dll", "Bink2Scarlett.dll"]
        );
    }

    #[test]
    fn a_complete_package_has_nothing_absent() {
        let wanted = |dll: &str| dll.starts_with("Title");
        assert!(absent_title_dlls(&["Title.dll", "Host.dll"], &["TITLE.DLL"], &wanted).is_empty());
        assert!(absent_title_dlls(&[], &[], &wanted).is_empty());
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::{Arc, Mutex};

    /// `LEONIDA_PREFER_HW_RT=1` turns hardware ray tracing on only with the title's ray tracing asked
    /// for, `LEONIDA_HW_RT` not given and a DXR 1.1 card; the card is not asked otherwise.
    #[test]
    fn hardware_rt_is_preferred_only_when_asked_and_the_card_has_it() {
        use super::prefers_hardware_rt;
        assert!(prefers_hardware_rt(true, true, false, || true));
        assert!(!prefers_hardware_rt(true, true, false, || false), "no DXR 1.1: the shaders' walk stays");
        for (prefer, builder, set) in [(false, true, false), (true, false, false), (true, true, true)] {
            assert!(!prefers_hardware_rt(prefer, builder, set, || panic!("the card is not asked here")));
        }
    }

    #[test]
    fn loader_lock_is_reentrant_and_exclusive() {
        let lock = Arc::new(super::LoaderLock::default());
        assert_eq!(lock.hold(|| lock.hold(|| 7)), 7);
        let order = Arc::new(Mutex::new(Vec::new()));
        let other = lock.hold(|| {
            let (theirs, their_order) = (lock.clone(), order.clone());
            let other = std::thread::spawn(move || {
                theirs.hold(|| their_order.lock().unwrap().push(2));
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            order.lock().unwrap().push(1);
            other
        });
        other.join().unwrap();
        assert_eq!(*order.lock().unwrap(), [1, 2]);
    }

    #[test]
    fn cpu_feature_check_matches_host() {
        let skip = std::env::var(super::SKIP_CPU_CHECK_ENV).ok();
        #[cfg(target_arch = "x86_64")]
        let expected_ok =
            std::arch::is_x86_feature_detected!("avx2") || skip.as_deref() == Some("1");
        #[cfg(not(target_arch = "x86_64"))]
        let expected_ok = true;
        assert_eq!(super::check_cpu_features().is_ok(), expected_ok);
    }

    #[test]
    fn watch_report_does_not_panic_when_stderr_pipe_is_closed() {
        use std::io::Write as _;
        const CHILD_ENV: &str = "RUN_WATCH_CLOSED_STDERR_TEST";
        if std::env::var_os(CHILD_ENV).is_some() {
            let mut buf = [0u8; 1];
            let _ = std::io::Read::read(&mut std::io::stdin(), &mut buf);
            assert!(
                writeln!(std::io::stderr(), "probe").is_err(),
                "expected writing to a closed stderr pipe to fail"
            );
            for value in 0..3 {
                super::report_watch(0x1234, value);
            }
            return;
        }
        let exe = std::env::current_exe().expect("current test executable");
        let mut child = std::process::Command::new(exe)
            .env(CHILD_ENV, "1")
            .args([
                "--exact",
                "run::tests::watch_report_does_not_panic_when_stderr_pipe_is_closed",
                "--nocapture",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn closed-stderr child");
        drop(child.stderr.take());
        drop(child.stdin.take());
        let output = child.wait_with_output().expect("wait for child");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "run::report_watch failed on closed stderr (status={:?}, stdout={stdout})",
            output.status,
        );
    }
}

#[cfg(test)]
mod cpu_check_tests {
    use super::{SKIP_CPU_CHECK_ENV, check_cpu_features_with};

    #[test]
    fn avx2_present_passes() {
        assert!(check_cpu_features_with(true, None).is_ok());
        assert!(check_cpu_features_with(true, Some("0")).is_ok());
        assert!(check_cpu_features_with(true, Some("1")).is_ok());
    }

    #[test]
    fn avx2_missing_fails_with_clear_error() {
        for skip in [None, Some(""), Some("0"), Some("true")] {
            let err = check_cpu_features_with(false, skip).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("AVX2"), "unexpected error: {msg}");
            assert!(msg.contains("Xbox Series"), "unexpected error: {msg}");
            assert!(msg.contains(SKIP_CPU_CHECK_ENV), "unexpected error: {msg}");
        }
    }

    #[test]
    fn skip_env_var_bypasses_missing_avx2() {
        assert!(check_cpu_features_with(false, Some("1")).is_ok());
    }
}

#[cfg(not(windows))]
pub fn run(_: &Path, _: Unimplemented, _: bool, _: bool, _: Console) -> Result<()> {
    anyhow::bail!("running titles requires Windows")
}
