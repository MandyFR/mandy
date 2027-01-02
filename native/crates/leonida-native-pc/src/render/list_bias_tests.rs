//! The depth of shadows is the same to the bit whether their bias is made into the pipeline or set in the list, on the card and on Windows' software device.
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::ahead::name_of;
use super::super::bindings::tests::{Data, VERTEX};
use super::super::created::plain;
use super::super::desc::Pipeline;
use super::super::pack::{Pack, tests::pack};
use super::super::pipelines::{Made, Pipelines, tests::compiled};
use super::super::testgpu::Gpu;
use super::*;

/// Clamps and slopes as a game's shadows have them, for five sizes of a map and four cascades.
fn usual() -> Vec<(i32, f32, f32)> {
    (0..20).map(|n| (0, 0.0006 * (1 + n % 5) as f32, [0.52, 0.91, 1.4, 2.27][n / 5])).collect()
}

fn biased((bias, clamp, slope): (i32, f32, f32), depth: DXGI_FORMAT) -> Graphics {
    let mut g = plain();
    (g.rasterizer.DepthBias, g.rasterizer.DepthBiasClamp, g.rasterizer.SlopeScaledDepthBias) = (bias, clamp, slope);
    g.rasterizer.CullMode = D3D12_CULL_MODE_NONE;
    g.topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE.0;
    g.depth_format = depth;
    g
}

fn shape(g: Graphics) -> Pipeline {
    Pipeline { compute: None, mesh: None, vertex: Some(SLANTED), pixel: None, graphics: Some(g) }
}

#[test]
fn only_a_bias_with_a_clamp_that_a_float_holds_is_the_lists() {
    let of = |bias| of(&biased(bias, DXGI_FORMAT_D16_UNORM)).map(|b| [b.bias, b.clamp, b.slope]);
    assert_eq!(of((0, 0.003, 2.265_625)), Some([0.0, 0.003, 2.265_625]));
    assert_eq!(of((-4, -0.5, 0.0)), Some([-4.0, -0.5, 0.0]));
    assert_eq!(of((1 << 24, 1.0, 0.0)), Some([16_777_216.0, 1.0, 0.0]));
    for stays in [(0, 0.0, 0.0), (1, 0.0, 1.0), (1, -0.0, 1.0), (0, 1.0, 0.0), ((1 << 24) + 1, 1.0, 0.0), (i32::MAX, 1.0, 0.0), (0, f32::NAN, 1.0), (0, 1.0, f32::INFINITY)] {
        assert_eq!(of(stays), None, "{stays:?}");
    }
    let bare = without(biased((3, 0.5, 2.0), DXGI_FORMAT_D16_UNORM).rasterizer);
    assert_eq!((bare.DepthBias, bare.DepthBiasClamp.to_bits(), bare.SlopeScaledDepthBias.to_bits(), bare.CullMode), (0, 0, 0, D3D12_CULL_MODE_NONE));
    let one = |clamp| Bias { bias: 0.0, clamp, slope: 1.0 };
    assert!(one(0.0) != one(-0.0) && one(f32::NAN) == one(f32::NAN), "the list was told bits");
}

const SLANTED: u64 = 0x51;
const SIDE: u32 = 128;

/// Sixty-four triangles beside each other, each with another slope: from ones the clamp cuts to ones that hardly rise, up and down, along and across.
const TRIANGLES: &str = "
    float4 main(uint id : SV_VertexID) : SV_Position {
        uint t = id / 3, c = id % 3;
        float2 corner = float2(c == 1, c == 2);
        float2 at = (float2(t % 8, t / 8) + corner) / 4 - 1;
        float rise = (t & 1 ? 0.37 : -0.37) * exp2(-float(t / 4));
        float across = (t & 2 ? 0.29 : 0.0) * exp2(-float(t / 6));
        return float4(at, 0.5 + 0.007 * (t % 13) + rise * corner.x + across * corner.y, 1);
    }";

fn shapes(name: &str) -> Option<Arc<Pack>> {
    Some(Arc::new(pack(name, &[(SLANTED, 1, 0, Data::of(VERTEX).written(), compiled("vs_6_0", TRIANGLES)?)])))
}

/// A depth target of a grid of squares, `SIDE` texels each.
struct Paper {
    depth: ID3D12Resource,
    view: ID3D12DescriptorHeap,
    heaps: [Option<ID3D12DescriptorHeap>; 2],
    grid: [u32; 2],
}

