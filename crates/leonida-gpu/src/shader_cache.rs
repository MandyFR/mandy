//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content, by the translator
//! that translated it (the BLAKE3 of its sources and settings, [`build`]),
//! and by the rules by hash that apply to the container's program
//! (`leonida_shader::emit::rules_for`), so a changed translator never serves
//! an old translation, one that did not change keeps its translations
//! through a rebuild, and a rule by hash edited, added or removed translates
//! again only the programs it applies to. Entries go through
//! `leonida-pipeline`'s content-addressed cache, which writes them
//! atomically; an entry that does not read back is translated again.
//!
//! The entry is our own encoding of [`HostShader`]: a field added to it
//! must be added to `encode` and `decode` too (entries of older builds
//! are ignored anyway).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use leonida_pipeline::{Cache, Converter, Made};
use leonida_shader::emit::{HostShader, StaticSampler, UserData};
use leonida_shader::resource::RootIndexedView;
use leonida_shader::{HwStage, RootType};

use crate::pipeline::Form;

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static CACHE: OnceLock<Option<Cache>> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

pub use crate::cache_generations::set_source_time;

/// Keeps translated shaders in `dir` from now on: in a folder of this translator's there
/// (`crate::cache_generations`), opened at the first translation, when the translator's settings
/// are known ([`build`]: they follow the host).
pub fn use_shader_cache(dir: PathBuf) {
    let _ = ROOT.set(dir);
}

/// The cache of this translator ([`use_shader_cache`]); `None` without one.
fn cache() -> Option<&'static Cache> {
    let root = ROOT.get()?;
    // Before the cache's own lock: the translator's identity makes the host.
    let build = build();
    CACHE.get_or_init(|| crate::cache_generations::open(root, build)).as_ref()
}

/// Opens the cache now and waits until the older translators' translations are removed
/// (`crate::cache_generations`): for a drive short of room, before it is looked at.
pub(crate) fn tidied() {
    if cache().is_some() {
        crate::cache_generations::tidied();
    }
}

/// How many translations this translator has in the cache.
pub(crate) fn kept() -> usize {
    ROOT.get().map_or(0, |root| entries(&root.join(crate::cache_generations::folder_name(build()))))
}

/// The files in the folders of `dir`.
fn entries(dir: &std::path::Path) -> usize {
    let list = |dir: &std::path::Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    list(dir).filter(|e| e.path().is_dir()).map(|e| list(&e.path()).count()).sum()
}

