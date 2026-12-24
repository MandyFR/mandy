//! The water's own surface in the guides of DLSS Ray Reconstruction (`LEONIDA_RR_WATER`, on by
//! default, and with no effect while ray reconstruction does not answer).
//!
//! The title draws water after its G-buffer, so the guides ([`super::decode`]) hold the ground
//! below it, or nothing: ray reconstruction cannot tell that what it sees there is a reflection,
//! and at night the lights of a town keep their noise on the water. The title's own ray pass for
//! water ([`PREPASSES`]) reads two textures of the view's size: the water's normal, packed as the
//! G-buffer's, with six bits of roughness in alpha, and its depth.
//!
//! [`keep`] copies both on the list that dispatches that pass, right before the dispatch (later in
//! the frame their memory may be another texture's). After the decode, [`overlay`] writes a
//! surface of water into the guides of every pixel where water stands in front of what the depth
//! holds: no colour of its own, two percent of specular over the view's angle, its normal and its
//! roughness, and how far its own rays went ([`super::hit`]), none where that is not known (the one
//! there is the ground's). The pass and its textures are ours: no shader or pipeline of the title's
//! changes.
//!
//! What is left out: a frame in which two views of the scene's size had water (which is the
//! player's cannot be told), water of a view of another size, and water whose textures share memory
//! with others.
//!
//! The idea and what the title's textures hold are from a GPL-3.0 port (see docs/credits.md).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::decode::{self, Decoded};
use super::hit;
use super::pool::{Kind, Pool, Slot, if_never_sent};
use crate::host::HostList;
use crate::object::This;

/// The programs of the title's ray pass for water, without hits found on the screen and with them.
pub(crate) const PREPASSES: [&str; 2] = ["049459e0c78e0d50", "11276d0c8bbe180a"];
/// Where their views of the water's surface and of its depth are: root table 1, so many dwords in.
pub(crate) const SURFACE: (usize, u64) = (1, 72);
pub(crate) const DEPTH: (usize, u64) = (1, 24);

/// Between the copies and the overlay: a shader's read outside the pixel stage.
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
pub(super) const SURFACE_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
/// The colour format a plane of depth is copied into, and read as.
pub(super) const DEPTH_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;

/// Views in a heap of the overlay: the water's two textures, the scene's depth and the copy of the
/// water's rays, then the four outputs (null ones for no copy and no distance).
const VIEWS: u32 = 8;

/// Where there is water, for the overlay and for the pass that asks the same behind it
/// ([`super::motion`]).
pub(super) const STANDS_HLSL: &str = r#"
// Whether water stands at a pixel in front of what the scene's depth holds there (`behind`), by the title's texel of
// its surface and its depth. The larger depth is the nearer. The scene's may hold the water's own by now.
bool water_stands(float4 surface, float depth, float behind)
{
    uint gloss = (uint)round(saturate(surface.a) * 255.0) & 63u;
    return any(surface.rgb) && gloss != 0u && depth > 0.0 && depth <= 1.0 && behind >= 0.0 && depth >= behind * 0.999;
}
"#;

/// The overlay's entry point, behind the decode pass's own functions ([`source`]).
const ENTRY: &str = r#"
Texture2D<float4> w_surface : register(t0);
Texture2D<float> w_depth : register(t1);
Texture2D<float> g_depth : register(t2);
Texture2D<float4> w_rays : register(t3);
RWTexture2D<float4> o_albedo : register(u0);
RWTexture2D<float4> o_normal_roughness : register(u1);
RWTexture2D<float4> o_specular : register(u2);
RWTexture2D<float> o_hit : register(u3);

