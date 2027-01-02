//! Pipeline states. Both descriptions start as on PC: the root signature,
//! then the shader stages (five for graphics, one for compute); streams
//! carry the rest of the graphics state as subobjects of the standard
//! types.
//!
//! Host pipelines are made on a pipeline's first draw, not at creation:
//! The title creates some 60,000 pipelines in its first 20
//! seconds and draws with a few dozen (decision 0007, step 3). Shader
//! containers are shared by content hash and translated once, on first
//! use (decision 0003).
//!
//! shortcut: only vertex plus pixel pipelines from streams and compute
//! pipelines get host pipelines; mesh, tessellation and geometry stages,
//! and the plain graphics description, keep their containers only. The 32-byte
//! packet after the header stays zero: titles only copy it inline, which
//! our null command-list limits keep from running.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::HashMap;
use std::mem::offset_of;
use std::sync::{Arc, Mutex, OnceLock};

use crate::object::{self, E_INVALIDARG, HRESULT, Iid, Object, PIPELINE, Table, This, guid};
use crate::resource::PAGEABLE_IIDS;

const PIPELINE_IIDS: [Iid; 4] = [
    guid(
        0x765a30f3,
        0xf624,
        0x4c6f,
        [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
pub(crate) struct Bytecode {
    code: *const u8,
    size: usize,
}

#[repr(C)]
pub(crate) struct GraphicsHead {
    root: This,
    /// Vertex, pixel, domain, hull, geometry.
    stages: [Bytecode; 5],
}

#[repr(C)]
pub(crate) struct ComputeHead {
    root: This,
    stage: Bytecode,
}

/// A shader container a title passed, shared by every pipeline with the
/// same bytes.
pub(crate) struct Shader {
    pub(crate) stage: &'static str,
    /// The first 8 bytes of its BLAKE3, as logged.
    pub(crate) hash: String,
    container: Vec<u8>,
    translated: OnceLock<Option<Translated>>,
    /// A pixel program's quad mask variant ([`Shader::quad_translated`]).
    quad: OnceLock<Option<Translated>>,
    /// The translation with the 16-bit pairs unpacked ([`Shader::unpacked_translated`]): a vertex
    /// or mesh program's, or a pixel program's beside a replaced vertex or mesh program or in a
    /// rectangle, line or point list ([`Form::Unpacked`]).
    unpacked: OnceLock<Option<Translated>>,
    /// A pixel program's quad mask variant with the 16-bit pairs unpacked
    /// ([`Shader::translation`] of [`Form::QuadMaskedUnpacked`]).
    quad_unpacked: OnceLock<Option<Translated>>,
}

/// Which translation of its program a pipeline's stage runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// The translation ([`Shader::translated`]).
    Plain,
    /// A pixel program's quad mask variant ([`Shader::quad_translated`]).
    QuadMasked,
    /// Its translation with the 16-bit pairs unpacked ([`Shader::unpacked_translated`]): a
    /// vertex or mesh program's whose pipeline's pixel program is a replacement, a pixel
    /// program's whose pipeline's vertex or mesh program is one, both stages' of a pipeline that
    /// draws rectangle lists, lines or points (`host::stage_forms`).
    Unpacked,
    /// A pixel program's quad mask variant with the 16-bit pairs unpacked: the quad mask variant
    /// of a pipeline whose pixel stage runs unpacked (rectangle lists, lines or points, or beside a
    /// replaced vertex or mesh program, `host::stage_forms`).
    /// Reached through the draw-time quad variants (`draw.rs` `quad_pipeline`: any graphics
    /// pipeline drawn with a quad sample mask that leaves pixels out); only the creation-time
    /// prewarm wants triangles (`GraphicsState::takes_quad_mask`).
    QuadMaskedUnpacked,
}

impl std::fmt::Debug for Shader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.stage, self.hash)
    }
}

/// Every container seen, by full content hash.
static SHADERS: Mutex<Option<HashMap<[u8; 32], Arc<Shader>>>> = Mutex::new(None);

/// For the memory lines: containers kept and their bytes, translations
/// kept and the bytes of their host code. None but the last is ever let go
/// ([`code`]).
static KEPT: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// What the shader table keeps in memory: containers and their bytes,
/// translations and their bytes.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn kept() -> [u64; 4] {
    use std::sync::atomic::Ordering::Relaxed;
    [
        KEPT[0].load(Relaxed),
        KEPT[1].load(Relaxed),
        KEPT[2].load(Relaxed),
        KEPT[3].load(Relaxed),
    ]
}

/// The shared container for `bytes`.
fn shader(stage: &'static str, bytes: &[u8]) -> Arc<Shader> {
    shader_hashed(stage, bytes, blake3::hash(bytes))
}

