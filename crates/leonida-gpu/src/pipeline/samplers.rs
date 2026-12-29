//! Static samplers given to NVIDIA's driver in one order in every run.
//!
//! The driver gives each distinct static sampler a place in a table of the
//! device's when a root signature with it is made, first come first served,
//! and a compiled pipeline holds its samplers' places. So does its cached
//! blob (`super::blobs`), and the driver takes the blob in a later run
//! whatever the places are then: the pipeline samples through other samplers,
//! with no error. The pipeline workers' order differs from run to run, so a
//! first start was right and the next ones showed blocky shadows and dark
//! skin (gamingwithhomie/leonida #1554, #1607; Linux: #1007).
//!
//! Measured on an RTX 5080, driver 617.42: a compute pipeline loaded from its
//! blob read 0.800 for 0.500 with one to thirty other samplers made before
//! its own, and 0.500 with its samplers made first in a fixed order.
//!
//! So the title's samplers ([`TITLE`]) are made right after the device, in
//! the table's order, and kept ([`prime`]). The places are part of a blob's
//! name ([`places`]): blobs written before this are not read.
//!
//! So is a [`GENERATION`]: blobs with static samplers written before it
//! (leonida 1.2.2 to 1.2.6-rc.1, whose names had none) are not read either, and
//! their pipelines are compiled again, once, in the same order and places.
//! Only leonida's own blob names change: the serialized root signatures stay
//! byte for byte the same, so the driver's own shader cache still serves
//! what it holds, and pipelines without static samplers, AMD and Intel
//! are as before.
//!
//! Under Wine NVIDIA's Linux driver gives a sampler its place when the first pipeline with it is made, so a pipeline is
//! made for each too ([`Claim`]). Measured on an RTX 3060, driver 620.85.02, GE-Proton11-16, with vkd3d-proton's
//! descriptor heaps: the places are part of the key the driver finds a blob by, so with other places nothing was drawn
//! wrong, but the pipeline was compiled again at every load. Of 950 blobs written by one run, the 729 without static
//! samplers had the same key in every run and the 221 with them hardly ever. 964 pipelines loaded by a later run in
//! another order: 167 s of work before this, 29 of them over 1 s, the longest 11.5 s; 25 s with it, the longest 0.6 s.
//!
//! The same idea as Darner's static sampler order (TrustNo1/Darner,
//! GPL-3.0-or-later) and its Wine version in mandy/leonida #1008.

use std::borrow::Cow;
use std::sync::{Mutex, OnceLock};

use leonida_shader::emit::StaticSampler;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4};

/// Filter, the three address modes, LOD bias (bits), anisotropy, comparison,
/// border, least and greatest LOD (bits).
type Words = [u32; 10];

/// Every static sampler of the title's shaders and of `shaders/replace`, then
/// the anisotropic ones at 16 to 1 ([`given`]), made whether they are wanted
/// or not.
/// Append only: an entry's index is its place, which blobs are named by.
const TITLE: [Words; 28] = [
    [0x15, 0x3, 0x3, 0x3, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x1, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x3, 0x3, 0x3, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x14, 0x3, 0x3, 0x3, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x95, 0x4, 0x4, 0x3, 0x0, 0x1, 0x4, 0x2, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x3, 0x0, 0x1, 0x1, 0x2, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x1, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x95, 0x3, 0x3, 0x3, 0x0, 0x1, 0x4, 0x0, 0x0, 0x41400000],
    [0x14, 0x1, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x1, 0x1, 0x1, 0x0, 0x4, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x3, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x14, 0x1, 0x1, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x4, 0x4, 0x4, 0x0, 0x4, 0x1, 0x0, 0x0, 0x41400000],
    [0x14, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x3, 0x3, 0x3, 0x0, 0x4, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x3, 0x3, 0x3, 0x0, 0x8, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x1, 0x1, 0x1, 0xbfc00000, 0x2, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x4, 0x0, 0x1, 0x1, 0x2, 0x0, 0x41400000],
    [0x15, 0x1, 0x1, 0x1, 0xbf000000, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x3, 0x4, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x4, 0x4, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x0, 0x4, 0x4, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x15, 0x3, 0x3, 0x1, 0x0, 0x1, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x1, 0x1, 0x1, 0x0, 0x10, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x4, 0x4, 0x4, 0x0, 0x10, 0x1, 0x0, 0x0, 0x41400000],
    [0x55, 0x3, 0x3, 0x3, 0x0, 0x10, 0x1, 0x0, 0x0, 0x41400000],
];

