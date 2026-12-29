//! Samplers in programs, and the places the driver gives them (`docs/PC_RENDER.md`, "Samplers in programs").
//!
//! NVIDIA's driver has a table of all different ones, in the order it hears of them, which is when a root signature with one is made. What it compiles
//! has their places in that table in it, and what it compiled is kept from run to run ([`super::compiled`]). In a run with another order such a
//! pipeline reads through other samplers, and nobody says so: a table of colours was read without mixing, and faces had blotches. So a device hears of
//! all that the game's programs have before anything else is made with it, always in the order of [`ORDER`], and they stay ([`take`]).
//!
//! Somebody else may have been first all the same (an overlay, a mod). So one program is kept with the others that reads through every sampler of the
//! list, and has to read what it should before any kept pipeline is used ([`hold`]).
use std::mem::ManuallyDrop;
use std::path::Path;

use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::bindings::StaticSampler;
use crate::d3d::err;

/// The parts of a [`StaticSampler`] one after the other, the decimals as their words.
type Words = [u32; 10];

/// New ones come at the end (of [`WIDE`]), and none ever moves: what is on players' disks was compiled with these places.
const ORDER: [Words; 27] = [
    [0x15, 3, 3, 3, 0, 1, 1, 0, 0, TWELVE],
    [0x15, 1, 1, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x00, 3, 3, 3, 0, 1, 1, 0, 0, TWELVE],
    [0x14, 3, 3, 3, 0, 1, 1, 0, 0, TWELVE],
    [0x95, 4, 4, 3, 0, 1, 4, 2, 0, TWELVE],
    [0x15, 4, 4, 3, 0, 1, 1, 2, 0, TWELVE],
    [0x15, 4, 4, 4, 0, 1, 1, 0, 0, TWELVE],
    [0x00, 1, 1, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x95, 3, 3, 3, 0, 1, 4, 0, 0, TWELVE],
    [0x14, 1, 1, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x55, 1, 1, 1, 0, 4, 1, 0, 0, TWELVE],
    [0x00, 4, 4, 4, 0, 1, 1, 0, 0, TWELVE],
    [0x15, 3, 1, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x14, 1, 1, 4, 0, 1, 1, 0, 0, TWELVE],
    [0x55, 4, 4, 4, 0, 4, 1, 0, 0, TWELVE],
    [0x14, 4, 4, 4, 0, 1, 1, 0, 0, TWELVE],
    [0x55, 3, 3, 3, 0, 4, 1, 0, 0, TWELVE],
    [0x55, 3, 3, 3, 0, 8, 1, 0, 0, TWELVE],
    [0x55, 1, 1, 1, 0xbfc0_0000, 2, 1, 0, 0, TWELVE],
    [0x15, 4, 4, 4, 0, 1, 1, 2, 0, TWELVE],
    [0x15, 1, 1, 1, 0xbf00_0000, 1, 1, 0, 0, TWELVE],
    [0x15, 3, 4, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x15, 4, 4, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x00, 4, 4, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x15, 3, 3, 1, 0, 1, 1, 0, 0, TWELVE],
    [0x15, 2, 2, 2, 0, 1, 1, 0, 0, TWELVE],
    [0x00, 3, 3, 1, 0, 1, 1, 0, 0, TWELVE],
];
/// The anisotropic ones of [`ORDER`] with 16 texels ([`texels`]). They take their places behind it whether they are wanted or not, so the places above
/// stay what they were, and the program that is kept goes on telling of them: whoever comes before these comes before those too. New ones come at the end
/// here as well, and none can go to [`ORDER`] any more. (origin: NOTICE.md)
const WIDE: [Words; 3] = [
    [0x55, 1, 1, 1, 0, 16, 1, 0, 0, TWELVE],
    [0x55, 4, 4, 4, 0, 16, 1, 0, 0, TWELVE],
    [0x55, 3, 3, 3, 0, 16, 1, 0, 0, TWELVE],
];
/// 12.0
const TWELVE: u32 = 0x4140_0000;
/// What each of them reads between the two texels 0 and 1 of the first row, at the upper edge, of a texture whose second row is 1 and 1. (One texel: 1.
/// Mixed: a half, and that with what is past the edge: itself, black, white or the second row.)
const READS: [f32; 27] = [
    0.5, 0.75, 1.0, 0.5, 0.75, 0.75, 0.25, 1.0, 0.5, 0.75, 0.75, 1.0, 0.75, 0.75, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 0.75, 0.25, 0.25, 1.0, 0.5, 0.5, 1.0,
];
const PROBE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sampler_places.dxil"));
/// The program that is kept: a number, and what the driver made of it.
const FILE: &str = "places.bin";

