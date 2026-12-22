//! The reflections' hit distance for DLSS Ray Reconstruction (`DLSSD.SpecularHitDistance`, a
//! `R16F` texture at the render size, in metres): how far each reflected ray went, which lets the
//! denoiser move a reflection with its own depth instead of the surface's and keep a mirror's
//! reflections sharp. Off by default (`LEONIDA_RR_HIT_DISTANCE`), and with no effect while ray
//! reconstruction is not asked for and usable ([`super::wanted`]).
//!
//! The title keeps the distance for a moment only: when the program of its reflections' temporal
//! resolve ([`RESOLVE`]) runs, the view 16 dwords into its second root table ([`VIEW`]) is a
//! `RGBA16F` texture whose active region holds, in red, the signed distance a reflected ray went
//! (the title writes 10000 where it lost the ray, or hit the sky), and the first 8 bytes of the
//! constant buffer 1032 dwords into its first root table ([`REFL_CBV`]) are the active region's
//! size as two floats: half the render size on the console's settings, all of it at the highest
//! global illumination quality. Both places were read from that program's code.
//!
//! [`snapshot`] copies the active region into a texture of ours, on the list that dispatches the
//! program, right before the dispatch; the decode pass ([`super::decode`]) filters it into the
//! texture NGX reads. Nothing of the title's shaders, pipelines or denoisers changes.
//!
//! What is left out: a view of memory the title placed (a [`crate::descriptor::View::Placed`]) is not
//! followed, nor is a single-channel hit distance; a frame whose program was not seen gets none.
//!
//! Adapted from a GPL-3.0 port (see docs/credits.md).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::host::HostList;
use crate::object::This;

/// The program whose dispatch the snapshot is taken at (`CS_TemporalResolve2_Opaque_FrameStatistics`).
pub(crate) const RESOLVE: &str = "71883e40620a567a";
/// Its hit distance view: root table 1, 16 dwords in.
pub(crate) const VIEW: (usize, u64) = (1, 16);
/// Its constant buffer view of the active region's size: root table 0, 1032 dwords in
/// (4128 bytes), the size in the buffer's first 8 bytes.
pub(crate) const REFL_CBV: (usize, u64) = (0, 1032);
/// The bytes of one view descriptor record of the title's heaps.
const RECORD_BYTES: u64 = 32;
/// Snapshots in turn: none is written while a list that names it has not run.
pub(super) const RING: usize = 4;
/// The snapshots' state between their copies: a shader's read outside the pixel stage (legal on
/// every queue).
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
/// The state the distance texture is in between passes and when handed to NGX.
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0,
);
/// The format of the snapshots, and of the sources they are taken of (typeless or not).
const SNAPSHOT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
/// Seconds between two lines about frames that lack the distance.
const SAID_EVERY_SECS: u64 = 10;

/// `LEONIDA_RR_HIT_DISTANCE`: `1`, `on`, `true` or `yes`; off otherwise. Read once.
pub(super) fn switch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        super::switch(
            std::env::var("LEONIDA_RR_HIT_DISTANCE").ok().as_deref(),
            false,
        )
    })
}

/// Ray reconstruction is asked for with the switch on: [`crate::draw`] looks the program up from
/// then on, and the evaluations set the distance (null where a frame has none).
static ARMED: AtomicBool = AtomicBool::new(false);

/// Whether `crate::draw` and `crate::dlss` have anything to do here: one relaxed load, false for
/// all of a run with the switch off or without ray reconstruction.
#[inline(always)]
pub(crate) fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// Ray reconstruction was asked for (`on`) or not any more, or failed: armed only with the switch
/// on; what is held goes when it is not.
pub(super) fn arm(on: bool) {
    if on && switch_on() {
        if !ARMED.swap(true, Relaxed) {
            tracing::info!(
                "DLSS Ray Reconstruction: the reflections' hit distance is asked for, given where the title's \
                 reflection resolve leaves one (LEONIDA_RR_HIT_DISTANCE)"
            );
        }
    } else if ARMED.swap(false, Relaxed) {
        release();
    }
}

/// The frame a snapshot is taken for, and one is wanted for: the one being recorded.
pub(crate) fn current_frame() -> u64 {
    crate::queue::presented() + 1
}

/// The format a snapshot of a source of `format` has, if the source is one we copy: the title's
/// `RGBA16F` texture, typeless or not.
fn snapshot_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    matches!(
        format,
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_TYPELESS
    )
    .then_some(SNAPSHOT)
}

/// The format a compute shader reads the title's depth through, if it can.
pub(super) fn depth_view_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match crate::mvfg::read_format(format) {
        read @ (DXGI_FORMAT_R32_FLOAT
        | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
        | DXGI_FORMAT_R24_UNORM_X8_TYPELESS
        | DXGI_FORMAT_R16_UNORM) => Some(read),
        _ => None,
    }
}