/// Part of the name of every blob with static samplers ([`places`]). Bumped
/// when a release must pass over the blobs with static samplers written
/// before it on native Windows NVIDIA, without touching the serialized root
/// signatures or the driver's own shader cache. The old blobs stay on disk
/// under names no longer asked for.
const GENERATION: u32 = 1;

/// The samplers made, by place, and their root signatures: kept, so that the
/// driver keeps the places.
struct Made {
    samplers: Vec<Words>,
    _roots: Vec<ID3D12RootSignature>,
    /// Under Wine, a pipeline for each ([`Claim`]).
    claims: Vec<ID3D12PipelineState>,
}

// SAFETY: D3D12 objects are free-threaded; these are only held.
unsafe impl Send for Made {}

/// Set by [`prime`] where the order matters (NVIDIA, on Windows and under Wine).
static MADE: OnceLock<Mutex<Made>> = OnceLock::new();

/// Makes the title's samplers in their order. Called right after the device
/// is made, before anything else has a static sampler.
pub(crate) fn prime(device: &ID3D12Device) {
    if !nvidia(device) {
        return;
    }
    let claim = match crate::host::on_wine().then(Claim::new).transpose() {
        Ok(claim) => claim,
        Err(e) => {
            // The names are then without places, as where the order does not matter.
            tracing::warn!(error = %e, "static samplers: no shader to claim their places with, pipelines with any may be compiled at every start");
            return;
        }
    };
    let mut roots = Vec::with_capacity(TITLE.len());
    let mut pipelines = Vec::new();
    let made = each(|w| {
        let root = root_with(device, w)?;
        if let Some(claim) = &claim {
            pipelines.push(claim.pipeline(device, &root, w)?);
        }
        roots.push(root);
        Ok(())
    });
    let samplers = match made {
        Ok(samplers) => samplers,
        Err((w, e)) => {
            // The places after it would be off: [`places`] then names
            // every blob for this run alone.
            tracing::warn!(error = %e, sampler = ?w, "static samplers: one was refused, pipelines with any are not kept");
            let _ = MADE.set(Mutex::new(Made { samplers: Vec::new(), _roots: roots, claims: Vec::new() }));
            return;
        }
    };
    tracing::info!(samplers = roots.len(), pipelines = pipelines.len(), "static samplers: made first, in a fixed order (NVIDIA)");
    let _ = MADE.set(Mutex::new(Made { samplers, _roots: roots, claims: pipelines }));
}

/// Has `make` make each of [`TITLE`], in the order of their places: those
/// made, by place, or the one it refused.
fn each(mut make: impl FnMut(&Words) -> windows::core::Result<()>) -> Result<Vec<Words>, (Words, windows::core::Error)> {
    let mut made = Vec::with_capacity(TITLE.len());
    for w in &TITLE {
        make(w).map_err(|e| (*w, e))?;
        made.push(*w);
    }
    Ok(made)
}

/// Whether the samplers have their places under Wine: the names of the blobs with static samplers hold them there,
/// which those of 2.2.0 did not ([`super::precompile::naming`]). To be asked with the device made.
pub(crate) fn claimed() -> bool {
    MADE.get().is_some_and(|made| !made.lock().unwrap_or_else(|e| e.into_inner()).claims.is_empty())
}

/// The static samplers of program `hash` as its root signature has them: the
/// anisotropic ones at 16 to 1 like those the title makes, unless that is
/// off (`crate::sampler::aniso_16_in_shaders`). (origin: docs/credits.md)
pub(crate) fn given<'a>(hash: &str, stage: &str, samplers: &'a [StaticSampler]) -> Cow<'a, [StaticSampler]> {
    at_16(hash, stage, samplers, crate::sampler::aniso_16_in_shaders())
}

/// The programs whose plain sampler that wraps goes to 16 to 1 as well. Part
/// of what the names say (`super::precompile::naming`).
/// `PS_ResolveWaterSurface` reads nine textures through it with derivatives.
/// The ripples of far water are fine with it and a smear without (seen on an
/// RTX 3090 in the native version); that the foam is among them is taken from
/// its name and reads.
/// (What it reads at a level it names is the same through either.)
/// (origin: docs/credits.md)
pub(super) const PLAIN_TOO: [&str; 1] = ["87e1b24c2ba5f304"];

