//! Device method 0x1c8: a graphics pipeline (pixel, vertex or mesh stages) the title loads precompiled.
//! `LEONIDA_DESERIALIZED_PIPELINES=3` builds it, and the compute ones of method 0x218 with it (`1` and `2`
//! build 0x218 only); unset, `0`, `1` or `2` keep this method failing as before (`out` null, `E_NOTIMPL`),
//! and the switch is off by default. A pipeline with a stage that does not translate is answered `E_NOTIMPL`
//! too (counted as `refused_shader_not_translated`), so that the title keeps its fallback.
//!
//! Five states differ from the normal path (`create_stream`) and are why the switch stays off: alpha to
//! coverage (always off), the strip cut (always disabled), the rasterizer's MSAA fields (all 0), the sense
//! of `FACE` (`FrontCounterClockwise = !FACE`, not checked in a world frame) and the order of the input
//! elements (the C++ runtime's, while `docs/fspx.md` reads the other: 4,935 elements read differently in one
//! run). They are not corrected here.
//!
//! Clean-room: written from the repository's own FSPX notes and a behaviour note; the kit was not read
//! by the author of this code.
//!
//! What the description holds and how it is read is in [`super::graphics_registers`]. This file is the
//! method around it:
//! - the state packet and the pipeline metadata become a [`GraphicsState`], the same structure the
//!   stream method 0x2b0 fills from the PC description, so the host pipeline is made the same way;
//! - the code the title passes is NOT used: the GPU code of a description is a second build of the
//!   shader, per pipeline, and no program of it equals one of the containers. Each stage's metadata
//!   names, by a 16-byte fingerprint, the container it was built from, and that container (the one
//!   the title also gives to `create_stream`, which Mandy translates) is joined by the fingerprint, in
//!   the containers this run has seen, then in `known-shaders.bin` of the cache folder. A stage whose
//!   container is not found refuses the whole pipeline: never a success with an object that lacks a
//!   shader;
//! - the pipeline is handed out as any other (`hand_out`: its key, the known pipelines, the workers).
//!
//! The fingerprint is looked up under two names, since the notes do not say which one it is: the DXBC
//! header's digest, and the 16 bytes of the `HASH` part. The counters say which found it.
//!
//! shortcut: the root signature word is ignored (the host pipeline has its own, as for a stream);
//! alpha to coverage, the strip cut value and the sampling states have no field in the packet
//! (`docs/fspx.md`), so they stay at D3D12's defaults.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use leonida_shader::dxbc::{self, FourCC};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::deserialized::read_title;
use super::graphics_registers as gr;
use super::host::GraphicsState;
use super::{Shader, known};
use crate::object::{E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, HRESULT, Iid, S_OK, This};

/// Why a description was refused, for the counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cause {
    /// The description itself, or a piece of title memory, could not be read.
    Unreadable,
    /// The description's pieces: pointers, sizes, the stages present.
    Description,
    /// The state packet is not one of the measured shapes.
    StateA,
    /// The pipeline metadata is not readable.
    StateB,
    /// A blend D3D12 cannot say.
    Blend,
    /// A depth, stencil or raster state D3D12 cannot say.
    DepthRaster,
    /// A stage's metadata names no fingerprint.
    NoFingerprint,
    /// No container for a stage's fingerprint.
    NotFound,
    /// A container found, of another stage.
    StageMismatch,
}

const CAUSES: [(Cause, &str); 9] = [
    (Cause::Unreadable, "unreadable"),
    (Cause::Description, "description"),
    (Cause::StateA, "state_packet"),
    (Cause::StateB, "pipeline_metadata"),
    (Cause::Blend, "blend"),
    (Cause::DepthRaster, "depth_raster"),
    (Cause::NoFingerprint, "no_fingerprint"),
    (Cause::NotFound, "container_not_found"),
    (Cause::StageMismatch, "stage_mismatch"),
];

impl Cause {
    fn index(self) -> usize {
        CAUSES.iter().position(|c| c.0 == self).unwrap_or(0)
    }