/// Shaders found in the cache and translated since the start.
pub(crate) fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// What identifies this translator: the BLAKE3 of its sources
/// (`leonida_shader::sources`: the rules by hash are not among them, each
/// program's key takes its own, [`cached`]), of this file (the entries' encoding), of
/// and of the translation settings it runs with (the loop limit, the view heap's null slot and the
/// end of the title's slots there, the clean-up passes, and every
/// `LEONIDA_` switch a translation reads, `leonida_shader::SWITCHES`).
fn build() -> &'static [u8; 32] {
    static BUILD: OnceLock<[u8; 32]> = OnceLock::new();
    BUILD.get_or_init(|| {
        let limit = leonida_shader::emit::loop_limit();
        if limit != leonida_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::info!(
                limit,
                "LEONIDA_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        if leonida_shader::emit::point_round::on() {
            tracing::info!(
                "LEONIDA_POINT_ROUNDING: point samples through an immediate sampler that rounds move up by 1/512 texel \
                 in every program (only the programs with such samples are translated again)"
            );
        }
        if leonida_shader::emit::sites::degenerate_normal() {
            tracing::info!(
                "LEONIDA_RT_DEGENERATE_NORMAL: on: a hit triangle whose copied corners make no normal takes the stand-in corners \
                 (only the programs whose ray queries give the corners are translated again)"
            );
        }
        if leonida_shader::emit::sites::stand_in_corners() {
            tracing::info!(
                "LEONIDA_RT_STAND_IN_CORNERS: on: every hit triangle takes the stand-in corners, none from the copy of the positions \
                 (a diagnostic; only the programs whose ray queries give the corners are translated again)"
            );
        }
        let diagnostics = leonida_shader::emit::sites::rt_diagnostics();
        if diagnostics != 0 {
            let programs = leonida_shader::emit::sites::rt_diagnostic_programs();
            if diagnostics & leonida_shader::emit::sites::RT_STORE_SCRUB != 0 {
                tracing::info!(
                    programs,
                    "LEONIDA_RT_STORE_SCRUB: on: typed buffer and image stores write +0 for a float that is not finite \
                     and at most 65504 (a diagnostic; only the programs whose ray queries give the corners are translated again)"
                );
            }
            if diagnostics & leonida_shader::emit::sites::RT_ALPHA_LOD0 != 0 {
                tracing::info!(
                    programs,
                    "LEONIDA_RT_ALPHA_LOD0: on: image_sample_l inside a ray query's candidate body reads level 0 \
                     (a diagnostic; only the programs whose ray queries give the corners are translated again)"
                );
            }
            if diagnostics & leonida_shader::emit::sites::RT_GLOBAL_LOAD_CHECK != 0 {
                tracing::info!(
                    programs,
                    "LEONIDA_RT_GLOBAL_LOAD_CHECK: on: global loads from title memory give 0 at a null or unaligned address \
                     or on a page without a copy (a diagnostic; only the programs whose ray queries give the corners are translated again)"
                );
            }
        }
        let mut hash = blake3::Hasher::new();
        for source in leonida_shader::sources().iter().copied().chain([include_str!("shader_cache.rs")]) {
            hash.update(&(source.len() as u64).to_le_bytes());
            hash.update(source.as_bytes());
        }
        hash.update(&limit.to_le_bytes());
        // So are the view heap's null slot (it differs by host GPU) and the
        // null slot that ends the title's slots there (it follows from the
        // host's own regions, `descriptor/host.rs`): a translation cached
        // with another clamp must not be served.
        crate::descriptor::host::probe_view_limit();
        note_rx_9000();
        hash.update(&leonida_shader::emit::view_heap_limit().to_le_bytes());
        hash.update(&leonida_shader::emit::view_title_limit().to_le_bytes());
        // And whether the host runs waves of 32 (wave64 programs are made
        // for them then): known once the host is made, as it is now.
        hash.update(&[u8::from(leonida_shader::emit::host_uses_wave32())]);
        hash.update(&leonida_shader::emit::host_float_bits().to_le_bytes());
        // And whether the host is NVIDIA's, whose graphics stages read user
        // data at rows the driver cannot know (`leonida_shader::emit::USER_ZERO`).
        hash.update(&[u8::from(leonida_shader::emit::host_nvidia())]);
        // And whether it has 16-bit operations of its own (`leonida_shader::emit::passes::native_f16`).
        hash.update(&[u8::from(leonida_shader::emit::host_native_16bit())]);
        // So are the switches a translation reads: without them here a
        // run with a translator switch set is served the translations an
        // earlier run of the same executable cached with the switch unset.
        // (`LEONIDA_HALF_PAIRS` by the level it gives on this host: its default follows the host's card
        // and whether it runs under Wine, known once the host is made; `LEONIDA_FAST_MATH` and
        // `LEONIDA_FLM3` by the mode they give on it, below)
        hash.update(&switches(|name| std::env::var_os(name), leonida_shader::emit::hpairs::default_on()));
        // And what the translations suppose of the console's floats: its default follows the card.
        let mode = leonida_shader::emit::fast_math();
        tracing::info!(
            ?mode,
            card = leonida_shader::emit::fast_math_card(),
            "fast maths of the translated shaders (LEONIDA_FAST_MATH)"
        );
        hash.update(&fast_math_key(mode));
        // And whether a table list's words hold the shifts of raw views.
        hash.update(&[u8::from(leonida_shader::emit::packed_shifts())]);
        // And whether compute programs have them, and their constants, in their root.
        hash.update(&[u8::from(leonida_shader::emit::root_tables())]);
        // And which clean-up passes ran over the translated code.
        hash.update(&leonida_shader::emit::shader_opt().to_le_bytes());
        *hash.finalize().as_bytes()
    })
}

/// The translator's switches (`leonida_shader::SWITCHES`) as [`build`] takes them, each read by
/// `var`, on a host where the 16-bit pairs are on by default or not (`half_pairs_on`): `NAME=` and
/// what the key takes of its value (`leonida_shader::switch_key`), then a 0.
fn switches(var: impl Fn(&str) -> Option<std::ffi::OsString>, half_pairs_on: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for name in leonida_shader::SWITCHES {
        out.extend(name.as_bytes());
        out.push(b'=');
        if let Some(value) = leonida_shader::switch_key(name, var(name).as_deref(), half_pairs_on) {
            out.extend(value);
        }
        out.push(0);
    }
    out
}

