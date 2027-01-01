//! The forms of the game's mesh programs beside each other on the card: whether they hand on the same, and what each costs.
//!
//! A mesh program can be made with one of the console's lanes in each thread or with several (`pack/crates/leonida-native-shader/src/emit/bitcode/weave.rs`).
//! Its test `the_forms_of_the_games_mesh_programs` writes them; they come from a PC that has the game, so this is run by hand:
//!
//! ```text
//! LEONIDA_NATIVE_TEST_PACK=<render.pack> LEONIDA_NATIVE_TEST_FORMS=<that folder> LEONIDA_NATIVE_TEST_PAIRS=<a file: mesh pixel, a line each>
//! cargo test --release -p leonida-native-pc --lib -- --ignored --nocapture the_card_makes_the_same_of_each_form
//! LEONIDA_NATIVE_TEST_ROUNDS=<n>       how often each form is timed, by turns (60)
//! LEONIDA_NATIVE_TEST_WAITS=<file>;... it stands still while one of these is there: somebody else measures
//! ```
//!
//! What the programs read is made up. Wherever they are led by it there is memory (a buffer of 5 GiB that is the same 16 MiB over and over) and a view
//! (the whole heap is full of them), so no value can lose the card. What the words are changes from round to round ([`KINDS`]): with the ways a
//! program's threads take, what a form is worth changes too, so one is worth something only where it is with all of them. No pixel is drawn.
use std::path::PathBuf;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::desc::Stage;
use super::pack::{Pack, tests::real};
use super::plan::{Plan, Source, WordsAt};
use super::testgpu::{Gpu, committed};
use super::{rootsig, shorter, views};

/// Where the forms that tell write to, and how much for a group (`emit/bitcode/weave/tests.rs`).
const TOLD: u32 = 900_000;
const EACH: u64 = 1 << 20;
const GROUPS: u32 = 16;
/// Views of the stages' own tables.
const OURS: u32 = 700_000;
const LANES: [u32; 3] = [1, 2, 4];
/// The memory that is there, and how far it reaches as the programs see it.
const REAL: u64 = 16 << 20;
const SEEN: u64 = 5 << 30;
const TILE: u64 = 1 << 16;

/// What the programs read, by round: numbers of a few bits, so that reads stay near each other and flags are mostly alike; numbers of a byte; floats
/// with a few small numbers between them; all kinds.
const KINDS: [&str; 4] = ["bits", "bytes", "floats", "all"];

struct Memory {
    samplers: ID3D12DescriptorHeap,
    seen: ID3D12Resource,
    _there: ID3D12Heap,
    heap: ID3D12DescriptorHeap,
    told: ID3D12Resource,
}