impl Paper {
    fn new(gpu: &Gpu, format: DXGI_FORMAT, grid: [u32; 2]) -> Paper {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(SIDE * grid[0]),
            Height: SIDE * grid[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            ..Default::default()
        };
        let clear = D3D12_CLEAR_VALUE { Format: format, Anonymous: D3D12_CLEAR_VALUE_0 { DepthStencil: D3D12_DEPTH_STENCIL_VALUE { Depth: 1.0, Stencil: 0 } } };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        // SAFETY: plain creations on a live device.
        unsafe {
            let mut depth: Option<ID3D12Resource> = None;
            gpu.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_DEPTH_WRITE, Some(&clear), &mut depth).unwrap();
            let heap = |kind, flags| gpu.device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 1, Flags: flags, NodeMask: 0 }).unwrap();
            let view = heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, D3D12_DESCRIPTOR_HEAP_FLAG_NONE);
            let heaps = [D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER].map(|kind| Some(heap(kind, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)));
            let depth = depth.unwrap();
            gpu.device.CreateDepthStencilView(&depth, None, view.GetCPUDescriptorHandleForHeapStart());
            Paper { depth, view, heaps, grid }
        }
    }

    /// Clears it and draws the triangles into a square each, one list for all, and reads what is there: the depth's bytes by squares.
    fn draw(&self, gpu: &Gpu, all: &[(Arc<Made>, Graphics)]) -> Vec<Vec<u8>> {
        use crate::d3d::tests::{buffer, mapped, transition};
        // SAFETY: a list of our own that has run when it is read; everything it names outlives it.
        unsafe {
            let (mut place, mut total) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0);
            gpu.device.GetCopyableFootprints(&self.depth.GetDesc(), 0, 1, 0, Some(&mut place), None, None, Some(&mut total));
            let back = buffer(&gpu.device, D3D12_HEAP_TYPE_READBACK, total, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST).unwrap();
            gpu.run(|l| {
                l.SetDescriptorHeaps(&self.heaps);
                let view = self.view.GetCPUDescriptorHandleForHeapStart();
                l.ClearDepthStencilView(view, D3D12_CLEAR_FLAG_DEPTH, 1.0, 0, None);
                l.OMSetRenderTargets(0, None, false, Some(&view));
                l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                let (mut told, mut last) = (Told::default(), None);
                for (i, (made, g)) in all.iter().enumerate() {
                    let [x, y] = [i as u32 % self.grid[0] * SIDE, i as u32 / self.grid[0] * SIDE];
                    l.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: x as f32, TopLeftY: y as f32, Width: SIDE as f32, Height: SIDE as f32, MinDepth: 0.0, MaxDepth: 1.0 }]);
                    l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: x as i32, top: y as i32, right: (x + SIDE) as i32, bottom: (y + SIDE) as i32 }]);
                    // As a recorder does it.
                    if last != Some(Arc::as_ptr(made)) {
                        assert!(made.set(l));
                        l.SetGraphicsRootSignature(made.signature.as_ref());
                        told.forget();
                        last = Some(Arc::as_ptr(made));
                    }
                    if made.listed {
                        let bias = of(g).unwrap();
                        assert!(told.has(bias) || told.tell(l, bias));
                    }
                    l.DrawInstanced(3 * 64, 1, 0, 0);
                }
                l.ResourceBarrier(&[transition(&self.depth, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&back),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: place },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&self.depth),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            });
            let bytes = std::slice::from_raw_parts(mapped(&back).unwrap() as *const u8, total as usize);
            let texel = if self.depth.GetDesc().Format == DXGI_FORMAT_D16_UNORM { 2 } else { 4 };
            let (pitch, row) = (place.Footprint.RowPitch as usize, SIDE as usize * texel);
            let square = |i: usize| {
                let (x, y) = (i % self.grid[0] as usize * row, i / self.grid[0] as usize * SIDE as usize);
                (0..SIDE as usize).flat_map(|n| bytes[(y + n) * pitch + x..][..row].iter().copied()).collect()
            };
            (0..all.len()).map(square).collect()
        }
    }
}

fn made(pipelines: &Pipelines, all: &[Graphics]) -> Vec<(Arc<Made>, Graphics)> {
    all.iter()
        .map(|g| {
            let made = pipelines.get(&shape(g.clone()), false);
            assert!(made.wait(Duration::from_secs(60)).is_some(), "{:?}", made.failed());
            (made, g.clone())
        })
        .collect()
}