/// What the key takes of the translations' float mode.
fn fast_math_key(mode: leonida_shader::emit::FastMath) -> Vec<u8> {
    format!("fast math {mode:?}").into_bytes()
}

/// Tells the translation, once and with the host made, whether the card is a Radeon RX 9000, which
/// takes fast maths (`leonida_shader::emit::fast_math_card`). Before the first translation and
/// before the cache's key ([`build`]).
fn note_rx_9000() {
    static NOTED: std::sync::Once = std::sync::Once::new();
    NOTED.call_once(|| {
        let host = crate::host::host().filter(|h| h.is_amd());
        let rx_9000 = host.and_then(|h| h.device_id()).is_some_and(leonida_shader::emit::rx_9000_device);
        leonida_shader::emit::set_host_rx_9000(rx_9000);
    });
}

/// What tells one set of translations from another ([`build`]).
///
/// Leonida: Mandy's (`shader_cache.rs`, as it was before the fork), on this base's [`build`].
pub(crate) fn translation() -> [u8; 32] {
    *build()
}

/// Puts the translation of `container` into the cache before any title asks
/// for it (`leonida shaders`): whether it was there already, or why it does
/// not translate. The host is opened first, as a run does: what the card
/// can do decides the form of some programs.
///
/// Leonida: Mandy's, as it was before the fork.
pub fn precompile(container: &[u8]) -> Result<bool, String> {
    let _ = crate::host::host();
    let misses = MISSES.load(Ordering::Relaxed);
    host_shader(container)?;
    // (Counts other threads' misses too: the caller only adds them up.)
    Ok(MISSES.load(Ordering::Relaxed) == misses)
}

/// The translation of a console shader container, from the cache when
/// there is one.
pub(crate) fn host_shader(container: &[u8]) -> Result<HostShader, String> {
    host_shader_as(Form::Plain, container)
}

/// The translation of a console shader container in the form `form` (the program's
/// translation, its quad mask variant, either with the 16-bit pairs unpacked: what a
/// pipeline's stage runs, `crate::pipeline::host::stage_forms`), from the cache when there is
/// one, in an entry of the form's own ([`converter`]).
pub(crate) fn host_shader_as(form: Form, container: &[u8]) -> Result<HostShader, String> {
    let (id, translate) = converter(form);
    match cache() {
        Some(cache) => in_cache(cache, build(), id, translate, container),
        None => {
            note_rx_9000();
            translate(container).map_err(|e| e.to_string())
        }
    }
}

/// A translation entry point of `leonida_shader::emit`.
type Translator = fn(&[u8]) -> Result<HostShader, leonida_shader::ShaderError>;

/// A form's cache entry name (its converter's) and its translation.
fn converter(form: Form) -> (&'static str, Translator) {
    use leonida_shader::emit;
    match form {
        Form::Plain => ("shader.dxil", emit::translate),
        Form::QuadMasked => ("shader-quad-mask.dxil", emit::translate_quad_masked),
        Form::Unpacked => ("shader-unpacked.dxil", emit::translate_unpacked),
        Form::QuadMaskedUnpacked => ("shader-quad-mask-unpacked.dxil", emit::translate_quad_masked_unpacked),
    }
}

/// [`host_shader_as`] through `cache`, for the translator `build`, with a form's converter
/// ([`converter`]: its entry name `id` and its translation).
fn in_cache(cache: &Cache, build: &[u8; 32], id: &'static str, translate: Translator, container: &[u8]) -> Result<HostShader, String> {
    cached(
        cache,
        id,
        build,
        leonida_shader::emit::host_uses_wave32(),
        leonida_shader::emit::differs_by_diagnostics(container),
        // (and the setting of the plain legacy products, `LEONIDA_LEGACY_MUL`, and, for the
        // composites it changes only, the `no_vignette` option: `leonida_shader::emit::vignette`;
        // for the reflections' upscale it changes only, `LEONIDA_REFLECT_SKIPPED_TEXELS` and
        // `LEONIDA_REFLECT_UPSCALE_DENOM`: `leonida_shader::emit::reflect`)
        &leonida_shader::emit::reflect::keyed(
            container,
            leonida_shader::emit::vignette::keyed(
                container,
                leonida_shader::emit::lmul::keyed(leonida_shader::emit::rules_for(container)),
            ),
        ),
        container,
        |c: &[u8]| translate(c).map_err(|e| e.to_string()),
    )
}