    /// What the title is told: a description that cannot be read is invalid; one that is read and
    /// cannot be built is not implemented, as the method was.
    fn code(self) -> HRESULT {
        match self {
            Cause::Unreadable | Cause::Description | Cause::StateA | Cause::StateB => E_INVALIDARG,
            _ => E_NOTIMPL,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refusal(pub(super) Cause, pub(super) &'static str);

fn refuse<T>(cause: Cause, why: gr::Why) -> Result<T, Refusal> {
    Err(Refusal(cause, why.0))
}

// ------------------------------------------------------------------ counters

static CALLS: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);
static REFUSED: [AtomicU64; CAUSES.len()] = [const { AtomicU64::new(0) }; CAUSES.len()];
static UNKNOWN_INTERFACE: AtomicU64 = AtomicU64::new(0);
/// Descriptions with a stage that does not translate, answered `E_NOTIMPL`.
static UNTRANSLATED: AtomicU64 = AtomicU64::new(0);
static MESH: AtomicU64 = AtomicU64::new(0);
/// Fingerprints of stages that no container answered (a stage of a refused call, one each).
static NOT_FOUND: AtomicU64 = AtomicU64::new(0);
static FOUND_RUN: AtomicU64 = AtomicU64::new(0);
static FOUND_FILE: AtomicU64 = AtomicU64::new(0);
static FOUND_HEADER: AtomicU64 = AtomicU64::new(0);
static FOUND_HASH_PART: AtomicU64 = AtomicU64::new(0);
/// A container joined by a fingerprint that the metadata's shape did not name.
static FOUND_SCANNED: AtomicU64 = AtomicU64::new(0);
/// A lookup that missed while the index of `known-shaders.bin` was still being built.
static INDEX_PENDING: AtomicU64 = AtomicU64::new(0);
/// Input elements read differently by the two orders ([`gr::StateB::order_disagrees`]).
static ORDER_DISAGREES: AtomicU64 = AtomicU64::new(0);
/// Pipelines whose bytes at +0x10 do not read as formats of the target count.
static RTV_INCONSISTENT: AtomicU64 = AtomicU64::new(0);
/// Containers in the run's fingerprint index.
static INDEXED: AtomicU64 = AtomicU64::new(0);
/// Pipelines with a depth bias whose depth format has no known driver factor (bias read as is).
static BIAS_FORMAT_UNKNOWN: AtomicU64 = AtomicU64::new(0);

// ------------------------------------------------------------------ the fingerprint index

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Via {
    Header,
    HashPart,
}

/// A container's fingerprints: the DXBC header's digest, and the digest of its `HASH` part (4 bytes
/// of flags, then 16).
fn container_fingerprints(bytes: &[u8]) -> Vec<([u8; 16], Via)> {
    let Ok(c) = dxbc::Container::parse(bytes) else { return Vec::new() };
    let mut all = vec![(c.digest, Via::Header)];
    if let Some(p) = c.part(FourCC::HASH).filter(|p| p.data.len() == 20) {
        all.push((p.data[4..20].try_into().expect("16 bytes"), Via::HashPart));
    }
    all
}

type RunIndex = HashMap<[u8; 16], (Arc<Shader>, Via)>;

/// The containers of this run, by fingerprint.
static RUN_INDEX: Mutex<Option<RunIndex>> = Mutex::new(None);

/// `known-shaders.bin`'s containers by fingerprint: stage, place, length. Filled by a thread started at
/// the first call; absent until it is done.
static FILE_INDEX: OnceLock<HashMap<[u8; 16], (u8, u64, u32)>> = OnceLock::new();

/// A container the title (or this method) made: its fingerprints are looked up from now on. The first
/// container of a fingerprint stays.
pub(super) fn note_container(shader: &Arc<Shader>) {
    let prints = container_fingerprints(&shader.container);
    if prints.is_empty() {
        return;
    }
    let mut index = RUN_INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let index = index.get_or_insert_with(HashMap::new);
    for (print, via) in prints {
        if let std::collections::hash_map::Entry::Vacant(v) = index.entry(print) {
            v.insert((shader.clone(), via));
            INDEXED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Starts the thread that indexes `known-shaders.bin`, once. Called when the switch is read as on (the
/// first container the title makes) and again at each call of the method; without the cache folder
/// yet it does nothing and tries again at the next call.
pub(super) fn start_file_index() {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some(dir) = super::library::folder() else { return };
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = INDEX_STARTED.set(std::time::Instant::now());
    let spawned = std::thread::Builder::new().name("known-fingerprints".into()).spawn(move || {
        let started = std::time::Instant::now();
        let mut index = HashMap::new();
        known::each_container(&dir, |stage, place, size, bytes| {
            for (print, _) in container_fingerprints(bytes) {
                index.entry(print).or_insert((stage, place, size));
            }
        });
        tracing::info!(
            fingerprints = index.len(),
            ms = started.elapsed().as_millis() as u64,
            "containers of known-shaders.bin indexed by fingerprint (method 0x1c8)"
        );
        let _ = FILE_INDEX.set(index);
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "the fingerprint index of known-shaders.bin was not started");
    }
}

/// When the index thread was started.
static INDEX_STARTED: OnceLock<std::time::Instant> = OnceLock::new();
/// The most a call waits for the index, counted from its start: a burst of loads at the start of a run
/// would otherwise be refused while it is read.
const INDEX_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

fn wait_for_index() {
    let Some(started) = INDEX_STARTED.get() else { return };
    while FILE_INDEX.get().is_none() && started.elapsed() < INDEX_WAIT {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// How a container was found.
enum Found {
    Run(Arc<Shader>, Via),
    File(Arc<Shader>),
}

/// The container of `print` for the stage `hw`; `Ok(None)` if there is none, `Err` if there is one of
/// another stage.
fn lookup(print: &[u8; 16], hw: gr::Hw) -> Result<Option<Found>, ()> {
    let in_run = RUN_INDEX
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|i| i.get(print).cloned());
    if let Some((shader, via)) = in_run {
        return if shader.stage == hw.name() { Ok(Some(Found::Run(shader, via))) } else { Err(()) };
    }
    let Some(files) = FILE_INDEX.get() else {
        INDEX_PENDING.fetch_add(1, Ordering::Relaxed);
        return Ok(None);
    };
    let Some(&(stage, place, size)) = files.get(print) else { return Ok(None) };
    if known::stage_name(stage) != Some(hw.name()) {
        return Err(());
    }
    let bytes = super::library::folder().and_then(|dir| known::read_container(&dir, place, size));
    Ok(bytes.map(|b| Found::File(super::shader(hw.name(), &b))))
}

/// The container of one stage's metadata.
fn join(hw: gr::Hw, records: &[u8]) -> Result<Arc<Shader>, Refusal> {
    let prints = gr::fingerprints(records);
    if prints.all().next().is_none() {
        return Err(Refusal(Cause::NoFingerprint, "a stage whose metadata holds no fingerprint"));
    }
    let mut mismatch = false;
    for (print, structured) in prints.all() {
        match lookup(&print, hw) {
            Ok(Some(found)) => {
                let shader = match found {
                    Found::Run(shader, via) => {
                        FOUND_RUN.fetch_add(1, Ordering::Relaxed);
                        match via {
                            Via::Header => FOUND_HEADER.fetch_add(1, Ordering::Relaxed),
                            Via::HashPart => FOUND_HASH_PART.fetch_add(1, Ordering::Relaxed),
                        };
                        shader
                    }
                    Found::File(shader) => {
                        FOUND_FILE.fetch_add(1, Ordering::Relaxed);
                        shader
                    }
                };
                if !structured {
                    FOUND_SCANNED.fetch_add(1, Ordering::Relaxed);
                }
                return Ok(shader);
            }
            Ok(None) => {}
            Err(()) => mismatch = true,
        }
    }
    NOT_FOUND.fetch_add(1, Ordering::Relaxed);
    if mismatch {
        Err(Refusal(Cause::StageMismatch, "a container of another stage under the stage's fingerprint"))
    } else {
        Err(Refusal(Cause::NotFound, "no container under the stage's fingerprint"))
    }
}

// ------------------------------------------------------------------ the state

/// D3D12's state from what the description holds.
fn graphics_state(b: &gr::StateB, regs: &gr::Registers) -> Result<Box<GraphicsState>, Refusal> {
    let depth_format = crate::resource::pc_format(u32::from(b.dsv_format));
    let blend = gr::blend(regs, usize::from(b.rt_count), &b.rtv_formats)
        .or_else(|e| refuse(Cause::Blend, e))?;
    let dr = gr::depth_raster(regs, depth_format)
        .or_else(|e| refuse(Cause::DepthRaster, e))?;
    if dr.bias_format_unknown {
        BIAS_FORMAT_UNKNOWN.fetch_add(1, Ordering::Relaxed);
    }
    let mut g = GraphicsState::default();

    g.blend.IndependentBlendEnable = (b.rt_count > 1).into();
    for (to, t) in g.blend.RenderTarget.iter_mut().zip(&blend).take(usize::from(b.rt_count)) {
        *to = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: t.enable.into(),
            LogicOpEnable: false.into(),
            SrcBlend: D3D12_BLEND(i32::from(t.src)),
            DestBlend: D3D12_BLEND(i32::from(t.dst)),
            BlendOp: D3D12_BLEND_OP(i32::from(t.op)),
            SrcBlendAlpha: D3D12_BLEND(i32::from(t.src_alpha)),
            DestBlendAlpha: D3D12_BLEND(i32::from(t.dst_alpha)),
            BlendOpAlpha: D3D12_BLEND_OP(i32::from(t.op_alpha)),
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: t.write_mask,
        };
    }
    g.sample_mask = b.sample_mask;
    g.rasterizer = D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_SOLID,
        CullMode: D3D12_CULL_MODE(i32::from(dr.cull)),
        FrontCounterClockwise: dr.front_ccw.into(),
        DepthBias: dr.depth_bias,
        DepthBiasClamp: dr.bias_clamp,
        SlopeScaledDepthBias: dr.slope_bias,
        DepthClipEnable: dr.depth_clip.into(),
        ..Default::default()
    };
    let face = |s: &gr::Stencil| D3D12_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D12_STENCIL_OP(i32::from(s.fail)),
        StencilDepthFailOp: D3D12_STENCIL_OP(i32::from(s.depth_fail)),
        StencilPassOp: D3D12_STENCIL_OP(i32::from(s.pass)),
        StencilFunc: D3D12_COMPARISON_FUNC(i32::from(s.func)),
    };
    g.depth = D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: dr.depth_enable.into(),
        DepthWriteMask: if dr.depth_write {
            D3D12_DEPTH_WRITE_MASK_ALL
        } else {
            D3D12_DEPTH_WRITE_MASK_ZERO
        },
        DepthFunc: D3D12_COMPARISON_FUNC(i32::from(dr.depth_func)),
        StencilEnable: dr.stencil_enable.into(),
        StencilReadMask: dr.read_mask,
        StencilWriteMask: dr.write_mask,
        FrontFace: face(&dr.front),
        BackFace: face(&dr.back),
    };
    g.depth_bounds = false;
    g.names = Vec::with_capacity(b.elements.len());
    for e in &b.elements {
        // No NUL inside: checked when the name was read.
        g.names.push(CString::new(e.name.clone()).map_err(|_| {
            Refusal(Cause::StateB, "a semantic name with a NUL inside")
        })?);
    }
    g.inputs = b
        .elements
        .iter()
        .zip(&g.names)
        .map(|(e, name)| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(name.as_ptr().cast()),
            SemanticIndex: e.semantic_index,
            Format: DXGI_FORMAT(crate::resource::pc_format(e.format) as i32),
            InputSlot: e.slot,
            AlignedByteOffset: e.offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION(e.class as i32),
            InstanceDataStepRate: e.step_rate,
        })
        .collect();
    g.topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE(i32::from(b.topology));
    g.targets.NumRenderTargets = u32::from(b.rt_count);
    for (to, &f) in g.targets.RTFormats.iter_mut().zip(&b.rtv_formats).take(usize::from(b.rt_count)) {
        *to = DXGI_FORMAT(
            crate::resource::target_format(crate::resource::pc_format(u32::from(f))) as i32,
        );
    }
    g.depth_format = DXGI_FORMAT(depth_format as i32);
    g.samples = DXGI_SAMPLE_DESC { Count: u32::from(b.samples), Quality: 0 };
    Ok(Box::new(g))
}

// ------------------------------------------------------------------ the method

/// What a description makes: the stages' containers, in stream order, and the state.
struct Built {
    shaders: Vec<Arc<Shader>>,
    state: Box<GraphicsState>,
}

fn read_piece(pair: gr::Pair, min: u64, max: u64, cause: Cause, what: &'static str) -> Result<Vec<u8>, Refusal> {
    if pair.at == 0 || pair.size < min || pair.size > max {
        return Err(Refusal(cause, what));
    }
    read_title(pair.at as usize, pair.size as usize)
        .ok_or(Refusal(Cause::Unreadable, "a piece of title memory that cannot be read"))
}

/// The pipeline of the description at `desc` (an address in title memory).
fn build(desc: usize) -> Result<Built, Refusal> {
    let bytes = read_title(desc, gr::DESCRIPTION)
        .ok_or(Refusal(Cause::Unreadable, "the description cannot be read"))?;
    let d = gr::parse_description(&bytes)
        .ok_or(Refusal(Cause::Description, "the description is short"))?;
    let stages = gr::stages(&d).or_else(|e| refuse(Cause::Description, e))?;
    let a = read_piece(d.state_a, 380, gr::MAX_STATE_A, Cause::StateA, "state packet of a size out of bounds")?;
    let regs = gr::registers(&a).or_else(|e| refuse(Cause::StateA, e))?;
    let b = read_piece(
        d.state_b,
        gr::STATE_B_HEADER as u64,
        gr::MAX_STATE_B,
        Cause::StateB,
        "pipeline metadata of a size out of bounds",
    )?;
    // The element order of the C++ runtime; `docs/fspx.md` reads it the other way (see `graphics_registers`).
    let b = gr::decode_state_b(&b, gr::ElementOrder::D3d12).or_else(|e| refuse(Cause::StateB, e))?;
    let state = graphics_state(&b, &regs)?;
    // The cheap refusals are all behind: the lookups.
    let mut shaders = Vec::with_capacity(stages.len());
    for (hw, records) in &stages {
        let meta = read_piece(*records, gr::STAGE_MIN, gr::MAX_RECORDS, Cause::Description, "stage metadata out of bounds")?;
        shaders.push(join(*hw, &meta)?);
    }
    if stages.iter().any(|s| s.0 == gr::Hw::Mesh) {
        MESH.fetch_add(1, Ordering::Relaxed);
    }
    ORDER_DISAGREES.fetch_add(u64::from(b.order_disagrees), Ordering::Relaxed);
    if b.rtv_inconsistent {
        RTV_INCONSISTENT.fetch_add(1, Ordering::Relaxed);
    }
    Ok(Built { shaders, state })
}

/// Device method 0x1c8, `(this, description, interface id, out)`.
pub(crate) extern "system" fn deserialize_graphics(
    this: This,
    desc: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    if !super::deserialized::graphics_enabled() {
        return crate::device::unknown_pipeline::<0x1c8>(this, desc, iid, out);
    }
    make(desc as usize, iid, out)
}

/// The method with the switch taken as on.
fn make(desc: usize, iid: *const Iid, out: *mut This) -> HRESULT {
    make_with(desc, iid, out, &super::translate_all)
}

/// [`make`] with the check that the shaders translate given (a test's stand-in for the translator).
fn make_with(
    desc: usize,
    iid: *const Iid,
    out: *mut This,
    translates: &dyn Fn(&[std::sync::Arc<super::Shader>]) -> bool,
) -> HRESULT {
    if !out.is_null() {
        // SAFETY: the title's out pointer (a local of its own).
        unsafe { *out = std::ptr::null() };
    }
    start_file_index();
    wait_for_index();
    let calls = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    let hr = match build(desc) {
        // A shader that does not translate: `E_NOTIMPL` and `out` null, so the title keeps its fallback.
        Ok(built) if !super::translates_guarded(translates, &built.shaders) => {
            UNTRANSLATED.fetch_add(1, Ordering::Relaxed);
            E_NOTIMPL
        }
        Ok(built) => {
            let hr = super::hand_out(built.shaders, Some(built.state), iid, out);
            if hr == E_NOINTERFACE {
                UNKNOWN_INTERFACE.fetch_add(1, Ordering::Relaxed);
            } else if hr == S_OK {
                MADE.fetch_add(1, Ordering::Relaxed);
            }
            hr
        }
        Err(Refusal(cause, why)) => {
            let n = REFUSED[cause.index()].fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 4 || n.is_power_of_two() {
                tracing::warn!(cause = CAUSES[cause.index()].1, n, why, "a graphics pipeline description refused (method 0x1c8)");
            }
            cause.code()
        }
    };
    if calls <= 4 || calls.is_power_of_two() {
        let refused = |c: Cause| REFUSED[c.index()].load(Ordering::Relaxed);
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        tracing::info!(
            calls,
            made = get(&MADE),
            refused_unreadable = refused(Cause::Unreadable),
            refused_description = refused(Cause::Description),
            refused_state_packet = refused(Cause::StateA),
            refused_pipeline_metadata = refused(Cause::StateB),
            refused_blend = refused(Cause::Blend),
            refused_depth_raster = refused(Cause::DepthRaster),
            refused_no_fingerprint = refused(Cause::NoFingerprint),
            refused_container_not_found = refused(Cause::NotFound),
            refused_stage_mismatch = refused(Cause::StageMismatch),
            refused_unknown_interface = get(&UNKNOWN_INTERFACE),
            refused_shader_not_translated = get(&UNTRANSLATED),
            fingerprints_not_found = get(&NOT_FOUND),
            found_in_run = get(&FOUND_RUN),
            found_in_file = get(&FOUND_FILE),
            found_by_header = get(&FOUND_HEADER),
            found_by_hash_part = get(&FOUND_HASH_PART),
            found_by_scan = get(&FOUND_SCANNED),
            index_pending = get(&INDEX_PENDING),
            indexed_containers = get(&INDEXED),
            mesh_pipelines = get(&MESH),
            input_order_disagrees = get(&ORDER_DISAGREES),
            rtv_formats_inconsistent = get(&RTV_INCONSISTENT),
            bias_format_unknown = get(&BIAS_FORMAT_UNKNOWN),
            "deserialized graphics pipelines (0x1c8)"
        );
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::S_FALSE;

    /// The method with a translator that accepts every shader (the tests' containers are not real code).
    fn make(desc: usize, iid: *const Iid, out: *mut This) -> HRESULT {
        make_with(desc, iid, out, &|_| true)
    }

    fn put(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// Container whose header digest is `digest` and, if `hash_part`, whose `HASH` part holds
    /// `part` (after 4 bytes of flags); a different body per `salt` so that the containers differ.
    fn container(digest: [u8; 16], part: Option<[u8; 16]>, salt: u8) -> Vec<u8> {
        let mut hash = vec![1, 0, 0, 0];
        hash.extend_from_slice(&part.unwrap_or([0; 16]));
        let other = [salt; 8];
        let mut bytes = if part.is_some() {
            dxbc::build(&[(FourCC::SFI0, &other), (FourCC::HASH, &hash)])
        } else {
            dxbc::build(&[(FourCC::SFI0, &other)])
        };
        bytes[4..20].copy_from_slice(&digest);
        bytes
    }

    /// A stage's metadata with `print` as its fingerprint (the shape of `graphics_registers`).
    fn meta(print: [u8; 16]) -> Vec<u8> {
        let mut m = vec![0u8; 0x10 + 0x20 * 3];
        put(&mut m, 0, 2);
        put(&mut m, 8, 0x66);
        put(&mut m, 12, 0x40);
        put(&mut m, 0x10, 0x41);
        put(&mut m, 0x30, 0x42);
        put(&mut m, 0x50, 0x43);
        m[0x54..0x64].copy_from_slice(&print);
        m
    }

    fn state_a(mesh: bool) -> Vec<u8> {
        let shift = if mesh { 84 } else { 0 };
        let mut a = vec![0u8; 388 + shift];
        put(&mut a, 0, 0x4005_d808);
        put(&mut a, 0x78 + shift, 0xf);
        put(&mut a, 0x7c + shift, 0xcc_0010);
        put(&mut a, 0xcc + shift, 0xf);
        put(&mut a, 0xd0 + shift, 0xe501_0504);
        put(&mut a, 0x9c + shift, 1 << 19);
        put(&mut a, 0xa0 + shift, 0x1802);
        put(&mut a, 0xb8 + shift, 0x2 | 0x4 | 6 << 4);
        put(&mut a, 0xb0 + shift, 32.0f32.to_bits());
        put(&mut a, 0xb4 + shift, 8.0f32.to_bits());
        a
    }

    /// One target R8G8B8A8, D16, triangles, 4 samples; POSITION and TEXCOORD1 (first word 1, third 0).
    fn state_b(elements: bool) -> Vec<u8> {
        let mut b = vec![0u8; 0x50];
        b[0x10] = 28;
        put(&mut b, 0x1c, 0xffff_fff0);
        b[0x24] = 55;
        b[0x25] = 1;
        b[0x26] = 0x13;
        b[0x28] = 4;
        if elements {
            put(&mut b, 0x4c, 2);
            for (name, w) in [(&b"POSITION\0"[..], [0u32, 6, 0, 0, 0, 0]), (&b"TEXCOORD\0"[..], [1, 16, 0, 12, 1, 3])] {
                b.extend_from_slice(&(name.len() as u32).to_le_bytes());
                b.extend_from_slice(name);
                for v in w {
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        b
    }

    /// The pieces of a description, kept alive with it.
    struct Pieces {
        a: Vec<u8>,
        b: Vec<u8>,
        code: Vec<u8>,
        metas: [Option<Vec<u8>>; 7],
    }

    impl Pieces {
        /// The words, borrowing `self`: they hold raw pointers into its vectors, so they cannot outlive it.
        fn words(&self) -> Words<'_> {
            let mut w = [0u64; 33];
            w[1] = self.a.as_ptr() as u64;
            w[2] = self.a.len() as u64;
            w[3] = self.b.as_ptr() as u64;
            w[4] = self.b.len() as u64;
            for (k, m) in self.metas.iter().enumerate() {
                if let Some(m) = m {
                    w[5 + 4 * k] = self.code.as_ptr() as u64;
                    w[6 + 4 * k] = self.code.len() as u64;
                    w[7 + 4 * k] = m.as_ptr() as u64;
                    w[8 + 4 * k] = m.len() as u64;
                }
            }
            Words { w, _pieces: std::marker::PhantomData }
        }
    }

    /// The description words of a [`Pieces`], tied to it by lifetime.
    struct Words<'a> {
        w: [u64; 33],
        _pieces: std::marker::PhantomData<&'a Pieces>,
    }

    impl std::ops::Deref for Words<'_> {
        type Target = [u64; 33];
        fn deref(&self) -> &[u64; 33] {
            &self.w
        }
    }

    impl std::ops::DerefMut for Words<'_> {
        fn deref_mut(&mut self) -> &mut [u64; 33] {
            &mut self.w
        }
    }

    fn pieces(mesh: bool, pixel: Option<[u8; 16]>, first: [u8; 16]) -> Pieces {
        let mut metas: [Option<Vec<u8>>; 7] = Default::default();
        metas[if mesh { 2 } else { 1 }] = Some(meta(first));
        metas[0] = pixel.map(meta);
        Pieces { a: state_a(mesh), b: state_b(!mesh), code: vec![0x5a; 64], metas }
    }

    fn iid() -> &'static Iid {
        &super::super::PIPELINE_IIDS[0]
    }

    /// A container of stage `stage` in the run's index.
    fn known_container(stage: &'static str, digest: [u8; 16], part: Option<[u8; 16]>, salt: u8) -> Arc<Shader> {
        let s = super::super::shader(stage, &container(digest, part, salt));
        note_container(&s);
        s
    }

    fn call(p: &Pieces) -> (HRESULT, This) {
        let words = p.words();
        let mut out = std::ptr::null();
        let hr = make(words.as_ptr() as usize, iid(), &mut out);
        (hr, out)
    }

    /// A stage that does not translate: `E_NOTIMPL`, `out` null, counted, nothing handed out.
    #[test]
    fn untranslatable_stage_is_not_implemented() {
        let (vs_print, ps_print) = ([0x71; 16], [0x72; 16]);
        known_container("vertex", vs_print, None, 7);
        known_container("pixel", ps_print, None, 8);
        let p = pieces(false, Some(ps_print), vs_print);
        let words = p.words();
        let before = UNTRANSLATED.load(Ordering::Relaxed);
        let mut out = 0x10 as This;
        let seen = std::cell::Cell::new(0);
        let hr = make_with(words.as_ptr() as usize, iid(), &mut out, &|shaders| {
            seen.set(shaders.len());
            false
        });
        assert_eq!(hr, E_NOTIMPL);
        assert!(out.is_null());
        assert_eq!(seen.get(), 2);
        assert!(UNTRANSLATED.load(Ordering::Relaxed) > before);
        // The same description is made when the stages translate.
        let (hr, out) = call(&p);
        assert_eq!(hr, S_OK);
        assert!(!out.is_null());
    }

    /// A translator that panics is a stage that does not translate, not a dead process.
    #[test]
    fn panicking_translator_is_not_implemented() {
        let (vs_print, ps_print) = ([0x73; 16], [0x74; 16]);
        known_container("vertex", vs_print, None, 9);
        known_container("pixel", ps_print, None, 10);
        // The pieces own the buffers the words point at: they must outlive the call.
        let p = pieces(false, Some(ps_print), vs_print);
        let words = p.words();
        let mut out = 0x10 as This;
        let hr = make_with(words.as_ptr() as usize, iid(), &mut out, &|_| panic!("translator bug"));
        assert_eq!(hr, E_NOTIMPL);
        assert!(out.is_null());
    }

    #[test]
    fn t1_vertex_and_pixel_by_the_header_digest() {
        let (vs_print, ps_print) = ([0x11; 16], [0x12; 16]);
        let vs = known_container("vertex", vs_print, None, 1);
        let ps = known_container("pixel", ps_print, None, 2);
        let p = pieces(false, Some(ps_print), vs_print);
        let (hr, out) = call(&p);
        assert_eq!(hr, S_OK);
        assert!(!out.is_null());
        let made = super::super::pipeline(out);
        // A vertex stage then the pixel stage, as a stream lists them: the very containers.
        assert_eq!(made.shaders.len(), 2);
        assert!(Arc::ptr_eq(&made.shaders[0], &vs));
        assert!(Arc::ptr_eq(&made.shaders[1], &ps));
        let g = made.host.graphics.as_deref().expect("a graphics state");
        assert_eq!(g.topology, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE);
        assert_eq!(g.samples.Count, 4);
        assert_eq!(g.sample_mask, 0xffff_fff0);
        assert_eq!(g.targets.NumRenderTargets, 1);
        assert_eq!(g.targets.RTFormats[0], DXGI_FORMAT(28));
        assert_eq!(g.depth_format, DXGI_FORMAT(55));
        assert_eq!(g.rasterizer.CullMode, D3D12_CULL_MODE_BACK);
        assert!(g.rasterizer.FrontCounterClockwise.as_bool());
        // The register holds 8 for a bias of 2 on D16 (x4).
        assert_eq!((g.rasterizer.DepthBias, g.rasterizer.SlopeScaledDepthBias), (2, 2.0));
        assert!(g.depth.DepthEnable.as_bool());
        assert_eq!(g.depth.DepthFunc, D3D12_COMPARISON_FUNC_GREATER_EQUAL);
        let t = g.blend.RenderTarget[0];
        assert!(t.BlendEnable.as_bool());
        assert_eq!((t.SrcBlend, t.DestBlend), (D3D12_BLEND_SRC_ALPHA, D3D12_BLEND_INV_SRC_ALPHA));
        assert_eq!((t.SrcBlendAlpha, t.DestBlendAlpha), (D3D12_BLEND_ONE, D3D12_BLEND_INV_SRC_ALPHA));
        assert_eq!(t.RenderTargetWriteMask, 0xf);
        // The elements, with the order of D3D12_INPUT_ELEMENT_DESC.
        assert_eq!(g.inputs.len(), 2);
        assert_eq!((g.inputs[1].SemanticIndex, g.inputs[1].InputSlot), (1, 0));
        assert_eq!((g.inputs[1].AlignedByteOffset, g.inputs[1].InputSlotClass), (12, D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA));
        assert_eq!(g.inputs[1].InstanceDataStepRate, 3);
        assert_eq!(g.inputs[1].Format, DXGI_FORMAT(16));
        // The same description again makes an equal pipeline: the same key.
        let (hr, again) = call(&p);
        assert_eq!(hr, S_OK);
        assert_eq!(super::super::pipeline(again).host.key(), made.host.key());
    }

    #[test]
    fn t2_mesh_and_pixel_by_the_hash_part() {
        let (ms_print, ps_print) = ([0x21; 16], [0x22; 16]);
        // The header digests are elsewhere: only the HASH parts name the containers.
        let ms = known_container("mesh", [0x91; 16], Some(ms_print), 3);
        let ps = known_container("pixel", [0x92; 16], Some(ps_print), 4);
        let p = pieces(true, Some(ps_print), ms_print);
        let (hr, out) = call(&p);
        assert_eq!(hr, S_OK);
        let made = super::super::pipeline(out);
        assert!(Arc::ptr_eq(&made.shaders[0], &ms));
        assert!(Arc::ptr_eq(&made.shaders[1], &ps));
        let g = made.host.graphics.as_deref().unwrap();
        // A mesh pipeline: the layout is empty, the registers moved by 84 bytes and still read.
        assert!(g.inputs.is_empty());
        assert_eq!(g.rasterizer.CullMode, D3D12_CULL_MODE_BACK);
        assert!(g.blend.RenderTarget[0].BlendEnable.as_bool());
        // Mesh alone (no pixel stage) is a pipeline too.
        let alone = pieces(true, None, ms_print);
        let (hr, out) = call(&alone);
        assert_eq!(hr, S_OK);
        assert_eq!(super::super::pipeline(out).shaders.len(), 1);
    }

    #[test]
    fn t3_a_missing_or_foreign_container_refuses_the_whole_pipeline() {
        let ps_print = [0x32; 16];
        known_container("pixel", ps_print, None, 5);
        // The vertex stage's fingerprint is nowhere.
        let p = pieces(false, Some(ps_print), [0x31; 16]);
        let (hr, out) = call(&p);
        assert_eq!(hr, E_NOTIMPL);
        assert!(out.is_null());
        // A container of another stage under the fingerprint: refused too.
        let p = pieces(false, Some(ps_print), ps_print);
        let (hr, out) = call(&p);
        assert_eq!(hr, E_NOTIMPL);
        assert!(out.is_null());
        // The causes, as the join says them.
        let m = meta([0x31; 16]);
        assert_eq!(join(gr::Hw::Vertex, &m).unwrap_err().0, Cause::NotFound);
        assert_eq!(join(gr::Hw::Vertex, &meta(ps_print)).unwrap_err().0, Cause::StageMismatch);
        assert_eq!(join(gr::Hw::Vertex, &[0u8; 0x20]).unwrap_err().0, Cause::NoFingerprint);
    }

    #[test]
    fn t4_a_fingerprint_the_shape_does_not_name_is_found_by_scan() {
        let print = [0x41; 16];
        let vs = known_container("vertex", print, None, 6);
        // Metadata of a size that is not 0x10 + n * 0x20, with the 0x43 record in the middle.
        let mut m = vec![0u8; 0x68];
        put(&mut m, 0x20, 0x43);
        m[0x24..0x34].copy_from_slice(&print);
        assert!(Arc::ptr_eq(&join(gr::Hw::Vertex, &m).unwrap(), &vs));
        // The header's digest is looked up before the HASH part's: one container, two names.
        let both = known_container("vertex", [0x42; 16], Some([0x43; 16]), 7);
        assert!(Arc::ptr_eq(&join(gr::Hw::Vertex, &meta([0x42; 16])).unwrap(), &both));
        assert!(Arc::ptr_eq(&join(gr::Hw::Vertex, &meta([0x43; 16])).unwrap(), &both));
    }

    /// The refusals of the description's shape, each with `out` null and the cause as counted.
    #[test]
    fn t5_refusals() {
        let print = [0x51; 16];
        known_container("vertex", print, None, 8);
        let good = pieces(false, None, print);
        assert_eq!(call(&good).0, S_OK);
        let refused = |edit: &dyn Fn(&mut [u64; 33])| {
            let p = pieces(false, None, print);
            let mut w = p.words();
            edit(&mut w);
            // Edits to the pieces move nothing: rebuild the words after, then apply the word edits.
            let mut out = 0x10 as This;
            let hr = make(w.as_ptr() as usize, iid(), &mut out);
            assert!(out.is_null());
            hr
        };
        // A block of the fetch stage; a hull stage.
        assert_eq!(refused(&|w| { w[29] = 0x1000; w[30] = 8; w[31] = 0x1000; w[32] = 0x30; }), E_INVALIDARG);
        assert_eq!(refused(&|w| { w[17] = 0x1000; w[18] = 8; }), E_INVALIDARG);
        // The packet: null, too short, too long.
        assert_eq!(refused(&|w| w[1] = 0), E_INVALIDARG);
        assert_eq!(refused(&|w| w[2] = 379), E_INVALIDARG);
        assert_eq!(refused(&|w| w[2] = 521), E_INVALIDARG);
        // The metadata: null, shorter than its header.
        assert_eq!(refused(&|w| w[3] = 0), E_INVALIDARG);
        assert_eq!(refused(&|w| w[4] = 0x4f), E_INVALIDARG);
        // The vertex stage's metadata: smaller than a head and a fingerprint.
        assert_eq!(refused(&|w| w[8 + 4] = 0x20), E_INVALIDARG);
        // The description itself.
        let mut out = 0x10 as This;
        assert_eq!(make(0, iid(), &mut out), E_INVALIDARG);
        assert!(out.is_null());
        // A tag that is not the packet's.
        let mut bad = pieces(false, None, print);
        put(&mut bad.a, 0, 0x1234_5678);
        assert_eq!(call(&bad).0, E_INVALIDARG);
        // A blend D3D12 has no value for: unimplemented, not invalid.
        let mut bad = pieces(false, None, print);
        put(&mut bad.a, 0xd0, 1 << 30 | 11);
        assert_eq!(call(&bad).0, E_NOTIMPL);
        // Culling both faces.
        let mut bad = pieces(false, None, print);
        put(&mut bad.a, 0xa0, 3);
        assert_eq!(call(&bad).0, E_NOTIMPL);
        // Nine targets.
        let mut bad = pieces(false, None, print);
        bad.b[0x25] = 9;
        assert_eq!(call(&bad).0, E_INVALIDARG);
        // A page nobody maps.
        #[cfg(windows)]
        assert_eq!(refused(&|w| w[3] = 0x1000), E_INVALIDARG);
    }

    #[test]
    fn t6_out_null_and_unknown_interface() {
        let print = [0x61; 16];
        known_container("vertex", print, None, 9);
        let p = pieces(false, None, print);
        let words = p.words();
        // A known interface with `out` null: nothing handed out.
        assert_eq!(make(words.as_ptr() as usize, iid(), std::ptr::null_mut()), S_FALSE);
        let unknown: Iid = crate::object::guid(1, 2, 3, [4; 8]);
        let mut out = std::ptr::null();
        assert_eq!(make(words.as_ptr() as usize, &unknown, &mut out), E_NOINTERFACE);
        assert!(out.is_null());
    }

    /// Reads the notes' integer-format rule through the whole path: no blend on an integer target.
    #[test]
    fn t7_state_of_targets_and_masks() {
        let mut p = pieces(false, None, [0; 16]);
        // Three targets: R8G8B8A8, R8_UINT (blend asked, taken away), R16G16B16A16_FLOAT.
        p.b[0x10..0x13].copy_from_slice(&[28, 62, 10]);
        p.b[0x25] = 3;
        put(&mut p.a, 0x78, 0x00f_ffff);
        put(&mut p.a, 0xcc, 0x0000_03f5);
        put(&mut p.a, 0xd4, 0xe501_0504);
        put(&mut p.a, 0xd8, 1 << 30 | 3 << 5 | 2 | 1 << 8 | 1 << 29 | 1 << 16 | 1 << 24);
        let b = gr::decode_state_b(&p.b, gr::ElementOrder::D3d12).unwrap();
        let r = gr::registers(&p.a).unwrap();
        let g = graphics_state(&b, &r).unwrap();
        assert!(g.blend.IndependentBlendEnable.as_bool());
        let t = g.blend.RenderTarget;
        assert_eq!([t[0].RenderTargetWriteMask, t[1].RenderTargetWriteMask, t[2].RenderTargetWriteMask], [5, 0xf, 3]);
        assert!(t[0].BlendEnable.as_bool());
        assert!(!t[1].BlendEnable.as_bool());
        assert!(t[2].BlendEnable.as_bool());
        assert_eq!(t[2].SrcBlend, D3D12_BLEND_SRC_COLOR);
        assert_eq!(t[2].BlendOp, D3D12_BLEND_OP_MAX);
        assert_eq!(g.targets.NumRenderTargets, 3);
        assert_eq!(g.targets.RTFormats[1], DXGI_FORMAT(62));
        // A single target is not independent.
        let b = gr::decode_state_b(&state_b(true), gr::ElementOrder::D3d12).unwrap();
        assert!(!graphics_state(&b, &r).unwrap().blend.IndependentBlendEnable.as_bool());
    }

    /// A target and a depth format the console numbers differently map as the stream path does.
    #[test]
    fn t8_console_formats_become_pc_formats() {
        let mut p = pieces(false, None, [0; 16]);
        p.b[0x24] = 119;
        p.b[0x10] = 120;
        let b = gr::decode_state_b(&p.b, gr::ElementOrder::D3d12).unwrap();
        let r = gr::registers(&p.a).unwrap();
        let g = graphics_state(&b, &r).unwrap();
        assert_eq!(g.depth_format, DXGI_FORMAT(46));
        assert_eq!(g.targets.RTFormats[0], DXGI_FORMAT(47));
    }

    #[test]
    fn t9_no_depth_target_turns_depth_off() {
        let mut p = pieces(false, None, [0; 16]);
        p.b[0x24] = 0;
        let b = gr::decode_state_b(&p.b, gr::ElementOrder::D3d12).unwrap();
        let g = graphics_state(&b, &gr::registers(&p.a).unwrap()).unwrap();
        assert!(!g.depth.DepthEnable.as_bool());
        assert_eq!(g.depth.DepthWriteMask, D3D12_DEPTH_WRITE_MASK_ZERO);
        assert_eq!(g.depth_format, DXGI_FORMAT_UNKNOWN);
    }

    /// With the switch below 3 the method is `unknown_pipeline`: the old answer, `out` null.
    #[test]
    fn t10_off_is_the_old_answer() {
        let mut out = 0x10 as This;
        let hr = crate::device::unknown_pipeline::<0x1c8>(std::ptr::null(), std::ptr::null(), iid(), &mut out);
        assert_eq!(hr, E_NOTIMPL);
        assert!(out.is_null());
        // `deserialize_graphics` itself answers so while the switch is not 3 (the tests never set it).
        let mut out = 0x10 as This;
        if !super::super::deserialized::graphics_enabled() {
            assert_eq!(deserialize_graphics(std::ptr::null(), std::ptr::null(), iid(), &mut out), E_NOTIMPL);
            assert!(out.is_null());
        }
    }
}
