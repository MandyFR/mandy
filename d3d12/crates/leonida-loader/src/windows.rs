//! Loading a prepared image as a real Windows module and binding it.

use std::collections::HashSet;
use std::ffi::{CString, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use anyhow::{Context, Result, bail};
use leonida_pe::{ImageInfo, ImportSymbol};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW};
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};

use crate::thunks::{ImportSite, ThunkBlock, UnimplementedPolicy};
use crate::{
    DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH, ImportResolver, PreparedImage, Provenance, Resolution,
    prepare,
};

/// A title image mapped into this process. A clone names the same mapping
/// (no reference of its own): unload one copy only.
#[derive(Debug, Clone)]
pub struct LoadedImage {
    module: HMODULE,
    path: PathBuf,
    info: ImageInfo,
    /// Whether the original image is the Series X 1.0.2.1 executable (`hooks::BUILD_1_0_2_1`).
    build_1_0_2_1: bool,
}

// SAFETY: HMODULE is a process-wide handle (the base address); using it from
// any thread is fine.
unsafe impl Send for LoadedImage {}
// SAFETY: as above; `LoadedImage` has no interior mutability.
unsafe impl Sync for LoadedImage {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingImport {
    pub dll: String,
    pub symbol: String,
}

/// Outcome of [`LoadedImage::bind_imports`].
#[derive(Debug, Default, Clone)]
pub struct BindReport {
    pub hle: usize,
    pub host: usize,
    pub title: usize,
    pub missing: Vec<MissingImport>,
}

/// Writes the prepared copy into `dir` and maps it with the Windows loader.
///
/// `dir` receives derived game data, so it must be outside the repository.
pub fn load(prepared: &PreparedImage, dir: &Path) -> Result<LoadedImage> {
    map_image(prepared, dir, false)
}

/// Maps the Series X executable with its 1080p or 1440p UI profile when requested.
pub fn load_series_x(prepared: &PreparedImage, dir: &Path) -> Result<LoadedImage> {
    map_image(prepared, dir, true)
}

fn map_image(prepared: &PreparedImage, dir: &Path, series_x: bool) -> Result<LoadedImage> {
    leonida_core::ensure_outside_repo(dir)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(prepared.file_name());
    write_if_changed(&path, &prepared.bytes, &prepared.prepared_hash)?;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a NUL-terminated path. The image has no entry point
    // and no imports, so loading it runs no title code.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if module.is_null() {
        bail!(
            "LoadLibraryExW({}) failed: {}{}",
            path.display(),
            std::io::Error::last_os_error(),
            if prepared.info.has_relocations {
                ""
            } else {
                " (image has no relocations; its preferred base may be taken)"
            }
        );
    }
    let loaded = LoadedImage {
        module,
        path,
        info: prepared.info.clone(),
        build_1_0_2_1: crate::hooks::is_build_1_0_2_1(&prepared.original_hash),
    };
    // A DLL indexes its TLS properly; only an exe assumes index 0.
    if !loaded.info.is_dll() {
        // SAFETY: just mapped, and no title code has run.
        unsafe { crate::tls::redirect(loaded.base(), &loaded.info) }?;
        // Leonida: what must change the title's code before any hook of ours copies or compares it
        // (`before_hooks`: the recording threads' arrays, which move the operands that address them).
        if let Some(early) = BEFORE_HOOKS.get() {
            early(loaded.base(), &prepared.original_hash.to_hex());
        }
    }
    // LOCAL (leonida-perf, via our wt5): title patches, each checked against the 1.0.2.1 hash and its bytes. The
    // watchdog's is on unless LEONIDA_NO_WATCHDOG=0 (see `hooks::watchdog_disarmed`).
    if crate::hooks::watchdog_disarmed(std::env::var(crate::hooks::NO_WATCHDOG_ENV).ok().as_deref()) {
        // SAFETY: just mapped, and no title code has run.
        let applied = unsafe { crate::hooks::disarm_watchdog(loaded.base(), &prepared.original_hash) };
        tracing::info!(applied, "title watchdog hooks ({})", crate::hooks::NO_WATCHDOG_ENV);
    }
    // SAFETY: just mapped, and no title code has run.
    let levers = unsafe { crate::hooks::resolution_levers(loaded.base(), &prepared.original_hash, series_x) };
    if levers > 0 {
        tracing::warn!(
            applied = levers,
            "title resolution levers ({}, {}, {}, {})",
            crate::hooks::RENDER_SCALE_ENV,
            crate::hooks::OWN_UPSCALER_ENV,
            crate::hooks::FSR_UPSCALER_ENV,
            crate::hooks::OUTPUT_ENV
        );
    }
    // SAFETY: just mapped, and no title code has run.
    let timing = unsafe { crate::hooks::measured_frame_timing(loaded.base(), &prepared.original_hash) };
    if timing > 0 {
        tracing::info!(places = timing, "frame pacing and measured simulation steps");
    }
    // Leonida: the longest step the title's game time takes a frame (`LEONIDA_SIM_MAX_STEP_MS`), so that frames
    // under 15 a second do not run in slow motion.
    // SAFETY: just mapped, and no title code has run.
    let stepped = unsafe { crate::hooks::max_step(loaded.base(), &prepared.original_hash) };
    if stepped > 0 {
        tracing::info!(places = stepped, "game step ({})", crate::hooks::MAX_STEP_ENV);
    }
    // Leonida: the texture detail (`LEONIDA_TEXTURE_DETAIL=1|2`): a detour of the title's band
    // choice for streamed textures. Nothing is placed at 0.
    // SAFETY: just mapped, and no title code has run.
    let detail = unsafe { crate::texture_detail::place(loaded.base(), &prepared.original_hash) };
    if detail {
        tracing::info!(levels = crate::texture_detail::current(), "texture detail ({})", crate::texture_detail::TEXTURE_DETAIL_ENV);
    }
    // Leonida: the write-combined heap committed as the title allocates from it (`LEONIDA_WC_ON_DEMAND=1`):
    // two detours of the title's allocator class, placed only for the 1.0.2.1 hash and the entries' bytes.
    // SAFETY: just mapped, and no title code has run.
    if unsafe { crate::wcdemand::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("write-combined heap on demand ({})", crate::wcdemand::WC_ON_DEMAND_ENV);
    }
    // Leonida: the texture block's replacements (`LEONIDA_EVENT_MEMORY`): the pieces' functions, the streaming pager's five
    // entries and the mips' functions, placed together or not at all, only for the 1.0.2.1 hash and all entries' bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::event_textures::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("pieces, streaming pager and mips replaced ({})", crate::heap_events::EVENT_MEMORY_ENV);
    }
    // Leonida: the title's streaming pager heard (`LEONIDA_STREAMED_FINALS=1`): three detours that run
    // the title's functions as they were, placed only for the 1.0.2.1 hash and the functions' first bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::streamed::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("streamed chunks heard as final ranges ({})", crate::streamed::STREAMED_FINALS_ENV);
    }
    // Leonida: the engine's root shader resource view setters heard (`LEONIDA_ROOT_SIZES=1`): two detours that run the
    // title's functions as they were, placed only for the 1.0.2.1 hash and both entries' bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::rootsize::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("root view sizes heard from the engine's setters ({})", crate::rootsize::ROOT_SIZES_ENV);
    }
    // Leonida: the title's buffer object events heard (`LEONIDA_BUFOBJ_FINALS=1`): four detours that run the title's
    // functions as they were, placed only for the 1.0.2.1 hash and all four entries' bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::bufobj::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("buffer object locks heard: final between unlocks ({})", crate::bufobj::BUFOBJ_FINALS_ENV);
    }
    // Leonida: the graphics heap's write-back announcements heard and counted (`LEONIDA_HEAP_EVENTS=1`): a detour of
    // `xmem_cache_writeback_range` that runs it as it was, placed only for the 1.0.2.1 hash and the entry's bytes.
    // SAFETY: just mapped, and no title code has run.
    let write_back_heard = !loaded.info.is_dll() && unsafe { crate::heapevents::place(loaded.base(), &prepared.original_hash) };
    if write_back_heard {
        tracing::info!("heap write-backs heard ({} or {})", crate::heapevents::HEAP_EVENTS_ENV, crate::heapfeed::HEAP_FEED_ENV);
    }
    // Leonida: the fed graphics heap's other announcements heard (`LEONIDA_HEAP_FEED=1`): detours that run the title's
    // functions as they were, placed only for the 1.0.2.1 hash and every entry's bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::heapfeed::place(loaded.base(), &prepared.original_hash, write_back_heard) } {
        tracing::info!("the graphics heap's announcements heard, all {} hooks in ({})", crate::heapfeed::HOOKS_HEARD, crate::heapfeed::HEAP_FEED_ENV);
    }
    // Leonida: the alias pool enlarged (`LEONIDA_ALIAS_POOL=1`): the page count of its allocation and
    // its table of page numbers, placed only for the 1.0.2.1 hash and the bytes they replace.
    // SAFETY: just mapped, and no title code has run.
    if unsafe { crate::alias_pool::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("alias pool enlarged ({})", crate::alias_pool::ALIAS_POOL_ENV);
    }
    // Leonida: faults of the title's own code (`title_fixes.rs`): the audio mix's lock given back when it has no
    // output stream (on unless `LEONIDA_AUDIO_MIX_UNLOCK=0`), the rain height range read with its view
    // (`LEONIDA_RAIN_RANGE=1`); placed only for the 1.0.2.1 hash and the bytes they replace.
    if !loaded.info.is_dll() {
        // SAFETY: just mapped, and no title code has run.
        let fixed = unsafe { crate::title_fixes::place(loaded.base(), &prepared.original_hash) };
        if fixed > 0 {
            tracing::info!(
                fixed,
                "title fixes ({}, {})",
                crate::title_fixes::AUDIO_MIX_UNLOCK_ENV,
                crate::title_fixes::RAIN_RANGE_ENV
            );
        }
    }
    // Leonida: the menu's upscaler taken at the title's frame reset (`LEONIDA_LIVE_UPSCALER=1`), placed only for the
    // 1.0.2.1 hash and the bytes the hooks replace.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::upscaler_reset::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("upscaler changes while running ({})", crate::upscaler_reset::LIVE_UPSCALER_ENV);
    }
    // Leonida: the title's texture streaming events counted (`LEONIDA_TEX_EVENTS=check`), for `leonida_gpu::texcheck`;
    // placed only for the 1.0.2.1 hash and the bytes the hooks replace.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::mip_counts::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("texture events counted ({}=check)", crate::mip_counts::TEX_EVENTS_ENV);
    }
    // Leonida: the title's ray-traced shadows at a chosen quality (`LEONIDA_RT_QUALITY`, off by default): a detour of
    // `frame_settings_mgr_apply`, placed only for the 1.0.2.1 hash and the function's first bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::title_settings::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("ray tracing quality written at each settings apply ({})", crate::title_settings::RT_QUALITY_ENV);
    }
    // Leonida: the view finish job spared listed objects the frame's instance map lacks
    // (`LEONIDA_VIEW_FINISH_GUARD=1`): a detour placed only for the 1.0.2.1 hash and the job's first bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::view_finish_guard::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("view finish guard ({})", crate::view_finish_guard::VIEW_FINISH_GUARD_ENV);
    }
    // Leonida: the title's announcements that its graphics heap is written told to the GPU layer's fed heap
    // (`LEONIDA_EVENT_MEMORY`): its detours, placed only for the 1.0.2.1 hash and each function's first bytes (the
    // heap is not fed if one is missing); excludes `LEONIDA_VIEW_FINISH_GUARD`.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::heap_events::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("heap events ({})", crate::heap_events::EVENT_MEMORY_ENV);
    }
    // Leonida: the title's creations, locks and releases of buffers told to the GPU layer's buffer objects
    // (`LEONIDA_EVENT_MEMORY`): placed only for the 1.0.2.1 hash and each function's first bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::wcheap_events::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("buffer object events ({})", crate::heap_events::EVENT_MEMORY_ENV);
    }
    // Leonida: the title's root view setters told to the GPU layer's root view sizes (`LEONIDA_EVENT_MEMORY`).
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::rootsize_events::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("root view size events ({})", crate::heap_events::EVENT_MEMORY_ENV);
    }
    // Leonida: the title's CPU views of the textures the card writes read through the GPU layer's readback buffers
    // (`LEONIDA_EVENT_MEMORY`): seven functions replaced and one call retargeted, all or none, only for the 1.0.2.1 hash
    // and every entry's bytes; none placed, `LEONIDA_TEXTURE_BACK` serves those textures as before.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::event_copyback::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("copies back's replacements ({})", crate::heap_events::EVENT_MEMORY_ENV);
    }
    // Leonida: the title's freed view slots told to the GPU layer (`LEONIDA_VIEW_SLOT_RETURN=1`): a
    // detour of `desc_view_pool_free`, placed only for the 1.0.2.1 hash and the function's first bytes.
    // SAFETY: just mapped, and no title code has run.
    if unsafe { crate::view_slot_return::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("freed view slots told to the GPU layer ({})", crate::view_slot_return::VIEW_SLOT_RETURN_ENV);
    }
    // Leonida: the mouse turning the camera 1:1 (`LEONIDA_KEYBOARD=1`): an entry hook of the title's
    // look input, placed only for the 1.0.2.1 hash and the function's first bytes.
    // SAFETY: just mapped, and no title code has run.
    if !loaded.info.is_dll() && unsafe { crate::keyboard_look::place(loaded.base(), &prepared.original_hash) } {
        tracing::info!("mouse look 1:1 ({})", crate::keyboard_look::KEYBOARD_ENV);
    }
    // Leonida: the game patches after VI-Patch (`vipatch.rs`, docs/vi_patch.md), for the title's executable
    // only (its DLLs come here too): 60 frames a second always, the others by their switches.
    if !loaded.info.is_dll() {
        // SAFETY: just mapped, and no title code has run.
        let applied = unsafe { crate::hooks::game_patches(loaded.base(), &loaded.info) };
        tracing::info!(
            applied,
            "game patches: places changed (60 fps always; {}=1)",
            crate::vipatch::NO_VIGNETTE_ENV
        );
    }
    tracing::info!(
        base = format_args!("{:#x}", loaded.base()),
        preferred = format_args!("{:#x}", loaded.info.image_base),
        path = %loaded.path.display(),
        "image mapped"
    );
    crate::threads::mapped(&loaded);
    Ok(loaded)
}