/// One whose 16 to 1 is not in [`TITLE`] keeps its ratio: it would have no
/// place that lasts. The one with a bias of its own (-1.5, in the 22 programs
/// that draw the cracks in car windows) is left out for that: the title asks a
/// finer level than the picture's for it already, and 16 to 1 would add up to
/// three more. So do those of compute programs: they read through them
/// at a level they name, where the ratio changes nothing, and some are the
/// longest of all to compile.
fn at_16<'a>(hash: &str, stage: &str, samplers: &'a [StaticSampler], on: bool) -> Cow<'a, [StaticSampler]> {
    let raised = |s: &StaticSampler| {
        if words(s) == TITLE[1] && PLAIN_TOO.contains(&hash) {
            return StaticSampler { filter: 0x55, max_anisotropy: 16, ..*s };
        }
        let finer = StaticSampler { max_anisotropy: 16, ..*s };
        if s.max_anisotropy > 1 && TITLE.contains(&words(&finer)) { finer } else { *s }
    };
    if on && stage != "compute" { samplers.iter().map(raised).collect::<Vec<_>>().into() } else { samplers.into() }
}

/// What [`given`] changes, in what says which names a list was made with
/// (`super::precompile::naming`): the samplers raised to, and [`PLAIN_TOO`].
pub(super) fn mark() -> Vec<u8> {
    let finer = TITLE[25..].iter().flatten().flat_map(|w| w.to_le_bytes());
    finer.chain(PLAIN_TOO.concat().into_bytes()).collect()
}

/// What the name of a blob takes besides its root signature: the places of
/// its samplers. Empty without samplers and where the order does not matter.
/// For a sampler not in [`TITLE`] the place is this run's own, and so is the
/// name: a later run never reads the blob. Call before the root signature is
/// made.
pub(crate) fn places(device: &ID3D12Device, samplers: &[StaticSampler]) -> Vec<u8> {
    let Some(made) = MADE.get().filter(|_| !samplers.is_empty()) else {
        return Vec::new();
    };
    let mut made = made.lock().unwrap_or_else(|e| e.into_inner());
    let Made { samplers: list, _roots: roots, .. } = &mut *made;
    places_in(
        list,
        samplers,
        run,
        |w| match root_with(device, w) {
            Ok(root) => roots.push(root),
            Err(e) => tracing::warn!(error = %e, "static samplers: refused"),
        },
    )
}

/// [`places`] without the device: looks each sampler up in `made` (the
/// samplers made, by place), appends one not there and calls `unlisted` with
/// it to make it, and gives the bytes of [`encode`]. `run` is asked only for
/// a sampler whose place is not its index in [`TITLE`].
fn places_in(
    made: &mut Vec<Words>,
    samplers: &[StaticSampler],
    run: impl Fn() -> u128,
    mut unlisted: impl FnMut(&Words),
) -> Vec<u8> {
    let mut places = Vec::with_capacity(samplers.len());
    for s in samplers {
        let w = words(s);
        let place = made.iter().position(|m| *m == w).unwrap_or_else(|| {
            tracing::warn!(sampler = ?w, "static samplers: one not in the list, its pipelines are compiled at every start");
            unlisted(&w);
            made.push(w);
            made.len() - 1
        });
        places.push((place as u32, (TITLE.get(place) != Some(&w)).then(&run)));
    }
    encode(&places)
}

/// The bytes [`places`] gives: the [`GENERATION`], then each place, followed
/// by this run's number for one not in [`TITLE`]. Nothing for no places.
fn encode(places: &[(u32, Option<u128>)]) -> Vec<u8> {
    if places.is_empty() {
        return Vec::new();
    }
    let mut name = b"sampler places".to_vec();
    name.extend(GENERATION.to_le_bytes());
    for &(place, run) in places {
        name.extend(place.to_le_bytes());
        if let Some(run) = run {
            name.extend(run.to_le_bytes());
        }
    }
    name
}

/// A number of this run's own.
fn run() -> u128 {
    static RUN: OnceLock<u128> = OnceLock::new();
    *RUN.get_or_init(|| std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_nanos()) ^ u128::from(std::process::id()) << 96)
}

fn nvidia(device: &ID3D12Device) -> bool {
    // SAFETY: plain calls on live objects.
    unsafe {
        CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid()))
            .and_then(|a| a.GetDesc1())
            .is_ok_and(|d| d.VendorId == 0x10de)
    }
}

fn words(s: &StaticSampler) -> Words {
    let [u, v, w] = s.address;
    [
        s.filter,
        u,
        v,
        w,
        s.mip_lod_bias.to_bits(),
        s.max_anisotropy,
        s.comparison,
        s.border,
        s.min_lod.to_bits(),
        s.max_lod.to_bits(),
    ]
}