[RootSignature("RootConstants(num32BitConstants=16, b0), DescriptorTable(SRV(t0, numDescriptors=4), UAV(u0, numDescriptors=4))")]
[numthreads(8, 8, 1)]
void water_guides(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size))
        return;
    float4 surface = w_surface[id.xy];
    if (!water_stands(surface, w_depth[id.xy], g_depth[id.xy]))
        return;
    float3 normal = unpack_normal(surface.rgb);
    // (The two bits above are something else's.)
    float roughness = (float)((uint)round(saturate(surface.a) * 255.0) & 63u) / 63.0;
    float2 ndc = ((float2(id.xy) + 0.5) / float2(size) * 2.0 - 1.0) * float2(1.0, -1.0);
    float3 to_eye = normalize(back.xyz - ndc.x / right_sx.w * right_sx.xyz - ndc.y / up_sy.w * up_sy.xyz);
    float n_dot_v = saturate(abs(dot(normal, to_eye)));
    o_albedo[id.xy] = float4(0.0, 0.0, 0.0, 1.0);
    o_normal_roughness[id.xy] = float4(normal, roughness);
    o_specular[id.xy] = float4(saturate(environment_brdf(float3(0.02, 0.02, 0.02), roughness, n_dot_v)), 1.0);
    o_hit[id.xy] = ray_distance(w_rays, id.xy, true);
}
"#;

/// The overlay's shader: the constants and the functions of the decode pass, then [`ENTRY`]. None
/// if the decode pass's text has no such parts any more.
pub(super) fn source() -> Option<String> {
    let text = decode::SOURCE;
    let part = |from: &str, to: &str| {
        let start = text.find(from)?;
        Some(&text[start..start + text[start..].find(to)?])
    };
    let constants = part("cbuffer Frame", "Texture2D<float4> g_albedo")?;
    let functions = part("// 24-bit octahedral normal", "[RootSignature(ROOT)]")?;
    Some(format!("{constants}{functions}{}{STANDS_HLSL}{ENTRY}", decode::DISTANCE_HLSL))
}

/// `LEONIDA_RR_WATER`: on unless `0`, `off`, `false` or `no`. Read once.
pub(super) fn switch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::switch(std::env::var("LEONIDA_RR_WATER").ok().as_deref(), true))
}

/// Ray reconstruction is asked for with the switch on: `crate::draw` looks the programs up from
/// then on.
static ARMED: AtomicBool = AtomicBool::new(false);

/// Whether `crate::draw` and `crate::dlss` have anything to do here: one relaxed load.
#[inline(always)]
pub(crate) fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// Ray reconstruction was asked for (`on`) or not any more, or failed.
pub(super) fn arm(on: bool) {
    let on = on && switch_on();
    if ARMED.swap(on, Relaxed) != on {
        if on {
            tracing::info!("DLSS Ray Reconstruction: the water's surface is asked for in its guides (LEONIDA_RR_WATER)");
        } else {
            release();
        }
    }
}

/// A frame's water: ours, both of the scene's size and in [`REST`] between lists.
pub(super) struct Kept {
    pub(super) surface: ID3D12Resource,
    pub(super) depth: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Kept {}
// SAFETY: as above.
unsafe impl Sync for Kept {}

/// The copies, and the last frame that has one.
struct Copies<T> {
    pool: Pool<T>,
    newest: Option<(u64, Arc<Slot<T>>)>,
    /// The last frame a pass was seen in.
    seen: u64,
}

impl<T> Copies<T> {
    const fn new() -> Self {
        Copies { pool: Pool::new(), newest: None, seen: 0 }
    }

    /// A pass of `frame` is recorded, whose water is no other's from here: whether it is the
    /// frame's first. No copy stands after this until [`Self::newest`] is set again.
    fn first_of(&mut self, frame: u64) -> bool {
        self.newest = None;
        std::mem::replace(&mut self.seen, frame) != frame
    }