/// Run by [`load`] for the title's executable right after its TLS is redirected and before the loader's own
/// hooks, with the image's base and its original BLAKE3 hash in hex.
static BEFORE_HOOKS: std::sync::OnceLock<fn(usize, &str)> = std::sync::OnceLock::new();

/// Asks [`load`] to run `early` on the title's executable before any hook is placed in it (once; a later call
/// is ignored). For changes that rewrite operands other hooks compare or copy.
pub fn before_hooks(early: fn(usize, &str)) {
    let _ = BEFORE_HOOKS.set(early);
}

/// Maps the DLLs the title ships in `title_dir` that `main` imports,
/// directly or through each other, in initialisation order (dependencies
/// first). Only DLL names `wanted` accepts are considered, so DLLs the host
/// or our runtime provide stay with them. Imports are not bound.
pub fn load_title_dlls(
    main: &ImageInfo,
    title_dir: &Path,
    cache_dir: &Path,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<(String, LoadedImage)>> {
    let mut loaded = Vec::new();
    let dirs = (title_dir, cache_dir);
    map_imports(main, dirs, wanted, &mut HashSet::new(), &mut loaded)?;
    Ok(loaded)
}

/// Maps the DLL `name` from `title_dir` like [`load_title_dlls`] does, with
/// the title DLLs it imports (dependencies first, `name` last); empty if
/// `wanted` refuses it or the folder has no such file. For DLLs a title
/// loads itself; `wanted` must refuse those already mapped.
pub fn load_title_dll(
    name: &str,
    title_dir: &Path,
    cache_dir: &Path,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<(String, LoadedImage)>> {
    let mut loaded = Vec::new();
    let dirs = (title_dir, cache_dir);
    map_dll(name, dirs, wanted, &mut HashSet::new(), &mut loaded)?;
    Ok(loaded)
}

fn map_imports(
    info: &ImageInfo,
    dirs: (&Path, &Path),
    wanted: &dyn Fn(&str) -> bool,
    seen: &mut HashSet<String>,
    loaded: &mut Vec<(String, LoadedImage)>,
) -> Result<()> {
    for module in info.imports.iter().chain(&info.delay_imports) {
        map_dll(&module.dll, dirs, wanted, seen, loaded)?;
    }
    Ok(())
}

fn map_dll(
    name: &str,
    dirs: (&Path, &Path),
    wanted: &dyn Fn(&str) -> bool,
    seen: &mut HashSet<String>,
    loaded: &mut Vec<(String, LoadedImage)>,
) -> Result<()> {
    let name = name.to_ascii_lowercase();
    let path = dirs.0.join(&name);
    if !seen.insert(name.clone()) || !wanted(&name) || !path.is_file() {
        return Ok(());
    }
    let original = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let prepared = prepare(&original).with_context(|| format!("preparing {}", path.display()))?;
    let image = load(&prepared, dirs.1).with_context(|| format!("loading {}", path.display()))?;
    map_imports(&image.info, dirs, wanted, seen, loaded)?;
    loaded.push((name, image));
    Ok(())
}

/// Resolves through `inner`, then through the exports of the title's DLLs.
pub struct WithTitleDlls<'a> {
    pub inner: &'a dyn ImportResolver,
    pub dlls: &'a [(String, LoadedImage)],
}

impl ImportResolver for WithTitleDlls<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        let found = self.inner.resolve(dll, symbol);
        if found != Resolution::Missing {
            return found;
        }
        self.dlls
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(dll))
            .and_then(|(_, image)| image.export_symbol(symbol))
            .map_or(Resolution::Missing, |address| Resolution::Found {
                address,
                provenance: Provenance::Title,
            })
    }
}