fn words(s: &StaticSampler) -> Words {
    let [u, v, w] = s.address;
    [s.filter, u, v, w, s.lod_bias.to_bits(), s.max_anisotropy, s.comparison, s.border, s.min_lod.to_bits(), s.max_lod.to_bits()]
}

/// The sampler with 16 texels, if it is an anisotropic one of the list. Not the one with a bias of its own (-1.5, in the 22 programs that draw the cracks in
/// car windows): the game asks a finer level than the picture's for it already, and 16 texels would add up to three more.
fn raised(w: Words) -> Words {
    let mut finer = w;
    finer[5] = 16;
    if w[5] > 1 && WIDE.contains(&finer) { finer } else { w }
}

/// How many texels a program's own sampler takes at most. `wide` ([`super::samplers::programs_finer`]): 16 if it is an anisotropic one of the list, as
/// those the engine makes do. The ground and other surfaces are read through such ones, which ask for 4 or 8.
pub(super) fn texels(s: &StaticSampler, wide: bool) -> u32 {
    if wide { raised(words(s))[5] } else { s.max_anisotropy }
}

/// The programs whose plain sampler that goes round gets 16 texels as well; a preparation goes by them. The one that draws the water's surface reads nine
/// textures through it with derivatives. The ripples of far water are fine with it and a smear without (seen on an RTX 3090); that the foam is among them is
/// taken from its name and its reads. (What it reads at a level it names is the same through either.) (origin: NOTICE.md)
pub(super) const PLAIN_TOO: [u64; 1] = [0x87e1_b24c_2ba5_f304];

/// The samplers of program `hash`, `wide` as for [`texels`].
pub(super) fn of_program(hash: u64, samplers: &mut [StaticSampler], wide: bool) {
    if wide && PLAIN_TOO.contains(&hash) {
        samplers.iter_mut().filter(|s| words(s) == ORDER[1]).for_each(|s| (s.filter, s.max_anisotropy) = (0x55, 16));
    }
}

/// Whether each of these has its place in every run, also with more [`texels`]. What has another one is of no use on disk.
pub(super) fn lasting(samplers: &[StaticSampler]) -> bool {
    samplers.iter().map(words).all(|w| ORDER.contains(&w) || WIDE.contains(&w))
}

/// A root signature with these samplers, a texture (`t0`, in a table) and a buffer to write (`u0`). (`number`: with another one it is another
/// signature to the driver.)
fn signature(device: &ID3D12Device, samplers: &[Words], number: u32) -> Result<ID3D12RootSignature, String> {
    let described: Vec<_> = samplers
        .iter()
        .zip(0..)
        .map(|(&[filter, u, v, w, bias, samples, comparison, border, least, most], register)| D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER(filter as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(u as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(v as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(w as i32),
            MipLODBias: f32::from_bits(bias),
            MaxAnisotropy: samples,
            ComparisonFunc: D3D12_COMPARISON_FUNC(comparison as i32),
            BorderColor: D3D12_STATIC_BORDER_COLOR(border as i32),
            MinLOD: f32::from_bits(least),
            MaxLOD: f32::from_bits(most),
            ShaderRegister: register,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        })
        .collect();
    let texture = D3D12_DESCRIPTOR_RANGE1 { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 1, ..Default::default() };
    let parameters = [
        D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER1_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 { NumDescriptorRanges: 1, pDescriptorRanges: &texture } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV, ..Default::default() },
        D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                // (The highest spaces are Windows' own.)
                Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 1, RegisterSpace: number & 0x7fff_ffff, Num32BitValues: 1 },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: parameters.len() as u32,
                pParameters: parameters.as_ptr(),
                NumStaticSamplers: described.len() as u32,
                pStaticSamplers: described.as_ptr(),
                Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
            },
        },
    };
    let what = "a root signature with samplers";
    // SAFETY: all the description points at lives through the call; the blob is read within its size.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        D3D12SerializeVersionedRootSignature(&desc, &mut blob, None).map_err(err(what))?;
        let blob = blob.ok_or("a root signature of no bytes")?;
        device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())).map_err(err(what))
    }
}

