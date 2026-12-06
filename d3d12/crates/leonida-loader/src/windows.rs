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
    leonida_core::ensure_outside_repo(dir)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(prepared.file_name());
    write_if_changed(&path, &prepared.bytes)?;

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
    let levers = unsafe { crate::hooks::resolution_levers(loaded.base(), &prepared.original_hash) };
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

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::publish::write_if_changed(path, bytes)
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

    /// Protects and restores each slot on its own: import tables can sit in
    /// sections with different protections (delay-load tables in `.didat`).
    fn write_slots(&self, slots: &[(u32, usize)]) -> Result<()> {
        for &(rva, address) in slots {
            let slot = (self.base() + rva as usize) as *mut u64;
            let mut old = 0;
            // SAFETY: the parser only yields slots inside the image.
            if unsafe { VirtualProtect(slot as *const c_void, 8, PAGE_READWRITE, &mut old) } == 0 {
                bail!(
                    "VirtualProtect(IAT slot {rva:#x}) failed: {}",
                    std::io::Error::last_os_error()
                );
            }
            // SAFETY: inside the image, now writable, 8-byte aligned by the PE format.
            unsafe { slot.write_volatile(address as u64) };
            let mut ignored = 0;
            // SAFETY: restoring the protection we just changed.
            unsafe { VirtualProtect(slot as *const c_void, 8, old, &mut ignored) };
        }
        Ok(())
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
