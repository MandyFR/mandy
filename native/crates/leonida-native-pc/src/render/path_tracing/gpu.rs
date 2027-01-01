//! The four programs, and what a run of one needs until the card is through with it. They use the renderer's own heap, for they open its places by
//! number. From an earlier port (origin: NOTICE.md).
use super::{
    Lane, SceneHandle, Why,
    camera::{self, Frame, WORDS, sun_bound, word},
    held,
    slots::{self, RAW_BUFFER, Slots, TEXTURE, TYPED_WORDS, shows},
    sun,
};
use crate::engine::path_tracing as title;
use crate::render::{
    clock, hooks, ours,
    passes::{self, Is, Seen, turn},
    recorder::Renderer,
    space::{self, Space},
    views::{Mapped, SLOTS, Views, Visible},
};
use std::{
    mem::ManuallyDrop,
    sync::{Mutex, Once},
    time::Instant,
};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

type List = ID3D12GraphicsCommandList7;
type Handle = D3D12_GPU_DESCRIPTOR_HANDLE;
type Place = D3D12_CPU_DESCRIPTOR_HANDLE;

macro_rules! program {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/path_tracing_", $name, ".dxil"))
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(super) enum Program {
    Sun = 0,
    Contact = 1,
    Guide = 2,
    Bounce = 3,
}
const PROGRAMS: [&[u8]; 4] = [program!("sun"), program!("contact"), program!("guide"), program!("bounce")];

/// The probes' four, the exposure, the air before the sun, and the sun's colour in three.
const BOUNCE_TABLES: usize = 10;
const SUN_BUFFERS: usize = 8;

struct Pass {
    root: ID3D12RootSignature,
    state: ID3D12PipelineState,
}

fn pass(device: &ID3D12Device, program: Program) -> Result<Pass, String> {
    let code = PROGRAMS[program as usize];
    let said = |e: windows::core::Error| format!("{program:?}: {e}");
    // SAFETY: the program has its root signature in it.
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, code) }.map_err(said)?;
    let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
        ..Default::default()
    };
    // SAFETY: all it names is there for the call; what it counts is given back.
    let state = unsafe {
        let state = device.CreateComputePipelineState(&desc);
        ManuallyDrop::drop(&mut desc.pRootSignature);
        state
    };
    Ok(Pass { root, state: state.inspect(ours::pipeline).map_err(said)? })
}

/// The format programs read a depth texture in.
pub(super) fn depth_view(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_FLOAT => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS),
        DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_UNORM => Some(DXGI_FORMAT_R16_UNORM),
        _ => None,
    }
}

fn read_view(device: &ID3D12Device, (texture, format): Seen<'_>, at: Place) {
    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
    };
    // SAFETY: a texture that has this view, and a place the caller has.
    unsafe { device.CreateShaderResourceView(texture, Some(&desc), at) };
}

fn write_view(device: &ID3D12Device, (texture, format): Seen<'_>, at: Place) {
    let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: format, ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D, ..Default::default() };
    // SAFETY: as above.
    unsafe { device.CreateUnorderedAccessView(texture, None, Some(&desc), at) };
}

/// A view of nothing, of the kind the bounce reads at table `i`.
fn no_view(device: &ID3D12Device, i: usize, at: Place) {
    let (dimension, format) = match i {
        1 => (D3D12_SRV_DIMENSION_BUFFER, DXGI_FORMAT_R32_UINT),
        3 | 4 => (D3D12_SRV_DIMENSION_TEXTURE2D, DXGI_FORMAT_R16G16B16A16_FLOAT),
        6 => (D3D12_SRV_DIMENSION_TEXTURE1D, DXGI_FORMAT_R16G16B16A16_FLOAT),
        _ => (D3D12_SRV_DIMENSION_BUFFER, DXGI_FORMAT_R32_TYPELESS),
    };
    let flags = if format == DXGI_FORMAT_R32_TYPELESS { D3D12_BUFFER_SRV_FLAG_RAW } else { D3D12_BUFFER_SRV_FLAG_NONE };
    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: dimension,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: if dimension == D3D12_SRV_DIMENSION_BUFFER {
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: 1, Flags: flags, ..Default::default() } }
        } else {
            // (One with one dimension begins with the same three numbers.)
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } }
        },
    };
    // SAFETY: a view of nothing.
    unsafe { device.CreateShaderResourceView(None, Some(&desc), at) };
}