/// What keeps the samplers of the list in their places, for as long as it is there.
pub(super) struct Taken {
    _signatures: Vec<ID3D12RootSignature>,
    _read: Vec<(ID3D12RootSignature, ID3D12PipelineState)>,
}

/// Every sampler of the list takes its place, for a device nothing was made with yet. They have it for as long as what comes back is there.
///
/// On Wine a root signature is not enough: vkd3d names its samplers to the driver only with a pipeline that has them, and the driver forgets them with
/// the last such pipeline. So there one that reads through all of [`ORDER`] is made at once, then one with those of [`WIDE`] in it, and both stay.
pub(super) fn take(device: &ID3D12Device) -> Result<Taken, String> {
    let _signatures = in_turn().map(|w| signature(device, &[w], 0)).collect::<Result<_, _>>()?;
    let _read = if crate::panels::on_wine() { on_wine().iter().map(|all| probe(device, all, 0, &[])).collect::<Result<_, _>>()? } else { Vec::new() };
    Ok(Taken { _signatures, _read })
}

/// All that take a place, in the order of their places.
fn in_turn() -> impl Iterator<Item = Words> {
    ORDER.into_iter().chain(WIDE)
}

/// What the programs read through that name them to the driver on Wine: every one of [`in_turn`], each first where its turn is.
fn on_wine() -> [[Words; 27]; 2] {
    [ORDER, ORDER.map(raised)]
}

/// What of all this a preparation goes by: the ones with 16 texels, and [`PLAIN_TOO`].
pub(super) fn mark() -> Vec<u8> {
    WIDE.iter().flatten().flat_map(|w| w.to_le_bytes()).chain(PLAIN_TOO.into_iter().flat_map(u64::to_le_bytes)).collect()
}

/// The program that reads through every sampler of the list (`samplers`: [`ORDER`], or that with 16 texels where they can be), with what the driver made
/// of it before, if that is known.
fn probe(device: &ID3D12Device, samplers: &[Words; 27], number: u32, before: &[u8]) -> Result<(ID3D12RootSignature, ID3D12PipelineState), String> {
    let signature = signature(device, samplers, number)?;
    let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(signature.clone())),
        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: PROBE.as_ptr().cast(), BytecodeLength: PROBE.len() },
        ..Default::default()
    };
    if !before.is_empty() {
        desc.CachedPSO = D3D12_CACHED_PIPELINE_STATE { pCachedBlob: before.as_ptr().cast(), CachedBlobSizeInBytes: before.len() };
    }
    // SAFETY: a description that lives for the call.
    let made = unsafe { device.CreateComputePipelineState(&desc) };
    // SAFETY: the reference taken above, given back once.
    unsafe { ManuallyDrop::drop(&mut desc.pRootSignature) };
    made.inspect(super::ours::pipeline).map(|state| (signature, state)).map_err(err("a pipeline that reads through samplers"))
}

/// Memory for the program: for the processor to write, for it to read, or the card's own.
fn memory(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) }.map_err(err("memory for reading through samplers"))?;
    made.inspect(|made| super::ours::buffer(kind, made, desc.Width)).ok_or_else(|| "no memory for reading through samplers".to_owned())
}

