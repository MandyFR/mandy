//! What takes the place of the engine's calls ([`super::edits`]). The light is given to the engine's lighting before it is written: so what is given is
//! decided by whether the frame before was filled, and what was given is filled in any case. From an earlier port (origin: NOTICE.md).

use super::{Camera, Exposure, Frame, KeyLight, Lighting, Wants, base, call, global, read, scene, sites::*, traced};
use std::sync::{
    Mutex,
    atomic::{
        AtomicU64, AtomicUsize,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
};

/// How the engine says that shaders read a texture.
pub(super) const READ: u16 = 0x103;
/// The targets' formats, by the engine's numbers: R16G16B16A16_FLOAT, R8_UNORM.
const FORMATS: [u8; 2] = [10, 61];
/// Our two targets, as the engine's own are: the light from other surfaces, the sun's shadow.
static TARGETS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The picture a view of the game's is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sample {
    pub(super) viewport: usize,
    pub(super) serial: u64,
    pub(super) jitter: [f32; 2],
    pub(super) epoch: u64,
}

static VIEWS: Mutex<[Option<Sample>; 2]> = Mutex::new([None; 2]);

fn views() -> std::sync::MutexGuard<'static, [Option<Sample>; 2]> {
    VIEWS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether one of the targets can be given to the engine.
pub(super) struct Gate {
    /// The epoch it was filled in, and one (0: it was not): after a reset what was in it is of another picture.
    written: AtomicU64,
    /// The picture whose lighting was given it.
    bound: AtomicU64,
}

impl Gate {
    pub(super) const fn new() -> Self {
        Self { written: AtomicU64::new(0), bound: AtomicU64::new(0) }
    }

    pub(super) fn clear(&self) {
        self.wrote(None);
        self.bound.store(0, Release);
    }

    pub(super) fn wrote(&self, epoch: Option<u64>) {
        self.written.store(epoch.map_or(0, |e| e.wrapping_add(1)), Release);
    }

    pub(super) fn latch(&self, serial: u64, epoch: u64) -> bool {
        if serial == 0 || self.written.load(Acquire).checked_sub(1) != Some(epoch) {
            return false;
        }
        self.bound.store(serial, Release);
        true
    }

    pub(super) fn latched(&self, serial: u64) -> bool {
        serial != 0 && self.bound.load(Acquire) == serial
    }
}

static GATES: [Gate; 2] = [const { Gate::new() }; 2];

fn forget() {
    *views() = [None; 2];
    GATES.iter().for_each(Gate::clear);
}

/// The view of the game's this thread is at: the one that is drawn, or the one that is recorded.
pub(super) fn slot() -> Option<usize> {
    let tls = crate::engine::thread_block();
    if tls == 0 {
        return None;
    }
    unsafe {
        let rva = if read::<u32>(tls + 0x12d8) & 0x26 != 0 {
            RENDERED
        } else {
            RECORDED
        };
        let i = read::<u32>(base() + rva);
        (i < 2).then_some(i as usize)
    }
}

/// The context this thread records with, if it is one for drawing.
pub(super) fn context() -> Option<usize> {
    let tls = crate::engine::thread_block();
    if tls == 0 {
        return None;
    }
    unsafe {
        let ctx = read::<usize>(tls + 0x12a8);
        (ctx != 0 && read::<u8>(ctx + 0x1220c) == 1).then_some(ctx)
    }
}

/// The world itself is drawn, and not one of the pictures beside it.
pub(super) fn layer_zero() -> bool {
    let tls = crate::engine::thread_block();
    tls != 0 && unsafe { read::<u32>(tls + 0x9a0) == 0 }
}

/// The picture this thread is at.
pub(super) fn sample() -> Option<Sample> {
    let s = views()[slot()?]?;
    (s.epoch == traced::epoch()).then_some(s)
}

/// The upscaler moves the camera of a view by part of a pixel: a new picture begins. It has just noted by how much, and that it goes the other way
/// with y; we count both the other way.
pub(super) unsafe extern "system" fn jitter(object: usize, clip: *const [f32; 2]) {
    unsafe {
        if traced::on() {
            let i = read::<u32>(base() + RECORDED) as usize;
            if i < 2 {
                let inverted = read::<u8>(object + 0x147) != 0;
                let jitter = [0x118, 0x120].map(|off| -read::<f32>(object + off + 4 * i));
                let sample = (inverted && jitter.iter().all(|v| v.is_finite())).then(|| Sample {
                    viewport: i,
                    serial: NEXT.fetch_add(1, Relaxed),
                    jitter,
                    epoch: traced::epoch(),
                });
                views()[i] = sample;
            }
        }
        let original: unsafe extern "system" fn(usize, *const [f32; 2]) =
            std::mem::transmute(base() + CLIP_JITTER);
        original(object, clip);
    }
}