/// Under Wine a root signature alone gives its samplers no place: with descriptor heaps vkd3d-proton only writes them
/// down and hands them to the driver with each pipeline (`pEmbeddedSampler`), so the driver places a sampler when the
/// first pipeline with it is made. These are the shaders of a small pipeline for each, made in the same order.
struct Claim {
    plain: Vec<u8>,
    comparison: Vec<u8>,
}

impl Claim {
    fn new() -> windows::core::Result<Self> {
        use windows::core::s;
        const PLAIN: &str = "Texture2D<float4> t : register(t0); SamplerState s : register(s0); \
            RWByteAddressBuffer o : register(u0); \
            [numthreads(1, 1, 1)] void main() { o.Store4(0, asuint(t.SampleLevel(s, float2(0.5, 0.5), 0))); }";
        const COMPARISON: &str = "Texture2D<float> t : register(t0); SamplerComparisonState s : register(s0); \
            RWByteAddressBuffer o : register(u0); \
            [numthreads(1, 1, 1)] void main() { o.Store(0, asuint(t.SampleCmpLevelZero(s, float2(0.5, 0.5), 0.5))); }";
        Ok(Self {
            plain: crate::host::compile(PLAIN, s!("main"), s!("cs_5_1"))?,
            comparison: crate::host::compile(COMPARISON, s!("main"), s!("cs_5_1"))?,
        })
    }

    /// The pipeline that samples through `w`, the static sampler of `root`.
    fn pipeline(&self, device: &ID3D12Device, root: &ID3D12RootSignature, w: &Words) -> windows::core::Result<ID3D12PipelineState> {
        // D3D12_FILTER_REDUCTION_TYPE_COMPARISON, in the filter's bits 7 and 8.
        let code = if w[0] >> 7 & 3 == 1 { &self.comparison } else { &self.plain };
        // SAFETY: the root signature and the code are borrowed for the call and outlive it.
        unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
        }
    }
}