/// `full` was computed from these bytes, not from a pipeline's short recorded name.
fn shader_hashed(stage: &'static str, bytes: &[u8], full: blake3::Hash) -> Arc<Shader> {
    let mut shaders = SHADERS.lock().unwrap_or_else(|e| e.into_inner());
    shaders
        .get_or_insert_with(HashMap::new)
        .entry(*full.as_bytes())
        .or_insert_with(|| {
            KEPT[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            KEPT[1].fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
            Arc::new(Shader {
                stage,
                hash: full.to_hex()[..16].to_owned(),
                container: bytes.to_vec(),
                translated: OnceLock::new(),
                quad: OnceLock::new(),
                unpacked: OnceLock::new(),
                quad_unpacked: OnceLock::new(),
            })
        })
        .clone()
}

/// A translated shader and the console resources its code reads.
pub(crate) struct Translated {
    /// (Its `dxil` is empty: the code is in `code`.)
    pub(crate) host: leonida_shader::emit::HostShader,
    /// The host code, asked for by [`Shader::code`].
    code: code::Code,
    pub(crate) used: Vec<leonida_shader::UsedResource>,
    /// Whether the shader's code can store to buffer memory ([`stores`]);
    /// true when its code is not known.
    pub(crate) stores: bool,
    /// Whether it can store through raw addresses ([`stores_by_address`]);
    /// true when its code is not known.
    pub(crate) stores_by_address: bool,
    /// Whether it can store to textures through unordered access
    /// ([`stores_images`]); true when its code is not known.
    pub(crate) stores_images: bool,
    /// A compute program's thread-group size on the console (`numthreads`;
    /// a host group runs one console group, whatever its own size).
    pub(crate) threads: Option<[u32; 3]>,
    /// Its code is a replacement's (`crate::shader_replace`), not the translation's.
    pub(crate) replaced: bool,
}

impl Shader {
    /// The container the title passed.
    pub(crate) fn container(&self) -> &[u8] {
        &self.container
    }

    /// The translation, made on first use; a shader that does not
    /// translate is logged once.
    pub(crate) fn translated(&self) -> Option<&Translated> {
        timed(
            self.cell(Form::Plain),
            || {
                let zone = leonida_tracy::zone!("shader translation", "{} {}", self.stage, self.hash);
                let mut done = translate(&self.container, Form::Plain);
                drop(zone);
                // A program that does not translate, with a replacement whose interface is made
                // from the console layout (`shader_replace::without_translation`).
                let mut without = false;
                if let Err(e) = &done
                    && let Some(t) = untranslated(&self.container, &self.hash, self.stage)
                {
                    tracing::debug!(
                        stage = self.stage,
                        hash = %self.hash,
                        error = %e,
                        "shader: does not translate, its replacement is used without a translation"
                    );
                    done = Ok(t);
                    without = true;
                }
                // `LEONIDA_SHADER_SAVE=<dir>`: each shader as the title gave it (`.cdxil`) and as
                // translated (`.dxil`), by the hash crash reports name it with
                if let Some(dir) = std::env::var_os("LEONIDA_SHADER_SAVE") {
                    let dir = std::path::PathBuf::from(dir);
                    let _ = std::fs::create_dir_all(&dir);
                    let stem = format!("{}.{}", self.hash, self.stage);
                    let _ = std::fs::write(dir.join(format!("{stem}.cdxil")), &self.container);
                    if let Ok(t) = &done {
                        let _ = std::fs::write(dir.join(format!("{stem}.dxil")), &t.host.dxil);
                    }
                }
                // Our own code for the program in place of the translation's, its bindings the
                // translation's (`shader_replace`); after the save, which keeps the translator's
                // output.
                match &mut done {
                    Ok(t) => {
                        let applied = crate::shader_replace::apply(&self.hash, self.stage, &mut t.host);
                        t.replaced = applied.is_some();
                        if without && applied.is_none() {
                            done = Err("it does not translate, and its replacement was refused".to_owned());
                        }
                    }
                    Err(_) => crate::shader_replace::untranslated(&self.hash, self.stage),
                }
                if let Ok(t) = &done {
                    crate::halves::translated(&self.hash, self.stage, &t.host);
                    #[cfg(feature = "diagnostics")]
                    if let [made, left] = t.host.lds_meetings
                        && made + left > 0
                    {
                        use std::sync::atomic::Ordering::Relaxed;
                        LDS_MEETINGS[0].fetch_add(1, Relaxed);
                        LDS_MEETINGS[1].fetch_add(u64::from(made), Relaxed);
                        LDS_MEETINGS[2].fetch_add(u64::from(left), Relaxed);
                        tracing::debug!(
                            hash = %self.hash,
                            made,
                            left,
                            "console waves in two host waves: LDS meetings made, and left out where no LDS write lies \
                             since they met"
                        );
                    }
                    KEPT[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    KEPT[3].fetch_add(t.host.dxil.len() as u64, std::sync::atomic::Ordering::Relaxed);
                }
                match &done {
                    Ok(t) => tracing::trace!(
                        stage = self.stage,
                        hash = %self.hash,
                        user_data = t.host.user_data.len(),
                        samplers = t.host.samplers.len(),
                        "shader: translated"
                    ),
                    // One of the title's known ones (#81): counted, and said in one line for all.
                    Err(e) if no_dxil::harmless(self.stage, &self.hash, e) => {
                        tracing::debug!(
                            stage = self.stage,
                            hash = %self.hash,
                            error = %e,
                            "shader: does not translate, its pipelines' draws are dropped (known, harmless, see #81)"
                        );
                        no_dxil::met();
                    }
                    Err(e) => tracing::warn!(
                        stage = self.stage,
                        hash = %self.hash,
                        error = %e,
                        "shader: does not translate, its pipelines' draws are dropped"
                    ),
                }
                if let Some(e) = leonida_shader::emit::live_quads_fell_back() {
                    tracing::debug!(
                        hash = %self.hash,
                        error = %e,
                        "killed lanes: leave at the kill in this program, which does not translate with them going on \
                         with their quad"
                    );
                }
                #[cfg(feature = "diagnostics")]
                if done.is_ok() && self.stage == "pixel" {
                    let kills = leonida_shader::emit::live_quad_kills(&self.container);
                    if kills > 0 {
                        use std::sync::atomic::Ordering::Relaxed;
                        LIVE_QUADS[0].fetch_add(1, Relaxed);
                        LIVE_QUADS[1].fetch_add(kills as u64, Relaxed);
                        tracing::trace!(hash = %self.hash, kills, "killed lanes go on with their quad");
                    }
                }
                #[cfg(feature = "diagnostics")]
                if done.is_ok() {
                    use std::sync::atomic::Ordering::Relaxed;
                    for (k, n) in leonida_shader::emit::lane_reads(&self.container).into_iter().enumerate() {
                        if n > 0 {
                            LANE_READS[2 * k].fetch_add(1, Relaxed);
                            LANE_READS[2 * k + 1].fetch_add(n as u64, Relaxed);
                        }
                    }
                }
                done.ok()
            },
        )
    }

    /// A pixel program's quad mask variant, made on first use: its translation
    /// that begins by killing the pixels the draw's quad sample mask leaves out
    /// and is depth-tested after it runs
    /// (`leonida_shader::emit::translate_quad_masked`). None for other stages, for
    /// a program that does not translate, and for one whose code is a
    /// replacement's (a replacement has no variant): its draws with a quad
    /// sample mask are drawn whole. Each is said once.
    pub(crate) fn quad_translated(&self) -> Option<&Translated> {
        self.quad_translated_as(Form::QuadMasked)
    }

    /// [`Shader::quad_translated`] in the form `form` ([`Form::QuadMasked`], or
    /// [`Form::QuadMaskedUnpacked`]).
    fn quad_translated_as(&self, form: Form) -> Option<&Translated> {
        timed(
            self.cell(form),
            || {
                if self.stage != "pixel" || self.translated()?.replaced {
                    if self.stage == "pixel" {
                        tracing::warn!(
                            hash = %self.hash,
                            "quad mask variant: none for a replaced pixel program, its draws with a quad sample \
                             mask are drawn whole"
                        );
                    }
                    return None;
                }
                let zone = leonida_tracy::zone!("shader translation (quad mask variant)", "{}", self.hash);
                let done = translate(&self.container, form);
                drop(zone);
                match done {
                    Ok(t) => {
                        let first = depth_first(&self.container);
                        let stores = t.stores || t.stores_images;
                        tracing::trace!(
                            hash = %self.hash,
                            depth_tested_first_on_the_console = first,
                            stores,
                            "quad mask variant: translated"
                        );
                        #[cfg(feature = "diagnostics")]
                        crate::draw::quad_variant_translated(first, stores);
                        Some(t)
                    }
                    Err(e) => {
                        tracing::warn!(
                            hash = %self.hash,
                            error = %e,
                            "quad mask variant: does not translate, draws with a quad sample mask are drawn whole"
                        );
                        None
                    }
                }
            },
        )
    }

    /// Its translation with the 16-bit pairs unpacked (`leonida_shader::emit::translate_unpacked`),
    /// made on first use: what a stage runs where packed pairs would not hold (`host::stage_forms`:
    /// the first stage beside a replaced pixel program, the pixel beside a replaced vertex or mesh
    /// program, both stages of a rectangle list, a line or a point list). One that does not
    /// translate is said once; such pipelines then get no host pipeline.
    pub(crate) fn unpacked_translated(&self) -> Option<&Translated> {
        timed(self.cell(Form::Unpacked), || {
            let zone = leonida_tracy::zone!("shader translation (16-bit pairs unpacked)", "{} {}", self.stage, self.hash);
            let done = translate(&self.container, Form::Unpacked);
            drop(zone);
            match done {
                Ok(t) => {
                    tracing::debug!(
                        stage = self.stage,
                        hash = %self.hash,
                        "16-bit pairs unpacked: translated, for a pipeline whose pixel, vertex or mesh program is a \
                         replacement or that draws rectangle lists, lines or points"
                    );
                    Some(t)
                }
                Err(e) => {
                    tracing::warn!(
                        stage = self.stage,
                        hash = %self.hash,
                        error = %e,
                        "16-bit pairs unpacked: does not translate, its pipelines with a replaced pixel, vertex or \
                         mesh program or of rectangle lists, lines or points get no host pipeline"
                    );
                    None
                }
            }
        })
    }

    /// A program whose translation is `translated`, made already.
    fn with_translation(stage: &'static str, hash: String, container: Vec<u8>, translated: Translated) -> Shader {
        Shader {
            stage,
            hash,
            container,
            translated: OnceLock::from(Some(translated.apart())),
            quad: OnceLock::new(),
            unpacked: OnceLock::new(),
            quad_unpacked: OnceLock::new(),
        }
    }

    /// This program run as translated where its code is a replacement's ([`refused`]). None where it does not
    /// translate (its replacement's interface is the console layout's, [`untranslated`]).
    fn own(&self) -> Option<Arc<Shader>> {
        match translate(&self.container, Form::Plain) {
            Ok(translated) => {
                let (hash, container) = (self.hash.clone(), self.container.clone());
                Some(Arc::new(Shader::with_translation(self.stage, hash, container, translated)))
            }
            Err(e) => {
                tracing::warn!(
                    stage = self.stage,
                    hash = %self.hash,
                    error = %e,
                    "shader replacement: the driver does not make its pipeline, and the program has no translation to run in its \
                     place"
                );
                None
            }
        }
    }

    /// Its program's translation in the form `form`.
    pub(crate) fn translation(&self, form: Form) -> Option<&Translated> {
        match form {
            Form::Plain => self.translated(),
            Form::QuadMasked => self.quad_translated(),
            Form::QuadMaskedUnpacked => self.quad_translated_as(form),
            Form::Unpacked => self.unpacked_translated(),
        }
    }

    /// Where its translation in the form `form` is kept, made on first use: a cell of each form's
    /// own, so a program two pipelines run in two forms gives each its own.
    fn cell(&self, form: Form) -> &OnceLock<Option<Translated>> {
        match form {
            Form::Plain => &self.translated,
            Form::QuadMasked => &self.quad,
            Form::Unpacked => &self.unpacked,
            Form::QuadMaskedUnpacked => &self.quad_unpacked,
        }
    }
}

/// The time taken to have a shader's translation (or its quad mask
/// variant's), in ns since the start: by the thread that made it (with the
/// cache's read and the console program's parse; a variant's includes its
/// program's translation where that was made for it), and by threads that
/// waited for another's to be made. Read by the "host pipelines: all made" line.
pub(crate) static TRANSLATION_NS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// `cell`'s translation, made by `init` on first use, its time counted in
/// [`TRANSLATION_NS`] unless it was there already.
fn timed(cell: &OnceLock<Option<Translated>>, init: impl FnOnce() -> Option<Translated>) -> Option<&Translated> {
    if let Some(t) = cell.get() {
        return t.as_ref();
    }
    let began = std::time::Instant::now();
    let mut made_here = false;
    let t = cell.get_or_init(|| {
        made_here = true;
        init().map(Translated::apart)
    });
    let ns = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
    TRANSLATION_NS[usize::from(!made_here)].fetch_add(ns, std::sync::atomic::Ordering::Relaxed);
    t.as_ref()
}

/// Whether the console depth-tests the pixel program of `container` before it
/// runs (its depth control's test-before-the-program bit, 12, with no depth,
/// stencil or coverage export, bits 0 to 2 and 8). For the diagnostics'
/// counts: the translation declares such a program early depth and stencil
/// to the host unless its outputs' kinds forbid it (`leonida_shader`
/// `lower::early_depth`), and its quad mask variant does not.
fn depth_first(container: &[u8]) -> bool {
    use leonida_shader::{Container, FourCC, HwStage, native::StageIo};
    let Some(programs) = Container::parse(container)
        .ok()
        .and_then(|c| leonida_shader::native_programs(c.part(FourCC::DXIL)?.data).ok())
    else {
        return false;
    };
    programs.iter().any(|p| {
        matches!((p.stage, &p.io), (HwStage::Ps, StageIo::Ps { db_shader_control, .. })
            if db_shader_control & 1 << 12 != 0 && db_shader_control & (0b111 | 1 << 8) == 0)
    })
}

/// The pixel stage of the quad mask variant of a pipeline that has none, for
/// its first stage `first` (`leonida_shader::emit::quad_mask_ps`): it reads
/// nothing of the title's and stores nothing.
pub(crate) fn quad_mask_stage(first: &Shader) -> Option<Arc<Shader>> {
    let host = match leonida_shader::emit::quad_mask_ps(&first.code(Form::Plain)?) {
        Ok(host) => host,
        Err(e) => {
            tracing::warn!(first = %first.hash, error = %e, "quad mask variant: no pixel stage made");
            return None;
        }
    };
    let translated = Translated {
        host,
        code: code::Code::default(),
        used: Vec::new(),
        stores: false,
        stores_by_address: false,
        stores_images: false,
        threads: None,
        replaced: false,
    };
    // (not a program's hash: nothing is found by it)
    Some(Arc::new(Shader::with_translation("pixel", format!("{}-quad-mask", first.hash), Vec::new(), translated)))
}

/// For a program that does not translate, what its replacement binds when
/// the folder has one with an interface (`shader_replace::without_translation`),
/// and the console resources its code reads, as [`translate`] gives them.
fn untranslated(container: &[u8], hash: &str, stage: &str) -> Option<Translated> {
    use leonida_shader::{Container, FourCC};
    let c = Container::parse(container).ok()?;
    let programs = leonida_shader::native_programs(c.part(FourCC::DXIL)?.data).ok()?;
    use leonida_shader::HwStage;
    let native = programs.iter().find(|p| matches!(p.stage, HwStage::Vs | HwStage::Ps | HwStage::Ms | HwStage::Cs))?;
    let host = crate::shader_replace::without_translation(hash, stage, native)?;
    Some(native_half(host, programs))
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: [`translate`] without the probe of the host's view limit, which
    /// makes the host (a D3D12 device); the translation takes the limit as with no device.
    static NO_PROBE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The translation of `container` in the form `form` (`crate::shader_cache::host_shader_as`).
fn translate(container: &[u8], form: Form) -> Result<Translated, String> {
    use leonida_shader::{Container, FourCC};
    // The translation depends on it (a view index past a capped heap). (It makes the host: a test
    // on a thread that says so translates without it, as with no device.)
    #[cfg(test)]
    let probe = !NO_PROBE.get();
    #[cfg(not(test))]
    let probe = true;
    if probe {
        crate::descriptor::host::probe_view_limit();
    }
    let c = Container::parse(container).map_err(|e| e.to_string())?;
    let programs = match c.part(FourCC::DXIL) {
        Some(part) => leonida_shader::native_programs(part.data).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    let host = crate::shader_cache::host_shader_as(form, container)?;
    Ok(native_half(host, programs))
}

/// [`Translated`] of `host` and the console programs of its container.
fn native_half(host: leonida_shader::emit::HostShader, programs: Vec<leonida_shader::NativeProgram>) -> Translated {
    use leonida_shader::HwStage;
    let stores = programs.is_empty() || programs.iter().any(stores);
    let stores_by_address = programs.is_empty() || programs.iter().any(stores_by_address);
    let stores_images = programs.is_empty() || programs.iter().any(stores_images);
    let threads = programs.iter().find_map(|p| match p.io {
        leonida_shader::native::StageIo::Cs(cs) => Some(cs.threads),
        _ => None,
    });
    let used = programs
        .into_iter()
        .find(|p| {
            matches!(
                p.stage,
                HwStage::Vs | HwStage::Ps | HwStage::Ms | HwStage::Cs
            )
        })
        .map(|p| p.used)
        .unwrap_or_default();
    Translated {
        host,
        code: code::Code::default(),
        used,
        stores,
        stores_by_address,
        stores_images,
        threads,
        replaced: false,
    }
}

/// The console's ray-tracing structure builder (`XboxBvhBuilder.dll`; its programs are the
/// ones with a spilled user-data table) never runs: its calls are answered by host structures
/// (`crate::bvh`), so its stages are dispatched only when those calls are not hooked. Its
/// pipelines are created by the DLL as any other; none gets a host pipeline, and a dispatch of
/// one is dropped (`draw.rs`).
/// Whether `shaders` are a pipeline of the structure builder.
fn of_builder(shaders: &[Arc<Shader>]) -> bool {
    use leonida_shader::{Container, FourCC};
    let [shader] = shaders else { return false };
    if shader.stage != "compute" {
        return false;
    }
    let Ok(c) = Container::parse(&shader.container) else {
        return false;
    };
    c.part(FourCC::DXIL)
        .and_then(|part| leonida_shader::native_programs(part.data).ok())
        .is_some_and(|programs| programs.iter().any(leonida_shader::spill::is_spilled))
}

/// Whether the title's pipeline `this` is one of the structure builder's.
pub(crate) fn is_builder(this: This) -> bool {
    !this.is_null() && pipeline(this).builder
}

/// Whether a console program can store to buffer memory: it has a buffer,
/// typed-buffer, scalar-memory, flat or global store or atomic, or code
/// that is not all known (an instruction of those kinds outside our table,
/// an indirect jump, code that does not decode). Stores to textures
/// (image instructions) and to the program's own scratch memory do not
/// count: neither reaches a buffer's host copy. After upstream #413,
/// which leaves scalar-memory stores out and counts image stores.
fn stores(program: &leonida_shader::NativeProgram) -> bool {
    use leonida_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        let name = i.name();
        match i.encoding {
            Encoding::Mubuf
            | Encoding::Mtbuf
            | Encoding::Smem
            | Encoding::Flat
            | Encoding::Global => name.is_none_or(|n| {
                (n.contains("store") || n.contains("atomic")) && !n.contains("scratch")
            }),
            Encoding::Sop1 => name.is_none_or(|n| matches!(n, "s_setpc_b64" | "s_swappc_b64")),
            _ => false,
        }
    })
}

/// Whether a console program can store to a texture through unordered
/// access: an image store or atomic, or code that does not decode. With
/// [`stores`] these are all of a program's unordered-access writes.
fn stores_images(program: &leonida_shader::NativeProgram) -> bool {
    use leonida_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        matches!(i.encoding, Encoding::Mimg) && i.name().is_none_or(|n| n.contains("store") || n.contains("atomic"))
    })
}

