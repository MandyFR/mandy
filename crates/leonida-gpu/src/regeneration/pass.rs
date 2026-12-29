//! Our two passes around AMD's denoiser and the textures between them.

use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Interface, s};

use super::{Frame, sdk};
use crate::rr::decode::{self, Heaps, Pass, srv, uav};

const SPLIT: &str = include_str!("split.hlsl");
const COMPOSE: &str = include_str!("compose.hlsl");
const GROUP: u32 = 8;

/// The state our textures rest in: the one [`crate::ffx::STATE_COMPUTE_READ`] names.
pub(super) const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
const WRITE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
const RGBA: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const Z: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;

/// The root constants of the pass before the denoiser.
const SPLIT_WORDS: usize = 9;
/// Views of the pass before (read, written), then of the pass behind.
const SPLIT_VIEWS: [usize; 2] = [8, 5];
const COMPOSE_VIEWS: [usize; 2] = [10, 1];
const VIEWS: usize = SPLIT_VIEWS[0] + SPLIT_VIEWS[1] + COMPOSE_VIEWS[0] + COMPOSE_VIEWS[1];

static RING: Mutex<Heaps> = Mutex::new(Heaps::new());
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn compiled(device: &ID3D12Device, source: &str, entry: windows::core::PCSTR) -> Result<Pass, String> {
    let code = crate::host::compile(source, entry, s!("cs_5_1")).map_err(|e| format!("a pass did not compile: {e}"))?;
    decode::build(device, &code).map_err(|e| format!("a pass was not made: {e}"))
}

pub(super) fn split(device: &ID3D12Device) -> Result<Pass, String> {
    compiled(device, SPLIT, s!("split"))
}

pub(super) fn compose(device: &ID3D12Device) -> Result<Pass, String> {
    compiled(device, COMPOSE, s!("compose"))
}

fn texture(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, READ, None, &mut made) }
        .map_err(|e| format!("no texture for the denoiser: {e}"))?;
    let made = made.ok_or("no texture for the denoiser")?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Ok(made)
}