    /// The copy of `frame`, and of no other.
    fn of(&self, frame: u64) -> Option<&Arc<Slot<T>>> {
        self.newest.as_ref().filter(|(at, _)| *at == frame).map(|(_, slot)| slot)
    }
}

static COPIES: Mutex<Copies<Kept>> = Mutex::new(Copies::new());
/// Whether there are textures: [`idle`] looks no further than this.
static HOLDING: AtomicBool = AtomicBool::new(false);

fn copies() -> std::sync::MutexGuard<'static, Copies<Kept>> {
    COPIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Lets the textures go; a list that names them holds its own share.
fn release() {
    let old = {
        let mut copies = copies();
        (copies.newest.take(), copies.pool.clear())
    };
    drop(old);
    HOLDING.store(false, Relaxed);
}

/// Ray reconstruction does not answer: what is held goes.
#[inline]
pub(super) fn idle() {
    if HOLDING.load(Relaxed) {
        release();
    }
}

/// A line said once for each reason a view's water is left out.
fn left_out(why: &'static str) {
    static SAID: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&why) {
        said.push(why);
        tracing::info!("DLSS Ray Reconstruction: a frame's water is left out of the guides: {why} (said once)");
    }
}

fn texture(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> Option<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, REST, None, &mut made) }.ok()?;
    let made = made?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Some(made)
}

/// The size of a pass's surface and depth, if both are textures the copies and the overlay know.
fn readable(surface: &D3D12_RESOURCE_DESC, depth: &D3D12_RESOURCE_DESC) -> Option<[u32; 2]> {
    let plain = |d: &D3D12_RESOURCE_DESC| {
        d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && d.DepthOrArraySize == 1 && d.SampleDesc.Count == 1 && d.MipLevels == 1
    };
    let packed = matches!(surface.Format, DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM);
    // (Their first plane is 32 bits of depth: a copy into a colour texture takes it as it is.)
    let deep = matches!(
        depth.Format,
        DXGI_FORMAT_R32_TYPELESS
            | DXGI_FORMAT_R32_FLOAT
            | DXGI_FORMAT_D32_FLOAT
            | DXGI_FORMAT_R32G8X24_TYPELESS
            | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
    );
    let same = (surface.Width, surface.Height) == (depth.Width, depth.Height);
    (plain(surface) && plain(depth) && packed && deep && same).then_some([u32::try_from(surface.Width).ok()?, surface.Height])
}

/// At the dispatch of the title's ray pass for water on `list` (its views bound): copies the
/// title's surface and depth it reads for the frame. Where it cannot, the frame has no water.
/// Water of a view of another size than the scene's is no concern of the guides.
pub(crate) fn keep(list: &HostList, bound: Option<[usize; 2]>) {
    if !super::wanted() || crate::dlss::upscaler() != crate::dlss::DLSS {
        return;
    }
    // Before the first dispatch of the upscaler there is no frame to guide.
    let Some(render) = crate::dlss::last_render_size() else { return };
    // By the upscale it is recorded ahead of: another thread presents, maybe behind the next frame's
    // water, and that one would then pass for a second view of this frame's.
    let frame = super::next_upscale();
    let found = bound.ok_or("its views cannot be told").and_then(|bound| look(list, bound));
    if found.as_ref().is_ok_and(|found| found.size != render) {
        return left_out("it is not of the scene's size");
    }
    // Held to the end: a pass's water is recorded whole before another's is looked at.
    let mut copies = copies();
    let done = if copies.first_of(frame) {
        found.and_then(|found| copy(list, &mut copies, &found, frame))
    } else {
        Err("two views had water in one frame")
    };
    drop(copies);
    if let Err(why) = done {
        left_out(why);
    }
}

/// What a pass reads: the host copies of the surface and the depth with the layouts the list has
/// them in, and their size.
struct Found {
    surface: (Arc<crate::resource::HostTexture>, u32),
    depth: (Arc<crate::resource::HostTexture>, u32),
    size: [u32; 2],
}