/// The usual ones, and some with steps in front, over slopes to both sides of each clamp.
#[test]
fn a_shadow_is_the_same_to_the_bit_with_its_bias_in_the_list() {
    let Some(pack) = shapes("list-bias") else { return };
    for gpu in Gpu::get().into_iter().chain([Gpu::software()]).filter(|gpu| can(&gpu.device)) {
        gpu.complaints();
        let ways = [false, true].map(|on| Pipelines::biased(&gpu.device, pack.clone(), 2, None, on).unwrap());
        for depth in [DXGI_FORMAT_D16_UNORM, DXGI_FORMAT_D32_FLOAT] {
            let steps = [(3, 0.003, 1.0), (-7, -0.002, -1.5), (4096, 0.01, 0.0), (40_000, 0.5, 2.0), (0, 1.0, 0.25)];
            let mut all: Vec<_> = usual().into_iter().chain(steps).map(|bias| biased(bias, depth)).collect();
            // (One the list has no part in, between others.)
            all.insert(7, biased((0, 0.0, 0.0), depth));
            let paper = Paper::new(&gpu, depth, [6, 5]);
            let [own, lists] = [0, 1].map(|way| made(&ways[way], &all));
            let alone: HashSet<_> = lists.iter().filter(|(m, _)| m.listed).map(|(m, _)| Arc::as_ptr(m)).collect();
            assert_eq!((alone.len(), lists.iter().filter(|(m, _)| m.listed).count()), (1, all.len() - 1), "one pipeline for all of them");
            assert!(own.iter().all(|(m, _)| !m.listed));
            let [own, lists] = [own, lists].map(|made| paper.draw(&gpu, &made));
            for (i, (a, b)) in own.iter().zip(&lists).enumerate() {
                let g = &all[i].rasterizer;
                assert!(a == b, "{depth:?}: bias {} clamp {} slope {}: {} bytes differ", g.DepthBias, g.DepthBiasClamp, g.SlopeScaledDepthBias, a.iter().zip(b).filter(|(a, b)| a != b).count());
            }
            // (The test would see it if nobody had set anything.)
            let distinct: HashSet<_> = own.iter().collect();
            assert!(own.iter().enumerate().all(|(i, a)| (i == 7) == (*a == own[7])) && distinct.len() > 20, "{} pictures", distinct.len());
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }
}

#[test]
fn what_differs_in_the_bias_alone_is_one_pipeline_and_the_way_back_has_the_old_names() {
    let (Some(gpu), Some(pack)) = (Gpu::get(), shapes("list-bias-names")) else { return };
    let [before, now] = [false, true].map(|on| Pipelines::biased(&gpu.device, pack.clone(), 0, None, on).unwrap());
    let d16 = DXGI_FORMAT_D16_UNORM;
    let all: Vec<_> = usual().into_iter().map(|bias| shape(biased(bias, d16))).collect();
    let one = now.get(&all[0], false);
    assert!(one.listed);
    assert!(all.iter().all(|of| Arc::ptr_eq(&one, &now.get(of, false)) && now.listed(of) && !before.listed(of)));
    // Another state, the quad mask, and no bias at all are other ones, though all else is the same.
    let mut other = biased(usual()[0], d16);
    other.depth.DepthFunc = D3D12_COMPARISON_FUNC_GREATER;
    let none = shape(biased((0, 0.0, 0.0), d16));
    let others = [now.get(&shape(other), false), now.get(&all[0], true), now.get(&none, false), now.get(&shape(biased((1, 0.0, 1.0), d16)), false)];
    assert!(others.iter().all(|m| !Arc::ptr_eq(&one, m)));
    assert_eq!(others.each_ref().map(|m| m.listed), [true, true, false, false]);
    // Without it each has its own, under the name it always had; and what the list has no part in has that in any case.
    let old: Vec<_> = all.iter().map(|of| before.get(of, false)).collect();
    assert!(old.iter().enumerate().all(|(i, a)| !a.listed && old[..i].iter().all(|b| !Arc::ptr_eq(a, b))));
    assert_eq!(before.kept_as(&none), now.kept_as(&none));
    let names: HashSet<_> = all.iter().map(|of| before.kept_as(of)).chain([now.kept_as(&all[0]), now.kept_as(&none)]).collect();
    assert_eq!(names.len(), all.len() + 2);
    // For the next start it goes by the first that asked, which a list of the engine's descriptions knows.
    assert_eq!((one.said, others[2].said), (name_of(&all[0], false), name_of(&none, false)));
}