impl Memory {
    fn new(gpu: &Gpu) -> Self {
        let d = &gpu.device;
        // SAFETY: plain creations; every tile gets a place inside the heap, and that is done before anything reads.
        unsafe {
            let desc = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: SEEN, Height: 1, DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default() };
            let mut seen: Option<ID3D12Resource> = None;
            d.CreateReservedResource(&desc, D3D12_RESOURCE_STATE_COMMON, None, &mut seen).unwrap();
            let mut there: Option<ID3D12Heap> = None;
            d.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: REAL, Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, ..Default::default() }, &mut there).unwrap();
            let (seen, there) = (seen.unwrap(), there.unwrap());
            let times = (SEEN / REAL) as usize;
            let region = D3D12_TILE_REGION_SIZE { NumTiles: (SEEN / TILE) as u32, ..Default::default() };
            let (flags, first, count) = (vec![D3D12_TILE_RANGE_FLAG_NONE; times], vec![0u32; times], vec![(REAL / TILE) as u32; times]);
            gpu.queue.UpdateTileMappings(&seen, 1, Some(&D3D12_TILED_RESOURCE_COORDINATE::default()), Some(&region), &there, times as u32, Some(flags.as_ptr()), Some(first.as_ptr()), Some(count.as_ptr()), D3D12_TILE_MAPPING_FLAG_NONE);
            gpu.run(|_| ());
            let heap: ID3D12DescriptorHeap = d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: views::SLOTS, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 }).unwrap();
            let samplers: ID3D12DescriptorHeap = d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, NumDescriptors: 1024, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 }).unwrap();
            for n in 0..1024 {
                let at = samplers.GetCPUDescriptorHandleForHeapStart().ptr + n * d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER) as usize;
                let usual = D3D12_TEXTURE_ADDRESS_MODE_WRAP;
                d.CreateSampler(&D3D12_SAMPLER_DESC { AddressU: usual, AddressV: usual, AddressW: usual, MaxLOD: 16.0, ..Default::default() }, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: at });
            }
            let told = committed(d, D3D12_HEAP_TYPE_DEFAULT, EACH * u64::from(GROUPS), D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            let m = Self { samplers, seen, _there: there, heap, told };
            for slot in 0..views::SLOTS {
                m.show(gpu, slot, &m.seen, 11, 64 << 20);
            }
            let written = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: DXGI_FORMAT_R32_TYPELESS, ViewDimension: D3D12_UAV_DIMENSION_BUFFER, Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV { NumElements: (EACH * u64::from(GROUPS) / 4) as u32, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() } } };
            d.CreateUnorderedAccessView(&m.told, None, Some(&written), m.place(gpu, TOLD));
            // The tables all programs share: any entry of the title's tables names one of the full heap's views, without a shift.
            for (n, word) in [None, Some(0), None, Some(1)].into_iter().enumerate() {
                let words: Vec<u8> = (0..1u32 << 16).flat_map(|i| word.unwrap_or(1000 + i % 4096).to_le_bytes()).collect();
                let table = committed(d, D3D12_HEAP_TYPE_DEFAULT, words.len() as u64, D3D12_RESOURCE_FLAG_NONE);
                gpu.write_buffer(&table, 0, &words);
                m.show(gpu, views::SYSTEM + n as u32, &table, 11, words.len() as u32);
                // (It stays for as long as the process.)
                std::mem::forget(table);
            }
            m
        }
    }

    fn place(&self, gpu: &Gpu, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: plain queries.
        unsafe { D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.heap.GetCPUDescriptorHandleForHeapStart().ptr + slot as usize * gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize } }
    }

    /// The view of `shape` ([`super::plan::TableView`]) of `bytes` of `what`; of a texture one of nothing, which reads as nought.
    fn show(&self, gpu: &Gpu, slot: u32, what: &ID3D12Resource, shape: u8, bytes: u32) {
        let whole = shape & 0x80 != 0;
        let of = if whole { DXGI_FORMAT_R32G32B32A32_UINT } else { DXGI_FORMAT_R32G32B32A32_FLOAT };
        let (there, format, dimension, view) = match shape & 0x3f {
            10 => (Some(what), of, D3D12_SRV_DIMENSION_BUFFER, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: bytes / 16, ..Default::default() } }),
            11 => (Some(what), DXGI_FORMAT_R32_TYPELESS, D3D12_SRV_DIMENSION_BUFFER, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: bytes / 4, Flags: D3D12_BUFFER_SRV_FLAG_RAW, ..Default::default() } }),
            1 => (None, of, D3D12_SRV_DIMENSION_TEXTURE1D, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture1D: D3D12_TEX1D_SRV { MipLevels: 1, ..Default::default() } }),
            4 => (None, of, D3D12_SRV_DIMENSION_TEXTURE3D, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture3D: D3D12_TEX3D_SRV { MipLevels: 1, ..Default::default() } }),
            5 => (None, of, D3D12_SRV_DIMENSION_TEXTURECUBE, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { TextureCube: D3D12_TEXCUBE_SRV { MipLevels: 1, ..Default::default() } }),
            7 => (None, of, D3D12_SRV_DIMENSION_TEXTURE2DARRAY, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2DArray: D3D12_TEX2D_ARRAY_SRV { MipLevels: 1, ArraySize: 1, ..Default::default() } }),
            _ => (None, of, D3D12_SRV_DIMENSION_TEXTURE2D, D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } }),
        };
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC { Format: format, ViewDimension: dimension, Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, Anonymous: view };
        // SAFETY: a view in our own heap, of what is there or of nothing.
        unsafe { gpu.device.CreateShaderResourceView(there, Some(&desc), self.place(gpu, slot)) };
    }

    fn fill(&self, gpu: &Gpu, round: u64) {
        let mut dice = round.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x1234_5678_9abc_def1;
        let words: Vec<u8> = (0..REAL / 4)
            .flat_map(|_| {
                dice ^= dice << 13;
                dice ^= dice >> 7;
                dice ^= dice << 17;
                let r = (dice >> 20) as u32;
                let number = ((r >> 8) as f32 / (1 << 21) as f32 - 4.0).to_bits();
                let word = match (round % 4, r & 7) {
                    (0, _) => r >> 8 & if r & 7 == 0 { 0xff } else { 3 },
                    (1, _) | (2, 0) | (3, 0 | 1) => r >> 8 & 0xff,
                    (3, 2) => r,
                    _ => number,
                };
                word.to_le_bytes()
            })
            .collect();
        gpu.write_buffer(&self.seen, 0, &words);
    }
}