fn look(list: &HostList, bound: [usize; 2]) -> Result<Found, &'static str> {
    let texture = |resource: usize| {
        let resource = resource as This;
        if crate::resource::alias_of(resource).is_some() {
            return Err("one of its textures is another's memory");
        }
        let copy = crate::resource::host_copy(resource).ok_or("one of its textures has no host copy")?;
        let layout = list.layout_of_now(&copy, 0).ok_or("one of its textures is in no known layout")?;
        Ok((copy, layout))
    };
    let (surface, depth) = (texture(bound[0])?, texture(bound[1])?);
    // SAFETY: descriptions of live textures.
    let descs = unsafe { [surface.0.texture.GetDesc(), depth.0.texture.GetDesc()] };
    let size = readable(&descs[0], &descs[1]).ok_or("its textures are not of the formats looked for")?;
    Ok(Found { surface, depth, size })
}

fn copy(list: &HostList, copies: &mut Copies<Kept>, found: &Found, frame: u64) -> Result<(), &'static str> {
    let Found { surface, depth, size } = found;
    let size = *size;
    let host = crate::host::host().ok_or("no host device")?;
    let bytes = u64::from(size[0]) * u64::from(size[1]) * 8;
    let kept = copies
        .pool
        .take(Kind { size, format: SURFACE_FORMAT }, bytes, || {
            HOLDING.store(true, Relaxed);
            let surface = texture(&host.device, size, SURFACE_FORMAT)?;
            Some(Kept { surface, depth: texture(&host.device, size, DEPTH_FORMAT)? })
        })
        .ok_or("no texture of ours is free for it")?;
    list.hold(Box::new(kept.clone()));
    for (ours, (theirs, layout)) in [(&kept.of.surface, surface), (&kept.of.depth, depth)] {
        list.hold(Box::new(theirs.clone()));
        let [there, back] =
            crate::barriers::around(&theirs.texture, crate::barriers::WHOLE, *layout, crate::barriers::ACCESS_COPY_SOURCE);
        // SAFETY: an open list; live textures of one size, which the list holds; the title's goes to
        // a copy source layout and back to the one it was in, ours to a copy destination and back;
        // the first plane whole (a depth's cannot be copied in part).
        unsafe {
            list.list.ResourceBarrier(&[crate::host::transition(ours, REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
            crate::barriers::record_textures(&list.list, std::slice::from_ref(&there));
            list.list.CopyTextureRegion(&whole(ours), 0, 0, 0, &whole(&theirs.texture), None);
            crate::barriers::record_textures(&list.list, std::slice::from_ref(&back));
            list.list.ResourceBarrier(&[crate::host::transition(ours, D3D12_RESOURCE_STATE_COPY_DEST, REST)]);
        }
    }
    // A list given up before it is sent leaves an older frame's water in the copy.
    let of = Arc::downgrade(&kept);
    if_never_sent(list, move || {
        let mut copies = self::copies();
        copies.newest.take_if(|(at, slot)| *at == frame && std::sync::Weak::ptr_eq(&of, &Arc::downgrade(slot)));
    });
    copies.newest = Some((frame, kept));
    Ok(())
}

/// The first subresource of `texture`, as a copy names it.
pub(super) fn whole(texture: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: the same pointer, not counted: a copy location does not own its resource.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    }
}

/// The overlay's pass, made behind the decode pass's on its thread and only with the switch on.
static MADE: OnceLock<Option<decode::Pass>> = OnceLock::new();

/// Makes the pass (on the decode pass's thread).
pub(super) fn make() {
    let _ = MADE.set((|| {
        let host = crate::host::host()?;
        let code = crate::host::compile(&source()?, s!("water_guides"), s!("cs_5_1"))
            .inspect_err(|e| tracing::warn!(error = %e, "DLSS Ray Reconstruction: the water guide shader did not compile"))
            .ok()?;
        decode::build(&host.device, &code)
            .inspect_err(|e| tracing::warn!(error = %e, "DLSS Ray Reconstruction: the water guide pass was not made"))
            .ok()
    })());
}

static HEAPS: Mutex<decode::Heaps> = Mutex::new(decode::Heaps::new());
static NEXT_HEAP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// After the decode of upscale `now`'s guides on `list`: writes the water recorded ahead of it over
/// them, where there is some, which `guides` then says. `depth` is the scene's, readable by a compute shader and inverted (1 near).
/// Leaves the list's heaps, root signature and pipeline changed, as the decode does.
pub(crate) fn overlay(
    list: &HostList,
    guides: &mut Decoded,
    depth: Option<&ID3D12Resource>,
    inverted: bool,
    camera: &[[[f32; 4]; 4]; 2],
    now: u64,
) {
    if !armed() {
        return;
    }
    // (Its reason is said where it was looked for.)
    let Some(water) = copies().of(now).cloned() else { return };
    match record(list, guides, &water, depth, inverted, camera) {
        Ok(()) => guides.water = Some(water),
        Err(why) => left_out(why),
    }
}

fn record(
    list: &HostList,
    guides: &Decoded,
    water: &Arc<Slot<Kept>>,
    depth: Option<&ID3D12Resource>,
    inverted: bool,
    camera: &[[[f32; 4]; 4]; 2],
) -> Result<(), &'static str> {
    if !inverted {
        return Err("the scene's depth is not inverted");
    }
    let size = water.kind.size;
    if guides.size() != size {
        return Err("it is not of the scene's size");
    }
    let pass = MADE.get().and_then(Option::as_ref).ok_or("the pass is not made yet")?;
    let depth = depth.ok_or("there is no scene depth")?;
    // SAFETY: a live texture's description.
    let desc = unsafe { depth.GetDesc() };
    let covers = desc.Width >= u64::from(size[0]) && desc.Height >= size[1];
    let view = hit::depth_view_format(desc.Format).filter(|_| covers).ok_or("the scene's depth cannot be read")?;
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let heap = decode::take_heap(device, &HEAPS, &NEXT_HEAP, VIEWS)?;
    let words = decode::constants(size, camera);
    let distance = guides.hit.as_ref().map(|target| &target.texture);
    let rays = guides.given.water().map(|copied| (&copied.of, copied.kind.format));
    let inputs = [
        (Some(&water.of.surface), SURFACE_FORMAT),
        (Some(&water.of.depth), DEPTH_FORMAT),
        (Some(depth), view),
        (rays.map(|r| r.0), rays.map_or(DXGI_FORMAT_R16G16_FLOAT, |r| r.1)),
    ];
    let outputs = [Some(&guides.albedo), Some(&guides.normal_roughness), Some(&guides.specular), distance];
    write_views(device, &heap, inputs, outputs);
    let writes: Vec<&ID3D12Resource> = outputs.into_iter().flatten().collect();
    let l = &list.list;
    let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    // SAFETY: an open list; views of live textures (the list holds them) in a heap no frame in
    // flight reads (taken in turn); the outputs go from READ to unordered access and back.
    unsafe {
        l.ResourceBarrier(&writes.iter().map(|o| crate::host::transition(o, decode::READ, unordered)).collect::<Vec<_>>());
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(size[0].div_ceil(decode::GROUP), size[1].div_ceil(decode::GROUP), 1);
        l.ResourceBarrier(&writes.iter().map(|o| crate::host::transition(o, unordered, decode::READ)).collect::<Vec<_>>());
    }
    list.keep(&heap);
    list.hold(Box::new(water.clone()));
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::info!(size = format_args!("{}x{}", size[0], size[1]), "DLSS Ray Reconstruction: the water's surface is in the guides");
    }
    Ok(())
}