fn write_if_changed(path: &Path, bytes: &[u8], hash: &blake3::Hash) -> Result<()> {
    crate::publish::write_content_addressed(path, bytes, hash)
        .with_context(|| format!("publishing {}", path.display()))
}

impl LoadedImage {
    /// Whether this is the 1.0.2.1 executable, whose offsets the title patches (`hooks.rs`,
    /// `descriptor_sites`) are for.
    pub fn is_build_1_0_2_1(&self) -> bool {
        self.build_1_0_2_1
    }

    pub fn base(&self) -> usize {
        self.module as usize
    }

    /// Parsed from the original image (imports, entry point, TLS callbacks).
    pub fn info(&self) -> &ImageInfo {
        &self.info
    }

    /// Address of an export of the image, if it has one by that name.
    pub fn export(&self, name: &str) -> Option<usize> {
        let name = CString::new(name).ok()?;
        // SAFETY: valid module handle and NUL-terminated name.
        unsafe { GetProcAddress(self.module, name.as_ptr().cast()) }
            .map(|f| f as *const () as usize)
    }

    /// Address of an export, by name or ordinal.
    pub fn export_symbol(&self, symbol: &ImportSymbol) -> Option<usize> {
        match symbol {
            ImportSymbol::Name { name, .. } => self.export(name),
            // SAFETY: MAKEINTRESOURCE-style ordinal lookup on a valid module.
            ImportSymbol::Ordinal(o) => unsafe { GetProcAddress(self.module, *o as usize as _) }
                .map(|f| f as *const () as usize),
        }
    }