/// A pair of programs with all they are run with.
struct Stand<'a> {
    samplers: Vec<u32>,
    gpu: &'a Gpu,
    memory: &'a Memory,
    signature: ID3D12RootSignature,
    plan: Plan,
    tables: Vec<(u32, u32)>,
}

impl<'a> Stand<'a> {
    fn new(gpu: &'a Gpu, memory: &'a Memory, stages: &[(Stage, &super::bindings::Bindings)]) -> Option<Self> {
        let built = rootsig::build(stages, false, false).ok()?;
        // SAFETY: a plain creation.
        let signature = unsafe { gpu.device.CreateRootSignature(0, &built.bytes) }.ok()?;
        let (mut slot, mut tables) = (OURS, Vec::new());
        for s in &built.plan.stages {
            // (A pixel program's: none of them runs.)
            if s.stage == Stage::Mesh && !(s.structures.is_empty() && s.root_uavs.is_empty() && s.uavs.is_empty()) {
                return None;
            }
            for run in &s.uavs {
                tables.push((run.param, slot));
                slot += run.count;
            }
            for run in &s.srvs {
                tables.push((run.param, slot));
                run.views.iter().for_each(|(at, v)| memory.show(gpu, slot + at, &memory.seen, v.shape, 64 << 20));
                slot += run.count;
            }
        }
        let samplers = built.plan.stages.iter().flat_map(|s| s.samplers.iter().map(|s| s.param)).collect();
        Some(Self { samplers, gpu, memory, signature, plan: built.plan, tables })
    }

    fn pipeline(&self, mesh: &[u8], pixel: Option<&[u8]>) -> Result<ID3D12PipelineState, String> {
        pipeline_of(&self.gpu.device, &self.signature, mesh, pixel)
    }