/// The title's two plane distances (in its order) as `[near, far]`, `far` 0 for none (an infinite
/// far plane); `None` where they cannot tell a depth's distance.
pub(super) fn planes(raw: [f32; 2]) -> Option<[f32; 2]> {
    if raw.iter().any(|v| v.is_nan()) {
        return None;
    }
    let (near, far) = (raw[0].min(raw[1]), raw[0].max(raw[1]));
    if !(near.is_finite() && near > 0.0) {
        return None;
    }
    // (FLT_MAX stands for infinity too: a sum with it only loses the near plane.)
    if far >= 1.0e30 {
        return Some([near, 0.0]);
    }
    (far > near).then_some([near, far])
}

/// The handle of the record `dwords` dwords into the table at `base`, if it and the whole record lie in
/// the heap `[heap_start, heap_end)` and on a record boundary.
pub(crate) fn checked_handle(
    base: u64,
    dwords: u64,
    heap_start: u64,
    heap_end: u64,
) -> Option<u64> {
    if heap_start == 0 || heap_end <= heap_start || base < heap_start || base >= heap_end {
        return None;
    }
    if !(base - heap_start).is_multiple_of(RECORD_BYTES) {
        return None;
    }
    let offset = dwords.checked_mul(4)?;
    if !offset.is_multiple_of(RECORD_BYTES) {
        return None;
    }
    let handle = base.checked_add(offset)?;
    let end = handle.checked_add(RECORD_BYTES)?;
    (end <= heap_end).then_some(handle)
}

/// The active region's size the resolve's constant buffer at `addr` (`size` bytes) holds, if it can
/// be read.
pub(crate) fn read_cbv_size(addr: u64, size: u32) -> Option<[f32; 2]> {
    if addr == 0 || size < 8 {
        return None;
    }
    // Memory the GPU owns is read on the card, not here (a read there is a stale one, and counted).
    if crate::regions::touches_taken(addr as usize, 8) {
        return None;
    }
    let mut bytes = [0u8; 8];
    if !crate::host::read_into(addr as *const u8, &mut bytes) {
        return None;
    }
    Some([
        f32::from_le_bytes(bytes[0..4].try_into().ok()?),
        f32::from_le_bytes(bytes[4..8].try_into().ok()?),
    ])
}

/// The active region of a source texture of `source` size: the constant buffer's size where it
/// reads (and is whole and inside the texture); else the texture itself where it is plainly the
/// reflections' own (no bigger than half the render size); else none. A size that cannot be
/// told is never guessed: a full-size texture with a quarter of it active would be stretched.
pub(crate) fn active_size(
    source: [u32; 2],
    cbv: Option<[f32; 2]>,
    render: [u32; 2],
) -> Option<[u32; 2]> {
    if source.contains(&0) {
        return None;
    }
    match cbv {
        Some([w, h]) => {
            let inside = |v: f32, limit: u32| v.is_finite() && v >= 1.0 && v <= limit as f32 + 0.5;
            (inside(w, source[0]) && inside(h, source[1])).then(|| {
                [
                    (w.round() as u32).clamp(1, source[0]),
                    (h.round() as u32).clamp(1, source[1]),
                ]
            })
        }
        None => (0..2)
            .all(|i| render[i] > 0 && source[i] <= render[i].div_ceil(2))
            .then_some(source),
    }
}

/// Whether an active region of `active` is the reflections' resolution of a frame rendered at
/// `render`: all of it or half of it (a pixel of room each way, for the rounding).
pub(crate) fn plausible(active: [u32; 2], render: [u32; 2]) -> bool {
    let near = |a: u32, r: u32| a.abs_diff(r) <= 1;
    let half = |a: u32, r: u32| (u64::from(a) * 2).abs_diff(u64::from(r)) <= 2;
    render.iter().all(|&r| r > 0)
        && ((0..2).all(|i| active[i] >= 1 && near(active[i], render[i]))
            || (0..2).all(|i| active[i] >= 1 && half(active[i], render[i])))
}

/// The snapshots' ring, whatever its slots are.
struct Newest {
    index: usize,
    frame: u64,
    seq: u64,
    /// The source's format, for the line said the first time.
    format: i32,
}

pub(super) struct Ring<T> {
    size: [u32; 2],
    slots: Vec<Arc<T>>,
    next: usize,
    newest: Option<Newest>,
}

pub(super) struct State<T> {
    ring: Option<Ring<T>>,
    /// Bumped by whatever invalidates what is published or recorded: a capture that began before
    /// it never publishes.
    generation: u64,
    seq: u64,
    /// The latest frame a capture began or was invalidated for: an older one is dropped.
    latest_frame: u64,
}

/// A slot taken for a capture. The ring holds one share of every slot, and a list that names it
/// another until it is reset: a slot with the ring's alone is read and written by nothing.
pub(super) struct Taken<T> {
    generation: u64,
    seq: u64,
    index: usize,
    pub(super) slot: Arc<T>,
}

pub(super) enum Step<T> {
    Taken(Taken<T>),
    /// There is no ring of this size: the caller makes slots (outside the lock) and installs them.
    Alloc {
        generation: u64,
    },
    /// No slot is free, or the capture is of an older frame than one seen.
    Busy,
}

impl<T> State<T> {
    pub(super) const fn new() -> Self {
        State {
            ring: None,
            generation: 0,
            seq: 0,
            latest_frame: 0,
        }
    }