/// A flat texture of this size and nothing else.
pub(super) fn fits(texture: &ID3D12Resource, size: [u32; 2]) -> bool {
    // SAFETY: a plain query.
    let d = unsafe { texture.GetDesc() };
    d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && [d.Width, d.Height.into()] == size.map(u64::from) && d.DepthOrArraySize == 1 && d.SampleDesc.Count == 1 && d.MipLevels == 1
}

/// Whether a program can write the lane's format straight into it.
fn takes_writes(out: &ID3D12Resource, format: DXGI_FORMAT) -> bool {
    // SAFETY: a plain query.
    let d = unsafe { out.GetDesc() };
    let bare = match format {
        DXGI_FORMAT_R8_UNORM => DXGI_FORMAT_R8_TYPELESS,
        DXGI_FORMAT_R16G16B16A16_FLOAT => DXGI_FORMAT_R16G16B16A16_TYPELESS,
        DXGI_FORMAT_R16_FLOAT => DXGI_FORMAT_R16_TYPELESS,
        _ => return false,
    };
    d.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS) && (d.Format == format || d.Format == bare)
}

/// Where the programs count what they did. Nobody reads it but a test.
const COUNTED: u64 = 1024;
/// Runs the card has at once: six frames of three programs for a picture and one beside it.
const MOST: usize = 24;

/// What one run has for itself until the card is through with it.
struct Flight {
    lane: Lane,
    size: [u32; 2],
    /// Made when it is first needed: where a program cannot write its picture in place.
    scratch: Option<ID3D12Resource>,
    counted: ID3D12Resource,
    constants: Mapped,
    slots: Option<Mapped>,
    since: Option<Instant>,
    epoch: u64,
}

impl Flight {
    fn new(device: &ID3D12Device, lane: Lane, size: [u32; 2]) -> Result<Self, String> {
        Ok(Self {
            lane,
            size,
            scratch: None,
            counted: written_buffer(device, COUNTED)?,
            constants: Mapped::new(device, (WORDS * 4) as u64)?,
            slots: None,
            since: None,
            epoch: super::epoch(),
        })
    }

    /// Where the program writes: the picture itself if that goes, or else a texture that is copied into it.
    fn target(&mut self, device: &ID3D12Device, reads: &[Seen<'_>; 3], out: &ID3D12Resource) -> Result<ID3D12Resource, String> {
        if reads.iter().all(|(t, _)| *t != out) && takes_writes(out, self.lane.format()) {
            return Ok(out.clone());
        }
        if self.scratch.is_none() {
            self.scratch = Some(passes::texture(device, self.size, self.lane.format())?);
        }
        self.scratch.clone().ok_or_else(|| "no texture to write".into())
    }

    /// The heap's places as they are now, in memory nobody else changes.
    fn slots(&mut self, device: &ID3D12Device, all: &[slots::Slot]) -> Result<u64, String> {
        let bytes = size_of_val(all) as u64;
        if all.len() > SLOTS as usize {
            return Err("more places than there are".into());
        }
        if self.slots.as_ref().is_none_or(|m| m.bytes < bytes) {
            self.slots = Some(Mapped::new(device, bytes)?);
        }
        let to = self.slots.as_ref().ok_or("no room for the places")?;
        // SAFETY: room for them all, and the card is through with what was there.
        unsafe { std::ptr::copy_nonoverlapping(all.as_ptr(), to.cpu as *mut slots::Slot, all.len()) };
        Ok(to.va)
    }

    fn counted_va(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.counted.GetGPUVirtualAddress() }
    }
}

fn written_buffer(device: &ID3D12Device, bytes: u64) -> Result<ID3D12Resource, String> {
    let mut made: Option<ID3D12Resource> = None;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &space::buffer_desc(bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_COMMON, None, &mut made) }
        .map_err(|e| format!("a buffer to count in: {e}"))?;
    made.inspect(|made| ours::buffer(D3D12_HEAP_TYPE_DEFAULT, made, bytes)).ok_or_else(|| "no buffer to count in".into())
}

/// What was written to memory before is there for what follows.
fn memory(list: &List) {
    let barrier = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_ALL,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
    };
    // SAFETY: an open list of ours.
    unsafe { list.Barrier(&[D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &barrier } }]) };
}

#[derive(Default)]
struct Pool {
    flights: Vec<Flight>,
    programs: [Option<Pass>; 4],
    slots: Slots,
}
static POOL: Mutex<Option<Pool>> = Mutex::new(None);