    /// Fills every IAT slot of the image.
    ///
    /// Each import goes to `resolver`; whatever it cannot resolve gets an
    /// unimplemented-import stub that behaves according to `policy`.
    pub fn bind_imports(
        &self,
        resolver: &dyn ImportResolver,
        policy: UnimplementedPolicy,
    ) -> Result<BindReport> {
        let mut report = BindReport::default();
        let mut slots: Vec<(u32, usize)> = Vec::with_capacity(self.info.import_count());
        let mut unresolved: Vec<(u32, &str, &ImportSymbol)> = Vec::new();

        // Delay-load slots are bound eagerly too, so the title's own
        // delay-load helper (which would ask the host) never runs.
        for module in self.info.imports.iter().chain(&self.info.delay_imports) {
            for entry in &module.entries {
                match resolver.resolve(&module.dll, &entry.symbol) {
                    Resolution::Found {
                        address,
                        provenance,
                    } => {
                        match provenance {
                            Provenance::Hle => report.hle += 1,
                            Provenance::Host => report.host += 1,
                            Provenance::Title => report.title += 1,
                        }
                        slots.push((entry.iat_slot_rva, address));
                    }
                    Resolution::Missing => {
                        unresolved.push((entry.iat_slot_rva, &module.dll, &entry.symbol));
                    }
                }
            }
        }

        if !unresolved.is_empty() {
            let mut block = ThunkBlock::new(unresolved.len())?;
            for (slot, dll, symbol) in unresolved {
                let site: &'static ImportSite = Box::leak(Box::new(ImportSite {
                    dll: dll.to_owned(),
                    symbol: symbol.to_string(),
                    policy,
                    calls: AtomicU64::new(0),
                }));
                slots.push((slot, block.emit(site)?));
                report.missing.push(MissingImport {
                    dll: site.dll.clone(),
                    symbol: site.symbol.clone(),
                });
            }
            block.seal()?;
        }

        self.write_slots(&slots)?;
        tracing::info!(
            hle = report.hle,
            host = report.host,
            missing = report.missing.len(),
            "imports bound"
        );
        Ok(report)
    }

    /// Protects and restores each page once: import tables can sit in
    /// sections with different protections (delay-load tables in `.didat`).
    fn write_slots(&self, slots: &[(u32, usize)]) -> Result<()> {
        // SAFETY: the parser only yields slots inside the image.
        unsafe { write_slots_os(self.base(), slots) }
    }

    /// Calls the image's TLS callbacks with `reason` (e.g. `DLL_PROCESS_ATTACH`).
    ///
    /// # Safety
    /// Runs title code. Imports must be bound first.
    pub unsafe fn run_tls_callbacks(&self, reason: u32) {
        // SAFETY: forwarded from the caller.
        unsafe { self.tls_callbacks(reason, std::ptr::null_mut()) }
    }

    /// # Safety
    /// See [`Self::run_tls_callbacks`].
    unsafe fn tls_callbacks(&self, reason: u32, reserved: *mut c_void) {
        let Some(tls) = &self.info.tls else { return };
        for &rva in &tls.callback_rvas {
            type TlsCallback = unsafe extern "system" fn(*mut c_void, u32, *mut c_void);
            // SAFETY: the RVA came from the image's own TLS directory.
            let callback: TlsCallback = unsafe { std::mem::transmute(self.base() + rva as usize) };
            // SAFETY: the caller guarantees imports are bound.
            unsafe { callback(self.module, reason, reserved) };
        }
    }

    /// Initialises a DLL as the Windows loader would: its TLS callbacks,
    /// then `DllMain(DLL_PROCESS_ATTACH)`. From then on it hears of every
    /// thread start and end (see `threads`).
    ///
    /// # Safety
    /// Runs title code. Imports must be bound first, and the DLLs this one
    /// depends on attached.
    pub unsafe fn attach(&self) -> Result<()> {
        // SAFETY: forwarded from the caller.
        if unsafe { self.notify(DLL_PROCESS_ATTACH, true, std::ptr::null_mut()) } == Some(0) {
            bail!("DllMain returned FALSE");
        }
        crate::threads::attached(self.base());
        Ok(())
    }

    /// `DLL_PROCESS_DETACH` as `FreeLibrary` sends it (TLS callbacks, then
    /// `DllMain`); the image hears of no more threads.
    ///
    /// # Safety
    /// Runs title code. The image must have been attached (or its attach
    /// failed), and no other thread may be using it.
    pub unsafe fn detach(&self) {
        crate::threads::detached(self.base());
        // SAFETY: forwarded from the caller.
        unsafe { self.notify(DLL_PROCESS_DETACH, true, std::ptr::null_mut()) };
    }

    /// Runs the image's TLS callbacks with `reason`, then, if `dll_main` and
    /// the image is a DLL with an entry point, its `DllMain`, whose result
    /// is returned. `reserved` is the entry points' third argument.
    ///
    /// # Safety
    /// Runs title code. Imports must be bound first.
    pub(crate) unsafe fn notify(
        &self,
        reason: u32,
        dll_main: bool,
        reserved: *mut c_void,
    ) -> Option<i32> {
        // SAFETY: forwarded from the caller.
        unsafe { self.tls_callbacks(reason, reserved) };
        if !dll_main || !self.info.is_dll() || self.info.entry_rva == 0 {
            return None;
        }
        type DllMain = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32;
        // SAFETY: the entry RVA came from the original image header.
        let main: DllMain =
            unsafe { std::mem::transmute(self.base() + self.info.entry_rva as usize) };
        // SAFETY: forwarded from the caller.
        Some(unsafe { main(self.module, reason, reserved) })
    }

    /// Starts the title: on a new thread with the stack size from the image
    /// header, attaches `dlls` in order (see [`Self::attach`]), runs the
    /// image's TLS callbacks (`DLL_PROCESS_ATTACH`), then its original entry
    /// point. Returns the thread so the caller can join it.
    ///
    /// # Safety
    /// Runs title code. Imports of the image and of `dlls` must be bound.
    pub unsafe fn spawn_main(
        self: Arc<Self>,
        dlls: Vec<(String, LoadedImage)>,
    ) -> Result<std::thread::JoinHandle<Result<u32>>> {
        if self.info.entry_rva == 0 {
            bail!("image has no entry point");
        }
        let stack = usize::try_from(self.info.stack_reserve)
            .unwrap_or(usize::MAX)
            .max(1 << 20);
        std::thread::Builder::new()
            .name("title-main".into())
            .stack_size(stack)
            .spawn(move || {
                for (name, dll) in &dlls {
                    // SAFETY: forwarded from the caller of `spawn_main`.
                    unsafe { dll.attach() }.with_context(|| format!("attaching {name}"))?;
                }
                // SAFETY: forwarded from the caller of `spawn_main`.
                unsafe { self.run_tls_callbacks(DLL_PROCESS_ATTACH) };
                crate::threads::attached(self.base());
                type Entry = unsafe extern "system" fn(*mut c_void) -> u32;
                // SAFETY: the entry RVA came from the original image header.
                let entry: Entry =
                    unsafe { std::mem::transmute(self.base() + self.info.entry_rva as usize) };
                // SAFETY: forwarded from the caller of `spawn_main`.
                Ok(unsafe { entry(std::ptr::null_mut()) })
            })
            .context("spawning title main thread")
    }

    /// Unmaps the image.
    ///
    /// # Safety
    /// No title code may be running or run later, and no pointer into the
    /// image may be used afterwards.
    pub unsafe fn unload(self) {
        crate::threads::unmapped(self.base());
        // SAFETY: guaranteed by the caller.
        unsafe { FreeLibrary(self.module) };
    }
}