/// The passes and the textures of one size.
pub(super) struct Passes {
    split: Pass,
    compose: Pass,
    /// Of this frame and of the one before, in turn.
    depth: [ID3D12Resource; 2],
    motion: ID3D12Resource,
    normals: ID3D12Resource,
    noisy: [ID3D12Resource; 2],
    clean: [ID3D12Resource; 2],
    pub(super) output: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Passes {}
// SAFETY: as above.
unsafe impl Sync for Passes {}

/// The title's three pictures with the formats they are read in, its albedo target, and the guides made of its surfaces.
pub(super) struct Inputs<'a> {
    /// Colour, depth, motion vectors.
    pub(super) pictures: [(&'a ID3D12Resource, DXGI_FORMAT); 3],
    pub(super) albedo_target: (&'a ID3D12Resource, DXGI_FORMAT),
    pub(super) diffuse: &'a ID3D12Resource,
    pub(super) specular: &'a ID3D12Resource,
    pub(super) normal_roughness: &'a ID3D12Resource,
}

/// The root constants of the pass before the denoiser.
pub(super) fn split_words(now: &Frame, before: Option<&Frame>) -> [u32; SPLIT_WORDS] {
    let [w, h] = now.size;
    let projection = &now.matrices[1];
    let old = before.unwrap_or(now);
    let f = f32::to_bits;
    [
        w,
        h,
        f(projection[2][2]),
        f(projection[3][2]),
        f(1.0 / w as f32),
        f(1.0 / h as f32),
        f(now.jitter[0] - old.jitter[0]),
        f(now.jitter[1] - old.jitter[1]),
        u32::from(before.is_some()),
    ]
}

impl Passes {
    pub(super) fn new(device: &ID3D12Device, size: [u32; 2]) -> Result<Passes, String> {
        let rgba = || texture(device, size, RGBA);
        Ok(Passes {
            split: split(device)?,
            compose: compose(device)?,
            depth: [texture(device, size, Z)?, texture(device, size, Z)?],
            motion: rgba()?,
            normals: rgba()?,
            noisy: [rgba()?, rgba()?],
            clean: [rgba()?, rgba()?],
            output: rgba()?,
        })
    }

    /// The descriptors of a frame: an error comes before anything is recorded.
    pub(super) fn views(&self, device: &ID3D12Device, given: &Inputs<'_>, slot: usize) -> Result<ID3D12DescriptorHeap, &'static str> {
        let heap = decode::take_heap(device, &RING, &NEXT, VIEWS as u32)?;
        let [colour, depth, motion] = given.pictures;
        let read = [
            colour,
            depth,
            motion,
            (given.diffuse, RGBA),
            (given.specular, RGBA),
            (given.normal_roughness, RGBA),
            (&self.depth[1 - slot], Z),
            given.albedo_target,
        ];
        let written = [(&self.depth[slot], Z), (&self.motion, RGBA), (&self.noisy[0], RGBA), (&self.noisy[1], RGBA), (&self.normals, RGBA)];
        let behind = [
            colour,
            (given.diffuse, RGBA),
            (given.specular, RGBA),
            (&self.normals, RGBA),
            (&self.depth[slot], Z),
            (&self.motion, RGBA),
            (&self.noisy[0], RGBA),
            (&self.noisy[1], RGBA),
            (&self.clean[0], RGBA),
            (&self.clean[1], RGBA),
        ];
        const { assert!(SPLIT_VIEWS[0] == 8 && SPLIT_VIEWS[1] == 5 && COMPOSE_VIEWS[0] == 10) };
        // SAFETY: views of live textures in a heap no frame in flight reads (taken in turn).
        unsafe {
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let cpu = heap.GetCPUDescriptorHandleForHeapStart();
            let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
            let shown = |first: usize, textures: &[(&ID3D12Resource, DXGI_FORMAT)]| {
                for (i, (texture, format)) in textures.iter().enumerate() {
                    device.CreateShaderResourceView(Some(*texture), Some(&srv(*format)), at(first + i));
                }
            };
            shown(0, &read);
            shown(SPLIT_VIEWS[0] + SPLIT_VIEWS[1], &behind);
            for (i, (texture, format)) in written.iter().enumerate() {
                device.CreateUnorderedAccessView(Some(*texture), None::<&ID3D12Resource>, Some(&uav(*format)), at(SPLIT_VIEWS[0] + i));
            }
            device.CreateUnorderedAccessView(&self.output, None::<&ID3D12Resource>, Some(&uav(RGBA)), at(VIEWS - 1));
        }
        Ok(heap)
    }

    /// Records a frame; the runtime's answer. [`Passes::output`] holds the picture where that is OK. Leaves the list's
    /// heaps, root signature and pipeline changed.
    pub(super) fn record(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        heap: &ID3D12DescriptorHeap,
        given: &Inputs<'_>,
        model: &sdk::Model,
        now: &Frame,
        before: Option<&Frame>,
    ) -> u32 {
        let slot = now.slot();
        let [w, h] = now.size;
        // SAFETY: a view heap of this device.
        let step = u64::from(unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) });
        let run = |pass: &Pass, first: usize, words: &[u32]| {
            // SAFETY: an open list and live objects; the table lies in the heap.
            unsafe {
                list.SetDescriptorHeaps(&[Some(heap.clone())]);
                list.SetComputeRootSignature(&pass.root);
                list.SetPipelineState(&pass.pso);
                list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
                let table = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: heap.GetGPUDescriptorHandleForHeapStart().ptr + first as u64 * step };
                list.SetComputeRootDescriptorTable(1, table);
                list.Dispatch(w.div_ceil(GROUP), h.div_ceil(GROUP), 1);
            }
        };
        let turn = |textures: &[&ID3D12Resource], from, to| {
            let barriers: Vec<_> = textures.iter().map(|t| crate::host::transition(t, from, to)).collect();
            // SAFETY: live textures, each in the state it is said to be in.
            unsafe { list.ResourceBarrier(&barriers) };
        };
        let depth = &self.depth[slot];
        let taken_apart = [depth, &self.motion, &self.noisy[0], &self.noisy[1], &self.normals];
        let clean = self.clean.each_ref();
        turn(&taken_apart, READ, WRITE);
        run(&self.split, 0, &split_words(now, before));
        turn(&taken_apart, WRITE, READ);
        turn(&clean, READ, WRITE);
        let of_the_frame = sdk::Given {
            diffuse: given.diffuse,
            specular: given.specular,
            normals: &self.normals,
            depth,
            motion: &self.motion,
            noisy: &self.noisy,
            clean: &self.clean,
        };
        let result = sdk::record(model, list.as_raw(), &of_the_frame, now, before);
        turn(&clean, WRITE, READ);
        if result == crate::ffx::OK {
            turn(&[&self.output], READ, WRITE);
            run(&self.compose, SPLIT_VIEWS[0] + SPLIT_VIEWS[1], &now.size);
            turn(&[&self.output], WRITE, READ);
        }
        result
    }
}