/// Whether a console program can store through a raw address (title
/// memory by address, `memory.rs`): a flat, global or scalar-memory store
/// or atomic, or code that is not all known. A program that reads by
/// address and stores only through its views writes no copy of title
/// memory by address.
fn stores_by_address(program: &leonida_shader::NativeProgram) -> bool {
    use leonida_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        let name = i.name();
        match i.encoding {
            Encoding::Smem | Encoding::Flat | Encoding::Global => {
                name.is_none_or(|n| (n.contains("store") || n.contains("atomic")) && !n.contains("scratch"))
            }
            Encoding::Sop1 => name.is_none_or(|n| matches!(n, "s_setpc_b64" | "s_swappc_b64")),
            _ => false,
        }
    })
}

#[repr(C)]
struct Pipeline {
    object: Object,
    packet: [u32; 8],
    /// Each used stage's container.
    shaders: Vec<Arc<Shader>>,
    /// Whether a list has bound it yet (its shaders are logged then).
    bound: std::sync::atomic::AtomicBool,
    /// What its host pipeline is made from, and the host pipeline once made
    /// (by a worker: the title may release the pipeline meanwhile).
    host: Arc<make::Pending>,
    /// Its quad mask variant's ([`quad_pipeline`]): the one queued at the
    /// start if the list had it (`make::listed`), else queued when a draw
    /// first asks for it.
    quad: OnceLock<Arc<make::Pending>>,
    /// One of the ray-tracing structure builder's ([`of_builder`]): never made nor run.
    builder: bool,
    /// The pair whose first draw the log tells of ([`crate::pairdrawn`]).
    pair: bool,
}
const _: () = assert!(offset_of!(Pipeline, packet) == 0x10);