/// The cache entry's converter: the build, host wave mode, diagnostics mark,
/// rules and container in ([`KEYED`] bytes before the container), the encoded
/// translation out. `ran` tells a miss from a hit.
struct Translate<F> {
    /// The converter's name: the translation or its quad mask variant.
    id: &'static str,
    translate: F,
    ran: AtomicBool,
}

impl<F: Fn(&[u8]) -> Result<HostShader, String> + Send + Sync> Converter for Translate<F> {
    fn id(&self) -> &'static str {
        self.id
    }
    fn version(&self) -> u32 {
        // Version 1 did not distinguish translations made for 32-lane hosts.
        2
    }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let shader = (self.translate)(&input[KEYED..]).map_err(anyhow::Error::msg)?;
        let _zone = leonida_tracy::zone!("shader cache: encode");
        Ok(encode(&shader))
    }
}

/// The key's bytes before the container: the build, the host wave mode, the
/// diagnostics mark and the rules.
const KEYED: usize = 32 + 1 + 1 + 32;

/// `diagnostics`: whether this build's translation of the container is one a
/// build without the diagnostics feature does not make
/// (`leonida_shader::emit::differs_by_diagnostics`). Only those entries are
/// kept apart: every other translation is the same in both builds, which
/// share them. `rules`: the digest of the rules by hash that apply to the
/// container's program (`leonida_shader::emit::rules_for`).
pub(crate) fn cached(
    cache: &Cache,
    id: &'static str,
    build: &[u8; 32],
    wave32: bool,
    diagnostics: bool,
    rules: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    let input = [&build[..], &[u8::from(wave32)], &[u8::from(diagnostics)], &rules[..], container].concat();
    debug_assert_eq!(input.len(), KEYED + container.len());
    let converter = Translate {
        id,
        translate,
        ran: AtomicBool::new(false),
    };
    for _ in 0..2 {
        let path = match cache.get_or_make(&converter, &input).map_err(|e| format!("{e:#}"))? {
            Made::Kept(path) => path,
            // Not kept (a full disk): used from memory, and translated again at the next start (`crate::disk`).
            Made::Unwritten { path, output, error } => {
                crate::disk::not_kept(&path, &error);
                match decode(&output) {
                    Some(shader) => {
                        MISSES.fetch_add(1, Ordering::Relaxed);
                        return Ok(shader);
                    }
                    None => break,
                }
            }
        };
        let read = {
            let _zone = leonida_tracy::zone!("shader cache: read");
            std::fs::read(&path).ok().and_then(|b| decode(&b))
        };
        if let Some(shader) = read {
            let (counter, what) = if converter.ran.load(Ordering::Relaxed) {
                (&MISSES, "translated and cached")
            } else {
                (&HITS, "from the cache")
            };
            counter.fetch_add(1, Ordering::Relaxed);
            tracing::trace!(path = %path.display(), "shader cache: {what}");
            return Ok(shader);
        }
        tracing::debug!(path = %path.display(), "shader cache: entry unreadable, translated again");
        let _ = std::fs::remove_file(&path);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    (converter.translate)(container)
}

const MAGIC: &[u8; 4] = b"VSH1";
const STAGES: [HwStage; 8] = [
    HwStage::Ls,
    HwStage::Hs,
    HwStage::Es,
    HwStage::Gs,
    HwStage::Vs,
    HwStage::Ps,
    HwStage::Ms,
    HwStage::Cs,
];

fn root_code(r: RootType) -> u32 {
    match r {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(x) => 6 + x,
    }
}

fn root_type(code: u32) -> RootType {
    match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        x => RootType::Other(x - 6),
    }
}