impl Pool {
    fn flight(&mut self, device: &ID3D12Device, lane: Lane, size: [u32; 2]) -> Result<Flight, String> {
        if let Some(i) = self.flights.iter().position(|f| f.since.is_none() && f.size == size && f.lane == lane) {
            return Ok(self.flights.swap_remove(i));
        }
        self.flights.retain(|f| f.since.is_some() || f.lane != lane);
        if self.flights.len() >= MOST {
            return Err("the card has too many of them already".into());
        }
        Flight::new(device, lane, size)
    }
}

/// What the card is through with can be used again. Whether all of an earlier epoch has gone; and all of it goes when nothing is traced any more.
pub(super) fn retire(r: &Renderer) -> bool {
    let mut locked = held(&POOL);
    let Some(pool) = locked.as_mut() else { return true };
    let (on, epoch) = (super::on(), super::epoch());
    pool.flights.retain_mut(|f| {
        if let Some(when) = f.since {
            if !r.lists.through(when) {
                return true;
            }
            f.since = None;
        }
        on && f.epoch == epoch
    });
    if !on && pool.flights.is_empty() {
        *locked = None;
        return true;
    }
    pool.flights.iter().all(|f| f.epoch == epoch)
}

/// Where the card finds `len` bytes of the engine's, if all of them are there in one piece.
fn address(r: &Renderer, at: u64, len: u64) -> Option<u64> {
    let at = r.space.title_address(at);
    if len == 0 || !Space::holds(at, len) || !r.space.backed(at, len) || r.space.run(at, len) != len {
        return None;
    }
    let va = r.space.va(at);
    (va != 0 && va % 4 == 0).then_some(va)
}

/// The scene as the card knows it: the two structures, and the corners of their triangles.
#[derive(Clone, Copy)]
struct Scene {
    roots: [u64; 2],
    corners: [u64; 3],
    flags: u32,
}

fn resolve(r: &Renderer, s: &SceneHandle) -> Option<Scene> {
    if s.epoch != super::epoch() {
        return None;
    }
    let pool = r.rays.pool();
    let mut scene = Scene { roots: s.roots, corners: [pool; 3], flags: 0 };
    for (i, root) in s.roots.into_iter().enumerate() {
        let (at, built) = r.built(root)?;
        if built != s.builds[i] {
            return None;
        }
        scene.roots[i] = at;
        if let Some(offset) = r.rays.beside(at) {
            scene.corners[i + 1] = pool + offset;
            scene.flags |= [camera::NEAR_POSITIONS, camera::FAR_POSITIONS][i];
        }
    }
    Some(scene)
}

/// The slot with the picture's exposure.
fn exposure(r: &Renderer, e: Option<title::Exposure>) -> Option<u32> {
    let e = e?;
    let slot = r.views.of(hooks::view_place(e.view)?);
    let va = r.views.va(slot);
    (e.bytes >= 12 && va != 0 && va % 4 == 0).then_some(slot)
}

/// What a program is given beside its textures.
struct Given {
    program: Program,
    words: [u32; WORDS],
    sun: [u64; SUN_BUFFERS],
    bounce: [Handle; BOUNCE_TABLES],
}

/// What the engine has for a picture.
#[derive(Default)]
pub(super) struct Live {
    pub(super) sun: sun::Inputs,
    pub(super) hits: Option<title::Hits>,
    pub(super) exposure: Option<title::Exposure>,
}