/// Stage names, in description order.
const GRAPHICS_STAGES: [&str; 5] = ["vertex", "pixel", "domain", "hull", "geometry"];

fn pipeline<'a>(this: This) -> &'a Pipeline {
    // SAFETY: the title passes one of our pipelines.
    unsafe { &*this.cast::<Pipeline>() }
}

/// Whether the title's pipeline at `at` tests or writes stencil, by the
/// description the title made it of. False for a compute pipeline.
///
/// # Safety
/// `at` is a pipeline the layer gave the title, alive.
pub unsafe fn uses_stencil(at: usize) -> bool {
    pipeline(at as This).host.graphics.as_ref().is_some_and(|g| g.depth.StencilEnable.as_bool())
}

/// Whether the title's pipeline at `at` blends by the list's blend factor, by the
/// description the title made it of. False for a compute pipeline.
///
/// # Safety
/// As [`uses_stencil`].
pub unsafe fn uses_blend_factor(at: usize) -> bool {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_BLEND_ALPHA_FACTOR, D3D12_BLEND_BLEND_FACTOR, D3D12_BLEND_INV_ALPHA_FACTOR, D3D12_BLEND_INV_BLEND_FACTOR,
    };
    const FACTORS: [i32; 4] =
        [D3D12_BLEND_BLEND_FACTOR.0, D3D12_BLEND_INV_BLEND_FACTOR.0, D3D12_BLEND_ALPHA_FACTOR.0, D3D12_BLEND_INV_ALPHA_FACTOR.0];
    pipeline(at as This).host.graphics.as_ref().is_some_and(|g| {
        g.blend.RenderTarget.iter().any(|t| {
            t.BlendEnable.as_bool() && [t.SrcBlend, t.DestBlend, t.SrcBlendAlpha, t.DestBlendAlpha].iter().any(|b| FACTORS.contains(&b.0))
        })
    })
}

/// List method: logs each pipeline's shaders the first time a list binds
/// it, so a run lists the shaders its frames need first.
pub(crate) fn bound(this: This) {
    if this.is_null() {
        return;
    }
    let p = pipeline(this);
    if p.bound.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let frame = crate::frame::current();
    for shader in &p.shaders {
        tracing::trace!(pipeline = ?this, frame, stage = shader.stage, size = shader.container.len(), hash = %shader.hash, "pipeline: first bind");
    }
}

/// The host pipeline of a title pipeline; `None` if one of its shaders does
/// not translate, the host refuses it, or it is still being made (its first
/// use starts that, see [`make`]).
pub(crate) fn host_pipeline<'a>(this: This) -> Option<&'a host::HostPipeline> {
    if this.is_null() {
        return None;
    }
    make::ready(&pipeline(this).host)
}

/// [`host_pipeline`] for a draw: in play, one of depth-tested geometry not made yet is not waited for when
/// `may_skip` says the draw is at the render size (`make::ready_for`); `None` then, and the draw is dropped.
pub(crate) fn host_pipeline_for_draw<'a>(this: This, may_skip: impl FnOnce() -> bool) -> Option<&'a host::HostPipeline> {
    if this.is_null() {
        return None;
    }
    make::ready_for(&pipeline(this).host, may_skip)
}

/// Whether a draw with `this` may go without its pipeline for a moment (`make::may_go_without`).
pub(crate) fn may_go_without(this: This, may_skip: impl FnOnce() -> bool) -> bool {
    !this.is_null() && make::may_go_without(&pipeline(this).host, may_skip)
}

/// The hashes of `this`'s programs, one a stage. Not for none.
pub(crate) fn hashes<'a>(this: This) -> impl Iterator<Item = &'a str> {
    pipeline(this).shaders.iter().map(|shader| shader.hash.as_str())
}

/// Whether `this` is the pair whose first draw the log tells of ([`crate::pairdrawn`]).
#[inline]
pub(crate) fn is_pair(this: This) -> bool {
    !this.is_null() && pipeline(this).pair
}

/// The pixel program of `this`, if it has one: its hash and the console's container. None for none.
pub(crate) fn pixel_program<'a>(this: This) -> Option<(&'a str, &'a [u8])> {
    if this.is_null() {
        return None;
    }
    let pixel = pipeline(this).shaders.iter().find(|shader| shader.stage == "pixel")?;
    Some((&pixel.hash, pixel.container()))
}

/// A draw was recorded with a depth target of size `extent` (`make::note_draw_extent`).
pub(crate) fn note_draw_extent(extent: u64) {
    make::note_draw_extent(extent);
}

/// Whether title pipeline `this` draws depth-tested geometry into colour targets it writes
/// (`make::draws_geometry`): only such draws count for the render size.
pub(crate) fn draws_geometry(this: This) -> bool {
    !this.is_null() && make::draws_geometry(&pipeline(this).host)
}

/// Whether `this` draws geometry whose nearer pixel wins (`make::nearer_wins`).
pub(crate) fn nearer_wins(this: This) -> bool {
    !this.is_null() && make::nearer_wins(&pipeline(this).host)
}

/// Whether `this` draws geometry whose farther pixel wins (`make::farther_wins`).
pub(crate) fn farther_wins(this: This) -> bool {
    !this.is_null() && make::farther_wins(&pipeline(this).host)
}

/// Whether a draw counts for the render size (`make::votes_for_render_size`).
pub(crate) fn votes_for_render_size(geometry: bool, full_view: bool) -> bool {
    make::votes_for_render_size(geometry, full_view)
}

/// Whether a viewport covers a target of size `extent` (`make::covers_target`).
pub(crate) fn covers_target(x: f32, y: f32, width: f32, height: f32, extent: u64) -> bool {
    make::covers_target(x, y, width, height, extent)
}

/// Whether a depth target of size `extent` is at the render size (`make::at_render_extent`).
pub(crate) fn at_render_extent(extent: u64) -> bool {
    make::at_render_extent(extent)
}

/// The quad mask variant of a title pipeline's host pipeline: its pixel
/// program's variant in place of the program (`Shader::quad_translated`), or a
/// pixel stage that kills by the mask where it has none, and the sample mask
/// all enabled (the quad mask takes the pipeline's place). Queued on first use;
/// `None` while it is being made, or if it cannot be made.
///
/// `base`: the first bind of the title pipeline's own, behind which the variant is asked for ([`apart`]).
pub(crate) fn quad_pipeline<'a>(this: This, base: &first_bind::FirstBind) -> Option<&'a host::HostPipeline> {
    if this.is_null() {
        return None;
    }
    let p = pipeline(this);
    let variant = p.quad.get_or_init(|| make::shared(make::Pending::quad_of(&p.host)));
    if apart::asks_later(variant, base) {
        return None;
    }
    make::ready(variant).filter(|made| !apart::puts_off(made))
}

/// Whether the quad mask variant of a title pipeline was asked for and its making ended without a
/// pipeline: [`quad_pipeline`] gives none for good, not for as long as one is being made.
pub(crate) fn quad_refused(this: This) -> bool {
    !this.is_null() && pipeline(this).quad.get().is_some_and(|p| make::refused(p))
}

/// Host pipelines queued and not made yet.
pub(crate) fn making() -> u64 {
    make::waiting()
}

/// Whether pipelines wait to be made: those the title created, or those made ahead of it (`make::from_the_book`). What the
/// opening film hides at a start with new shaders (`leonida_hle::modules::bink`).
pub fn still_making() -> bool {
    making() != 0
}

/// Host pipelines there are since the start, compiled or from their blob.
pub(crate) fn there() -> u64 {
    use std::sync::atomic::Ordering::Relaxed;
    library::MADE.load(Relaxed) + library::LOADED.load(Relaxed)
}