/// Little-endian words and length-prefixed lists.
fn encode(s: &HostShader) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u32;
    word(&mut out, stage);
    word(&mut out, s.dxil.len() as u32);
    out.extend(&s.dxil);
    word(&mut out, s.user_data.len() as u32);
    for u in &s.user_data {
        for v in [u.index, u32::from(u.slot), root_code(u.root), u.dword] {
            word(&mut out, v);
        }
    }
    word(&mut out, s.samplers.len() as u32);
    for sampler in &s.samplers {
        for &v in sampler {
            word(&mut out, v);
        }
    }
    word(&mut out, s.static_samplers.len() as u32);
    for t in &s.static_samplers {
        let [u, v, w] = t.address;
        let words = [
            t.filter,
            u,
            v,
            w,
            t.mip_lod_bias.to_bits(),
            t.max_anisotropy,
            t.comparison,
            t.border,
            t.min_lod.to_bits(),
            t.max_lod.to_bits(),
        ];
        for v in words {
            word(&mut out, v);
        }
    }
    for slots in [&s.root_cbvs, &s.root_srvs, &s.root_uavs, &s.table_lists] {
        word(&mut out, slots.len() as u32);
        out.extend(slots);
    }
    word(&mut out, s.root_constants.len() as u32);
    for c in &s.root_constants {
        for value in [u32::from(c.table), u32::from(c.entry), u32::from(c.reg) | u32::from(c.named) << 8, c.end] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.root_indexed_views.len() as u32);
    for view in &s.root_indexed_views {
        for value in [
            u32::from(view.table_slot),
            u32::from(view.constant_slot),
            view.constant_dword,
            view.byte_offset,
            u32::from(view.shift),
        ] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.half_views.len() as u32);
    for &(slot, dword) in &s.half_views {
        word(&mut out, u32::from(slot));
        word(&mut out, dword);
    }
    word(&mut out, s.half_accesses);
    for n in s.lds_meetings {
        word(&mut out, n);
    }
    word(&mut out, s.constant_reads.len() as u32);
    for &(slot, dword, end, computed) in &s.constant_reads {
        for value in [u32::from(slot), dword, end, computed] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.slot_views.len() as u32);
    for &(slot, entry) in &s.slot_views {
        word(&mut out, u32::from(slot));
        word(&mut out, entry);
    }
    word(&mut out, u32::from(s.packed_outputs));
    out
}

fn decode(bytes: &[u8]) -> Option<HostShader> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(n)?;
            self.0 = rest;
            Some(head)
        }
        fn word(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn list(&mut self) -> Option<Vec<u8>> {
            let n = self.word()? as usize;
            Some(self.take(n)?.to_vec())
        }
    }
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return None;
    }
    let stage = *STAGES.get(r.word()? as usize)?;
    let dxil = r.list()?;
    let n = r.word()? as usize;
    let mut user_data = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        user_data.push(UserData {
            index: r.word()?,
            slot: u8::try_from(r.word()?).ok()?,
            root: root_type(r.word()?),
            dword: r.word()?,
        });
    }
    let n = r.word()? as usize;
    let mut samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        samplers.push([r.word()?, r.word()?, r.word()?, r.word()?]);
    }
    let n = r.word()? as usize;
    let mut static_samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        static_samplers.push(StaticSampler {
            filter: r.word()?,
            address: [r.word()?, r.word()?, r.word()?],
            mip_lod_bias: f32::from_bits(r.word()?),
            max_anisotropy: r.word()?,
            comparison: r.word()?,
            border: r.word()?,
            min_lod: f32::from_bits(r.word()?),
            max_lod: f32::from_bits(r.word()?),
        });
    }
    let root_cbvs = r.list()?;
    let root_srvs = r.list()?;
    let root_uavs = r.list()?;
    let table_lists = r.list()?;
    let n = r.word()? as usize;
    let mut root_constants = Vec::with_capacity(n.min(16));
    for _ in 0..n {
        let (table, entry) = (u8::try_from(r.word()?).ok()?, u16::try_from(r.word()?).ok()?);
        let of = r.word()?;
        root_constants.push(leonida_shader::emit::RootConstants {
            table,
            entry,
            reg: u8::try_from(of & !0x100).ok()?,
            end: r.word()?,
            named: of & 0x100 != 0,
        });
    }
    let n = r.word()? as usize;
    let mut root_indexed_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        root_indexed_views.push(RootIndexedView {
            table_slot: u8::try_from(r.word()?).ok()?,
            constant_slot: u8::try_from(r.word()?).ok()?,
            constant_dword: r.word()?,
            byte_offset: r.word()?,
            shift: u8::try_from(r.word()?).ok().filter(|&s| s < 32)?,
        });
    }
    let n = r.word()? as usize;
    let mut half_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        half_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    let half_accesses = r.word()?;
    let lds_meetings = [r.word()?, r.word()?];
    let n = r.word()? as usize;
    let mut constant_reads = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        constant_reads.push((u8::try_from(r.word()?).ok()?, r.word()?, r.word()?, r.word()?));
    }
    let n = r.word()? as usize;
    let mut slot_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        slot_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    let packed_outputs = match r.word()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    r.0.is_empty().then_some(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        table_lists,
        root_constants,
        root_indexed_views,
        half_views,
        half_accesses,
        lds_meetings,
        constant_reads,
        slot_views,
        packed_outputs,
    })
}

