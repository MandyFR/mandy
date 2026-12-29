//! The passes of the raw reflections ([`super`]): made on a thread of their own once asked for, all
//! under one shape of root signature (`raw/common.hlsl`), and recorded behind the title's own.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use crate::host::HostList;
use crate::rr::decode;

/// Views in a heap of a pass: five textures and three buffers it reads, then five textures it writes, null
/// ones where it has none.
pub(super) const TEXTURES: usize = 5;
pub(super) const INPUTS: usize = TEXTURES + 3;
pub(super) const OUTPUTS: usize = 5;
pub(super) const WORDS: usize = 16;

/// The passes, by what each has a pipeline and a ring of descriptor heaps for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Of {
    /// How far the scene's rays went, and the water's.
    SceneRays,
    WaterRays,
    /// The scene's light, weighed as the title weighs it.
    Weighed,
    /// The same with the average of a dull surface's rays around each pixel, and the second one of those
    /// that spread what they reflect wider.
    Averaged,
    Wider,
    /// The water's light and the glass's.
    WaterLight,
    GlassLight,
    Panes,
    Glass,
}

pub(super) const ALL: [Of; 9] = [
    Of::SceneRays,
    Of::WaterRays,
    Of::Weighed,
    Of::Averaged,
    Of::Wider,
    Of::WaterLight,
    Of::GlassLight,
    Of::Panes,
    Of::Glass,
];

const RAYS: &str = concat!(include_str!("common.hlsl"), include_str!("rays.hlsl"));
const WEIGHED: &str = concat!(include_str!("common.hlsl"), include_str!("weighed.hlsl"));
const GRAIN: &str = concat!("#define GRAIN\n", include_str!("common.hlsl"), include_str!("weighed.hlsl"));
const LIGHT: &str = concat!(include_str!("common.hlsl"), include_str!("light.hlsl"));
const PANES: &str = concat!(include_str!("common.hlsl"), include_str!("panes.hlsl"));

impl Of {
    /// Its shader and the name of its entry; none where the decode pass's text has no such parts.
    pub(super) fn source(self) -> Option<(String, PCSTR)> {
        use windows::core::s;
        Some(match self {
            Of::SceneRays | Of::WaterRays => (RAYS.to_owned(), s!("rays")),
            Of::Weighed => (WEIGHED.to_owned(), s!("weighed")),
            Of::Averaged => (GRAIN.to_owned(), s!("weighed")),
            Of::Wider => (GRAIN.to_owned(), s!("wider")),
            Of::WaterLight | Of::GlassLight => (LIGHT.to_owned(), s!("light")),
            Of::Panes => (PANES.to_owned(), s!("panes")),
            Of::Glass => {
                let glass = [include_str!("common.hlsl"), &decode::shared()?, include_str!("glass.hlsl")].concat();
                (glass, s!("glass"))
            }
        })
    }

    /// The pixels a side of its thread groups.
    pub(super) fn group(self) -> u32 {
        if matches!(self, Of::Weighed | Of::Averaged | Of::Wider) { 16 } else { 8 }
    }
}

struct Ring {
    heaps: Mutex<decode::Heaps>,
    next: AtomicUsize,
}

static RINGS: [Ring; ALL.len()] =
    [const { Ring { heaps: Mutex::new(decode::Heaps::new()), next: AtomicUsize::new(0) } }; ALL.len()];

static MADE: OnceLock<Result<[decode::Pass; ALL.len()], String>> = OnceLock::new();

/// Makes the passes on a thread of their own, once.
pub(super) fn prepare() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("leonida-rr-raw".into()).spawn(|| {
        let made = crate::host::host().ok_or_else(|| "no host device".to_owned()).and_then(|host| all(&host.device));
        let _ = MADE.set(made);
    });
    if let Err(e) = spawned {
        let _ = MADE.set(Err(e.to_string()));
    }
}

/// Every pass, made on `device`.
pub(super) fn all(device: &ID3D12Device) -> Result<[decode::Pass; ALL.len()], String> {
    let made = ALL.iter().map(|&of| {
        let (source, entry) = of.source().ok_or("the guide decode shader has not the parts looked for")?;
        let code = crate::host::compile(&source, entry, windows::core::s!("cs_5_1")).map_err(|e| format!("{of:?}: {e}"))?;
        decode::build(device, &code).map_err(|e| format!("{of:?}: {e}"))
    });
    let made: Vec<decode::Pass> = made.collect::<Result<_, String>>()?;
    Ok(made.try_into().unwrap_or_else(|_| unreachable!("one for each")))
}

/// Whether they are made: none before that is known.
pub(super) fn made() -> Option<Result<(), &'static str>> {
    MADE.get().map(|made| made.as_ref().map(|_| ()).map_err(String::as_str))
}

/// A texture a pass reads, and how.
pub(super) type Read<'a> = Option<(&'a ID3D12Resource, D3D12_SHADER_RESOURCE_VIEW_DESC)>;

/// Bytes a pass reads: the buffer they are in, their first byte there (on 16) and how many (on 4).
pub(super) type Bytes<'a> = Option<(&'a ID3D12Resource, u64, u32)>;