/// Pipelines the driver really compiled (a making of 20 ms or more) in about
/// the last two seconds: what the F3 pill shows as compiling. [`making`]
/// counts the queue, which also holds pipelines that come from the driver's
/// cache or their blob at once, so a count of it showed hundreds "compiling"
/// on a warm cache.
pub(crate) fn compiling() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static AT_MS: AtomicU64 = AtomicU64::new(0);
    static COUNT_AT: AtomicU64 = AtomicU64::new(0);
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let count = library::COMPILED.load(Relaxed);
    if now.saturating_sub(AT_MS.load(Relaxed)) >= 2000 {
        LAST.store(count.saturating_sub(COUNT_AT.swap(count, Relaxed)), Relaxed);
        AT_MS.store(now, Relaxed);
    }
    // Those since the last window too, so that a compile shows at once.
    LAST.load(Relaxed)
        .max(count.saturating_sub(COUNT_AT.load(Relaxed)))
}

/// Host pipelines: made (compiled by the
/// driver) and loaded from the library since the start; being made now (our
/// translation and the driver's compile), and queued and not made yet.
pub(crate) fn host_counts() -> [u64; 4] {
    use std::sync::atomic::Ordering::Relaxed;
    [library::MADE.load(Relaxed), library::LOADED.load(Relaxed), make::making_now(), make::waiting()]
}

/// Draws and dispatches dropped since the last [`take_drops`], by reason
/// (diagnostics).
#[cfg(feature = "diagnostics")]
static DROPS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Shader hashes as printed in the pipeline diagnostics.
fn parse_skip_hashes(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|hash| !hash.is_empty())
        .filter_map(|hash| {
            if hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                Some(hash.to_ascii_lowercase())
            } else {
                tracing::warn!(
                    hash,
                    "LEONIDA_SKIP_PIPELINES: expects 16-digit shader hashes, this one is ignored"
                );
                None
            }
        })
        .collect()
}

fn skipped_shader(shaders: &[Arc<Shader>]) -> Option<&str> {
    static HASHES: OnceLock<Vec<String>> = OnceLock::new();
    let hashes = HASHES.get_or_init(|| {
        let value = std::env::var("LEONIDA_SKIP_PIPELINES").unwrap_or_default();
        parse_skip_hashes(&value)
    });
    if hashes.is_empty() {
        return None;
    }
    shaders
        .iter()
        .find(|shader| hashes.contains(&shader.hash))
        .map(|shader| shader.hash.as_str())
}

/// Leonida: whether the title pipeline `this` has no host pipeline because `warm-bad.txt`
/// lists it (`make::listed_out`): its draws and dispatches are dropped for that.
pub(crate) fn is_listed_out(this: This) -> bool {
    !this.is_null() && make::listed_out(&pipeline(this).host)
}

/// Leonida (tests): [`listed_title_pipeline_for_test`], whose quad mask variant was refused as well.
#[cfg(test)]
pub(crate) fn refused_variant_for_test(key: &str) -> This {
    let this = listed_title_pipeline_for_test(key);
    assert!(!quad_refused(this), "not asked for yet");
    assert!(pipeline(this).quad.set(make::refused_for_a_list(key)).is_ok());
    assert!(quad_refused(this) && !quad_refused(std::ptr::null()));
    this
}

/// Whether the variant of `this` was asked for (its making fails: its base was refused).
#[cfg(test)]
pub(crate) fn variant_asked_for(this: This) -> bool {
    pipeline(this).quad.get().is_some_and(|v| !make::unasked(v))
}

/// A draw that binds the base for the first time where it gets no variant does not ask for the variant: the frame
/// two behind the one its list was sent in does.
#[cfg(test)]
#[test]
fn a_variant_is_not_asked_for_by_the_draw_that_first_binds_its_base() {
    apart::TEST_ON.set(Some(true));
    let this = listed_title_pipeline_for_test("0123456789abcdef0123456789abcd13");
    let first = first_bind::FirstBind::default();
    assert!(quad_pipeline(this, &first).is_none());
    assert!(!variant_asked_for(this), "asked for ahead of the first bind of its base");
    assert!(!quad_refused(this), "one is still to come");
    first.told().sent(crate::frame::current());
    assert!(quad_pipeline(this, &first).is_none() && !variant_asked_for(this), "in the same frame");

    // Its base bound in no list that is sent, and not drawn again: a beginning frame asks for it, a second later.
    let once = listed_title_pipeline_for_test("0123456789abcdef0123456789abcd16");
    let began = std::time::Instant::now();
    assert!(quad_pipeline(once, &first_bind::FirstBind::default()).is_none());
    apart::frame_begins();
    assert!(!variant_asked_for(once));
    while !variant_asked_for(once) && began.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        apart::frame_begins();
    }
    assert!(variant_asked_for(once) && began.elapsed().as_millis() >= 990, "{:?}", began.elapsed());

    // Off, or on another maker's card: as ever.
    apart::TEST_ON.set(Some(false));
    let off = listed_title_pipeline_for_test("0123456789abcdef0123456789abcd15");
    assert!(quad_pipeline(off, &first_bind::FirstBind::default()).is_none());
    assert!(variant_asked_for(off));
}

/// Leonida (tests): a title pipeline, as the title holds one (never freed), whose host pipeline is refused because
/// `warm-bad.txt` lists its key `key`.
#[cfg(test)]
pub(crate) fn listed_title_pipeline_for_test(key: &str) -> This {
    title_pipeline_for_test(make::refused_for_a_list(key))
}

/// For tests: a title pipeline, never freed, whose host pipeline is `made`.
#[cfg(test)]
pub(crate) fn made_title_pipeline_for_test(key: &str, g: Option<host::GraphicsState>, made: host::HostPipeline) -> This {
    title_pipeline_for_test(make::made_for_a_test(key, g, made))
}

/// For tests: the variant of `this` is made, and is `made`.
#[cfg(test)]
pub(crate) fn variant_made_for_a_test(this: This, key: &str, made: host::HostPipeline) {
    assert!(pipeline(this).quad.set(make::made_for_a_test(key, None, made)).is_ok());
}

#[cfg(test)]
pub(crate) use make::{TEST_IN_PLAY, state_for_a_test};

/// For tests: a program no translation is asked of.
#[cfg(test)]
pub(crate) fn shader_for_test(stage: &'static str, hash: &str) -> Arc<Shader> {
    Arc::new(Shader {
        stage,
        hash: hash.to_owned(),
        container: Default::default(),
        translated: OnceLock::new(),
        quad: OnceLock::new(),
        unpacked: OnceLock::new(),
        quad_unpacked: OnceLock::new(),
    })
}

/// For tests: [`shader_for_test`], a mesh or a pixel program, already translated: it reads and stores nothing.
#[cfg(test)]
pub(crate) fn translated_shader_for_test(stage: &'static str, hash: &str) -> Arc<Shader> {
    let shader = shader_for_test(stage, hash);
    let kind = if stage == "mesh" { leonida_shader::HwStage::Ms } else { leonida_shader::HwStage::Ps };
    assert!(shader.translated.set(Some(host::empty_translation(kind))).is_ok());
    shader
}

#[cfg(test)]
fn title_pipeline_for_test(host: Arc<make::Pending>) -> This {
    let pipeline = Box::leak(Box::new(Pipeline {
        object: Object::new(&FUNCTIONS),
        packet: [0; 8],
        host,
        quad: OnceLock::new(),
        builder: false,
        pair: false,
        shaders: Vec::new(),
        bound: std::sync::atomic::AtomicBool::new(false),
    }));
    std::ptr::from_ref(pipeline).cast()
}

/// Leonida (tests): [`listed_title_pipeline_for_test`] with `container` for its pixel program, by the name `hash`, whose
/// depth test the nearer pixel passes, or every one.
#[cfg(test)]
pub(crate) fn title_pipeline_of_a_pixel_program_for_test(key: &str, hash: &str, container: Vec<u8>, nearer_wins: bool) -> This {
    let pixel = Arc::new(Shader {
        stage: "pixel",
        hash: hash.to_owned(),
        container,
        translated: OnceLock::new(),
        quad: OnceLock::new(),
        unpacked: OnceLock::new(),
        quad_unpacked: OnceLock::new(),
    });
    depth_tested_title_pipeline_for_test(key, vec![pixel], nearer_wins)
}

/// Leonida (tests): the depth format on the host of a pipeline the title creates with its format `title`, as the game
/// reads that creation.
#[cfg(test)]
pub(crate) fn depth_format_for_test(title: u32) -> u32 {
    /// A subobject of a stream: its type, then its data.
    #[repr(C)]
    struct Sub(u32, u32);
    let depth = Sub(16, title);
    let mut g = host::GraphicsState::default();
    // SAFETY: a whole subobject of this type.
    assert!(unsafe { g.read(16, (&raw const depth).cast()) });
    g.depth_format.0 as u32
}