    /// Draws `times` times `groups` groups; the time in microseconds.
    fn run(&self, pipeline: &ID3D12PipelineState, groups: u32, times: u32) -> f64 {
        let (gpu, m) = (self.gpu, self.memory);
        // SAFETY: a list that runs to its end before anything goes.
        unsafe {
            let mut asked: Option<ID3D12QueryHeap> = None;
            gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut asked).unwrap();
            let (asked, answers) = (asked.unwrap(), committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE));
            let base = m.seen.GetGPUVirtualAddress();
            gpu.run(|l| {
                l.SetDescriptorHeaps(&[Some(m.heap.clone()), Some(m.samplers.clone())]);
                l.SetGraphicsRootSignature(&self.signature);
                l.SetPipelineState(pipeline);
                for (n, s) in self.plan.stages.iter().enumerate() {
                    if let Some(w) = &s.words {
                        let mut words = vec![0u32; w.count as usize];
                        for &(at, from) in &w.from {
                            words[at as usize] = match from {
                                Source::Constant { dword, .. } => dword % 5,
                                Source::Table { slot, .. } => u32::from(slot) * 1024 * 32,
                                Source::QuadMask => 15,
                                _ => 0,
                            };
                        }
                        match w.at {
                            WordsAt::Constants { param } => l.SetGraphicsRoot32BitConstants(param, w.count, words.as_ptr().cast(), 0),
                            WordsAt::View { param } => l.SetGraphicsRootConstantBufferView(param, base + (12 << 20)),
                        }
                    }
                    // (Each at a place of its own.)
                    let at = |i: usize| base + ((n * 64 + i) as u64 * 0x1_1000) % (8 << 20);
                    s.cbvs.iter().enumerate().for_each(|(i, c)| l.SetGraphicsRootConstantBufferView(c.param, at(i)));
                    s.root_cbvs.iter().enumerate().for_each(|(i, c)| l.SetGraphicsRootConstantBufferView(c.param, at(i + 16)));
                    s.raw_srvs.iter().enumerate().for_each(|(i, c)| l.SetGraphicsRootShaderResourceView(c.param, at(i + 32)));
                    s.root_srvs.iter().enumerate().for_each(|(i, c)| l.SetGraphicsRootShaderResourceView(c.param, at(i + 48)));
                }
                let step = u64::from(gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
                for (param, slot) in self.tables.iter().copied().chain(self.plan.system.map(|p| (p, views::SYSTEM))) {
                    l.SetGraphicsRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: m.heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(slot) * step });
                }
                self.samplers.iter().for_each(|&param| l.SetGraphicsRootDescriptorTable(param, m.samplers.GetGPUDescriptorHandleForHeapStart()));
                // (The rectangle lies beside the picture: what a pixel program would cost is not asked.)
                l.RSSetViewports(&[D3D12_VIEWPORT { Width: 1024.0, Height: 1024.0, MaxDepth: 1.0, ..Default::default() }]);
                l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 4000, top: 4000, right: 4001, bottom: 4001 }]);
                l.EndQuery(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                (0..times).for_each(|_| l.DispatchMesh(groups, 1, 1));
                l.EndQuery(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                l.ResolveQueryData(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &answers, 0);
            });
            let read = gpu.read_buffer(&answers, 0, 16);
            let [from, to] = [0, 8].map(|at| u64::from_le_bytes(read[at..at + 8].try_into().unwrap()));
            to.wrapping_sub(from) as f64 * 1e6 / gpu.queue.GetTimestampFrequency().unwrap() as f64
        }
    }
}

/// A pipeline of a mesh program, and of the pixel program behind it, if there is one.
pub(super) fn pipeline_of(device: &ID3D12Device, signature: &ID3D12RootSignature, mesh: &[u8], pixel: Option<&[u8]>) -> Result<ID3D12PipelineState, String> {
    #[repr(C, align(8))]
    struct Part<T>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, T);
    #[repr(C)]
    struct All {
        root: Part<*mut std::ffi::c_void>,
        mesh: Part<D3D12_SHADER_BYTECODE>,
        pixel: Part<D3D12_SHADER_BYTECODE>,
        raster: Part<D3D12_RASTERIZER_DESC>,
        depth: Part<D3D12_DEPTH_STENCIL_DESC>,
        topology: Part<D3D12_PRIMITIVE_TOPOLOGY_TYPE>,
        targets: Part<D3D12_RT_FORMAT_ARRAY>,
    }
    let code = |c: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: if c.is_empty() { std::ptr::null() } else { c.as_ptr().cast() }, BytecodeLength: c.len() };
    let mut targets = D3D12_RT_FORMAT_ARRAY::default();
    for (n, whole) in pixel.map(targets_of).unwrap_or_default().into_iter().enumerate() {
        targets.RTFormats[n] = if whole { DXGI_FORMAT_R32G32B32A32_UINT } else { DXGI_FORMAT_R16G16B16A16_FLOAT };
        targets.NumRenderTargets = n as u32 + 1;
    }
    let mut all = All {
        root: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, signature.as_raw()),
        mesh: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, code(mesh)),
        pixel: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, code(pixel.unwrap_or_default())),
        raster: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_BACK, DepthClipEnable: true.into(), ..Default::default() }),
        depth: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL, D3D12_DEPTH_STENCIL_DESC::default()),
        topology: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE),
        targets: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, targets),
    };
    let desc = D3D12_PIPELINE_STATE_STREAM_DESC { SizeInBytes: size_of::<All>(), pPipelineStateSubobjectStream: (&raw mut all).cast() };
    // SAFETY: a description that is whole while this is asked.
    unsafe { device.cast::<ID3D12Device2>().unwrap().CreatePipelineState(&desc) }.map_err(|e| e.to_string())
}