/// The engine has light from other surfaces for this frame.
pub(super) unsafe fn enabled() -> bool {
    let base = base();
    unsafe { read::<u8>(base + GI_ENABLED) == 1 && read::<u8>(base + GI_VALID) == 1 }
}

/// Which of two is this frame's.
pub(super) unsafe fn parity(rva: usize) -> Option<usize> {
    let i = unsafe { read::<u32>(base() + rva) };
    (i < 2).then_some(i as usize)
}

/// The texture (or buffer) of a view or a target.
pub(super) unsafe fn backing(view: usize) -> usize {
    if view == 0 {
        0
    } else {
        unsafe { read(view + 8) }
    }
}

/// The object of Direct3D's behind it.
pub(super) unsafe fn resource(view: usize) -> usize {
    let texture = unsafe { backing(view) };
    if texture == 0 {
        0
    } else {
        unsafe { read(texture + 0x20) }
    }
}

/// The view with which programs read a target.
pub(super) unsafe fn srv(target: usize) -> Option<usize> {
    unsafe {
        let tex = backing(target);
        if tex == 0 {
            return None;
        }
        let view = read::<usize>(tex + 0x28);
        (backing(view) == tex).then_some(view)
    }
}

/// The size of the level a view shows.
pub(super) unsafe fn extent(view: usize, target: bool) -> Option<[u32; 2]> {
    unsafe {
        let tex = backing(view);
        if tex == 0 {
            return None;
        }
        let mip = if target {
            (read::<u8>(view + 0x12) >> 1) & 15
        } else if read::<u16>(view + 0x16) >= 0xf000 {
            0
        } else {
            read::<u8>(view + 0x12) & 15
        };
        let size = [0x38, 0x3a].map(|off| u32::from(read::<u16>(tex + off)) >> mip);
        (!size.contains(&0)).then_some(size)
    }
}

/// The engine keeps a state for it.
unsafe fn tracked(tex: usize) -> bool {
    tex != 0
        && unsafe {
            read::<u16>(tex + 0x12).wrapping_sub(1) < read::<u16>(base() + TRACKED)
        }
}

pub(super) unsafe fn usable(view: usize) -> bool {
    unsafe { tracked(backing(view)) && resource(view) != 0 }
}

/// What a view shows is used so from here on: the engine is told as it tells itself.
pub(super) unsafe fn transition(ctx: usize, view: usize, usage: u16) {
    unsafe {
        let tex = backing(view);
        if !tracked(tex) {
            return;
        }
        // (The part it shows is six bytes.)
        let mut range = [u32::MAX, 0xffff];
        std::ptr::copy_nonoverlapping((view + 0x12) as *const u8, range.as_mut_ptr().cast(), 6);
        ((ctx + 0x121a4) as *mut u8).write(1);
        let change: unsafe extern "system" fn(usize, u8, usize, *const u32, u16) =
            std::mem::transmute(base() + TRANSITION);
        change(ctx, 0, tex, range.as_ptr(), usage);
    }
}

/// The list the engine records, with all that was noted for it handed in: ours goes behind that.
pub(super) unsafe fn open(ctx: usize) -> Option<usize> {
    let base = base();
    unsafe {
        let flush: unsafe extern "system" fn(usize) = std::mem::transmute(base + FLUSH);
        let take: unsafe extern "system" fn(usize) -> u64 = std::mem::transmute(base + TAKE_LIST);
        flush(ctx + 0x12780);
        if read::<usize>(ctx + 0x127c8) == 0 {
            take(ctx + 0x12780);
        }
        let list = read::<usize>(ctx + 0x127c8);
        (list != 0).then_some(list)
    }
}

pub(super) fn key_light_of(
    direction: [f32; 3],
    sun: [f32; 3],
    strength: f32,
    tint: [f32; 3],
) -> Option<KeyLight> {
    let dot = |a: [f32; 3], b: [f32; 3]| a.into_iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    let length = dot(direction, direction);
    let radiance = tint.map(|v| v * strength);
    if !(0.98..1.02).contains(&length) || !radiance.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(KeyLight {
        direction,
        radiance,
        is_sun: dot(direction, sun) > 0.9999 * (length * dot(sun, sun)).sqrt(),
    })
}

pub(super) unsafe fn key_light() -> Option<KeyLight> {
    let base = base();
    unsafe {
        key_light_of(
            read(base + DIRECTION),
            read(base + SUN),
            read(base + STRENGTH),
            read(base + TINT),
        )
    }
}