/// [`title_pipeline_of_a_pixel_program_for_test`] with no pixel program.
#[cfg(test)]
pub(crate) fn title_pipeline_without_a_pixel_program_for_test(key: &str, nearer_wins: bool) -> This {
    depth_tested_title_pipeline_for_test(key, Vec::new(), nearer_wins)
}

/// [`title_pipeline_without_a_pixel_program_for_test`] whose depth test the farther pixel passes.
#[cfg(test)]
pub(crate) fn title_pipeline_that_keeps_the_farther_for_test(key: &str) -> This {
    refused_title_pipeline_for_test(make::refused_keeping_the_farther(key), Vec::new())
}

#[cfg(test)]
fn depth_tested_title_pipeline_for_test(key: &str, shaders: Vec<Arc<Shader>>, nearer_wins: bool) -> This {
    refused_title_pipeline_for_test(make::refused_with_a_depth_test(key, nearer_wins), shaders)
}

#[cfg(test)]
fn refused_title_pipeline_for_test(host: Arc<make::Pending>, shaders: Vec<Arc<Shader>>) -> This {
    let pipeline = Box::leak(Box::new(Pipeline {
        object: Object::new(&FUNCTIONS),
        packet: [0; 8],
        host,
        quad: OnceLock::new(),
        builder: false,
        pair: false,
        shaders,
        bound: std::sync::atomic::AtomicBool::new(false),
    }));
    std::ptr::from_ref(pipeline).cast()
}

pub(crate) fn is_skipped(this: This) -> bool {
    !this.is_null() && skipped_shader(&pipeline(this).shaders).is_some()
}

/// Whether a program of `shaders` may store into a buffer, and so write the numbers of an indirect call: so taken for one
/// that is not translated (yet).
fn writes_buffers(shaders: &[Arc<Shader>]) -> bool {
    shaders.iter().any(|s| s.translated.get().and_then(Option::as_ref).is_none_or(|t| t.stores || t.stores_by_address))
}

/// A dispatch of `this` is left out, its program not there or not bound: what it writes stays old memory
/// (`crate::unwritten`). One of no pipeline writes nothing.
#[cold]
pub(crate) fn note_unwritten(this: This) {
    if this.is_null() {
        return;
    }
    let shaders = &pipeline(this).shaders;
    if writes_buffers(shaders) {
        crate::unwritten::left_out(shaders.first().map_or("?", |shader| shader.hash.as_str()));
    }
}

/// Counts a draw or dispatch of `this` intentionally skipped or dropped
/// for want of a host pipeline (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn note_drop(this: This) {
    let why = if this.is_null() {
        Some("no pipeline set".to_owned())
    } else {
        let p = pipeline(this);
        skipped_shader(&p.shaders)
            .map(|hash| format!("skipped shader {hash}"))
            .or_else(|| {
                let why = make::missing(&p.host);
                if why.as_deref() == Some("being made") {
                    make::note_dropped(&p.host);
                }
                why
            })
    };
    if let Some(why) = why {
        note_why_of(this, why);
    }
}

/// Counts a draw or dispatch dropped for `why` (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn note_why(why: String) {
    note_why_of(std::ptr::null_mut(), why);
}

/// [`note_why`] for a draw or dispatch of `this`: its listing line names
/// the pipeline's programs (and whether they are the structure builder's).
#[cfg(feature = "diagnostics")]
pub(crate) fn note_why_of(this: This, why: String) {
    crate::capture::op(0, || {
        let mut line = format!("DROPPED {why}");
        if !this.is_null() {
            let p = pipeline(this);
            for shader in &p.shaders {
                line.push_str(" | ");
                line.push_str(&shader.hash);
                if p.builder {
                    line.push_str(" (the structure builder's)");
                }
            }
        }
        line
    });
    let mut drops = DROPS.lock().unwrap_or_else(|e| e.into_inner());
    *drops.get_or_insert_with(HashMap::new).entry(why).or_default() += 1;
}

/// The drops counted since the last call, most first (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn take_drops() -> Vec<(String, u64)> {
    let drops = DROPS.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut drops: Vec<(String, u64)> = drops.into_iter().flatten().collect();
    // Frame reports only show the first 40 reasons. Keep ties ordered so
    // a HashMap iteration order change cannot change which reasons appear.
    drops.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    drops
}

/// The stage's container, if it has one.
fn copy(stage: &'static str, code: &Bytecode) -> Option<Arc<Shader>> {
    if code.code.is_null() || code.size == 0 {
        return None;
    }
    // SAFETY: the title passes `size` bytes of shader code.
    Some(shader(stage, unsafe {
        std::slice::from_raw_parts(code.code, code.size)
    }))
}

fn hand_out(
    shaders: Vec<Arc<Shader>>,
    graphics: Option<Arc<host::GraphicsState>>,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    tracing::trace!(?shaders, "pipeline: created");
    let host = make::Pending::new(shaders.clone(), graphics);
    let builder = of_builder(&shaders);
    // The structure builder's are never made; every other is queued for
    // the workers now, and put in the book for the next start.
    let host = if builder || shaders.is_empty() {
        Arc::new(host)
    } else {
        // Leonida: Mandy's `hand_out` puts every creation in the book (`known::note`).
        known::note(host.key(), &shaders, host.graphics.as_deref());
        make::created(host)
    };
    let quad = OnceLock::new();
    let pair = crate::pairdrawn::is_pair(shaders.iter().map(|s| (s.stage, s.hash.as_str())));
    let pipeline = Box::new(Pipeline {
        object: Object::new(&FUNCTIONS),
        packet: [0; 8],
        host,
        quad,
        builder,
        pair,
        shaders,
        bound: std::sync::atomic::AtomicBool::new(false),
    });
    object::hand_out(PIPELINE, pipeline, iid, &PIPELINE_IIDS, out)
}

/// Device method.
pub(crate) extern "system" fn create_graphics(
    _: This,
    desc: *const GraphicsHead,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let stages = GRAPHICS_STAGES.iter().zip(&desc.stages);
    let shaders = stages.filter_map(|(s, c)| copy(s, c)).collect();
    hand_out(shaders, None, iid, out)
}

/// Device method.
pub(crate) extern "system" fn create_compute(
    _: This,
    desc: *const ComputeHead,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    hand_out(copy("compute", &desc.stage).into_iter().collect(), None, iid, out)
}

/// Device method 0x1f0: the plain compute description plus console
/// extensions `(desc, extension count, extensions, iid, out)`.
/// shortcut: the extensions (console shader settings) are ignored, as is
/// the rest of the description.
pub(crate) extern "system" fn create_compute_x(
    this: This,
    desc: *const ComputeHead,
    _extensions: u32,
    _extended: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    create_compute(this, desc, iid, out)
}

/// A pipeline described as a stream: its size and the subobjects, each a
/// type then its data, padded to 8 bytes before the next subobject.
#[repr(C)]
pub(crate) struct StreamDesc {
    size: usize,
    stream: *const u8,
}

/// A subobject type's size (type included), and the stage it is if it is a
/// shader. The console numbers amplification and mesh shaders 23 and 24
/// (PC: 24 and 25); its own types from 25 on are not sized yet.
fn subobject(kind: u32) -> Option<(usize, Option<&'static str>)> {
    let stage = |name| Some((24, Some(name)));
    match kind {
        1 => stage("vertex"),
        2 => stage("pixel"),
        3 => stage("domain"),
        4 => stage("hull"),
        5 => stage("geometry"),
        6 => stage("compute"),
        23 => stage("amplification"),
        24 => stage("mesh"),
        0 => Some((16, None)),
        12 | 19 => Some((24, None)),
        7 | 15 => Some((40, None)),
        8 => Some((336, None)),
        10 => Some((48, None)),
        11 => Some((56, None)),
        17 => Some((16, None)),
        21 => Some((64, None)),
        22 => Some((32, None)),
        9 | 13 | 14 | 16 | 18 | 20 => Some((8, None)),
        _ => None,
    }
}

/// Bytes of a subobject the reader uses, excluding its trailing alignment.
/// Blend and sample-description subobjects are padded to 8 bytes for the next
/// subobject, but the final subobject need not include that padding.
fn subobject_data_size(kind: u32, padded_size: usize) -> usize {
    let data_size = match kind {
        8 => std::mem::size_of::<windows::Win32::Graphics::Direct3D12::D3D12_BLEND_DESC>(),
        17 => std::mem::size_of::<windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC>(),
        _ => return padded_size,
    };
    4 + data_size
}