    /// Takes the ring out, for the caller to drop outside the lock: what began before cannot
    /// publish into one made later.
    pub(super) fn clear(&mut self) -> Option<Ring<T>> {
        self.generation = self.generation.wrapping_add(1);
        self.latest_frame = 0;
        self.ring.take()
    }

    /// Nothing published stands for `frame` or before it, and no capture begun before this can
    /// publish (ignored for a frame older than one seen).
    pub(super) fn invalidate(&mut self, frame: u64) {
        if frame < self.latest_frame {
            return;
        }
        self.latest_frame = frame;
        self.generation = self.generation.wrapping_add(1);
        if let Some(ring) = self.ring.as_mut() {
            ring.newest = None;
        }
    }

    pub(super) fn begin(&mut self, size: [u32; 2], frame: u64) -> Step<T> {
        if frame < self.latest_frame || size.contains(&0) {
            return Step::Busy;
        }
        if self.ring.as_ref().is_none_or(|r| r.size != size) {
            self.invalidate(frame);
            return Step::Alloc {
                generation: self.generation,
            };
        }
        self.take(frame).map_or(Step::Busy, Step::Taken)
    }

    /// The next slot nothing but the ring holds, in turn. A published one goes unpublished.
    fn take(&mut self, frame: u64) -> Option<Taken<T>> {
        let ring = self.ring.as_mut()?;
        let n = ring.slots.len();
        for k in 0..n {
            let index = (ring.next + k) % n;
            if Arc::strong_count(&ring.slots[index]) != 1 {
                continue;
            }
            if ring.newest.as_ref().is_some_and(|w| w.index == index) {
                ring.newest = None;
            }
            ring.next = (index + 1) % n;
            self.latest_frame = frame;
            self.seq = self.seq.wrapping_add(1);
            return Some(Taken {
                generation: self.generation,
                seq: self.seq,
                index,
                slot: ring.slots[index].clone(),
            });
        }
        self.invalidate(frame);
        None
    }

    /// Puts the slots made for `size` in place of the ring's, if nothing invalidated since `generation`;
    /// the slot taken, and the old and unused slots (dropped outside the lock by the caller).
    pub(super) fn install(
        &mut self,
        size: [u32; 2],
        frame: u64,
        generation: u64,
        slots: Vec<Arc<T>>,
    ) -> (Option<Taken<T>>, Vec<Arc<T>>) {
        if self.generation != generation || frame < self.latest_frame || slots.len() != RING {
            return (None, slots);
        }
        self.generation = self.generation.wrapping_add(1);
        let old = self
            .ring
            .replace(Ring {
                size,
                slots,
                next: 0,
                newest: None,
            })
            .map_or_else(Vec::new, |r| r.slots);
        (self.take(frame), old)
    }

    /// Whether the capture `taken` for `frame` is now the newest, unless something invalidated or
    /// a newer capture is published.
    pub(super) fn publish(&mut self, taken: &Taken<T>, frame: u64, format: i32) -> bool {
        if self.generation != taken.generation || frame < self.latest_frame {
            return false;
        }
        let Some(ring) = self.ring.as_mut() else {
            return false;
        };
        if ring
            .newest
            .as_ref()
            .is_some_and(|w| frame < w.frame || taken.seq <= w.seq)
        {
            return false;
        }
        ring.newest = Some(Newest {
            index: taken.index,
            frame,
            seq: taken.seq,
            format,
        });
        true
    }

    /// The newest snapshot, if it was taken for `frame` (never one of another frame), with a share
    /// of its slot for the list that reads it.
    pub(super) fn newest_for_frame(&self, frame: u64) -> Option<(Arc<T>, [u32; 2], i32)> {
        let ring = self.ring.as_ref()?;
        let newest = ring.newest.as_ref().filter(|w| w.frame == frame)?;
        Some((
            ring.slots.get(newest.index)?.clone(),
            ring.size,
            newest.format,
        ))
    }
}

/// One snapshot texture.
pub(super) struct Slot {
    pub(super) texture: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Slot {}
// SAFETY: as above.
unsafe impl Sync for Slot {}

static RINGS: Mutex<State<Slot>> = Mutex::new(State::new());
/// Whether the ring or the distance texture holds a texture: [`idle`] looks no further than this.
static HOLDING: AtomicBool = AtomicBool::new(false);

fn rings() -> std::sync::MutexGuard<'static, State<Slot>> {
    RINGS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Nothing published stands for `frame` or before it.
pub(crate) fn invalidate(frame: u64) {
    rings().invalidate(frame);
}

fn snapshot_texture(device: &ID3D12Device, size: [u32; 2]) -> Option<Arc<Slot>> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: SNAPSHOT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, REST, None, &mut made)
    }
    .ok()?;
    let made = made?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Some(Arc::new(Slot { texture: made }))
}