/// `first`: a place in the renderer's ring for views of nothing, in the list's own `heap`.
fn prepare(pool: &mut Pool, r: &Renderer, frame: &Frame<'_>, flight: &mut Flight, (heap, first): (&Visible, u32), scene: Scene, s: &SceneHandle, live: &Live) -> Result<Given, String> {
    let (device, v) = (&r.device, &r.views);
    let constants = flight.constants.va;
    let program = match frame.lane {
        Lane::Sun => Program::Sun,
        Lane::Guide => Program::Guide,
        Lane::Indirect if frame.traced && frame.params.bounces() => Program::Bounce,
        Lane::Indirect => Program::Contact,
    };
    let mut given = Given { program, words: frame.words(), sun: [constants; SUN_BUFFERS], bounce: [Handle::default(); BOUNCE_TABLES] };
    if !frame.traced || !matches!(program, Program::Sun | Program::Bounce) {
        return Ok(given);
    }
    let all = pool.slots.now(v).unwrap_or_default();
    let words = &mut given.words;
    let clouds = live.sun.clouds.filter(|_| frame.params.clouds);
    if program == Program::Sun {
        let hits = live.hits.filter(|h| h.valid_for(s.roots, s.epoch));
        if let Some(h) = hits
            && let Some(records) = address(r, h.records, h.bytes)
            && !all.is_empty()
        {
            given.sun[0] = records;
            given.sun[1] = flight.slots(device, all)?;
            words[word::RECORDS] = h.count.into();
            words[word::SLOTS] = all.len() as u32;
        }
        for (i, least) in [212, 312, 68, 32].into_iter().enumerate() {
            let (at, bytes) = live.sun.buffers[i];
            if bytes >= least
                && let Some(va) = address(r, at, bytes)
            {
                given.sun[2 + i] = va;
                match i {
                    0 | 1 => words[word::SUN_BOUND] |= sun_bound::CONSTANTS << i,
                    _ => words[word::SUN_BYTES + i - 2] = u32::try_from(bytes).unwrap_or(u32::MAX),
                }
            }
        }
        for (i, slot) in live.sun.textures.into_iter().enumerate() {
            if shows(all, slot, TEXTURE, 0) {
                words[word::SUN_TEXTURES + i] = slot;
            }
        }
        if frame.params.clouds {
            words[word::SUN_BOUND] |= sun_bound::CLOUDS_WANTED;
            let there = clouds.filter(|c| shows(all, c.picture, TEXTURE, 0)).and_then(|c| {
                let [numbers, over] = [0, 1].map(|i| address(r, c.buffers[i].0, sun::CLOUD_BYTES[i]));
                Some((numbers?, over?, c.picture))
            });
            static SAID: Once = Once::new();
            if let Some((numbers, over, picture)) = there {
                (given.sun[6], given.sun[7]) = (numbers, over);
                words[word::SUN_BOUND] |= sun_bound::CLOUDS;
                words[word::CLOUD_TEXTURE] = picture;
                SAID.call_once(|| tracing::info!("path tracing: the clouds' shadow is in the sun's"));
            } else {
                super::kept("the clouds' shadow cannot be read: the sun's stays the engine's");
            }
        }
        return Ok(given);
    }
    // The bounce.
    let exposure = exposure(r, live.exposure).filter(|&slot| shows(all, slot, RAW_BUFFER, 12));
    let mut slots = [0; BOUNCE_TABLES];
    slots[..4].copy_from_slice(&live.sun.probes);
    slots[5] = exposure.unwrap_or(0);
    slots[9] = clouds.map_or(0, |c| c.numbers);
    // (What a surface in the picture sends back, the air before the sun and the sun's two others are not looked for.)
    let wanted = [(RAW_BUFFER, 1844), (TYPED_WORDS, 4), (RAW_BUFFER, 56), (TEXTURE, 0), (TEXTURE, 0), (RAW_BUFFER, 12), (0, 0), (RAW_BUFFER, 16), (RAW_BUFFER, 4), (RAW_BUFFER, 584)];
    for (slot, (kind, least)) in slots.iter_mut().zip(wanted) {
        if kind == 0 || !shows(all, *slot, kind, least) {
            *slot = 0;
        }
    }
    words[word::FLAGS] |= scene.flags;
    if frame.sun_color.iter().any(|&v| v > 0.0) {
        words[word::FLAGS] |= camera::BOUNCE_SUN;
    }
    for (i, table) in given.bounce.iter_mut().enumerate() {
        *table = if slots[i] == 0 {
            let n = first + i as u32;
            no_view(device, i, v.at(n));
            heap.card(n)
        } else {
            heap.card(slots[i])
        };
    }
    if !slots[..4].contains(&0) && exposure.is_some() {
        words[word::FLAGS] |= camera::PROBES_BOUND;
    } else {
        super::kept("the engine's probes or the exposure cannot be read: there is contact without light that bounces");
    }
    for (i, flag) in [(7, camera::SUN_LIGHT_BOUND), (8, camera::SUN_SCALE_BOUND), (9, camera::SUN_CLOUDS_BOUND)] {
        if slots[i] != 0 {
            words[word::FLAGS] |= flag;
        }
    }
    let shifts = [
        (word::CACHE_SHIFT, 0),
        (word::HARMONICS_SHIFT, 2),
        (word::EXPOSURE_SHIFT, 5),
        (word::SUN_LIGHT_SHIFT, 7),
        (word::SUN_SCALE_SHIFT, 8),
        (word::SUN_CLOUDS_SHIFT, 9),
    ];
    for (to, i) in shifts {
        words[to] = all.get(slots[i] as usize).map_or(0, |s| s.bias);
    }
    Ok(given)
}