/// The exclusive end of a subobject. A missing alignment tail is allowed
/// only when the subobject's data ends exactly at the end of the stream.
fn subobject_end(at: usize, padded_size: usize, data_size: usize, total: usize) -> Option<usize> {
    let data_end = at.checked_add(data_size)?;
    let padded_end = at.checked_add(padded_size)?;
    if padded_end <= total {
        Some(padded_end)
    } else {
        (data_end == total).then_some(data_end)
    }
}
/// Device method: a pipeline from a stream; the shaders are kept, and the
/// graphics state for the host pipeline.
pub(crate) extern "system" fn create_stream(
    _: This,
    desc: *const StreamDesc,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    if desc.stream.is_null() {
        return E_INVALIDARG;
    }
    let mut shaders = Vec::new();
    let mut graphics = host::GraphicsState::default();
    let mut at = 0;
    while desc
        .size
        .checked_sub(at)
        .is_some_and(|remaining| remaining >= 8)
    {
        // SAFETY: inside the stream the title passes.
        let kind = unsafe { desc.stream.add(at).cast::<u32>().read_unaligned() };
        let Some((size, stage)) = subobject(kind) else {
            tracing::warn!(
                kind,
                at,
                "pipeline subobject: of unknown size, the rest of the description is ignored"
            );
            break;
        };
        let data_size = subobject_data_size(kind, size);
        let Some(end) = subobject_end(at, size, data_size, desc.size) else {
            tracing::warn!(
                kind,
                at,
                size,
                data_size,
                total = desc.size,
                "pipeline subobject: truncated, the description is rejected"
            );
            return E_INVALIDARG;
        };
        if let Some(stage) = stage {
            // SAFETY: `subobject_end` checked that the 24-byte shader
            // subobject fits in `desc.stream`, with its `Bytecode` at +8.
            let code = unsafe { desc.stream.add(at + 8).cast::<Bytecode>().read_unaligned() };
            shaders.extend(copy(stage, &code));
        }
        // SAFETY: the subobject's data bytes, `data_size`, were checked above.
        unsafe {
            graphics.read(kind, desc.stream.add(at));
        }
        at = end;
    }
    hand_out(shaders, Some(Arc::new(graphics)), iid, out)
}

extern "system" fn query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    let found = object::is(iid, &PIPELINE_IIDS).then_some(this);
    object::answer(PIPELINE, iid, found, out)
}
extern "system" fn release(this: This) -> u32 {
    object::release_boxed_later::<Pipeline>(this, PIPELINE, |_| Some(Default::default()))
}

/// IUnknown 3, object 4, device child 1, pipeline 3.
static FUNCTIONS: Table<24> = {
    let mut f = object::d3d12_object(object::missing_table::<PIPELINE, 24>());
    f[0] = query as *const ();
    f[2] = release as *const ();
    f[7] = object::parent_device as *const (); // 0x38
    Table(f)
};

/// How many workers prepare pipelines while the PC's memory changes, and the look at it they share.
mod admission;
mod blobs;
mod code;
mod compiler_guard;
mod entry;
pub mod fallback;
pub(crate) use blobs::BlobScope;
pub(crate) mod apart;
pub(crate) mod first_bind;
mod guard;
pub(crate) mod headroom;
pub(crate) mod host;
/// Leonida (this base): Mandy's book. Not reached here: `each_container`, `read_container` and `stage_name`
/// (Mandy's `deserialized_graphics`, not ported), `recipes` and `recipe_batches` (her in-game prefetch and
/// precompile, not ported; her tests use them).
#[allow(dead_code)]
pub mod known;
/// Leonida (this base): Mandy's blob glue. Not reached here: `allows_static_samplers`, `Kept::load`, `Kept::store`,
/// `cached`, `graphics_with` and `compute_with` (Mandy's `places.rs` and her own pipeline descriptions, not
/// ported), `slow`, `early_keys` and `save_now` (her prefetch and menu), `lists_changed` (the tags' run, point 6).
#[allow(dead_code)]
mod library;
mod make;
/// Leonida (this base): beta's `known.rs` (the title's programs known not to translate), renamed: Mandy's
/// `known.rs` (the book) takes its name.
mod no_dxil;
/// Leonida (this base): what the first start and the precompile ask of this base beside Mandy's book.
pub mod precompile;
// amd-only: begin
mod plain_raster;
// amd-only: end
mod refused;
pub(crate) mod samplers;
/// Leonida (this base): Mandy's tags. Not reached here: the run's notes (`note_drawn`, `note_compiled`,
/// `note_presented`, `Run`'s), which the tags' point 6 hooks in.
#[allow(dead_code)]
pub mod tags;
pub mod unanswered;
mod vignette;
mod vkd3d;
mod worked;

/// The pipeline makings' part of the report when the host device is
/// removed (`library::removal_note`).
pub(crate) fn removal_note() -> String {
    library::removal_note()
}

/// `dump` prints every thread's stack (`leonida_loader::dump_stacks`); the
/// stall observer calls it once a run, at its second report of a stall
/// (`crate::stall`).
pub fn stacks_at_stall(dump: fn()) {
    crate::stall::stacks_with(dump);
}

/// Has the stall observer ask `take` for something to log at each of its looks, ten times a second
/// (`crate::stall`): for code that runs where it may not log.
pub fn notices_from(take: fn() -> Option<String>) {
    crate::stall::notices_from(take);
}

pub use make::configure_graphics_pipeline_residency;
pub(crate) use make::{page_files_may_grow, parse_hashes};

/// Keeps compiled host pipelines (as blobs), and the list of title pipelines
/// to start early, in `dir` (a folder of the cache) across runs. The old
/// pipeline library's file there is removed the first time.
pub fn use_pipeline_cache(dir: std::path::PathBuf) {
    library::use_pipeline_cache(dir);
}

/// The title's watchdog heartbeat is at `at` (`leonida_loader::watchdog_heartbeat`):
/// while the title's threads wait for pipelines it is fed ([`make`]).
pub fn feed_watchdog_at(at: usize) {
    make::feed_watchdog_at(at);
}

/// The title's render phases are built (`make::render_phases_built`):
/// nothing waits here, the title's pipelines were made before it by the
/// first start.
pub fn render_phases_built() {
    make::render_phases_built();
}

/// The title begins a tick of the game in play (the detour of `frame_game_state_ingame_tick_q`): the
/// pipelines know it is in play (`make::ingame_tick`).
pub fn ingame_tick() {
    make::ingame_tick();
}

/// Whether the title is in play: neither its main menu nor a loading screen (`make::in_play`).
pub fn in_play() -> bool {
    make::in_play()
}

/// Sets what places the calling pipeline worker on a hybrid processor's efficiency cores in play (`true`) or
/// back on all of the process's processors (`false`), and what puts another worker (a thread handle with the
/// rights to set its affinity) back on all of them when a title thread waits for its pipeline
/// (`make::on_worker_cores`): the thread placement's.
pub fn on_worker_cores(place: fn(bool), unpin: fn(usize)) {
    make::on_worker_cores(place, unpin);
}

/// The detour that calls [`render_phases_built`] is placed
/// (`make::render_phases_hooked`).
pub fn render_phases_hooked() {
    make::render_phases_hooked();
}

/// Before the host device is made (`vkd3d::prepare_host`).
pub(crate) fn prepare_host() {
    vkd3d::prepare_host();
}

/// Saves the pipeline cache now (at the end of a run): waits for the blob
/// writer and writes the lists if anything changed.
pub fn save_pipeline_cache() {
    library::save(true);
}

/// The diagnostics report's line of the pipeline blobs.
///
/// Leonida (this base): Mandy's blobs have no report of their own; their summary (`blobs::summary`, the line a
/// save says) in its place.
#[cfg(feature = "diagnostics")]
pub(crate) fn blobs_report() {
    tracing::debug!("pipeline blobs since the start: {}", blobs::summary());
}

/// Pixel programs translated (or taken from the cache) whose killed lanes go on with their
/// quad, and their kills (`leonida_shader::emit::live_quad_kills`).
#[cfg(feature = "diagnostics")]
static LIVE_QUADS: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// Compute programs translated (or taken from the cache), not replaced, whose console waves run
/// as two host waves that meet around their LDS accesses, with their meetings made and left out
/// (`leonida_shader::emit::HostShader::lds_meetings`).
#[cfg(feature = "diagnostics")]
static LDS_MEETINGS: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// The diagnostics report's line of [`LDS_MEETINGS`].
#[cfg(feature = "diagnostics")]
pub(crate) fn lds_meetings_report() {
    use std::sync::atomic::Ordering::Relaxed;
    tracing::debug!(
        "compute programs whose console waves are two host waves meeting around their LDS accesses: {} \
         translated since the start, {} meetings made in them and {} left out where no LDS write lies since \
         they met (each named in a line \"console waves in two host waves\")",
        LDS_MEETINGS[0].load(Relaxed),
        LDS_MEETINGS[1].load(Relaxed),
        LDS_MEETINGS[2].load(Relaxed)
    );
}