/// A pass, ready to be recorded.
pub(super) struct Run<'a> {
    pub(super) of: Of,
    pub(super) size: [u32; 2],
    pub(super) words: [u32; WORDS],
    pub(super) reads: [Read<'a>; TEXTURES],
    pub(super) bytes: [Bytes<'a>; INPUTS - TEXTURES],
    pub(super) writes: [Option<(&'a ID3D12Resource, DXGI_FORMAT)>; OUTPUTS],
    /// The textures of ours among those written, which go from `resting` to unordered access and back.
    pub(super) ours: &'a [&'a ID3D12Resource],
    pub(super) resting: D3D12_RESOURCE_STATES,
}

/// Writes the views of `run` into `heap`.
pub(super) fn describe(device: &ID3D12Device, heap: &ID3D12DescriptorHeap, run: &Run<'_>) {
    // SAFETY: views of live textures and buffers, null ones for none, at the places of a heap of ours.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
        for (i, read) in run.reads.iter().enumerate() {
            let desc = read.map_or_else(|| decode::srv(DXGI_FORMAT_R16_FLOAT), |r| r.1);
            device.CreateShaderResourceView(read.map(|r| r.0), Some(&desc), at(i));
        }
        for (i, bytes) in run.bytes.iter().enumerate() {
            let (first, many) = bytes.map_or((0, 16), |b| (b.1, b.2));
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_SRV {
                        FirstElement: first / 4,
                        NumElements: many / 4,
                        Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                        ..Default::default()
                    },
                },
            };
            device.CreateShaderResourceView(bytes.map(|b| b.0), Some(&desc), at(TEXTURES + i));
        }
        for (i, write) in run.writes.iter().enumerate() {
            let format = write.map_or(DXGI_FORMAT_R32_UINT, |w| w.1);
            let resource = write.map(|w| w.0);
            device.CreateUnorderedAccessView(resource, None::<&ID3D12Resource>, Some(&decode::uav(format)), at(INPUTS + i));
        }
    }
}

/// Records `run` into `list`, by `count` (a buffer and the byte in it of how many dispatches there are,
/// 0 or 1) where the title's own dispatch goes by one. Leaves the list's heaps, root signature and
/// pipeline changed. An error comes before anything is recorded.
pub(super) fn record(list: &HostList, run: &Run<'_>, count: Option<(&ID3D12Resource, u64)>) -> Result<(), &'static str> {
    let passes = MADE.get().and_then(|made| made.as_ref().ok()).ok_or("the passes for it are not made (yet)")?;
    let host = crate::host::host().ok_or("no host device")?;
    let place = ALL.iter().position(|&of| of == run.of).expect("one of them");
    let (pass, ring) = (&passes[place], &RINGS[place]);
    let heap = decode::take_heap(&host.device, &ring.heaps, &ring.next, (INPUTS + OUTPUTS) as u32)?;
    let groups = run.size.map(|side| side.div_ceil(run.of.group()));
    let by_count = match count {
        Some(count) => Some((count, arguments(groups).ok_or("no arguments for a counted dispatch")?)),
        None => None,
    };
    describe(&host.device, &heap, run);
    let l = &list.list;
    let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    // (Behind the title's writes, whatever they were, and ahead of what reads ours.)
    crate::barriers::full(list, "raw reflections, before a pass");
    // SAFETY: an open list; views of live resources, which the list holds (the caller), in a heap no
    // frame in flight reads (taken in turn); ours go from their resting state to unordered access and
    // back; the arguments and the count lie in live buffers.
    unsafe {
        let moved = |to_write: bool| -> Vec<D3D12_RESOURCE_BARRIER> {
            let (from, to) = if to_write { (run.resting, unordered) } else { (unordered, run.resting) };
            run.ours.iter().map(|texture| crate::host::transition(texture, from, to)).collect()
        };
        if !run.ours.is_empty() {
            l.ResourceBarrier(&moved(true));
        }
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, WORDS as u32, run.words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        match &by_count {
            Some(((buffer, at), (signature, arguments, from))) => {
                l.ExecuteIndirect(*signature, 1, arguments, *from, Some(*buffer), *at);
            }
            None => l.Dispatch(groups[0], groups[1], 1),
        }
        if !run.ours.is_empty() {
            l.ResourceBarrier(&moved(false));
        }
    }
    crate::barriers::full(list, "raw reflections, behind a pass");
    list.keep(&heap);
    if let Some(((buffer, _), (_, arguments, _))) = &by_count {
        list.keep(*buffer);
        list.keep(arguments);
    }
    Ok(())
}

/// The arguments of a dispatch of `groups`, for one that a count of the title's lets run or not: the
/// signature, and the buffer they are in and their byte there. In turn: a place is not written again
/// while a frame in flight may read it.
fn arguments(groups: [u32; 2]) -> Option<(&'static ID3D12CommandSignature, ID3D12Resource, u64)> {
    const PLACES: usize = 256;
    struct Ours(ID3D12Resource, *mut u8);
    // SAFETY: a D3D12 buffer is free-threaded; its bytes are written a place at a time, each by the
    // thread that took it.
    unsafe impl Send for Ours {}
    // SAFETY: as above.
    unsafe impl Sync for Ours {}
    static OURS: OnceLock<Option<Ours>> = OnceLock::new();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let signature = crate::draw::dispatch_signature()?;
    let Ours(buffer, bytes) = OURS
        .get_or_init(|| {
            let (buffer, bytes) = crate::host::host()?.upload_buffer(crate::hostmem::Pool::Bind, (PLACES * 16) as u64)?;
            (!bytes.is_null()).then_some(Ours(buffer, bytes))
        })
        .as_ref()?;
    let at = NEXT.fetch_add(1, Relaxed) % PLACES * 16;
    // SAFETY: inside the mapped buffer, at a place of this call's own.
    unsafe { bytes.add(at).cast::<[u32; 3]>().write_unaligned([groups[0], groups[1], 1]) };
    Some((signature, buffer.clone(), at as u64))
}