/// At the dispatch of the resolve on `list` (its views bound): copies the active region of its
/// hit distance texture (title resource `source`, whose active size the constant buffer says,
/// `cbv`) into the next snapshot. In doubt, no copy: what stood for the frame is dropped.
pub(crate) fn snapshot(list: &HostList, source: usize, cbv: Option<[f32; 2]>, frame: u64) {
    // (Under another upscaler no evaluation takes it, and [`release`] let the textures go.)
    if !crate::rr::wanted() || crate::dlss::upscaler() != crate::dlss::DLSS {
        return;
    }
    // Before the first dispatch of the upscaler there is no frame to guide.
    let Some(render) = crate::dlss::last_render_size() else {
        return;
    };
    let Some(copy) = crate::resource::host_copy(source as This) else {
        invalidate(frame);
        return;
    };
    // The layout the title's barriers have it in at this point of the list.
    let Some(layout) = list.layout_of_now(&copy, 0) else {
        invalidate(frame);
        return;
    };
    // SAFETY: a live texture's description.
    let desc = unsafe { copy.texture.GetDesc() };
    let plain = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.MipLevels == 1
        && desc.DepthOrArraySize == 1
        && desc.SampleDesc.Count == 1
        && desc.Width >= 1
        && desc.Width <= u64::from(u32::MAX)
        && desc.Height >= 1;
    if !plain || snapshot_format(desc.Format).is_none() {
        invalidate(frame);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                format = desc.Format.0,
                width = desc.Width,
                height = desc.Height,
                "DLSS Ray Reconstruction: the reflections' hit distance is not where it was looked for (said once)"
            );
        }
        return;
    }
    let source_size = [desc.Width as u32, desc.Height];
    let Some(active) = active_size(source_size, cbv, render) else {
        invalidate(frame);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                source = format_args!("{}x{}", source_size[0], source_size[1]),
                "DLSS Ray Reconstruction: the reflections' hit distance has no active size that can be told (said once)"
            );
        }
        return;
    };
    let Some(host) = crate::host::host() else {
        return;
    };
    let step = rings().begin(active, frame);
    let taken = match step {
        Step::Taken(taken) => taken,
        Step::Busy => return,
        Step::Alloc { generation } => {
            // Made outside the lock: neither a creation nor a drop runs under it.
            let made: Option<Vec<Arc<Slot>>> = (0..RING)
                .map(|_| snapshot_texture(&host.device, active))
                .collect();
            let Some(made) = made else {
                invalidate(frame);
                return;
            };
            let (taken, old) = rings().install(active, frame, generation, made);
            drop(old);
            HOLDING.store(true, Relaxed);
            match taken {
                Some(taken) => taken,
                None => return,
            }
        }
    };
    // The slot is ours until the list is reset (the ring does not reuse a slot a list names),
    // and the title's texture lives until then too.
    list.hold(Box::new(taken.slot.clone()));
    list.hold(Box::new(copy.clone()));
    let [to, back] = crate::barriers::around(
        &copy.texture,
        crate::barriers::WHOLE,
        layout,
        crate::barriers::ACCESS_COPY_SOURCE,
    );
    let region = D3D12_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: active[0],
        bottom: active[1],
        back: 1,
    };
    // SAFETY: an open list; both textures live (the list holds them); the source goes to a copy
    // source layout and back to the layout it was in, ours from its rest state to a copy
    // destination and back; the region lies inside both.
    unsafe {
        let dst = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&taken.slot.texture),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        let src = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&copy.texture),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        list.list.ResourceBarrier(&[crate::host::transition(
            &taken.slot.texture,
            REST,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )]);
        crate::barriers::record_textures(&list.list, std::slice::from_ref(&to));
        list.list
            .CopyTextureRegion(&dst, 0, 0, 0, &src, Some(&region));
        crate::barriers::record_textures(&list.list, std::slice::from_ref(&back));
        list.list.ResourceBarrier(&[crate::host::transition(
            &taken.slot.texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            REST,
        )]);
    }
    rings().publish(&taken, frame, desc.Format.0);
}

/// The hit distance texture NGX reads, at a render size: ours, shared by the lists that name it.
pub(super) struct Distance {
    pub(super) texture: ID3D12Resource,
    size: [u32; 2],
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Distance {}
// SAFETY: as above.
unsafe impl Sync for Distance {}

static OUTPUT: Mutex<Option<Arc<Distance>>> = Mutex::new(None);

/// The distance texture for a `size` frame, made (again) if there is none of that size. It is in
/// [`READ`] between passes.
pub(super) fn output(device: &ID3D12Device, size: [u32; 2]) -> Result<Arc<Distance>, &'static str> {
    let mut slot = OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(have) = slot.as_ref().filter(|d| d.size == size) {
        return Ok(have.clone());
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, READ, None, &mut made)
    }
    .map_err(|_| "no texture for the hit distance")?;
    let made = made.ok_or("no texture for the hit distance")?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
    let distance = Arc::new(Distance {
        texture: made,
        size,
    });
    // (The old one goes once the lists that named it have run.)
    *slot = Some(distance.clone());
    HOLDING.store(true, Relaxed);
    Ok(distance)
}