/// Programs translated (or taken from the cache) that read other lanes as the console's lanes, and
/// those instructions, by kind (`leonida_shader::emit::lane_reads`): pixel reads within a quad,
/// compute samples with implicit derivatives, `ds_bpermute_b32` in a compute wave of 64.
#[cfg(feature = "diagnostics")]
static LANE_READS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// The diagnostics report's line of [`LANE_READS`].
#[cfg(feature = "diagnostics")]
pub(crate) fn lane_reads_report() {
    use std::sync::atomic::Ordering::Relaxed;
    let n = |k: usize| LANE_READS[k].load(Relaxed);
    tracing::debug!(
        "cross-lane reads as the console's, translated since the start: pixel programs reading within their \
         quads through quad operations (helper lanes included) {} ({} reads); compute programs sampling by \
         gradients from their quads {} ({} samples); compute programs permuting within each half of a wave of \
         64 {} ({} permutes)",
        n(0),
        n(1),
        n(2),
        n(3),
        n(4),
        n(5)
    );
}

/// The diagnostics report's line of [`LIVE_QUADS`].
#[cfg(feature = "diagnostics")]
pub(crate) fn live_quads_report() {
    use std::sync::atomic::Ordering::Relaxed;
    tracing::debug!(
        "pixel programs whose killed lanes go on with their quad (structure::live_quad_sources): {} \
         translated since the start, {} kills in them (each named in a line \"killed lanes go on \
         with their quad\")",
        LIVE_QUADS[0].load(Relaxed),
        LIVE_QUADS[1].load(Relaxed)
    );
}

#[cfg(test)]
mod stream_tests {
    use super::{PIPELINE_IIDS, StreamDesc, create_stream, release, subobject_data_size, subobject_end};

    #[test]
    fn create_stream_reads_unaligned_shader_bytecode_without_ub() {
        // Place a 24-byte vertex shader subobject (kind = 1, empty Bytecode at +8)
        // at unaligned offsets (+1 and +4) inside an aligned backing buffer.
        #[repr(align(8))]
        struct Backing([u8; 32]);

        for offset in [1usize, 4usize] {
            let mut backing = Backing([0u8; 32]);
            let subobject = &mut backing.0[offset..offset + 24];
            subobject[0..4].copy_from_slice(&1u32.to_le_bytes()); // vertex shader

            let desc = StreamDesc { size: 24, stream: subobject.as_ptr() };
            let mut out = std::ptr::null();
            let hr = create_stream(std::ptr::null(), &desc, &PIPELINE_IIDS[0], &mut out);
            assert_eq!(hr, 0, "offset {offset}: expected S_OK");
            assert!(!out.is_null());
            assert_eq!(release(out), 0);
        }
    }

    #[test]
    fn stream_subobject_bounds_allow_only_missing_final_padding() {
        // Blend (336 padded, 332 read) and sample description (16 padded,
        // 12 read) may omit their final 4-byte alignment tail.
        assert_eq!(subobject_data_size(8, 336), 332);
        assert_eq!(subobject_data_size(17, 16), 12);
        assert_eq!(subobject_end(0, 336, 332, 336), Some(336));
        assert_eq!(subobject_end(0, 336, 332, 332), Some(332));
        assert_eq!(subobject_end(0, 16, 12, 12), Some(12));

        // Rasterizer's 48 bytes are its 4-byte type plus 44-byte data, not
        // trailing padding; other subobjects have no optional tail either.
        assert_eq!(subobject_data_size(10, 48), 48);
        assert_eq!(subobject_data_size(9, 8), 8);
        assert_eq!(subobject_end(0, 48, 48, 48), Some(48));
        assert_eq!(subobject_end(0, 8, 8, 8), Some(8));
        assert_eq!(subobject_end(8, 8, 8, 16), Some(16));

        // Partial padding is not enough to start another subobject.
        assert_eq!(subobject_end(0, 336, 332, 333), None);
        assert_eq!(subobject_end(0, 336, 332, 335), None);
        assert_eq!(subobject_end(0, 336, 332, 331), None);
        assert_eq!(subobject_end(0, 16, 12, 13), None);
        assert_eq!(subobject_end(0, 16, 12, 15), None);

        // Checked arithmetic still rejects wrapped offsets and ends.
        assert_eq!(subobject_end(usize::MAX, 8, 4, usize::MAX), None);
        assert_eq!(subobject_end(usize::MAX - 3, 8, 4, usize::MAX), None);
    }
}

/// Console containers whose programs carry 16-bit pairs (`leonida-shader`'s test fixture), for this
/// crate's tests (here and `shader_cache`).
#[cfg(test)]
#[path = "../../leonida-shader/tests/half_pairs/containers.rs"]
pub(crate) mod half_pairs_containers;

/// A program's translations by form (`Shader::translation`), on console programs that carry 16-bit
/// pairs packed (`half_pairs_containers`), with the switch on and no host made (`NO_PROBE`).
#[cfg(test)]
mod form_tests {
    use std::sync::OnceLock;

    use leonida_shader::emit::hpairs::{Level, with_level};
    use leonida_shader::{Container, FourCC, RootType};

    use super::{Form, NO_PROBE, Shader, half_pairs_containers as containers};

    /// A shader of `container` that no pipeline shares and no replacement names.
    fn shader(stage: &'static str, container: Vec<u8>) -> Shader {
        Shader {
            stage,
            hash: "no replacement".to_owned(),
            container,
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            unpacked: OnceLock::new(),
            quad_unpacked: OnceLock::new(),
        }
    }

    /// Whether a translation's input signature declares a 32-bit unsigned element at row 3, as
    /// the 16-bit pairs of rows 3 and 4 packed (unpacked they are two 32-bit floats a row).
    fn inputs_packed(dxil: &[u8]) -> bool {
        let c = Container::parse(dxil).expect("a container");
        let Some(part) = c.part(FourCC::ISG1) else { return false };
        let word = |at: usize| u32::from_le_bytes(part.data[at..at + 4].try_into().unwrap());
        (0..word(0) as usize).any(|i| {
            let at = word(4) as usize + 32 * i;
            word(at + 12) == 0 && word(at + 16) == 1 && word(at + 20) == 3
        })
    }

    /// Each form of a program is translated as it says and kept apart: with the switch on, a
    /// vertex program that packs translates packed and, unpacked, packs nothing; a pixel program's
    /// quad mask variants read the quad mask and its plain forms do not, and its unpacked forms
    /// declare its 16-bit inputs unpacked; each form asked again gives the translation it gave,
    /// asked in any order.
    #[test]
    fn each_form_of_a_program_is_its_own_translation() {
        NO_PROBE.set(true);
        with_level(Level::On, || {
            let vs = shader("vertex", containers::packing_vertex_container());
            let packed = vs.translation(Form::Plain).expect("vertex, plain");
            let unpacked = vs.translation(Form::Unpacked).expect("vertex, unpacked");
            assert!(packed.host.packed_outputs, "vertex, plain");
            assert!(!unpacked.host.packed_outputs, "vertex, unpacked");
            assert!(std::ptr::eq(vs.translation(Form::Plain).unwrap(), packed), "vertex, plain again");
            assert!(std::ptr::eq(vs.translation(Form::Unpacked).unwrap(), unpacked), "vertex, unpacked again");
            let ps = shader("pixel", containers::packing_pixel_container());
            let quad_mask = |t: &super::Translated| {
                t.host.user_data.iter().any(|u| u.root == RootType::Other(leonida_shader::emit::USER_QUAD_MASK))
            };
            // (the quad mask variant asked before the unpacked one, which then must not be it)
            for form in [Form::Plain, Form::QuadMasked, Form::QuadMaskedUnpacked, Form::Unpacked] {
                let t = ps.translation(form).unwrap_or_else(|| panic!("pixel, {form:?}"));
                let (quad, unpacked) = match form {
                    Form::Plain => (false, false),
                    Form::QuadMasked => (true, false),
                    Form::Unpacked => (false, true),
                    Form::QuadMaskedUnpacked => (true, true),
                };
                assert_eq!(quad_mask(t), quad, "pixel, {form:?}: the quad mask");
                assert_eq!(inputs_packed(&ps.code(form).unwrap()), !unpacked, "pixel, {form:?}: the inputs packed");
                assert!(std::ptr::eq(ps.translation(form).unwrap(), t), "pixel, {form:?} again");
            }
        });
        NO_PROBE.set(false);
    }
}