pub(super) unsafe fn exposure(buffer: usize) -> Option<(usize, Exposure)> {
    if buffer == 0 {
        return None;
    }
    unsafe {
        let bytes =
            u64::from(read::<u32>(buffer + 8)) * u64::from(read::<u16>(buffer + 0xc) & 0xfff);
        let view = read::<usize>(buffer + 0x28);
        if bytes == 0 || backing(view) != buffer {
            return None;
        }
        let handle = read(view + 0x18);
        (handle != 0).then_some((view, Exposure { view: handle, bytes }))
    }
}

/// What is known of the picture, and the view of its exposure (0: it was not asked for, or there is none).
pub(super) unsafe fn frame(s: Sample, size: [u32; 2], key: Option<KeyLight>, wants: Wants) -> (Frame, usize) {
    let base = base();
    let at = base + VIEWPORTS + VIEWPORT_STRIDE * s.viewport;
    unsafe {
        let [near, far, fov_degrees, aspect] = read::<[f32; 4]>(at + 0x6d0);
        let camera = Camera { matrix: read(at + 0xc0), near, far, fov_degrees, aspect };
        let scene = scene::current();
        let hits = scene.filter(|_| wants.hits).and_then(|scene| scene::hits(scene));
        let exposure = if wants.exposure {
            let get: unsafe extern "system" fn() -> usize = std::mem::transmute(base + EXPOSURE);
            exposure(get()).filter(|(v, _)| tracked(backing(*v)))
        } else {
            None
        };
        let frame = Frame { viewport: s.viewport as u32, serial: s.serial, jitter: s.jitter, size, camera, key, scene, hits, exposure: exposure.map(|(_, e)| e) };
        (frame, exposure.map_or(0, |(v, _)| v))
    }
}

/// One of our targets goes.
unsafe fn release(i: usize) {
    let target = TARGETS[i].swap(0, AcqRel);
    if target != 0 {
        let drop_target: unsafe extern "system" fn(usize) =
            unsafe { std::mem::transmute(base() + RELEASE_TARGET) };
        unsafe { drop_target(target) };
    }
}

/// The engine makes the targets the surfaces are drawn into (at the start, and when sizes change): ours are made with them, by its own functions.
pub(super) unsafe extern "system" fn create(arg: usize) {
    unsafe {
        let original: unsafe extern "system" fn(usize) =
            std::mem::transmute(base() + CREATE_GUIDES);
        original(arg);
        if !traced::on() {
            return;
        }
        forget();
        let wants = traced::wants();
        let Some(size) = extent(global(NORMAL), true) else {
            tracing::warn!("path tracing: the size of the picture is not to be had; the engine keeps its light");
            return;
        };
        let init: unsafe extern "system" fn(*mut u8, u8, u16, u16, u8, u8, u8, u16, u8) =
            std::mem::transmute(base() + INIT_DESC);
        let create: unsafe extern "system" fn(
            u64,
            *const u64,
            usize,
            *const u8,
            *const [u32; 4],
            usize,
            u32,
            *mut [u32; 4],
        ) -> usize = std::mem::transmute(base() + CREATE_TARGET);
        for (i, format) in FORMATS.into_iter().enumerate() {
            if !wants.lighting[i] {
                release(i);
                continue;
            }
            let mut desc = [0u8; 16];
            init(
                desc.as_mut_ptr(),
                format,
                size[0] as u16,
                size[1] as u16,
                1,
                0,
                0xff,
                1,
                1,
            );
            let old = TARGETS[i].load(Acquire);
            let new = create(0, &0, old, desc.as_ptr(), &[0; 4], 0, 0x88, &mut [0; 4]);
            TARGETS[i].store(new, Release);
            if new == 0 {
                tracing::warn!("path tracing: target {i} was not made");
            }
        }
        if TARGETS.iter().all(|t| resource(t.load(Acquire)) == 0) {
            traced::forget_pictures();
        }
    }
}

/// The engine lets its targets go.
pub(super) unsafe extern "system" fn destroy() {
    forget();
    unsafe {
        release(0);
        release(1);
        traced::reset();
        call(DESTROY_GUIDES);
    }
}

/// The view of what the engine has made itself of the light from other surfaces, or of the sun's shadow.
unsafe fn stock_view(i: usize) -> Option<usize> {
    unsafe {
        if i == 1 {
            return srv(global(SUN_TEXTURE));
        }
        if !enabled() {
            return None;
        }
        let offset = 8 * (1 - parity(PARITY)?);
        let view = global(DIFFUSE_SRV + offset);
        let tex = backing(view);
        (tex != 0 && tex == backing(global(DIFFUSE + offset))).then_some(view)
    }
}