/// For each target of a pixel program whether it takes whole numbers.
fn targets_of(code: &[u8]) -> Vec<bool> {
    let mut all: Vec<[u32; 6]> = shorter::signature(code, b"OSG1").unwrap().into_iter().filter(|o| o.1 == b"SV_TARGET").map(|o| o.2).collect();
    all.sort_unstable();
    let mut out = vec![false; all.last().map_or(0, |o| o[0] as usize + 1)];
    all.iter().for_each(|o| out[o[0] as usize] = o[2] != 3);
    out
}

/// What of the outputs is not the same: how many words, how many steps of the last bit apart at most, and in which places of a vertex (or 1000 and
/// more: of a triangle, its corners, the counts). A sum near nought may be many steps apart: so also how far at most as numbers.
#[derive(Default)]
struct Others {
    count: usize,
    steps: u64,
    far: f32,
    places: std::collections::BTreeSet<usize>,
}

impl Others {
    fn look(&mut self, was: &[u32], now: &[u32]) {
        let nan = |w: u32| w & 0x7fff_ffff > 0x7f80_0000;
        let line = |w: u32| if w >> 31 != 0 { -i64::from(w & 0x7fff_ffff) } else { i64::from(w) };
        for (i, (&a, &b)) in was.iter().zip(now).enumerate().filter(|&(_, (&a, &b))| a != b && !(nan(a) && nan(b))) {
            self.count += 1;
            self.steps = self.steps.max(line(a).abs_diff(line(b)));
            let [x, y] = [a, b].map(f32::from_bits);
            self.far = self.far.max((x - y).abs() / x.abs().max(y.abs()).max(1.0));
            let in_group = i % (EACH as usize / 4);
            self.places.insert(if in_group < 1 << 16 { in_group % 512 } else { 1000 + (in_group >> 14) });
        }
    }
}

impl std::fmt::Display for Others {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.count == 0 { write!(f, "none") } else { write!(f, "{} ({} steps, {:e}, at {:?})", self.count, self.steps, self.far, self.places) }
    }
}

