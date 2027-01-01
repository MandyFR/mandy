//! Textures with nothing but noughts in them take no memory of the card's (`docs/PC_RENDER.md`, "Textures with nothing in them").
//!
//! The engine clears many textures when something is first done with them, or draws one black frame into them while it loads, and never uses them again:
//! pictures for a way to filter light that is off, a second set of the frame's pictures, sheets for things nobody looks at. They stay as long as the
//! engine has them. So one that nobody wrote for long is looked through by the card, every texel of it, and if all of them are noughts its memory
//! goes. Whoever reads it finds a texture of the same size and format that the card has no memory for ([`super::textures::Textures::stand_in`]): that reads as noughts,
//! which the card promises (tiled resources tier 2). Whoever writes it has a new one made, as when something was done with it for the first time.
//!
//! Only on a card with little memory ([`card::small`]); elsewhere nobody needs the room. `LEONIDA_NATIVE_NOUGHTS_REST=0`: never.
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;

use super::recorder::Recorder;
use super::sheet::{buffer, how};
use super::textures::{Tex, as_desc};
use super::{card, stale};
use crate::d3d::err;

const CODE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/noughts.dxil"));
/// Frames between two looks. (The card is asked besides whether it is through with one: on a loading screen so many go by in a few milliseconds.)
const FRAMES: u32 = 8;
/// So many frames nothing is looked for where nothing was found.
const QUIET: u32 = 300;
/// Words the program gets.
const WORDS: u32 = 7;
/// Views of a texture: one for each plane.
const VIEWS: u32 = 2;

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_NOUGHTS_REST"))
}

struct Program {
    signature: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

/// A texture the card looks through.
struct Job {
    object: usize,
    tex: Arc<Tex>,
    /// When it was written last, as it was picked.
    last: u32,
    frames: u32,
    /// Behind its recording.
    since: Instant,
    back: ID3D12Resource,
    _keep: (ID3D12Resource, ID3D12DescriptorHeap),
}

/// See the module.
#[derive(Default)]
pub(super) struct Noughts {
    program: Option<Program>,
    refused: bool,
    job: Option<Job>,
    wait: u32,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Noughts {}

impl Program {
    fn new(device: &ID3D12Device) -> Result<Program, String> {
        let mut parameters = [D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV, ..Default::default() }; 2];
        parameters[1].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
        parameters[1].Anonymous.Constants = D3D12_ROOT_CONSTANTS { Num32BitValues: WORDS, ..Default::default() };
        let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                    NumParameters: 2,
                    pParameters: parameters.as_ptr(),
                    Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
                    ..Default::default()
                },
            },
        };
        // SAFETY: descriptions that live for the calls, a program of ours.
        unsafe {
            let mut blob = None;
            D3D12SerializeVersionedRootSignature(&desc, &mut blob, None).map_err(err("a root signature of ours"))?;
            let blob = blob.ok_or("no root signature")?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let signature: ID3D12RootSignature = device.CreateRootSignature(0, bytes).map_err(err("a root signature of ours"))?;
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: CODE.as_ptr().cast(), BytecodeLength: CODE.len() },
                ..Default::default()
            };
            let pipeline = device.CreateComputePipelineState(&desc);
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            Ok(Program { signature, pipeline: pipeline.inspect(super::ours::pipeline).map_err(err("a program of ours"))? })
        }
    }

    /// What it takes to look through every texel of a texture: a word on the card and one the processor reads (nought, if there is nothing else), its views,
    /// and a run for each level of each slice.
    #[allow(clippy::type_complexity)]
    fn look(device: &ID3D12Device, tex: &Tex) -> Result<(ID3D12Resource, ID3D12Resource, ID3D12DescriptorHeap, Vec<[u32; WORDS as usize]>), String> {
        let (on_card, back) = (buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT)?, buffer(device, 256, D3D12_HEAP_TYPE_READBACK)?);
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: VIEWS,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        // SAFETY: plain creations and questions.
        let (heap, start, step) = unsafe {
            let heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&desc).map_err(err("the views for a program of ours"))?;
            super::ours::views(device, &heap);
            let start = heap.GetCPUDescriptorHandleForHeapStart();
            (heap, start, device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize)
        };
        let mut runs = Vec::new();
        for plane in 0..tex.planes.min(VIEWS) {
            // (A stencil as bytes is in red.)
            let words = [if plane == 1 { 62 } else { 0 }, 5, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, 0, 0, u32::MAX, 0, tex.title.slices(), plane, 0];
            let (w, part) = tex.view(Some(&words), false).ok_or_else(|| format!("no view of {:?}", tex.title))?;
            if part.plane != plane {
                return Err(format!("no view of plane {plane} of {:?}", tex.title));
            }
            let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + step * plane as usize };
            // SAFETY: a texture of ours, a description the card takes, a place in our own heap.
            unsafe { device.CreateShaderResourceView(&tex.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&w)), at) };
            let (kind, channels, _) = how(w[0], false, 1);
            let size = |n: u64, level: u32| (n >> level).max(1) as u32;
            for slice in 0..tex.title.slices() {
                runs.extend((0..tex.title.mips.max(1)).map(|level| [plane, kind, level, slice, size(tex.title.width, level), size(tex.title.height.into(), level), channels]));
            }
        }
        Ok((on_card, back, heap, runs))
    }

    /// Records that. Everything written before is seen, and the texture is at home.
    fn record(&self, list: &ID3D12GraphicsCommandList7, on_card: &ID3D12Resource, back: &ID3D12Resource, heap: &ID3D12DescriptorHeap, runs: &[[u32; WORDS as usize]]) {
        let all = D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_ALL,
            SyncAfter: D3D12_BARRIER_SYNC_ALL,
            AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
            AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
        };
        let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &all } };
        // SAFETY: an open list of ours; what it names is kept until the card is through with it, the barrier lives for the call.
        unsafe {
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootSignature(&self.signature);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootUnorderedAccessView(0, on_card.GetGPUVirtualAddress());
            for run in runs {
                list.SetComputeRoot32BitConstants(1, WORDS, run.as_ptr().cast(), 0);
                list.Dispatch(run[4].div_ceil(8), run[5].div_ceil(8), 1);
            }
            list.Barrier(&[group]);
            list.CopyBufferRegion(back, 0, on_card, 0, 4);
        }
    }
}