/// # Safety
/// Every `(rva, _)` must refer to an in-bounds 8-byte IAT slot inside `base`.
unsafe fn write_slots_os(base: usize, slots: &[(u32, usize)]) -> Result<()> {
    let mut protect = |addr: *const c_void, len: usize, new_prot: u32| -> Result<u32> {
        let mut old = 0;
        // SAFETY: `addr..addr+len` lies inside the mapped image.
        if unsafe { VirtualProtect(addr, len, new_prot, &mut old) } == 0 {
            bail!(
                "VirtualProtect(IAT {addr:p}, {len}) failed: {}",
                std::io::Error::last_os_error()
            );
        }
        Ok(old)
    };
    // SAFETY: forwarded from caller.
    unsafe { write_slots_with(base, slots, &mut protect) }
}

/// Writes `slots` (`(rva, address)` pairs) into `base`, batching `protect`
/// calls per 4 KiB page while preserving each page's original protection.
/// Adjacent pages can sit in sections with different protections (e.g. `.didat`).
///
/// # Safety
/// Every `(rva, _)` must refer to an in-bounds 8-byte slot inside `base`.
unsafe fn write_slots_with(
    base: usize,
    slots: &[(u32, usize)],
    mut protect: impl FnMut(*const c_void, usize, u32) -> Result<u32>,
) -> Result<()> {
    const PAGE: usize = 4096;
    let mut ordered = slots.to_vec();
    ordered.sort_by_key(|&(rva, _)| rva);
    let mut start = 0;
    while start < ordered.len() {
        let first = base + ordered[start].0 as usize;
        // An unaligned slot straddling a page boundary cannot be covered by one 4 KiB call.
        if (first & (PAGE - 1)) > PAGE - 8 {
            let old = protect(first as *const c_void, 8, PAGE_READWRITE)?;
            // SAFETY: caller guarantees the slot lies inside the mapped image, now writable.
            unsafe { (first as *mut u64).write_unaligned(ordered[start].1 as u64) };
            let _ = protect(first as *const c_void, 8, old);
            start += 1;
            continue;
        }
        let page = first & !(PAGE - 1);
        let mut end = start + 1;
        while end < ordered.len() {
            let addr = base + ordered[end].0 as usize;
            if (addr & !(PAGE - 1)) != page || (addr & (PAGE - 1)) > PAGE - 8 {
                break;
            }
            end += 1;
        }
        let old = protect(page as *const c_void, PAGE, PAGE_READWRITE)?;
        for &(rva, address) in &ordered[start..end] {
            let slot = (base + rva as usize) as *mut u64;
            // SAFETY: every slot in `start..end` lies completely inside `[page, page + PAGE)`.
            unsafe { slot.write_volatile(address as u64) };
        }
        let _ = protect(page as *const c_void, PAGE, old);
        start = end;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_READONLY,
        VirtualAlloc, VirtualFree, VirtualQuery,
    };

    #[test]
    fn write_slots_batches_virtual_protect_per_page() {
        // Ensure we have a 4 KiB-aligned 2-page slice inside a larger allocation.
        let mut raw = vec![0u8; 4096 * 3];
        let misalign = (raw.as_ptr() as usize) & 4095;
        let offset = (4096 - misalign) & 4095;
        let base = raw.as_mut_ptr() as usize + offset;

        // 20 unsorted slots across 2 pages (10 on page 0, 10 on page 1, including last aligned slot 0xFF8).
        let mut slots = Vec::new();
        for i in 0..10u32 {
            let rva1 = 0x1000 + (9 - i) * 16;
            let rva0 = if i == 0 { 0xFF8 } else { i * 16 };
            slots.push((rva1, 0x2000_0000 + i as usize));
            slots.push((rva0, 0x1000_0000 + i as usize));
        }
        // Duplicate RVA: later entry must still win (stable sort).
        slots.push((0x10, 0xDEAD_BEEF));

        let mut calls = Vec::new();
        // SAFETY: all RVAs are in-bounds inside our 2-page aligned buffer at `base`.
        unsafe {
            write_slots_with(base, &slots, |addr, len, prot| {
                let page_idx = (addr as usize - base) / 4096;
                calls.push((addr as usize - base, len, prot));
                Ok(if page_idx == 0 { PAGE_READONLY } else { 0x10 + page_idx as u32 })
            })
            .unwrap();
        }

        // Expect exactly 4 protect calls: (RW + restore) for page 0, then (RW + restore) for page 1.
        assert_eq!(
            calls,
            vec![
                (0x0000, 4096, PAGE_READWRITE),
                (0x0000, 4096, PAGE_READONLY),
                (0x1000, 4096, PAGE_READWRITE),
                (0x1000, 4096, 0x11),
            ]
        );
        // Verify all written values, including duplicate RVA overwrite.
        let read_u64 = |rva: u32| unsafe { ((base + rva as usize) as *const u64).read_volatile() };
        assert_eq!(read_u64(0xFF8), 0x1000_0000);
        assert_eq!(read_u64(0x10), 0xDEAD_BEEF);
        for i in 2..10u32 {
            assert_eq!(read_u64(i * 16), (0x1000_0000 + i as usize) as u64);
        }
        for i in 0..10u32 {
            assert_eq!(read_u64(0x1000 + (9 - i) * 16), (0x2000_0000 + i as usize) as u64);
        }
    }

    #[test]
    fn write_slots_os_updates_readonly_pages_and_restores_protection() {
        // SAFETY: reserving and committing 2 pages of private memory for this test.
        let ptr = unsafe {
            VirtualAlloc(std::ptr::null(), 8192, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
        };
        assert!(!ptr.is_null(), "VirtualAlloc failed");
        let base = ptr as usize;
        let mut old = 0;
        // SAFETY: `ptr..ptr+8192` is our committed allocation.
        assert_ne!(unsafe { VirtualProtect(ptr, 8192, PAGE_READONLY, &mut old) }, 0);

        let slots = [
            (0x1008u32, 0x2222_3333_4444_5555usize),
            (0x0000u32, 0x1111_2222_3333_4444usize),
            (0x0FF8u32, 0xAAAA_BBBB_CCCC_DDDDusize),
            // Unaligned slot straddling page 0 -> page 1 boundary.
            (0x0FFCu32, 0x5566_7788_99AA_BBCCusize),
        ];
        // SAFETY: all slots lie within our 8192-byte committed allocation.
        unsafe { write_slots_os(base, &slots) }.unwrap();

        let read_unaligned =
            |rva: u32| unsafe { ((base + rva as usize) as *const u64).read_unaligned() };
        assert_eq!(read_unaligned(0x0000), 0x1111_2222_3333_4444);
        assert_eq!(read_unaligned(0x0FFC), 0x5566_7788_99AA_BBCC);
        assert_eq!(read_unaligned(0x1008), 0x2222_3333_4444_5555);

        for page_offset in [0usize, 4096] {
            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            let got = unsafe {
                VirtualQuery(
                    (base + page_offset) as *const c_void,
                    &mut mbi,
                    std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            assert!(got > 0);
            assert_eq!(mbi.Protect, PAGE_READONLY, "page {page_offset:#x} protection not restored");
        }
        // SAFETY: releasing our VirtualAlloc region.
        assert_ne!(unsafe { VirtualFree(ptr, 0, MEM_RELEASE) }, 0);
    }
}