#[cfg(test)]
#[path = "../../leonida-shader/tests/page_boundaries/dispatch.rs"]
mod page_boundary;

#[cfg(test)]
#[test]
#[ignore = "requires D3D12 with shader model 6.6"]
fn page_boundary_shader_cache_replays_dispatch() {
    use leonida_shader::emit::{self, host::Host};

    let host = Host::new().expect("D3D12 host");
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("leonida-shader-boundary-{}-{unique}", std::process::id()));
    let cache = Cache::open(&dir).expect("create empty shader cache");
    let lookup = |cache: &Cache, container: &[u8], translate: fn(&[u8]) -> Result<HostShader, String>| {
        let build = build();
        cached(
            cache,
            "shader.dxil",
            build,
            emit::host_uses_wave32(),
            emit::differs_by_diagnostics(container),
            &emit::rules_for(container),
            container,
            translate,
        )
        .expect("load shader translation")
    };

    let before = counts();
    page_boundary::resident_boundary_load(&host, |container| {
        lookup(&cache, container, |bytes| emit::translate(bytes).map_err(|e| e.to_string()))
    });
    assert_eq!(counts(), (before.0, before.1 + 1), "cold dispatch must translate");

    let cache = Cache::open(&dir).expect("reopen populated shader cache");
    page_boundary::resident_boundary_load(&host, |container| {
        lookup(&cache, container, |_| panic!("disk cache did not serve the translation"))
    });
    assert_eq!(counts(), (before.0 + 1, before.1 + 1), "warm dispatch must load from disk");
    std::fs::remove_dir_all(dir).expect("remove test shader cache");
}

#[cfg(test)]
#[test]
fn scoped_rules_invalidation_preserves_unaffected_cache_entries() {
    use std::sync::atomic::AtomicUsize;

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("leonida-shader-scoped-{}-{unique}", std::process::id()));
    let cache = Cache::open(&dir).expect("open scoped cache");

    let stub = |tag: u8| -> HostShader {
        HostShader {
            stage: HwStage::Cs,
            dxil: vec![0x44, 0x58, 0x42, 0x43, tag],
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            table_lists: Vec::new(),
            root_constants: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0, 0],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            packed_outputs: false,
        }
    };

    let build_digest = [0xAAu8; 32];
    let containers: [&[u8]; 4] = [
        b"bucket-rayquery",
        b"bucket-alike",
        b"bucket-own-bits",
        b"bucket-plain",
    ];
    let base_rules: [[u8; 32]; 4] = [[1u8; 32], [2u8; 32], [3u8; 32], [0u8; 32]];

    let run_pass = |rules: &[[u8; 32]; 4]| -> usize {
        let misses = AtomicUsize::new(0);
        for (i, &c) in containers.iter().enumerate() {
            let tag = i as u8;
            let got = cached(&cache, "shader.dxil", &build_digest, true, false, &rules[i], c, |_| {
                misses.fetch_add(1, Ordering::Relaxed);
                Ok(stub(tag))
            })
            .expect("cached lookup");
            assert_eq!(got.dxil, vec![0x44, 0x58, 0x42, 0x43, tag]);
        }
        misses.load(Ordering::Relaxed)
    };

    // Cold pass: all 4 entries miss.
    assert_eq!(run_pass(&base_rules), 4);
    // Warm pass: all 4 hit on disk.
    assert_eq!(run_pass(&base_rules), 0);

    // Independent change in each scoped bucket invalidates only that 1 entry; 3 remain warm.
    for bucket in 0..3 {
        let mut mutated = base_rules;
        mutated[bucket][0] ^= 0xFF;
        assert_eq!(run_pass(&mutated), 1, "bucket {bucket} flip must miss exactly 1 entry");
        // Immediate replay with the mutated rules is 100% warm again.
        assert_eq!(run_pass(&mutated), 0);
    }

    // Aux-only edit leaves both `build_digest` and `rules` unchanged: 0 misses.
    assert_eq!(run_pass(&base_rules), 0);
    std::fs::remove_dir_all(dir).expect("remove test scoped cache");
}