/// What the program said: there is nothing but noughts.
fn nothing_there(back: &ID3D12Resource) -> Result<bool, String> {
    let mut p = std::ptr::null_mut();
    // SAFETY: a readback buffer the card is through with, mapped for the look.
    unsafe {
        back.Map(0, None, Some(&mut p)).map_err(err("reading what a program of ours found"))?;
        let word = p.cast::<u32>().read_unaligned();
        back.Unmap(0, None);
        Ok(word == 0)
    }
}

impl Noughts {
    /// A frame ended: one texture is looked for, looked through, or let go of.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn frame(&mut self, r: &mut Recorder) {
        if self.refused || !on() || !card::small() || crate::panels::on_mac() {
            return;
        }
        if let Some(job) = &mut self.job {
            job.frames += 1;
            // (Before the card is there the word it is to write says what nothing found says, and the texture went with all that was in it.)
            if job.frames >= FRAMES
                && r.renderer().lists.through(job.since)
                && let Some(job) = self.job.take()
            {
                match nothing_there(&job.back) {
                    Ok(true) => r.renderer().textures.rests(job.object, &job.tex, job.last),
                    Ok(false) => {}
                    Err(why) => self.refuse(why),
                }
            }
            return;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        let Some((object, tex, last)) = r.renderer().textures.forgotten(stale::now()) else {
            self.wait = QUIET;
            return;
        };
        let device = r.renderer().device.clone();
        if self.program.is_none() {
            match Program::new(&device) {
                Ok(p) => self.program = Some(p),
                Err(why) => return self.refuse(why),
            }
        }
        let program = self.program.as_ref().expect("just made");
        match Program::look(&device, &tex) {
            Ok((on_card, back, heap, runs)) => {
                // (Without a word that anything is done with it: it is at home between lists, and is only read.)
                // SAFETY: the caller's.
                if unsafe { r.aside(&[], |list| program.record(list, &on_card, &back, &heap, &runs)) } {
                    self.job = Some(Job { object, tex, last, frames: 0, since: Instant::now(), back, _keep: (on_card, heap) });
                }
            }
            Err(why) => tracing::info!("PC renderer: a texture nobody looks through: {why}"),
        }
    }

    fn refuse(&mut self, why: String) {
        tracing::warn!("PC renderer: textures with nothing in them keep their memory: {why}");
        (self.refused, self.job) = (true, None);
    }
}

/// Looks through a texture at once, for a test.
#[cfg(test)]
pub(super) fn is_empty(gpu: &super::testgpu::Gpu, tex: &Tex) -> bool {
    let program = Program::new(&gpu.device).expect("the program");
    let (on_card, back, heap, runs) = Program::look(&gpu.device, tex).expect("views");
    gpu.run(|l| program.record(l, &on_card, &back, &heap, &runs));
    nothing_there(&back).expect("an answer")
}

#[cfg(test)]
#[path = "noughts_tests.rs"]
mod tests;