/// What the program reads.
fn read(device: &ID3D12Device, queue: &ID3D12CommandQueue, signature: &ID3D12RootSignature, state: &ID3D12PipelineState) -> Result<[f32; 27], String> {
    const PITCH: u32 = D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;
    let what = "reading through samplers";
    let bytes = |width: u64, flags| D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: width,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let plane = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 2,
        Height: 2,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R32_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    let size = size_of_val(&READS) as u64;
    let rows = memory(device, D3D12_HEAP_TYPE_UPLOAD, &bytes(2 * u64::from(PITCH), D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_GENERIC_READ)?;
    let texture = memory(device, D3D12_HEAP_TYPE_DEFAULT, &plane, D3D12_RESOURCE_STATE_COPY_DEST)?;
    let (unordered, common) = (D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON);
    let written = memory(device, D3D12_HEAP_TYPE_DEFAULT, &bytes(size, unordered), common)?;
    let back = memory(device, D3D12_HEAP_TYPE_READBACK, &bytes(size, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_COPY_DEST)?;
    let turned = |of: &ID3D12Resource, before, after| D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier never releases.
                pResource: unsafe { std::mem::transmute_copy(of) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
        ..Default::default()
    };
    // SAFETY: plain creations; writes and reads within the buffers; one list, run to its end before anything of it goes.
    unsafe {
        let mut at = std::ptr::null_mut();
        rows.Map(0, None, Some(&mut at)).map_err(err(what))?;
        at.cast::<[f32; 2]>().write_unaligned([0.0, 1.0]);
        at.byte_add(PITCH as usize).cast::<[f32; 2]>().write_unaligned([1.0, 1.0]);
        rows.Unmap(0, None);
        let heap = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            ..Default::default()
        };
        let view: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&heap).map_err(err(what))?;
        super::ours::views(device, &view);
        device.CreateShaderResourceView(&texture, None, view.GetCPUDescriptorHandleForHeapStart());
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err(what))?;
        let l: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, state).map_err(err(what))?;
        super::ours::recording(&allocator, &l);
        let place = |of: &ID3D12Resource, kind, what| D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(of), Type: kind, Anonymous: what };
        let laid = D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R32_FLOAT, Width: 2, Height: 2, Depth: 1, RowPitch: PITCH };
        let laid = D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: laid } };
        let whole = D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 };
        let from = place(&rows, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, laid);
        l.CopyTextureRegion(&place(&texture, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, whole), 0, 0, 0, &from, None);
        l.ResourceBarrier(&[turned(&texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)]);
        l.SetDescriptorHeaps(&[Some(view.clone())]);
        l.SetComputeRootSignature(signature);
        l.SetComputeRootDescriptorTable(0, view.GetGPUDescriptorHandleForHeapStart());
        l.SetComputeRootUnorderedAccessView(1, written.GetGPUVirtualAddress());
        l.Dispatch(1, 1, 1);
        l.ResourceBarrier(&[turned(&written, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyBufferRegion(&back, 0, &written, 0, size);
        l.Close().map_err(err(what))?;
        queue.ExecuteCommandLists(&[Some(l.cast().map_err(err(what))?)]);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err(what))?;
        queue.Signal(&fence, 1).map_err(err(what))?;
        // (Without an event the call itself waits.)
        fence.SetEventOnCompletion(1, Default::default()).map_err(err(what))?;
        device.GetDeviceRemovedReason().map_err(err(what))?;
        back.Map(0, None, Some(&mut at)).map_err(err(what))?;
        let read = at.cast::<[f32; 27]>().read_unaligned();
        back.Unmap(0, None);
        super::card::through_with((allocator, l));
        Ok(read)
    }
}