/// A stub vertex program's translation for the tests below, its code ending in `tag`.
#[cfg(test)]
pub(crate) fn stub_translation(tag: u8) -> HostShader {
    HostShader {
        stage: HwStage::Vs,
        dxil: vec![0x44, 0x58, 0x42, 0x43, tag],
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        table_lists: Vec::new(),
        root_constants: Vec::new(),
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_indexed_views: Vec::new(),
        half_views: Vec::new(),
        half_accesses: 0,
        lds_meetings: [0, 0],
        constant_reads: Vec::new(),
        slot_views: Vec::new(),
        packed_outputs: false,
    }
}

/// A kept translation says of each of its root constants whether its code names their rows.
#[cfg(test)]
#[test]
fn a_kept_translation_says_whether_its_constants_rows_are_named() {
    use leonida_shader::emit::RootConstants;
    let mut kept = stub_translation(1);
    kept.root_constants = vec![
        RootConstants { table: 2, entry: 300, reg: 7, end: 65_280, named: true },
        RootConstants { table: 1, entry: 0, reg: 0, end: 16, named: false },
    ];
    let read = decode(&encode(&kept)).expect("decoded");
    assert_eq!(read.root_constants, kept.root_constants);
}

/// A vertex or mesh program's translation with the 16-bit pairs unpacked (for a pipeline whose
/// pixel program is a replacement) is an entry of its own beside the program's translation and its
/// quad mask variant: the same container, translator and rules give three entries, each served
/// back as it was put, so a pipeline is never given the other form.
#[cfg(test)]
#[test]
fn a_translation_unpacked_is_an_entry_of_its_own() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("leonida-shader-unpacked-{}-{unique}", std::process::id()));
    let cache = Cache::open(&dir).expect("open the cache");
    let ids = [Form::Plain, Form::QuadMasked, Form::Unpacked, Form::QuadMaskedUnpacked].map(|f| converter(f).0);
    let look = |id: &'static str, translate: &(dyn Fn() -> HostShader + Sync)| {
        cached(&cache, id, &[7; 32], true, false, &[0; 32], b"one producer", |_| Ok(translate())).expect("cached").dxil[4]
    };
    for (n, id) in ids.into_iter().enumerate() {
        assert_eq!(look(id, &|| stub_translation(n as u8)), n as u8, "{id}: another form's entry served");
    }
    for (n, id) in ids.into_iter().enumerate() {
        assert_eq!(look(id, &|| panic!("{id}: translated again")), n as u8, "{id}");
    }
    std::fs::remove_dir_all(dir).expect("remove the test cache");
}

/// Whether a translation exports its 16-bit pairs packed reads back from its entry as it was; an
/// entry whose flag is neither is not read.
#[cfg(test)]
#[test]
fn whether_the_outputs_are_packed_reads_back_from_an_entry() {
    for packed in [false, true] {
        let mut s = stub_translation(1);
        s.packed_outputs = packed;
        assert_eq!(decode(&encode(&s)).map(|d| d.packed_outputs), Some(packed));
    }
    let mut bytes = encode(&stub_translation(1));
    let flag = bytes.len() - 4;
    bytes[flag..].copy_from_slice(&2u32.to_le_bytes());
    assert!(decode(&bytes).is_none(), "a flag of 2 read");
}