/// Records one program. `views`: of what it reads (three) and of what it writes.
fn run(list: &List, pass: &Pass, flight: &Flight, given: &Given, scene: &Scene, views: [Handle; 4]) {
    // SAFETY: an open list of ours; the program's root signature has these parameters (`shaders/path_tracing/frame.hlsli` and the programs' own); all
    // that is named stays until the card is through.
    unsafe {
        std::ptr::copy_nonoverlapping(given.words.as_ptr(), flight.constants.cpu as *mut u32, WORDS);
        memory(list);
        list.SetComputeRootSignature(&pass.root);
        list.SetPipelineState(&pass.state);
        list.SetComputeRootConstantBufferView(0, flight.constants.va);
        list.SetComputeRootShaderResourceView(1, scene.roots[0]);
        list.SetComputeRootShaderResourceView(2, scene.roots[1]);
        list.SetComputeRootUnorderedAccessView(3, flight.counted_va());
        for (parameter, view) in (4..).zip(views) {
            list.SetComputeRootDescriptorTable(parameter, view);
        }
        match given.program {
            Program::Sun => (8..).zip(given.sun).for_each(|(parameter, va)| list.SetComputeRootShaderResourceView(parameter, va)),
            Program::Bounce => {
                (8..).zip(scene.corners).for_each(|(parameter, va)| list.SetComputeRootUnorderedAccessView(parameter, va));
                (11..).zip(given.bounce).for_each(|(parameter, table)| list.SetComputeRootDescriptorTable(parameter, table));
            }
            Program::Contact | Program::Guide => {}
        }
        list.Dispatch(flight.size[0].div_ceil(8), flight.size[1].div_ceil(8), 1);
    }
}

/// Puts the views of a run into four places.
fn write_views(device: &ID3D12Device, reads: [Seen<'_>; 3], out: Seen<'_>, at: impl Fn(u32) -> Place) {
    (0..).zip(reads).for_each(|(i, seen)| read_view(device, seen, at(i)));
    write_view(device, out, at(3));
}

/// Fills `out`, the lane's picture, which is at home before and after like all it reads: the depth, the way surfaces face, what the engine has.
pub(super) fn record(r: &Renderer, list: &List, frame: &Frame<'_>, reads: [Seen<'_>; 3], out: &ID3D12Resource, s: &SceneHandle, live: &Live) -> Result<(), Why> {
    if !fits(out, frame.size) || reads.iter().any(|(t, _)| !fits(t, frame.size)) {
        return Err(Why::Size);
    }
    let scene = resolve(r, s).ok_or(Why::Scene)?;
    let mut locked = held(&POOL);
    if !super::on() {
        return Err(Why::Off);
    }
    let pool = locked.get_or_insert_with(Pool::default);
    let device = &r.device;
    let mut done = || -> Result<(), String> {
        let mut flight = pool.flight(device, frame.lane, frame.size)?;
        let heap = clock::views_here().ok_or("no list of ours")?;
        let first = Views::ring_slot(r.block(&heap).ok_or("no room in the ring of views")?, 0);
        let given = prepare(pool, r, frame, &mut flight, (&heap, first + 4), scene, s, live)?;
        let program = given.program as usize;
        if pool.programs[program].is_none() {
            pool.programs[program] = Some(pass(device, given.program)?);
        }
        let pass = pool.programs[program].as_ref().ok_or("no program")?;
        let target = flight.target(device, &reads, out)?;
        write_views(device, reads, (&target, frame.lane.format()), |n| r.views.at(first + n));
        // (In a list of DLSS's others may be set.)
        r.views.set_heaps(list, &heap);
        reads.iter().for_each(|(t, _)| turn(list, t, Is::Home, Is::Read));
        turn(list, &target, Is::Home, Is::Written);
        run(list, pass, &flight, &given, &scene, [0, 1, 2, 3].map(|n| heap.card(first + n)));
        reads.iter().for_each(|(t, _)| turn(list, t, Is::Read, Is::Home));
        turn(list, &target, Is::Written, Is::Home);
        if target != *out {
            // SAFETY: two textures of one size and kind, both at home.
            unsafe { list.CopyResource(out, &target) };
        }
        flight.since = Some(Instant::now());
        pool.flights.push(flight);
        Ok(())
    };
    done().map_err(|why| {
        tracing::warn!("path tracing: {:?}: {why}", frame.lane);
        Why::Card
    })
}

#[cfg(test)]
#[path = "gpu_tests.rs"]
mod tests;