/// What the filter pass is given for a frame: a snapshot of this frame, the depth the filter stops
/// edges at, and what tells the depth's distances.
pub(crate) struct Given<'a> {
    pub(super) snapshot: Arc<Slot>,
    pub(super) active: [u32; 2],
    /// The source's format, as the title's resource has it.
    pub(super) format: i32,
    pub(super) render: [u32; 2],
    pub(super) depth: &'a ID3D12Resource,
    pub(super) depth_format: DXGI_FORMAT,
    pub(super) planes: Option<[f32; 2]>,
    pub(super) inverted: bool,
}

/// What an evaluation was given: for NGX, and for the line said the first time.
pub(crate) struct Used {
    pub(super) distance: Arc<Distance>,
    pub(super) active: [u32; 2],
    pub(super) render: [u32; 2],
    pub(super) format: i32,
}

impl Used {
    /// What `given` was filtered into `distance`.
    pub(super) fn of(distance: Arc<Distance>, given: &Given<'_>) -> Used {
        Used {
            distance,
            active: given.active,
            render: given.render,
            format: given.format,
        }
    }

    /// The texture, for `DLSSD.SpecularHitDistance`.
    pub(crate) fn as_raw(&self) -> *mut c_void {
        self.distance.texture.as_raw()
    }
}

/// The hit distance for the frame an evaluation is recorded for: this frame's snapshot, where the
/// switch is on (`None` with no work where it is off) and there is one that fits the frame. Says
/// why not (at changes). Never stops ray reconstruction: a frame without goes without.
pub(crate) fn for_dispatch<'a>(
    depth: Option<&'a ID3D12Resource>,
    render: [u32; 2],
    planes_raw: [f32; 2],
    inverted: bool,
) -> Option<Given<'a>> {
    if !armed() {
        return None;
    }
    let Some((snapshot, active, format)) = rings().newest_for_frame(current_frame()) else {
        lacks("the title's reflection resolve left none for this frame");
        return None;
    };
    if !plausible(active, render) {
        lacks("its active region is neither the render size nor half of it");
        return None;
    }
    let Some(depth) = depth else {
        lacks("there is no depth to stop the filter at edges");
        return None;
    };
    // SAFETY: a live host texture.
    let depth_desc = unsafe { depth.GetDesc() };
    let covers = depth_desc.Width >= u64::from(render[0]) && depth_desc.Height >= render[1];
    let Some(depth_format) = depth_view_format(depth_desc.Format).filter(|_| covers) else {
        lacks("the depth is smaller than the scene or cannot be read by a shader");
        return None;
    };
    Some(Given {
        snapshot,
        active,
        format,
        render,
        depth,
        depth_format,
        planes: planes(planes_raw),
        inverted,
    })
}

/// What was said last about whether evaluations have the distance, and when.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Said {
    Nothing,
    Given,
    Lacks(&'static str),
}

static SAID: Mutex<Said> = Mutex::new(Said::Nothing);
static SAID_AT: AtomicU64 = AtomicU64::new(0);

/// Whether a line last said at second `last` (0: never) is said again at second `now`.
fn said_now(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= SAID_EVERY_SECS
}

fn seconds() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    // From 1: 0 stands for never said.
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
        + 1
}

/// The frame has no distance, `why`: said when that is a change (the distance was there, or the
/// reason is another), at most every few seconds.
pub(super) fn lacks(why: &'static str) {
    let was = std::mem::replace(
        &mut *SAID.lock().unwrap_or_else(|e| e.into_inner()),
        Said::Lacks(why),
    );
    if was == Said::Lacks(why) {
        return;
    }
    let (last, now) = (SAID_AT.load(Relaxed), seconds());
    if said_now(last, now)
        && SAID_AT
            .compare_exchange(last, now, Relaxed, Relaxed)
            .is_ok()
    {
        tracing::info!(
            "DLSS Ray Reconstruction: no reflection hit distance for the frames that lack one ({why})"
        );
    }
}

static WITH: AtomicU64 = AtomicU64::new(0);
static WITHOUT: AtomicU64 = AtomicU64::new(0);

/// An evaluation of ray reconstruction went through, with `used` as its hit distance (`None`: null).
pub(crate) fn evaluated(used: Option<&Used>) {
    if !armed() {
        return;
    }
    let Some(used) = used else {
        WITHOUT.fetch_add(1, Relaxed);
        return;
    };
    WITH.fetch_add(1, Relaxed);
    let was = std::mem::replace(
        &mut *SAID.lock().unwrap_or_else(|e| e.into_inner()),
        Said::Given,
    );
    if was != Said::Given {
        static FIRST: AtomicBool = AtomicBool::new(false);
        if !FIRST.swap(true, Relaxed) {
            tracing::info!(
                active = format_args!("{}x{}", used.active[0], used.active[1]),
                render = format_args!("{}x{}", used.render[0], used.render[1]),
                source_format = used.format,
                "DLSS Ray Reconstruction: the reflections' hit distance is given (LEONIDA_RR_HIT_DISTANCE)"
            );
        }
    }
}

/// Evaluations with and without the distance since the last call (the report's).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn take_counts() -> (u64, u64) {
    (WITH.swap(0, Relaxed), WITHOUT.swap(0, Relaxed))
}