/// A root signature with the one static sampler `w`, and room for a [`Claim`]'s texture and buffer.
fn root_with(device: &ID3D12Device, w: &Words) -> windows::core::Result<ID3D12RootSignature> {
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER(w[0] as i32),
        AddressU: D3D12_TEXTURE_ADDRESS_MODE(w[1] as i32),
        AddressV: D3D12_TEXTURE_ADDRESS_MODE(w[2] as i32),
        AddressW: D3D12_TEXTURE_ADDRESS_MODE(w[3] as i32),
        MipLODBias: f32::from_bits(w[4]),
        MaxAnisotropy: w[5],
        ComparisonFunc: D3D12_COMPARISON_FUNC(w[6] as i32),
        BorderColor: D3D12_STATIC_BORDER_COLOR(w[7] as i32),
        MinLOD: f32::from_bits(w[8]),
        MaxLOD: f32::from_bits(w[9]),
        ShaderRegister: 0,
        RegisterSpace: 0,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let texture = D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 1, ..Default::default() };
    let params = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &texture },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let mut desc = D3D12_ROOT_SIGNATURE_DESC { NumStaticSamplers: 1, pStaticSamplers: &sampler, ..Default::default() };
    // On Windows the sampler alone.
    if crate::host::on_wine() {
        desc.NumParameters = params.len() as u32;
        desc.pParameters = params.as_ptr();
    }
    // SAFETY: the description points at `sampler`, `params` and `texture`, which live through the
    // call; the blob is read before it is released.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
        let blob = blob.ok_or_else(windows::core::Error::empty)?;
        let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        device.CreateRootSignature(0, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampler(w: &Words) -> StaticSampler {
        StaticSampler {
            filter: w[0],
            address: [w[1], w[2], w[3]],
            mip_lod_bias: f32::from_bits(w[4]),
            max_anisotropy: w[5],
            comparison: w[6],
            border: w[7],
            min_lod: f32::from_bits(w[8]),
            max_lod: f32::from_bits(w[9]),
        }
    }

    #[test]
    fn the_titles_samplers_are_distinct() {
        let distinct: std::collections::HashSet<_> = TITLE.iter().collect();
        assert_eq!(distinct.len(), TITLE.len());
    }

    /// What is on players' disks was compiled with these places, and is named by them.
    #[test]
    fn the_first_25_places_stay() {
        let bytes: Vec<u8> = TITLE[..25].iter().flatten().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(&blake3::hash(&bytes).to_hex()[..16], "1efb4de7fa24dc95");
    }

    /// The driver hears of them by place, of all of them, and those before one that is refused are no list.
    #[test]
    fn each_is_made_in_the_order_of_its_place() {
        let mut heard = Vec::new();
        let made = each(|w| {
            heard.push(*w);
            Ok(())
        });
        let made = made.unwrap();
        assert!(heard == TITLE && made == TITLE);
        let refused = each(|w| if *w == TITLE[26] { Err(windows::core::Error::empty()) } else { Ok(()) });
        assert_eq!(refused.unwrap_err().0, TITLE[26]);
    }

    /// A list made with other samplers at 16 to 1, or for other programs, is gone over again.
    #[test]
    fn the_mark_has_the_samplers_at_16_and_the_programs() {
        let words: Vec<u8> = TITLE[25..].iter().flatten().flat_map(|w| w.to_le_bytes()).collect();
        let mark = mark();
        assert!(words.len() == 120 && mark.windows(120).any(|m| m == words));
        assert!(mark.ends_with(PLAIN_TOO.concat().as_bytes()));
    }

    /// The shaders' anisotropic samplers at 16 to 1 are listed behind the title's own, so each has a place in every run
    /// and none of those before it moves.
    #[test]
    fn the_anisotropic_ones_go_to_16_behind_the_others() {
        let mut raised = Vec::new();
        for w in &TITLE[..25] {
            let own = [sampler(w)];
            assert_eq!(*at_16("", "pixel", &own, false), own, "turned off: as the title has it");
            let now = words(&at_16("", "pixel", &own, true)[0]);
            assert_eq!(*at_16("", "compute", &own, true), own, "read at a level of its own alone");
            if w[0] == 0x55 && w[4] == 0 {
                assert_eq!((now[5], &now[..5], &now[6..]), (16, &w[..5], &w[6..]));
                raised.push(now);
            } else {
                assert_eq!(now, *w, "point, linear and comparison ones stay, and the one with a bias of its own");
            }
        }
        assert_eq!(raised.len(), 4);
        raised.dedup();
        assert_eq!(raised, TITLE[25..], "two of them are one at 16 to 1");
        // One that would have no place in every run keeps its ratio.
        let other = StaticSampler { max_lod: 11.0, ..sampler(&TITLE[10]) };
        assert_eq!(*at_16("", "pixel", &[other], true), [other]);
    }

    /// The water's program reads through the plain sampler that wraps. At 16 to 1 that is one of the list.
    #[test]
    fn the_water_s_plain_sampler_goes_to_16_too() {
        let own = [0, 1, 2].map(|place: usize| sampler(&TITLE[place]));
        let at = |hash: &str, on: bool| at_16(hash, "pixel", &own, on).iter().map(|s| TITLE.iter().position(|t| *t == words(s))).collect::<Vec<_>>();
        assert_eq!(at(PLAIN_TOO[0], true), [Some(0), Some(25), Some(2)], "those that clamp or mix nothing stay");
        assert_eq!(at(PLAIN_TOO[0], false), [Some(0), Some(1), Some(2)], "turned off");
        assert_eq!(at("0123456789abcdef", true), [Some(0), Some(1), Some(2)], "another program");
    }

    /// A blob written by leonida 1.2.2 to 1.2.6-rc.1 was named by
    /// `"sampler places"` and the places alone. With the [`GENERATION`] after
    /// the tag, the same root signature names another blob, so those are
    /// never read; a blob with no static samplers keeps its name. (The old
    /// bytes cannot come back either: under one root signature the sampler
    /// count is the same, so the new bytes are 4 longer for every stage with
    /// samplers than old ones without a run's number, and those with one were
    /// never read.)
    #[test]
    fn generation_passes_over_earlier_blobs() {
        let root = b"a serialized root signature".as_slice();
        let named = |places: &[u8]| super::super::library::name("compute", &[root, places].concat(), &[b"code"], "");
        for place in [0u32, 1, 7, 24] {
            let before = [b"sampler places".as_slice(), &place.to_le_bytes()].concat();
            let now = encode(&[(place, None)]);
            assert_eq!(now, [b"sampler places".as_slice(), &GENERATION.to_le_bytes(), &place.to_le_bytes()].concat());
            assert_ne!(now, before);
            assert_ne!(named(&now), named(&before));
        }
        let two = encode(&[(3, None), (5, None)]);
        assert_ne!(two, [b"sampler places".as_slice(), &3u32.to_le_bytes(), &5u32.to_le_bytes()].concat());
        assert_eq!(encode(&[(3, Some(9))]).len(), 14 + 4 + 4 + 16);
        assert!(encode(&[]).is_empty());
        assert_eq!(named(&encode(&[])), super::super::library::name("compute", root, &[b"code"], ""));
    }

    /// [`places`] without a device, on the list [`prime`] makes: every
    /// listed sampler gets its index after the [`GENERATION`], so its blob
    /// is named apart from 1.2.2 to 1.2.6-rc.1; one not listed is made once,
    /// appended, and named with this run's number; no samplers, no bytes.
    #[test]
    fn places_lookup_encodes_title_and_unlisted_with_generation() {
        use std::cell::Cell;
        let root = b"a serialized root signature".as_slice();
        let named = |places: &[u8]| super::super::library::name("compute", &[root, places].concat(), &[b"code"], "");
        let tag = |places: &[u32]| {
            let mut bytes = b"sampler places".to_vec();
            bytes.extend(GENERATION.to_le_bytes());
            places.iter().for_each(|p| bytes.extend(p.to_le_bytes()));
            bytes
        };
        let run_id = 0x0123_4567_89ab_cdef_0011_2233_4455_6677u128;
        let runs = Cell::new(0);
        let run = || {
            runs.set(runs.get() + 1);
            run_id
        };
        let made_now = Cell::new(0);
        let mut made = TITLE.to_vec();

        for (i, w) in TITLE.iter().enumerate() {
            let now = places_in(&mut made, &[sampler(w)], run, |_| made_now.set(made_now.get() + 1));
            let before = [b"sampler places".as_slice(), &(i as u32).to_le_bytes()].concat();
            assert_eq!(now, tag(&[i as u32]));
            assert_ne!(now, before);
            assert_ne!(named(&now), named(&before));
        }
        let two = places_in(&mut made, &[sampler(&TITLE[3]), sampler(&TITLE[5])], run, |_| unreachable!());
        assert_eq!(two, tag(&[3, 5]));
        assert_ne!(named(&two), named(&[b"sampler places".as_slice(), &3u32.to_le_bytes(), &5u32.to_le_bytes()].concat()));
        assert_eq!((runs.get(), made_now.get(), made.len()), (0, 0, TITLE.len()));

        let mut other = TITLE[0];
        other[4] = 0.25f32.to_bits();
        let first = places_in(&mut made, &[sampler(&TITLE[2]), sampler(&other)], run, |w| {
            assert_eq!(*w, other);
            made_now.set(made_now.get() + 1);
        });
        let mut own = tag(&[2, TITLE.len() as u32]);
        own.extend(run_id.to_le_bytes());
        assert_eq!(first, own);
        assert_eq!((runs.get(), made_now.get(), made.len(), made[TITLE.len()]), (1, 1, TITLE.len() + 1, other));
        let again = places_in(&mut made, &[sampler(&TITLE[2]), sampler(&other)], run, |_| unreachable!());
        assert_eq!(again, first);
        assert_eq!((runs.get(), made.len()), (2, TITLE.len() + 1));

        let none = places_in(&mut made, &[], run, |_| unreachable!());
        assert!(none.is_empty());
        assert_eq!(runs.get(), 2);
        assert_eq!(named(&none), super::super::library::name("compute", root, &[b"code"], ""));
    }

    /// Needs an NVIDIA card, where [`prime`] makes the
    /// list: every listed sampler is accepted and has its index as its place;
    /// one not listed gets a name of this run's own. Skipped elsewhere.
    #[test]
    #[ignore = "needs an NVIDIA card"]
    fn places_are_the_lists() {
        let device = &crate::host::host().expect("a device").device;
        if !nvidia(device) {
            eprintln!("not NVIDIA, static samplers are not primed; skipped");
            return;
        }
        assert_eq!(MADE.get().expect("primed").lock().unwrap()._roots.len(), TITLE.len(), "all are held");
        for (i, w) in TITLE.iter().enumerate() {
            let name = places(device, &[sampler(w)]);
            assert_eq!(
                name,
                [b"sampler places".as_slice(), &GENERATION.to_le_bytes(), &(i as u32).to_le_bytes()].concat()
            );
        }
        let mut other = TITLE[0];
        other[4] = 0.25f32.to_bits();
        let name = places(device, &[sampler(&other)]);
        assert_eq!(name.len(), 14 + 4 + 4 + 16);
        assert_eq!(name, places(device, &[sampler(&other)]));
        assert!(places(device, &[]).is_empty());
    }
}