/// Our target, if the lighting of this picture gets it. `bind`: it is decided here; otherwise it was.
unsafe fn selected(i: usize, bind: bool) -> Option<usize> {
    if !traced::on() {
        return None;
    }
    let s = sample()?;
    let target = TARGETS[i].load(Acquire);
    unsafe {
        srv(target)?;
        if bind {
            if !traced::wants().lighting[i] || !usable(stock_view(i)?) {
                return None;
            }
            GATES[i].latch(s.serial, s.epoch).then_some(target)
        } else {
            GATES[i].latched(s.serial).then_some(target)
        }
    }
}

unsafe fn indirect(bind: bool) -> usize {
    unsafe {
        let original: unsafe extern "system" fn() -> usize =
            std::mem::transmute(base() + INDIRECT_VIEW);
        let stock = original();
        selected(0, bind).and_then(|t| srv(t)).unwrap_or(stock)
    }
}

pub(super) unsafe extern "system" fn indirect_view() -> usize {
    unsafe { indirect(true) }
}
pub(super) unsafe extern "system" fn indirect_transition() -> usize {
    unsafe { indirect(false) }
}

pub(super) unsafe extern "system" fn sun_bind() {
    unsafe {
        if let Some(target) = selected(1, true) {
            let bind: unsafe extern "system" fn(u32, usize) =
                std::mem::transmute(base() + BIND_TEXTURE);
            bind(
                u32::from(read::<u16>(base() + SUN_KEY)),
                backing(target),
            );
        } else {
            call(SUN_BIND);
        }
    }
}

pub(super) unsafe extern "system" fn sun_target() -> usize {
    unsafe {
        let original: unsafe extern "system" fn() -> usize =
            std::mem::transmute(base() + SUN_TARGET);
        selected(1, false).unwrap_or_else(|| original())
    }
}

/// Fills one of the two. `trace`: with rays, or else (and when that does not go) with what the engine has.
unsafe fn write_light(
    ctx: usize,
    frame: Frame,
    exposure_view: usize,
    i: usize,
    trace: bool,
) -> bool {
    unsafe {
        let Some(old) = stock_view(i) else {
            return false;
        };
        let output = TARGETS[i].load(Acquire);
        let [Some(d), Some(n), Some(result)] =
            [global(DEPTH), global(NORMAL), output].map(|t| srv(t))
        else {
            return false;
        };
        let views = [d, n, old, result];
        if views.iter().any(|&v| !usable(v)) || extent(output, true) != Some(frame.size) {
            return false;
        }
        let input = Lighting {
            frame,
            ids: views.map(|v| resource(v)),
            views: [old, result].map(|v| read(v + 0x18)),
            is_sun: i == 1,
        };
        for view in views {
            transition(ctx, view, READ);
        }
        if i == 0 && exposure_view != 0 {
            transition(ctx, exposure_view, READ);
        }
        let Some(list) = open(ctx) else {
            return false;
        };
        (trace && traced::light(list, &input)) || traced::carry_over(list, &input)
    }
}

/// Fills what is wanted of a picture and what its lighting was given; whether it was decides what the next one gets.
pub(super) fn light_frame<S: Copy>(
    gates: &[Gate; 2],
    serial: u64,
    epoch: u64,
    wanted: [bool; 2],
    resolve: impl FnOnce() -> Option<S>,
    mut write: impl FnMut(S, usize, bool) -> bool,
) {
    let bound = gates.each_ref().map(|g| g.latched(serial));
    let scene = if wanted.contains(&true) || bound.contains(&true) {
        resolve()
    } else {
        None
    };
    for i in 0..2 {
        let wrote = (wanted[i] || bound[i]) && scene.is_some_and(|s| write(s, i, wanted[i]));
        gates[i].wrote((wanted[i] && wrote).then_some(epoch));
        if bound[i] && !wrote {
            tracing::warn!("path tracing: picture {serial} has a target {i} that was not filled");
        }
    }
}

/// The light of a picture.
unsafe fn light(s: Sample, wants: Wants) {
    unsafe {
        let key = key_light();
        let lit = traced::lighting(key);
        let wanted = [0, 1].map(|i| wants.lighting[i] && lit[i]);
        light_frame(
            &GATES,
            s.serial,
            s.epoch,
            wanted,
            || {
                let ctx = context()?;
                let size = extent(global(DEPTH), true)?;
                let (frame, exposure) = frame(s, size, key, Wants { exposure: wanted[0] && wants.exposure, ..wants });
                Some((ctx, frame, exposure))
            },
            |(ctx, frame, exposure), i, trace| write_light(ctx, frame, exposure, i, trace),
        );
    }
}

/// The engine is about to add all light up: what it was given is filled now.
pub(super) unsafe extern "system" fn lighting() {
    if traced::on() {
        if layer_zero()
            && let Some(s) = sample()
        {
            unsafe { light(s, traced::wants()) };
        } else {
            GATES.iter().for_each(|g| g.wrote(None));
        }
    }
    unsafe { call(LIGHTING) };
}