/// Ray reconstruction is not asked for or not usable any more (checked at every dispatch the title
/// makes without it): what is held goes, to be made again at the size of a later frame.
#[inline]
pub(crate) fn idle() {
    if HOLDING.load(Relaxed) {
        release();
    }
}

/// Lets go of the ring, the distance texture and what was said. A list that names one holds its
/// own share, so a texture goes once the lists that name it have run.
pub(super) fn release() {
    let old = rings().clear();
    drop(old);
    drop(OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).take());
    HOLDING.store(false, Relaxed);
    *SAID.lock().unwrap_or_else(|e| e.into_inner()) = Said::Nothing;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_unless_asked_and_asking_for_ray_reconstruction_alone_arms_nothing() {
        assert!(!super::super::switch(None, false));
        assert!(!super::super::switch(Some(""), false));
        assert!(!super::super::switch(Some("0"), false));
        assert!(super::super::switch(Some("1"), false));
        // The switch is not set in the tests' environment: ray reconstruction asked for arms none.
        if std::env::var_os("LEONIDA_RR_HIT_DISTANCE").is_none() {
            arm(true);
            assert!(!armed());
        }
        assert!(for_dispatch(None, [1920, 1080], [0.1, 1000.0], false).is_none());
        assert!(!HOLDING.load(Relaxed));
    }

    #[test]
    fn the_resolve_s_views_are_at_their_places() {
        // Root table 1, 64 bytes in.
        assert_eq!(VIEW.1 * 4, 0x40);
        // Root table 0, 4128 bytes in.
        assert_eq!(REFL_CBV.1 * 4, 0x1020);
        assert_eq!((VIEW.0, REFL_CBV.0), (1, 0));
        assert_eq!(RESOLVE.len(), 16);
        // Both lie on a record boundary of the title's heaps.
        assert_eq!(VIEW.1 * 4 % RECORD_BYTES, 0);
        assert_eq!(REFL_CBV.1 * 4 % RECORD_BYTES, 0);
    }

    #[test]
    fn a_record_outside_its_heap_or_off_a_boundary_is_not_followed() {
        let (start, end) = (0x1000, 0x1000 + 32 * 100);
        assert_eq!(checked_handle(start, 16, start, end), Some(start + 64));
        assert_eq!(
            checked_handle(start + 32 * 3, 1032, start, end),
            None,
            "past the end"
        );
        assert_eq!(
            checked_handle(start + 32 * 98, 16, start, end),
            None,
            "the record would end past the heap"
        );
        assert_eq!(
            checked_handle(start + 32 * 97, 16, start, end),
            Some(start + 32 * 99),
            "the last record of the heap"
        );
        assert_eq!(
            checked_handle(start + 5, 16, start, end),
            None,
            "a table off a record"
        );
        assert_eq!(
            checked_handle(start, 15, start, end),
            None,
            "an offset off a record"
        );
        assert_eq!(
            checked_handle(start - 32, 16, start, end),
            None,
            "a table before the heap"
        );
        assert_eq!(
            checked_handle(end, 0, start, end),
            None,
            "a table past the heap"
        );
        assert_eq!(checked_handle(start, 16, 0, end), None, "no heap");
        assert_eq!(checked_handle(start, 16, end, start), None, "an empty heap");
        assert_eq!(
            checked_handle(u64::MAX - 8, 1 << 62, 1, u64::MAX),
            None,
            "an overflow"
        );
    }

    #[test]
    fn the_active_size_is_the_buffers_or_the_textures_when_plainly_half_and_never_a_guess() {
        let render = [1920, 1080];
        // The console's settings: half of the render size in the buffer, in a full-size texture.
        assert_eq!(
            active_size([1920, 1080], Some([960.0, 540.0]), render),
            Some([960, 540])
        );
        // The highest quality: all of it.
        assert_eq!(
            active_size([1920, 1080], Some([1920.0, 1080.0]), render),
            Some([1920, 1080])
        );
        assert_eq!(
            active_size([2688, 1560], Some([2688.0, 1560.0]), [2688, 1560]),
            Some([2688, 1560])
        );
        // A size a hair over the texture (rounding) is clamped to it.
        assert_eq!(
            active_size([1920, 1080], Some([1920.4, 1080.0]), render),
            Some([1920, 1080])
        );
        // No buffer: a texture of half the size is its own active region (odd sizes round up).
        assert_eq!(active_size([960, 540], None, render), Some([960, 540]));
        assert_eq!(
            active_size([961, 541], None, [1921, 1081]),
            Some([961, 541])
        );
        // No buffer and a full-size texture: ambiguous, refused (a quarter of it may be the active part).
        assert_eq!(active_size([1920, 1080], None, render), None);
        assert_eq!(active_size([960, 540], None, [0, 0]), None);
        // A size that cannot be right is refused, not replaced by a guess.
        for bad in [
            [f32::NAN, 540.0],
            [960.0, f32::INFINITY],
            [0.0, 540.0],
            [0.9, 540.0],
            [4096.0, 540.0],
            [960.0, -1.0],
        ] {
            assert_eq!(
                active_size([1920, 1080], Some(bad), render),
                None,
                "{bad:?}"
            );
            assert_eq!(
                active_size([960, 540], Some(bad), render),
                None,
                "{bad:?} in a half-size texture"
            );
        }
        assert_eq!(active_size([0, 1080], Some([960.0, 540.0]), render), None);
    }

    #[test]
    fn only_the_render_size_or_half_of_it_fits_a_frame() {
        let render = [1707, 960];
        assert!(plausible([1707, 960], render));
        assert!(plausible([854, 480], render), "half, rounded up");
        assert!(plausible([853, 480], render), "half, rounded down");
        assert!(plausible([1706, 959], render), "a pixel off");
        // One axis of each, a quarter, another size, nothing.
        assert!(!plausible([1707, 480], render));
        assert!(!plausible([427, 240], render));
        assert!(!plausible([1280, 720], render));
        assert!(!plausible([0, 0], render));
        assert!(!plausible([1, 1], [0, 0]));
    }

    #[test]
    fn planes_are_told_in_either_order_and_a_far_plane_may_be_infinite() {
        assert_eq!(planes([1000.0, 0.1]), Some([0.1, 1000.0]));
        assert_eq!(planes([0.1, 1000.0]), Some([0.1, 1000.0]));
        assert_eq!(planes([0.1, f32::INFINITY]), Some([0.1, 0.0]));
        assert_eq!(planes([f32::MAX, 0.1]), Some([0.1, 0.0]));
        for bad in [
            [0.0, 10.0],
            [f32::NAN, 10.0],
            [1.0, 1.0],
            [-1.0, 10.0],
            [10.0, f32::NAN],
            [f32::INFINITY, f32::INFINITY],
        ] {
            assert_eq!(planes(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_depth_is_read_through_its_data_and_other_formats_are_refused() {
        assert_eq!(
            depth_view_format(DXGI_FORMAT_R32_TYPELESS),
            Some(DXGI_FORMAT_R32_FLOAT)
        );
        assert_eq!(
            depth_view_format(DXGI_FORMAT_D32_FLOAT),
            Some(DXGI_FORMAT_R32_FLOAT)
        );
        assert_eq!(
            depth_view_format(DXGI_FORMAT_R32G8X24_TYPELESS),
            Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS)
        );
        assert_eq!(
            depth_view_format(DXGI_FORMAT_R24G8_TYPELESS),
            Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS)
        );
        assert_eq!(
            depth_view_format(DXGI_FORMAT_D16_UNORM),
            Some(DXGI_FORMAT_R16_UNORM)
        );
        assert_eq!(depth_view_format(DXGI_FORMAT_R8G8B8A8_UNORM), None);
        assert_eq!(depth_view_format(DXGI_FORMAT_R16G16B16A16_FLOAT), None);
    }

    #[test]
    fn only_the_titles_rgba16f_texture_is_copied() {
        assert_eq!(
            snapshot_format(DXGI_FORMAT_R16G16B16A16_FLOAT),
            Some(SNAPSHOT)
        );
        assert_eq!(
            snapshot_format(DXGI_FORMAT_R16G16B16A16_TYPELESS),
            Some(SNAPSHOT)
        );
        for other in [
            DXGI_FORMAT_R16_FLOAT,
            DXGI_FORMAT_R32_FLOAT,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            DXGI_FORMAT_R8G8B8A8_UNORM,
        ] {
            assert_eq!(snapshot_format(other), None, "{other:?}");
        }
    }

    fn slots(n: usize) -> Vec<Arc<u32>> {
        (0..n as u32).map(Arc::new).collect()
    }

    /// A ring of four slots of `size`, made as the capture makes it, and the first slot taken.
    fn ring_of(state: &mut State<u32>, size: [u32; 2], frame: u64) -> Taken<u32> {
        let Step::Alloc { generation } = state.begin(size, frame) else {
            panic!("a ring is wanted")
        };
        let (taken, old) = state.install(size, frame, generation, slots(RING));
        assert!(old.len() <= RING);
        taken.expect("a slot")
    }

    #[test]
    fn a_snapshot_of_another_frame_is_never_given() {
        let mut state = State::<u32>::new();
        let a = ring_of(&mut state, [960, 540], 10);
        assert!(
            state.newest_for_frame(10).is_none(),
            "taken, not yet published"
        );
        assert!(state.publish(&a, 10, 7));
        assert_eq!(
            state.newest_for_frame(10).map(|(s, size, f)| (*s, size, f)),
            Some((0, [960, 540], 7))
        );
        assert!(
            state.newest_for_frame(11).is_none(),
            "the next frame has none of its own"
        );
        assert!(state.newest_for_frame(9).is_none(), "nor an earlier one's");
    }

    #[test]
    fn an_older_capture_cannot_replace_a_newer_one_or_begin_after_it() {
        let mut state = State::<u32>::new();
        let first = ring_of(&mut state, [960, 540], 10);
        let Step::Taken(second) = state.begin([960, 540], 10) else {
            panic!("a slot")
        };
        assert!(state.publish(&second, 10, 1));
        assert!(
            !state.publish(&first, 10, 2),
            "an older sequence number, published late"
        );
        assert_eq!(state.newest_for_frame(10).map(|(s, ..)| *s), Some(1));
        // A capture for a frame before one that began is refused outright.
        let Step::Taken(next) = state.begin([960, 540], 12) else {
            panic!("a slot")
        };
        assert!(matches!(state.begin([960, 540], 11), Step::Busy));
        assert!(
            !state.publish(&second, 10, 1),
            "an older frame than the latest"
        );
        assert!(state.publish(&next, 12, 3));
    }

    #[test]
    fn a_slot_a_list_names_is_not_written_and_the_ring_gives_up_when_all_are_named() {
        let mut state = State::<u32>::new();
        let first = ring_of(&mut state, [64, 64], 1);
        // Every slot is named by a list (a share held), as lists in flight do.
        let mut named = vec![first.slot.clone()];
        for _ in 1..RING {
            let Step::Taken(t) = state.begin([64, 64], 1) else {
                panic!("a free slot")
            };
            named.push(t.slot.clone());
        }
        drop(first);
        let seen: Vec<u32> = named.iter().map(|s| **s).collect();
        assert_eq!(seen, [0, 1, 2, 3], "four different slots");
        assert!(
            matches!(state.begin([64, 64], 1), Step::Busy),
            "all four are named: no slot is written"
        );
        // One list is reset: its slot is free again, and nothing else is given.
        let freed = named.remove(2);
        drop(freed);
        let Step::Taken(t) = state.begin([64, 64], 2) else {
            panic!("the freed slot")
        };
        assert_eq!(*t.slot, 2);
    }

    #[test]
    fn a_published_snapshot_goes_unpublished_when_its_slot_is_taken_again() {
        let mut state = State::<u32>::new();
        let a = ring_of(&mut state, [64, 64], 1);
        assert!(state.publish(&a, 1, 0));
        let index = a.index;
        drop(a);
        // The ring turns: after four takes the first slot is the next free one.
        for k in 1..RING {
            let Step::Taken(t) = state.begin([64, 64], 1) else {
                panic!("a free slot")
            };
            assert_ne!(t.index, index, "take {k}");
        }
        assert!(
            state.newest_for_frame(1).is_some(),
            "still the newest while its slot is not taken"
        );
        let Step::Taken(again) = state.begin([64, 64], 2) else {
            panic!("a free slot")
        };
        assert_eq!(again.index, index);
        assert!(
            state.newest_for_frame(1).is_none(),
            "a slot about to be written is not offered"
        );
    }

    #[test]
    fn a_new_size_makes_a_new_ring_and_what_began_before_cannot_publish() {
        let mut state = State::<u32>::new();
        let old = ring_of(&mut state, [960, 540], 5);
        assert!(state.publish(&old, 5, 0));
        // The size changes: the published snapshot stands no more, and a capture that began before cannot publish.
        let Step::Alloc { generation } = state.begin([1920, 1080], 6) else {
            panic!("a new ring")
        };
        assert!(state.newest_for_frame(5).is_none());
        let (taken, retired) = state.install([1920, 1080], 6, generation, slots(RING));
        assert_eq!(
            retired.len(),
            RING,
            "the old slots are handed back to be dropped outside the lock"
        );
        let taken = taken.expect("a slot");
        assert!(!state.publish(&old, 5, 0), "a capture from the old ring");
        assert!(state.publish(&taken, 6, 0));
        assert_eq!(
            state.newest_for_frame(6).map(|(_, size, _)| size),
            Some([1920, 1080])
        );
        // Slots made while another thread invalidated or resized are not installed.
        let Step::Alloc { generation } = state.begin([640, 360], 7) else {
            panic!("a new ring")
        };
        state.invalidate(7);
        let (none, unused) = state.install([640, 360], 7, generation, slots(RING));
        assert!(none.is_none());
        assert_eq!(unused.len(), RING);
        // A ring of the wrong number of slots is not installed either.
        let Step::Alloc { generation } = state.begin([640, 360], 8) else {
            panic!("a new ring")
        };
        let (none, unused) = state.install([640, 360], 8, generation, slots(RING - 1));
        assert!(none.is_none());
        assert_eq!(unused.len(), RING - 1);
    }

    #[test]
    fn a_doubt_drops_what_stood_for_the_frame() {
        let mut state = State::<u32>::new();
        let a = ring_of(&mut state, [64, 64], 3);
        assert!(state.publish(&a, 3, 0));
        state.invalidate(3);
        assert!(state.newest_for_frame(3).is_none());
        // An invalidation for an older frame changes nothing.
        let Step::Taken(b) = state.begin([64, 64], 4) else {
            panic!("a slot")
        };
        assert!(state.publish(&b, 4, 0));
        state.invalidate(3);
        assert!(state.newest_for_frame(4).is_some());
    }

    #[test]
    fn a_said_line_is_said_the_first_time_then_every_few_seconds() {
        assert!(said_now(0, 1));
        assert!(!said_now(5, 5 + SAID_EVERY_SECS - 1));
        assert!(said_now(5, 5 + SAID_EVERY_SECS));
    }
}