pub(super) fn wait_for_others() {
    let files = std::env::var("LEONIDA_NATIVE_TEST_WAITS").unwrap_or_default();
    while files.split(';').any(|f| !f.is_empty() && std::path::Path::new(f).exists()) {
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

pub(super) fn middle(mut all: Vec<f64>) -> [f64; 3] {
    all.sort_by(f64::total_cmp);
    [1, 2, 3].map(|q| all[(all.len() * q / 4).min(all.len() - 1)])
}

#[test]
#[ignore = "wants a pack of the game's programs and the forms made of them"]
fn the_card_makes_the_same_of_each_form() {
    let Some(gpu) = Gpu::alone() else { return };
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name}"));
    let folder = PathBuf::from(var("LEONIDA_NATIVE_TEST_FORMS"));
    let rounds: usize = std::env::var("LEONIDA_NATIVE_TEST_ROUNDS").map_or(60, |n| n.parse().unwrap());
    wait_for_others();
    let pack = Pack::open(&real()).unwrap();
    let memory = Memory::new(&gpu);
    let mut wrong = Vec::new();
    for line in std::fs::read_to_string(var("LEONIDA_NATIVE_TEST_PAIRS")).unwrap().lines() {
        let [mesh, pixel] = [0, 1].map(|n| line.split_whitespace().nth(n).and_then(|h| u64::from_str_radix(h, 16).ok()));
        let mesh = mesh.expect("a mesh program");
        let form = |lanes: u32, told: &str| std::fs::read(folder.join(format!("{mesh:016x}.{lanes}{told}.dxil")));
        let (Ok(program), Ok(_)) = (pack.program(mesh, Stage::Mesh), form(1, "")) else {
            println!("{mesh:016x} is not there");
            continue;
        };
        let is_ours = form(1, "").unwrap() == program.code.to_vec();
        // The same outputs, bit for bit, in the same places.
        let Some(alone) = Stand::new(&gpu, &memory, &[(Stage::Mesh, &program.bindings)]) else {
            println!("{mesh:016x} wants what is not made here");
            continue;
        };
        let tells = LANES.map(|lanes| alone.pipeline(&form(lanes, ".told").unwrap(), None));
        let Ok(tells) = tells.into_iter().collect::<Result<Vec<_>, _>>() else {
            println!("{mesh:016x} is refused");
            continue;
        };
        let (mut others, mut kinds) = ([Others::default(), Others::default()], 0);
        for round in 0..8 {
            wait_for_others();
            memory.fill(&gpu, round);
            let told: Vec<Vec<u32>> = tells
                .iter()
                .map(|p| {
                    gpu.write_buffer(&memory.told, 0, &vec![0xa5; (EACH * u64::from(GROUPS)) as usize]);
                    alone.run(p, GROUPS, 1);
                    gpu.read_buffer(&memory.told, 0, EACH * u64::from(GROUPS)).as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect()
                })
                .collect();
            kinds = kinds.max(told[0].iter().step_by(61).collect::<std::collections::HashSet<_>>().len());
            others.iter_mut().zip(&told[1..]).for_each(|(o, now)| o.look(&told[0], now));
        }
        // What each costs, by turns; the first form twice, for what chance makes of it.
        let behind = pixel.and_then(|hash| pack.program(hash, Stage::Pixel).ok());
        let stages: Vec<_> = [(Stage::Mesh, &*program.bindings)].into_iter().chain(behind.as_ref().map(|p| (Stage::Pixel, &*p.bindings))).collect();
        let pair = Stand::new(&gpu, &memory, &stages);
        let (stand, pixel) = match &pair { Some(p) => (p, behind.as_ref().map(|p| p.code.to_vec())), None => (&alone, None) };
        let states = LANES.map(|lanes| stand.pipeline(&form(lanes, "").unwrap(), pixel.as_deref()));
        let Ok(states) = states.into_iter().collect::<Result<Vec<_>, _>>() else {
            println!("{mesh:016x}: no pipeline with the pixel program");
            continue;
        };
        let mut said = String::new();
        for (round, what) in KINDS.iter().enumerate() {
            memory.fill(&gpu, round as u64);
            let once = stand.run(&states[0], 256, 4).max(1.0);
            let times = ((1500.0 / once * 4.0) as u32).clamp(4, 400);
            let mut took = [const { Vec::new() }; 3];
            for turn in 0..rounds {
                wait_for_others();
                let all: [f64; 4] = {
                    let mut all = [0.0; 4];
                    for n in 0..4 {
                        let n = (n + turn) % 4;
                        all[n] = stand.run(&states[[0, 1, 2, 0][n]], 256, times);
                    }
                    all
                };
                let usual = (all[0] + all[3]) / 2.0;
                took[0].push(all[3] / all[0]);
                took[1].push(all[1] / usual);
                took[2].push(all[2] / usual);
            }
            let [same, two, four] = took.map(middle);
            said += &format!(" | {what} {:.2} us a draw: two {:.3} [{:.3} {:.3}], four {:.3} [{:.3} {:.3}], itself {:.3} [{:.3} {:.3}]", once / 4.0, two[1], two[0], two[2], four[1], four[0], four[2], same[1], same[0], same[2]);
        }
        println!("{mesh:016x}{}{}: {} kinds of words, others {} and {}{said}", if pixel.is_some() { "" } else { " alone" }, if is_ours { "" } else { " (not as in the pack)" }, kinds, others[0], others[1]);
        if others.iter().any(|o| o.count > 0) || kinds < 8 {
            wrong.push(format!("{mesh:016x}"));
        }
    }
    assert!(wrong.is_empty(), "not the same, or nothing to look at: {wrong:?}");
}