/// The translator's switches as the translator's identity takes them ([`switches`]): each as it is
/// set, but `LEONIDA_HALF_PAIRS` by the level it gives on the host (`leonida_shader::switch_key`):
/// `1` on and `0` off on any host; unset, a value that is no setting and one that is no UTF-8 the
/// host's default (`half_pairs_on`, `hpairs::default_on`: on for an NVIDIA card outside Wine or
/// Proton, off elsewhere), here taken on and off. So
/// translations are shared by the settings that give one level, and never by two levels.
#[cfg(test)]
#[test]
fn the_half_pairs_switch_keys_translations_by_its_level() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let with = |name: &str, value: Option<OsString>, default_on: bool| {
        switches(|n: &str| if n == name { value.clone() } else { None }, default_on)
    };
    let half = |value: Option<&str>, default_on: bool| {
        with("LEONIDA_HALF_PAIRS", value.map(OsString::from), default_on)
    };
    let on = half(Some("1"), true);
    let off = half(Some("0"), true);
    assert_ne!(on, off, "1 and 0");
    for (value, default_on, want, what) in [
        (Some("1"), false, &on, "1, default off"),
        (Some("0"), false, &off, "0, default off"),
        (Some(" 0 "), true, &off, "0 with spaces, default on"),
        (None, true, &on, "unset, default on"),
        (None, false, &off, "unset, default off"),
        (Some("maybe"), true, &on, "no setting, default on"),
        (Some("maybe"), false, &off, "no setting, default off"),
        (Some("Off"), true, &off, "off, default on"),
        (Some(" no "), true, &off, "no, default on"),
        (Some("yes"), false, &on, "yes, default off"),
        (Some("TRUE"), false, &on, "true, default off"),
    ] {
        assert_eq!(&half(value, default_on), want, "{what}");
    }
    // (a lone surrogate: no UTF-8, as `std::env::var` sees it, so the default)
    let not_utf8 = || Some(OsString::from_wide(&[0xD800]));
    assert_eq!(with("LEONIDA_HALF_PAIRS", not_utf8(), true), on, "no UTF-8, default on");
    assert_eq!(with("LEONIDA_HALF_PAIRS", not_utf8(), false), off, "no UTF-8, default off");
    // The fast maths' switches are keyed by the mode they give (`fast_math_key`), not as they are set.
    let modes = ["LEONIDA_FAST_MATH", "LEONIDA_FLM3"];
    for name in modes {
        assert_eq!(with(name, None, true), with(name, Some("1".into()), true), "{name}");
    }
    // Every other switch as it is set (unset and `1` apart), whatever the default.
    let others = |n: &&&str| **n != "LEONIDA_HALF_PAIRS" && !modes.contains(*n);
    for name in leonida_shader::SWITCHES.iter().filter(others) {
        for default_on in [true, false] {
            assert_ne!(with(name, None, default_on), with(name, Some("1".into()), default_on), "{name}");
        }
    }
}

/// Each float mode of the translations has a key of its own ([`build`]).
#[cfg(test)]
#[test]
fn each_fast_math_mode_has_its_key() {
    use leonida_shader::emit::FastMath;
    let modes = [FastMath::Exact, FastMath::Flm3, FastMath::Stored, FastMath::Full];
    let keys: std::collections::HashSet<_> = modes.into_iter().map(fast_math_key).collect();
    assert_eq!(keys.len(), modes.len());
}


/// Each form a pipeline's stage runs (`crate::pipeline::Form`) is translated as it says, into a
/// cache entry of its own: with the switch on, a console vertex program that packs its 16-bit
/// pairs translates packed (`packed_outputs`) as itself and, unpacked (for a pipeline whose pixel
/// program is a replacement, or a rectangle, line or point list), into the code of its translation
/// with the switch off, which packs nothing; each comes back from its own entry, not another
/// form's.
#[cfg(test)]
#[test]
fn each_form_translates_as_it_says_into_an_entry_of_its_own() {
    use crate::pipeline::Form;
    use leonida_shader::emit::hpairs::{Level, with_level};
    let container = crate::pipeline::half_pairs_containers::packing_vertex_container();
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("leonida-shader-forms-{}-{unique}", std::process::id()));
    let cache = Cache::open(&dir).expect("open the cache");
    let get = |form: Form| {
        let (id, translate) = converter(form);
        with_level(Level::On, || in_cache(&cache, &[7; 32], id, translate, &container)).expect("translated")
    };
    let off = with_level(Level::Off, || leonida_shader::emit::translate(&container)).expect("translated off");
    let forms = [Form::Plain, Form::Unpacked, Form::QuadMasked, Form::QuadMaskedUnpacked];
    let first: Vec<HostShader> = forms.iter().map(|&f| get(f)).collect();
    // (a vertex program has no quad mask variant: that form translates as the plain one)
    assert!(first[0].packed_outputs && first[2].packed_outputs, "packed");
    for (n, form) in forms.iter().enumerate() {
        let unpacked = matches!(form, Form::Unpacked | Form::QuadMaskedUnpacked);
        assert_eq!(first[n].packed_outputs, !unpacked, "{form:?}");
        assert_eq!(first[n].dxil == off.dxil, unpacked, "{form:?}: the code off");
        assert!(get(*form).dxil == first[n].dxil, "{form:?}: served another form's entry");
    }
    let ids: std::collections::HashSet<&str> = forms.iter().map(|&f| converter(f).0).collect();
    assert_eq!(ids.len(), forms.len(), "two forms share an entry name");
    std::fs::remove_dir_all(dir).expect("remove the test cache");
}
