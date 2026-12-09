//! `LEONIDA_AMBIENT_DEPTH_AWARE` ([`super::Aware`]): off, the passes compile to what they did before; on, a
//! cell of the estimate takes the places at its own depth and leaves out what lies behind it.

use super::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC};

/// The passes' text before the depth-aware parts were added, as it was on `beta` 09c58bec7e.
///
/// When the ambient shader is changed later, this test fails. Do not just copy the new text here: that keeps it
/// green without proving anything. Change this copy the same way (with the change outside the `#ifdef` parts), so
/// the test still shows that, with the switch off, the shader compiles to the code it would have without the
/// depth-aware parts.
const BEFORE: &str = include_str!("source_before.hlsl");

/// Every pass, by its part and entry.
const PASSES: [(&str, &[u8]); 7] = [
    ("KEEP", b"keep\0"),
    ("KEEP", b"mean\0"),
    ("PLACE", b"place\0"),
    ("GATHER", b"gather\0"),
    ("RAISE", b"raise\0"),
    ("AIR", b"clear_air\0"),
    ("REFLECT", b"guard_reflect\0"),
];

fn entry(name: &'static [u8]) -> windows::core::PCSTR {
    windows::core::PCSTR(name.as_ptr())
}

#[test]
fn settings() {
    let both = Aware { depth: true, grid: true };
    assert_eq!(parse_aware(""), Aware::OFF);
    assert_eq!(parse_aware("0"), Aware::OFF);
    assert_eq!(parse_aware("off"), Aware::OFF);
    assert_eq!(parse_aware("false"), Aware::OFF);
    // `1` is depth alone: grid's cost only when asked for by name.
    assert_eq!(parse_aware("1"), Aware { depth: true, grid: false });
    assert_eq!(parse_aware("true"), Aware { depth: true, grid: false });
    assert_eq!(parse_aware(" ALL "), both);
    assert_eq!(parse_aware("depth"), Aware { depth: true, grid: false });
    assert_eq!(parse_aware("grid"), Aware { depth: false, grid: true });
    assert_eq!(parse_aware("grid, depth"), both);
    assert_eq!(parse_aware("nonsense"), Aware::OFF);
}

#[test]
fn sizes() {
    assert_eq!(Aware::OFF.cell_bytes(), CELL_BYTES);
    assert_eq!(Aware::OFF.cell_groups(), (8, 9));
    assert_eq!(Aware::OFF.defines(), "");
    let fine = Aware { depth: false, grid: true };
    assert_eq!(fine.cell_groups(), (20, 23));
    assert_eq!(fine.cell_bytes(), (2 * 14_400 + 1) * 16);
    // The gather reads the cells 64 at a time.
    assert_eq!(fine.cells() % 64, 0);
    assert_eq!(Aware { depth: true, grid: false }.cell_bytes(), (9 * CELLS + 1) * 16);
}

/// Off, every pass compiles to the same code as from the text before, with every option on and off.
#[test]
fn off_is_the_same_code() {
    for options in [[false; 5], [true; 5]] {
        for (part, name) in PASSES {
            let now = crate::host::compile(&source_aware(part, options, Aware::OFF), entry(name), s!("cs_5_1"));
            let was = crate::host::compile(&source(part, options).replace(SOURCE, BEFORE), entry(name), s!("cs_5_1"));
            let (now, was) = (now.expect("the pass now"), was.expect("the pass before"));
            assert!(!now.is_empty() && now == was, "{part} {options:?}: the code differs");
        }
    }
}

/// Every pass compiles with each part on, alone and together.
#[test]
fn every_part_compiles() {
    for aware in [
        Aware { depth: true, grid: false },
        Aware { depth: false, grid: true },
        Aware { depth: true, grid: true },
    ] {
        for (part, name) in PASSES {
            let compiled = crate::host::compile(&source_aware(part, [false; 5], aware), entry(name), s!("cs_5_1"));
            assert!(compiled.as_ref().is_ok_and(|c| !c.is_empty()), "{part} {aware:?}: {compiled:?}");
        }
    }
}