/// Whether what was compiled in the runs before reads through the right samplers in this one: the program in `folder` says so. The first run there
/// compiles it. An error: nothing that is kept there may be used now.
pub(super) fn hold(device: &ID3D12Device, queue: &ID3D12CommandQueue, folder: &Path) -> Result<(), String> {
    let path = folder.join(FILE);
    let kept = std::fs::read(&path).unwrap_or_default();
    let kept = kept.split_first_chunk().map(|(number, blob)| (u32::from_le_bytes(*number), blob)).filter(|(_, blob)| !blob.is_empty());
    // (Refused: by another driver, and then the others begin anew, too.)
    let kept = kept.and_then(|(number, blob)| probe(device, &ORDER, number, blob).ok());
    let new = kept.is_none();
    let (signature, state) = match kept {
        Some(made) => made,
        None => {
            // (A number of its own: the driver finds this in none of its own files, unless it was compiled with these very places.)
            let number = std::time::UNIX_EPOCH.elapsed().map_or(1, |t| (t.as_nanos() / 100) as u32);
            let made = probe(device, &ORDER, number, &[])?;
            // SAFETY: a plain query, read within its size.
            let blob = unsafe {
                let blob = made.1.GetCachedBlob().map_err(err("what was compiled"))?;
                std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
            };
            std::fs::write(&path, [&number.to_le_bytes()[..], &blob].concat()).map_err(|e| format!("{}: {e}", path.display()))?;
            made
        }
    };
    let read = read(device, queue, &signature, &state)?;
    if read == READS {
        return Ok(());
    }
    let wrong = read.iter().zip(&READS).filter(|(a, b)| a != b).count();
    Err(if new {
        format!("{wrong} of {} samplers in a new program do not read what they should: {read:?}", READS.len())
    } else {
        format!("another part of this process (an overlay? a mod?) had samplers before the game's: {wrong} of {} would be others", READS.len())
    })
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use crate::render::compiled;
    use crate::render::pack::{Pack, tests::real};
    use crate::render::testgpu::Gpu;

    const ASKED: &str = "LEONIDA_NATIVE_TEST_PLACES";
    /// Somebody else's samplers.
    const OTHERS: [Words; 2] = [[0x15, 1, 1, 1, 0, 1, 1, 0, 0, 0x4000_0000], [0x15, 4, 4, 4, 0, 1, 1, 0, 0, 0x4000_0000]];

    #[test]
    fn no_sampler_stands_in_the_list_twice() {
        for (i, w) in ORDER.iter().enumerate() {
            assert!(!ORDER[..i].contains(w), "{i}");
        }
        // One place further, and most read something else.
        assert!(READS.windows(2).filter(|p| p[0] != p[1]).count() > 12);
        // And none of the 27 has another place than it had.
        let bytes: Vec<u8> = ORDER.iter().flatten().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(compiled::name(compiled::NAMELESS, &bytes), 0xbe82_b664_9619_0e08_a0ee_1956_a01b_9718);
        let of = |max_lod| StaticSampler { filter: 0x15, address: [3; 3], lod_bias: 0.0, max_anisotropy: 1, comparison: 1, border: 0, min_lod: 0.0, max_lod };
        assert!(lasting(&[]) && lasting(&[of(12.0), of(12.0)]));
        assert!(!lasting(&[of(12.0), of(11.0)]));
    }

    /// Those of the list keep their places: what gets 16 texels stands behind them, in the order in which the list has it.
    #[test]
    fn anisotropic_samplers_in_programs_take_16_texels_and_have_a_place() {
        let of = |&[filter, u, v, w, bias, max_anisotropy, comparison, border, min, max]: &Words| StaticSampler {
            filter,
            address: [u, v, w],
            lod_bias: f32::from_bits(bias),
            max_anisotropy,
            comparison,
            border,
            min_lod: f32::from_bits(min),
            max_lod: f32::from_bits(max),
        };
        let mut wide = Vec::new();
        for w in &ORDER {
            assert_eq!(texels(&of(w), false), w[5], "as the engine wants it");
            let now = raised(*w);
            assert_eq!(texels(&of(w), true), now[5]);
            if w[0] == 0x55 && w[4] == 0 {
                assert_eq!((now[5], &now[..5], &now[6..]), (16, &w[..5], &w[6..]));
                wide.push(now);
            } else {
                assert_eq!(now, *w, "points, plain mixes and those that compare stay, and the one with a bias of its own");
            }
        }
        assert_eq!(wide.len(), 4);
        wide.dedup();
        assert_eq!(wide, WIDE);
        assert!(WIDE.iter().all(|w| !ORDER.contains(w)));
        // One that is in no list keeps what it has: with more it would still have no place.
        let other = StaticSampler { max_lod: 11.0, ..of(&ORDER[10]) };
        assert_eq!(texels(&other, true), 4);
    }

    /// What the version before kept was compiled with the first 27 where they are.
    #[test]
    fn the_driver_hears_of_the_27_first_and_of_all() {
        let all: Vec<Words> = in_turn().collect();
        assert_eq!((all.len(), &all[..27], &all[27..]), (30, &ORDER[..], &WIDE[..]));
        let mut heard: Vec<Words> = Vec::new();
        for w in on_wine().into_iter().flatten() {
            if !heard.contains(&w) {
                heard.push(w);
            }
        }
        assert_eq!(heard, all, "on Wine by what the programs read through");
    }

    /// Prepared with other samplers of 16 texels, or for other programs, is not prepared.
    #[test]
    fn the_mark_has_the_samplers_with_16_texels_and_the_programs() {
        let words: Vec<u8> = WIDE.iter().flatten().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(mark(), [words, PLAIN_TOO.map(u64::to_le_bytes).concat()].concat());
    }

    /// The water's program reads through the plain sampler that goes round. With 16 texels that is one of [`WIDE`].
    #[test]
    fn the_waters_plain_sampler_gets_16_texels_too() {
        let of = |place: usize| {
            let [filter, u, v, w, bias, max_anisotropy, comparison, border, min, max] = ORDER[place];
            let [lod_bias, min_lod, max_lod] = [bias, min, max].map(f32::from_bits);
            StaticSampler { filter, address: [u, v, w], lod_bias, max_anisotropy, comparison, border, min_lod, max_lod }
        };
        let read = |hash, wide| {
            let mut samplers = [0, 1, 2].map(of);
            of_program(hash, &mut samplers, wide);
            assert!(lasting(&samplers), "each has its place");
            samplers.map(|s| words(&s))
        };
        let usual = [ORDER[0], ORDER[1], ORDER[2]];
        assert_eq!(read(PLAIN_TOO[0], true), [ORDER[0], WIDE[0], ORDER[2]]);
        assert_eq!([read(PLAIN_TOO[0], false), read(7, true)], [usual; 2], "turned off, or another program");
    }

    /// On Wine they get their places by a pipeline that reads through them (`take`).
    #[test]
    fn a_program_reads_through_the_samplers_with_16_texels() {
        let Some(gpu) = Gpu::get() else { return };
        let (signature, state) = probe(&gpu.device, &ORDER.map(raised), 0, &[]).expect("a program");
        assert_eq!(read(&gpu.device, &gpu.queue, &signature, &state).expect("what it reads"), READS);
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    #[ignore = "needs a pack (`LEONIDA_NATIVE_TEST_PACK`)"]
    fn the_games_programs_have_no_other_samplers() {
        let pack = Pack::open(&real()).unwrap();
        let mut each = [0; ORDER.len() + WIDE.len()];
        let mut others = std::collections::BTreeMap::<Words, u32>::new();
        let mut programs = 0;
        for (hash, stage) in pack.programs() {
            let Some(found) = pack.find(hash, stage) else { continue };
            programs += 1;
            for w in found.bindings.static_samplers.iter().map(words) {
                match ORDER.iter().chain(&WIDE).position(|o| *o == w) {
                    Some(place) => each[place] += 1,
                    None => *others.entry(w).or_default() += 1,
                }
            }
        }
        println!("{programs} programs; each of the list in so many: {each:?}; others: {others:x?}");
        assert!(others.is_empty());
    }

    /// A process of its own for `what_is_kept_is_used_only_with_the_same_places`: a device's table lasts as long as its process.
    #[test]
    #[ignore = "a part of another test"]
    fn one_run() {
        let Ok(asked) = std::env::var(ASKED) else { return };
        let (others, folder) = asked.split_once(';').unwrap();
        let Some(gpu) = Gpu::get() else { return };
        let _theirs = (others == "first").then(|| OTHERS.map(|w| signature(&gpu.device, &[w], 0).expect("another's root signature")));
        let _places = take(&gpu.device).expect("the places");
        let began = std::time::Instant::now();
        let held = hold(&gpu.device, &gpu.queue, Path::new(folder));
        println!("HELD {held:?} after {:.1} ms", began.elapsed().as_secs_f64() * 1000.0);
        // (Direct3D says itself that it cannot do anything with nonsense.)
        let complaints: Vec<_> = gpu.complaints().into_iter().filter(|c| others != "nonsense" || !c.contains("could not be understood")).collect();
        assert_eq!(complaints, Vec::<String>::new());
    }

    /// A process of its own for `what_is_kept_with_16_texels_is_good_in_the_next_run`.
    #[test]
    #[ignore = "a part of another test"]
    fn one_run_with_16_texels() {
        let Ok(file) = std::env::var(ASKED) else { return };
        let Some(gpu) = Gpu::get() else { return };
        let _places = take(&gpu.device).expect("the places");
        let kept = std::fs::read(&file).unwrap_or_default();
        // (Samplers of others that come later, as an upscaler's do. They mix nothing.)
        let _theirs = (!kept.is_empty()).then(|| [1f32, 2.0, 3.0, 4.0].map(|max| signature(&gpu.device, &[[0, 1, 1, 1, 0, 1, 1, 0, 0, max.to_bits()]], 0).expect("another's root signature")));
        let (signature, state) = probe(&gpu.device, &ORDER.map(raised), 1, &kept).expect("a program");
        println!("READ {:?}", read(&gpu.device, &gpu.queue, &signature, &state).expect("what it reads") == READS);
        if kept.is_empty() {
            // SAFETY: a plain query, read within its size.
            let blob = unsafe {
                let blob = state.GetCachedBlob().unwrap();
                std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec()
            };
            std::fs::write(&file, blob).unwrap();
        }
    }

    #[test]
    fn what_is_kept_with_16_texels_is_good_in_the_next_run() {
        if Gpu::get().is_none() {
            return;
        }
        let file = std::env::temp_dir().join(format!("leonida-native-places-16-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&file);
        for run in ["compiled", "kept"] {
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "render::sampler_places::tests::one_run_with_16_texels", "--ignored", "--nocapture"])
                .env(ASKED, &file)
                .output()
                .expect("a process");
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(out.status.success() && said.contains("READ true"), "{run}: {said}{}", String::from_utf8_lossy(&out.stderr));
        }
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn what_is_kept_is_used_only_with_the_same_places() {
        if Gpu::get().is_none() {
            return;
        }
        let folder = std::env::temp_dir().join(format!("leonida-native-places-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let run = |others: &str| {
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "render::sampler_places::tests::one_run", "--ignored", "--nocapture"])
                .env(ASKED, format!("{others};{}", folder.display()))
                .output()
                .expect("a process");
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(out.status.success(), "{said}{}", String::from_utf8_lossy(&out.stderr));
            let held = said.lines().find_map(|l| l.split_once("HELD ")).unwrap_or_else(|| panic!("{said}")).1.to_owned();
            println!("others {others}: {held}");
            held
        };
        assert!(run("none").starts_with("Ok"), "compiled");
        assert!(run("none").starts_with("Ok"), "kept");
        // (Other makers' cards have no such table, and it holds there, too.)
        let mixed = run("first");
        assert!(mixed.contains("had samplers before the game's") || mixed.starts_with("Ok"), "{mixed}");
        assert!(run("none").starts_with("Ok"), "and it is still good");
        std::fs::write(folder.join(FILE), b"nonsense").unwrap();
        assert!(run("nonsense").starts_with("Ok"), "refused, and made anew");
        assert!(run("none").starts_with("Ok"), "kept again");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