/// The overlay's views in `heap`, a null one for no texture (writes to it go nowhere).
fn write_views(
    device: &ID3D12Device,
    heap: &ID3D12DescriptorHeap,
    inputs: [(Option<&ID3D12Resource>, DXGI_FORMAT); 4],
    outputs: [Option<&ID3D12Resource>; 4],
) {
    // SAFETY: views of live textures at the eight places of a heap of ours.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
        for (i, (input, format)) in inputs.into_iter().enumerate() {
            device.CreateShaderResourceView(input, Some(&decode::srv(format)), at(i));
        }
        for (i, output) in outputs.into_iter().enumerate() {
            let format = if i == 3 { DXGI_FORMAT_R16_FLOAT } else { DXGI_FORMAT_R16G16B16A16_FLOAT };
            device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&decode::uav(format)), at(4 + i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_armed_with_ray_reconstruction_alone_and_let_go_with_it() {
        if std::env::var_os("LEONIDA_RR_WATER").is_none() {
            assert!(!armed());
            arm(true);
            assert!(armed());
            arm(false);
            assert!(!armed());
        }
        assert!(!HOLDING.load(Relaxed));
    }

    #[test]
    fn a_frame_has_the_water_of_its_only_pass_and_of_no_other_frame() {
        let kind = Kind { size: [1712, 960], format: SURFACE_FORMAT };
        let mut copies = Copies::<u32>::new();
        let keep = |copies: &mut Copies<u32>, frame, of| {
            let first = copies.first_of(frame);
            if first {
                copies.newest = Some((frame, copies.pool.take(kind, 0, || Some(of)).unwrap()));
            }
            first
        };
        assert!(keep(&mut copies, 7, 1));
        assert_eq!(copies.of(7).map(|s| s.of), Some(1));
        assert!(copies.of(6).is_none() && copies.of(8).is_none(), "of no other frame");
        // Which of two passes is the player's view is not known: none of them, nor a third.
        for _ in 0..2 {
            assert!(!keep(&mut copies, 7, 2));
            assert!(copies.of(7).is_none());
        }
        // The next frame's takes the texture of the one before, which no list names.
        assert!(keep(&mut copies, 8, 3));
        assert_eq!(copies.of(8).map(|s| s.of), Some(1), "the same texture");
        assert!(copies.of(7).is_none());
    }

    #[test]
    fn the_overlay_is_built_from_the_decode_pass_and_compiles() {
        let text = source().expect("the decode pass's parts");
        for once in ["bool water_stands", "cbuffer Frame", "float3 unpack_normal", "float3 environment_brdf", "float ray_distance", "void water_guides"] {
            assert_eq!(text.matches(once).count(), 1, "{once}");
        }
        assert!(!text.contains("g_albedo"), "none of the decode's own bindings");
        if let Err(e) = crate::host::compile(&text, s!("water_guides"), s!("cs_5_1")) {
            panic!("{e}");
        }
    }

    #[test]
    fn the_pass_s_views_lie_on_record_boundaries() {
        for (table, dwords) in [SURFACE, DEPTH] {
            assert_eq!(table, 1);
            assert!(hit::checked_handle(0x1000, dwords, 0x1000, 0x1000 + 32 * 10).is_some(), "{dwords}");
        }
    }

    #[test]
    fn water_is_kept_only_in_shapes_the_overlay_knows() {
        let desc = |format, size: [u32; 2]| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let size = [1712, 960];
        for surface in [DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_TYPELESS] {
            for depth in [DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32G8X24_TYPELESS] {
                assert_eq!(readable(&desc(surface, size), &desc(depth, size)), Some(size));
            }
        }
        let good = (desc(DXGI_FORMAT_R8G8B8A8_UNORM, size), desc(DXGI_FORMAT_R32_TYPELESS, size));
        for (surface, depth) in [
            (desc(DXGI_FORMAT_R16G16B16A16_FLOAT, size), good.1),
            (good.0, desc(DXGI_FORMAT_R16_TYPELESS, size)),
            (good.0, desc(DXGI_FORMAT_R32_TYPELESS, [856, 480])),
            (good.0, D3D12_RESOURCE_DESC { DepthOrArraySize: 2, ..good.1 }),
            (D3D12_RESOURCE_DESC { MipLevels: 3, ..good.0 }, good.1),
            (good.0, D3D12_RESOURCE_DESC { SampleDesc: DXGI_SAMPLE_DESC { Count: 4, Quality: 0 }, ..good.1 }),
        ] {
            assert_eq!(readable(&surface, &depth), None);
        }
    }
}