/// The keep of one cell whose left two columns of places see a bright street 100 m away and the rest a dark
/// car 5 m away, the cell placed at the car: the light it keeps, off and with `depth`.
fn keep_one_cell(aware: Aware) -> Option<[f32; 3]> {
    const W: u32 = 320;
    const H: u32 = 180;
    let host = host()?;
    let pass = make_aware(&host.device, |bytes| host.uav_buffer(bytes), aware).expect("the passes");
    let cells = aware.cells();
    let cell_bytes = aware.cell_bytes();
    let pitch = u64::from(W) * 16;
    let tex_bytes = pitch * u64::from(H);
    let (upload, data) = host.upload_buffer(cell_bytes + tex_bytes)?;
    let back = host.read_back_buffer(16)?;
    let list = host.new_list().ok()?;
    // SAFETY: the mapping holds cell_bytes + tex_bytes; every object lives until the list has run.
    unsafe {
        std::ptr::write_bytes(data, 0, (cell_bytes + tex_bytes) as usize);
        let float = |at: u64, v: f32| data.add(at as usize).cast::<f32>().write_unaligned(v);
        // Cell 0 placed 5 m away.
        float((cells + 1) * 16 + 8, 5.0);
        float((cells + 1) * 16 + 12, 25.0);
        if aware.depth {
            for s in 0..25u64 {
                let z = if s % 5 < 2 { 100.0 } else { 5.0 };
                float((2 * cells + 1) * 16 + s * 4, z);
            }
        }
        // 5x5 texels a cell at 320x180: the street bright, the car dark.
        for y in 0..5u64 {
            for x in 0..5u64 {
                let v = if x < 2 { 10.0 } else { 0.1 };
                for c in 0..3 {
                    float(cell_bytes + y * pitch + x * 16 + c * 4, v);
                }
            }
        }
        let radiance: ID3D12Resource = {
            let mut made: Option<ID3D12Resource> = None;
            host.device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                        Width: u64::from(W),
                        Height: H,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut made,
                )
                .ok()?;
            made?
        };
        let heap: ID3D12DescriptorHeap = host
            .device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .ok()?;
        host.device.CreateUnorderedAccessView(&radiance, None::<&ID3D12Resource>, None, heap.GetCPUDescriptorHandleForHeapStart());
        let l = &list.list;
        l.ResourceBarrier(&[crate::host::transition(&pass.cells, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST)]);
        l.CopyBufferRegion(&pass.cells, 0, &upload, 0, cell_bytes);
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&radiance),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&upload),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: cell_bytes,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        Width: W,
                        Height: H,
                        Depth: 1,
                        RowPitch: pitch as u32,
                    },
                },
            },
        };
        l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        l.ResourceBarrier(&[
            crate::host::transition(&pass.cells, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
            crate::host::transition(&radiance, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
            crate::host::transition(&pass.points, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
        ]);
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        let words = [0u32; WORDS as usize];
        l.SetComputeRoot32BitConstants(0, WORDS, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.SetComputeRootUnorderedAccessView(2, pass.cells.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(3, pass.points.GetGPUVirtualAddress());
        l.SetPipelineState(&pass.keep);
        let (x, y) = aware.cell_groups();
        l.Dispatch(x, y, 1);
        l.ResourceBarrier(&[crate::host::transition(&pass.cells, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyBufferRegion(&back, 0, &pass.cells, 0, 16);
        list.close();
        host.execute(&[&list]);
        host.device.GetDeviceRemovedReason().ok()?;
        let mut mapped = std::ptr::null_mut();
        back.Map(0, None, Some(&mut mapped)).ok()?;
        let got = std::slice::from_raw_parts(mapped.cast::<f32>(), 4);
        let light = [got[0], got[1], got[2]];
        back.Unmap(0, None);
        Some(light)
    }
}

/// Off, the cell keeps the mean of its 25 places, the street's light with the car's (4.06); with `depth`,
/// about the car's own (0.1): the street 95 m behind counts for about a thousandth of a place at the cell's
/// depth.
#[test]
fn a_cell_keeps_the_light_at_its_depth() {
    let Some(off) = keep_one_cell(Aware::OFF) else { return };
    let on = keep_one_cell(Aware { depth: true, grid: false }).expect("the keep with depth");
    for c in 0..3 {
        assert!((off[c] - 4.06).abs() < 1e-3, "off: {off:?}");
        assert!(on[c] < 0.12 && on[c] >= 0.1, "depth: {on:?}");
    }
}
