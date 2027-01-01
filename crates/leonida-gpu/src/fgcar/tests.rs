//! What sets the player's car apart, without a card: its rules, then its passes on the software adapter over a road
//! drawn here (no picture of the title's), and what AMD's own generator makes of that road, where its DLL is at hand.

use std::path::PathBuf;
use std::sync::MutexGuard;

use windows::core::Interface;

use super::*;
use crate::ffx::Library;

#[test]
fn only_fsr_3s_interpolation_is_given_other_inputs() {
    for (library, provider, on, want) in [
        (Library::Amd, "3.1.6", true, true),
        (Library::Amd, "3.1.4", true, true),
        (Library::Amd, "3.1.6", false, false),
        (Library::Amd, "4.0.1", true, false),
        (Library::Amd, "?", true, false),
        (Library::Amd, "31.0", true, false),
        (Library::Ditto, "3.1.6", true, false),
        (Library::Ditto, "DittoSR", true, false),
    ] {
        assert_eq!(
            wanted(library, provider, on),
            want,
            "{library:?} {provider} {on}"
        );
    }
}

#[test]
fn every_table_is_taken_once_and_the_one_let_go_is_free_again() {
    let tables = Tables::new(TABLES, TABLE);
    let mut held: Vec<Table> = (0..TABLES)
        .map(|_| tables.take().expect("a free table"))
        .collect();
    let mut firsts: Vec<u32> = held.iter().map(|t| t.first).collect();
    firsts.sort_unstable();
    assert_eq!(firsts, (0..TABLES).map(|t| t * TABLE).collect::<Vec<_>>());
    assert!(tables.take().is_none(), "none is given twice");
    let gone = held.remove(5).first;
    let again = tables.take().expect("the one let go");
    assert_eq!(again.first, gone);
    assert!(tables.take().is_none());
}

/// A table goes back with the rest of what its list names: when the fence behind that list has passed, not before.
#[test]
fn a_table_is_free_again_only_once_its_list_has_run() {
    let tables = Tables::new(1, TABLE);
    let under_way = tables.take().expect("a free table");
    let mut retiring: Vec<(u64, Box<dyn std::any::Any + Send>)> =
        vec![(7, Box::new(((), Some(under_way))))];
    crate::dlssfg::let_go(&mut retiring, 6);
    assert!(tables.take().is_none(), "its list may still run");
    crate::dlssfg::let_go(&mut retiring, 7);
    assert!(retiring.is_empty());
    assert!(tables.take().is_some());
}

#[test]
fn a_field_of_view_that_narrows_makes_what_stays_larger() {
    assert_eq!(zoom(None, 0.9), 1.0);
    assert_eq!(zoom(Some(0.9), 0.9), 1.0);
    assert!(zoom(Some(0.9), 0.88) > 1.0 && zoom(Some(0.88), 0.9) < 1.0);
    assert_eq!(zoom(Some(2.0), 0.5), 1.1, "a cut is no zoom");
    for bad in [0.0, f32::NAN, 3.2, -1.0] {
        assert_eq!(
            (zoom(Some(bad), 0.9), zoom(Some(0.9), bad)),
            (1.0, 1.0),
            "{bad}"
        );
    }
}

#[test]
fn inputs_that_do_not_fit_are_left_as_they_are() {
    let render = [1712, 960];
    assert_eq!(unfit(render, render, render, render, [2560, 1440]), None);
    assert!(
        unfit(render, [1280, 720], [1280, 720], render, render).is_some(),
        "another render size"
    );
    assert!(
        unfit(render, render, [2560, 1440], render, [2560, 1440]).is_some(),
        "motion vectors at the picture's size"
    );
    assert!(unfit(render, render, render, [1712, 720], render).is_some());
    assert!(unfit(render, render, render, render, [1280, 960]).is_some());
    assert!(
        planes(DXGI_FORMAT_R32G8X24_TYPELESS).is_some()
            && planes(DXGI_FORMAT_R24G8_TYPELESS).is_some()
    );
    assert!(
        planes(DXGI_FORMAT_R32_TYPELESS).is_none(),
        "no stencil, no car"
    );
    assert_eq!(
        motion_format(DXGI_FORMAT_R16G16_TYPELESS),
        Some(DXGI_FORMAT_R16G16_FLOAT)
    );
    assert_eq!(motion_format(DXGI_FORMAT_R16G16B16A16_FLOAT), None);
}

#[test]
fn the_passes_compile_and_name_what_is_bound() {
    assert_eq!(programs().map(<[_]>::len), Ok(PASSES));
    for line in [
        format!("#define FIGURES {FIGURES}u"),
        format!(": register(t{});", SRVS - 1),
        format!(": register(u{});", TABLE - SRVS - 1),
        format!("#elif PASS == {}", PASSES - 1),
    ] {
        assert!(SOURCE.contains(&line), "{line}");
    }
    assert!(!SOURCE.contains(&format!("#elif PASS == {PASSES}")));
}

// ---- The road ----------------------------------------------------------------------------------------------------

type V3 = [f32; 3];

/// A road with a car on it, seen from behind and above by a camera that follows the car: every frame's picture, depth,
/// stencil and motion vectors, and the picture at any time between two.
#[derive(Clone, Copy)]
struct Road {
    picture: [u32; 2],
    render: [u32; 2],
    /// What the road moves in a frame, towards the camera and to its left, in metres.
    speed: f32,
    drift: f32,
    car: bool,
    /// The car bounces, and its distance from the camera changes.
    sways: bool,
    /// From the second frame on the camera lets the car go to the side, by this much a frame, in metres.
    slides: f32,
    /// How much of its speed the road keeps from the third frame on.
    keeps: f32,
    /// Two lines of letters near the bottom of the picture that are in no input, as subtitles are.
    text: bool,
    /// None: night, with the car's lamps on the road behind it.
    sun: Option<V3>,
    /// The back of the car is of this one colour: no plate, no lamps.
    back: Option<V3>,
}

const EYE: V3 = [0.0, 2.3, 0.0];
const PITCH: f32 = 0.07;
const FOV: f32 = 0.873;
const NEAR: f32 = 0.1;
const FAR: f32 = 4000.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    Sky,
    Ground,
    Post,
    Body,
    Wheel,
}

#[derive(Clone, Copy)]
struct Hit {
    what: What,
    /// Along the camera's axis.
    depth: f32,
    at: V3,
}

/// Where the ray from `from` along `along` enters the box, behind `least`.
fn into_box(from: V3, along: V3, low: V3, high: V3, least: f32) -> Option<f32> {
    let (mut enter, mut leave) = (f32::MIN, f32::MAX);
    for i in 0..3 {
        let (a, b) = (
            (low[i] - from[i]) / along[i],
            (high[i] - from[i]) / along[i],
        );
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
    }
    (enter <= leave && enter > least).then_some(enter)
}

/// The car's boxes: the body, then the wheels.
const CAR_BOXES: [(What, V3, V3); 6] = [
    (What::Body, [-0.95, 0.32, 5.5], [0.95, 0.95, 10.0]),
    (What::Body, [-0.75, 0.95, 6.3], [0.75, 1.45, 8.8]),
    (What::Wheel, [-0.93, 0.0, 6.0], [-0.70, 0.62, 6.62]),
    (What::Wheel, [0.70, 0.0, 6.0], [0.93, 0.62, 6.62]),
    (What::Wheel, [-0.93, 0.0, 8.9], [-0.70, 0.62, 9.52]),
    (What::Wheel, [0.70, 0.0, 8.9], [0.93, 0.62, 9.52]),
];

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65535.0
}

impl Road {
    fn new() -> Road {
        let sun = Some([0.35, 1.0, 0.75]);
        Road {
            picture: [960, 540],
            render: [640, 360],
            speed: 1.0,
            drift: 0.0,
            car: true,
            sways: false,
            slides: 0.0,
            keeps: 1.0,
            text: false,
            sun,
            back: None,
        }
    }

    /// How far the road has come at `time`.
    fn gone(&self, time: f32) -> f32 {
        self.speed * (time.min(2.0) + (time - 2.0).max(0.0) * self.keeps)
    }

    /// Whether pixel `x`, `y` of the picture is a letter's.
    fn letter(&self, x: u32, y: u32) -> bool {
        let [w, h] = self.picture;
        let (line, at) = (y * 40 / h, x * 160 / w);
        self.text && matches!(line, 35 | 37) && (50..110).contains(&at) && hash(at as i32, line as i32) > 0.4
    }

    /// How far the car is from its place at `time`.
    fn swayed(&self, time: f32) -> V3 {
        let aside = self.slides * (time - 1.0).max(0.0);
        if self.sways {
            [aside, 0.03 * (2.1 * time).sin(), 0.12 * (1.3 * time).sin()]
        } else {
            [aside, 0.0, 0.0]
        }
    }

    fn boxes(&self, time: f32) -> impl Iterator<Item = (What, V3, V3)> {
        let off = self.swayed(time);
        let moved = move |v: V3| std::array::from_fn(|i| v[i] + off[i]);
        CAR_BOXES
            .into_iter()
            .filter(|_| self.car)
            .map(move |(what, low, high)| (what, moved(low), moved(high)))
    }

    fn aspect(&self) -> f32 {
        self.picture[0] as f32 / self.picture[1] as f32
    }

    /// What is seen at `uv` at `time`, in frames.
    fn seen(&self, uv: [f32; 2], time: f32) -> Hit {
        let half = (FOV / 2.0).tan();
        let (x, y) = (
            (2.0 * uv[0] - 1.0) * self.aspect() * half,
            (1.0 - 2.0 * uv[1]) * half,
        );
        let (sin, cos) = PITCH.sin_cos();
        let along = [x, y * cos - sin, cos + y * sin];
        let mut best = Hit {
            what: What::Sky,
            depth: f32::MAX,
            at: [0.0; 3],
        };
        let mut take = |what, depth: f32| {
            if depth < best.depth {
                best = Hit {
                    what,
                    depth,
                    at: std::array::from_fn(|i| EYE[i] + along[i] * depth),
                };
            }
        };
        if along[1] < -1e-5 {
            take(What::Ground, -EYE[1] / along[1]);
        }
        for (what, low, high) in self.boxes(time) {
            if let Some(depth) = into_box(EYE, along, low, high, 0.0) {
                take(what, depth);
            }
        }
        let gone = self.gone(time);
        let first = (gone / 12.0).floor() as i32;
        for k in first..first + 8 {
            let z = k as f32 * 12.0 - gone;
            for side in [-7.0 - self.drift * time, 7.0 - self.drift * time] {
                if let Some(depth) = into_box(
                    EYE,
                    along,
                    [side - 0.15, 0.0, z],
                    [side + 0.15, 4.0, z + 0.3],
                    0.5,
                ) {
                    take(What::Post, depth);
                }
            }
        }
        best
    }

    fn colour(&self, hit: &Hit, uv: [f32; 2], time: f32) -> V3 {
        let off = if hit.what == What::Body {
            self.swayed(time)
        } else {
            [0.0; 3]
        };
        let [x, y, z] = std::array::from_fn(|i| hit.at[i] - off[i]);
        match hit.what {
            What::Sky => [0.55 + 0.2 * uv[1], 0.65 + 0.15 * uv[1], 0.85],
            What::Post => [0.5, 0.45, 0.35],
            What::Wheel => [0.06; 3],
            What::Body if z < 5.51 && self.back.is_some() => self.back.unwrap_or_default(),
            What::Body if z < 5.51 => match (x.abs(), y) {
                (_, ..0.42) => [0.10, 0.10, 0.11],
                (..0.26, 0.5..0.64) => [0.88, 0.88, 0.80],
                (0.6.., 0.66..0.82) => [0.85, 0.12, 0.08],
                _ => [0.20, 0.33, 0.62],
            },
            What::Body if y > 1.44 => [0.32, 0.47, 0.78],
            What::Body if z < 6.8 => [0.12, 0.15, 0.18],
            What::Body => [0.24, 0.38, 0.68],
            What::Ground => {
                let (along, across) = (z + self.gone(time), x + self.drift * time);
                let cell = |scale: f32| {
                    hash(
                        (across * scale).floor() as i32,
                        (along * scale).floor() as i32,
                    ) - 0.5
                };
                let fine = if z < 40.0 { 0.05 * cell(12.0) } else { 0.0 };
                let mut grey = 0.40 + fine + 0.05 * cell(1.5);
                if (across.abs() - 1.9).abs() < 0.07 && along.rem_euclid(6.0) < 3.0
                    || (across.abs() - 4.2).abs() < 0.07
                {
                    grey = 0.86;
                }
                let lit = match self.sun {
                    Some(sun)
                        if self.boxes(time).any(|(_, low, high)| {
                            into_box([x, 0.0, z], sun, low, high, -1e-3).is_some()
                        }) =>
                    {
                        [0.38; 3]
                    }
                    Some(_) => [1.0; 3],
                    None => {
                        let lamp = if self.car {
                            (-2.0 * (x * x + (z - 4.9) * (z - 4.9))).exp()
                        } else {
                            0.0
                        };
                        [0.3 + 1.2 * lamp, 0.3 + 0.1 * lamp, 0.34]
                    }
                };
                let ground = if across.abs() > 5.5 {
                    [0.55, 0.8, 0.4]
                } else {
                    [1.0; 3]
                };
                std::array::from_fn(|i| grey * ground[i] * lit[i])
            }
        }
    }

    /// The picture at `time`, four samples a pixel.
    fn drawn(&self, time: f32) -> Vec<[u8; 4]> {
        let [w, h] = self.picture;
        let row = |y: u32| {
            (0..w).map(move |x| {
                if self.letter(x, y) {
                    return [230, 230, 230, 255];
                }
                let mut sum = [0.0f32; 3];
                for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let uv = [(x as f32 + dx) / w as f32, (y as f32 + dy) / h as f32];
                    let colour = self.colour(&self.seen(uv, time), uv, time);
                    (0..3).for_each(|i| sum[i] += colour[i] / 4.0);
                }
                let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                [byte(sum[0]), byte(sum[1]), byte(sum[2]), 255]
            })
        };
        std::thread::scope(|scope| {
            let parts: Vec<_> = (0..h)
                .step_by(h.div_ceil(8) as usize)
                .map(|from| {
                    scope.spawn(move || {
                        (from..(from + h.div_ceil(8)).min(h))
                            .flat_map(row)
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            parts
                .into_iter()
                .flat_map(|part| part.join().unwrap())
                .collect()
        })
    }

    /// Where a point is on the screen, in render pixels.
    fn put(&self, [x, y, z]: V3) -> [f32; 2] {
        let (sin, cos) = PITCH.sin_cos();
        let up = y - EYE[1];
        let (yc, zc) = (up * cos + z * sin, z * cos - up * sin);
        let half = (FOV / 2.0).tan();
        [
            (x / zc / half / self.aspect() + 1.0) * 0.5 * self.render[0] as f32,
            (1.0 - yc / zc / half) * 0.5 * self.render[1] as f32,
        ]
    }

    /// The depth (1 near), the stencil and the motion vectors at `time`, at the render size.
    fn inputs(&self, time: f32) -> (Vec<f32>, Vec<u8>, Vec<[f32; 2]>) {
        let (mut depth, mut stencil, mut motion) = (Vec::new(), Vec::new(), Vec::new());
        for y in 0..self.render[1] {
            for x in 0..self.render[0] {
                let uv = [
                    (x as f32 + 0.5) / self.render[0] as f32,
                    (y as f32 + 0.5) / self.render[1] as f32,
                ];
                let hit = self.seen(uv, time);
                depth.push(match hit.what {
                    What::Sky => 0.0,
                    _ => NEAR * (FAR - hit.depth) / (hit.depth * (FAR - NEAR)),
                });
                stencil.push(match hit.what {
                    What::Body => 0x42,
                    What::Wheel => 0x40,
                    _ => 0,
                });
                let (is, was) = (self.swayed(time), self.swayed(time - 1.0));
                let before: V3 = match hit.what {
                    What::Ground | What::Post => {
                        [hit.at[0] + self.drift, hit.at[1], hit.at[2] + self.gone(time) - self.gone(time - 1.0)]
                    }
                    _ => std::array::from_fn(|i| hit.at[i] - is[i] + was[i]),
                };
                motion.push(if hit.what == What::Sky {
                    [0.0, 0.0]
                } else {
                    let [px, py] = self.put(before);
                    [px - x as f32 - 0.5, py - y as f32 - 0.5]
                });
            }
        }
        (depth, stencil, motion)
    }
}

// ---- The software adapter ----------------------------------------------------------------------------------------

struct Warp {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    ran: u64,
    keep: Vec<ID3D12Resource>,
    /// (Last: let go once the rest is.)
    _one: MutexGuard<'static, ()>,
}

const COPIED_TO: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_COPY_DEST;

impl Warp {
    fn new() -> Warp {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory4};
        let one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain creation calls on the software adapter.
        let device = unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(Default::default()).unwrap();
            let adapter = factory
                .EnumWarpAdapter::<IDXGIAdapter>()
                .expect("the software adapter");
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(
                &adapter,
                windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0,
                &mut device,
            )
            .unwrap();
            device.unwrap()
        };
        Warp::on(device, one)
    }

    /// The same on another device than the software adapter's.
    fn on(device: ID3D12Device, one: MutexGuard<'static, ()>) -> Warp {
        // SAFETY: plain creation calls.
        unsafe {
            let allocator: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .unwrap();
            Warp {
                queue: device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())
                    .unwrap(),
                list: device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
                    .unwrap(),
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(),
                allocator,
                device,
                ran: 0,
                keep: Vec::new(),
                _one: one,
            }
        }
    }

    fn buffer(
        &self,
        bytes: usize,
        kind: D3D12_HEAP_TYPE,
        state: D3D12_RESOURCE_STATES,
    ) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        self.made(kind, &desc, state)
    }

    fn made(
        &self,
        kind: D3D12_HEAP_TYPE,
        desc: &D3D12_RESOURCE_DESC,
        state: D3D12_RESOURCE_STATES,
    ) -> ID3D12Resource {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: kind,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe {
            self.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                desc,
                state,
                None,
                &mut made,
            )
        }
        .unwrap();
        made.unwrap()
    }

    fn texture(
        &self,
        size: [u32; 2],
        format: DXGI_FORMAT,
        flags: D3D12_RESOURCE_FLAGS,
        state: D3D12_RESOURCE_STATES,
    ) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: flags,
            ..Default::default()
        };
        self.made(D3D12_HEAP_TYPE_DEFAULT, &desc, state)
    }

    /// The place of `size` texels of `bpp` bytes in a buffer, or of subresource `plane` of a texture.
    fn rows(
        resource: &ID3D12Resource,
        size: [u32; 2],
        format: DXGI_FORMAT,
        bpp: usize,
    ) -> (D3D12_TEXTURE_COPY_LOCATION, usize) {
        let pitch = (size[0] as usize * bpp).next_multiple_of(256);
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT {
            Format: format,
            Width: size[0],
            Height: size[1],
            Depth: 1,
            RowPitch: pitch as u32,
        };
        let at = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the same pointer, not counted: a copy location does not own its resource.
            pResource: unsafe { std::mem::transmute_copy(resource) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: footprint,
                },
            },
        };
        (at, pitch)
    }

    fn plane(resource: &ID3D12Resource, plane: u32) -> D3D12_TEXTURE_COPY_LOCATION {
        D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as in `rows`.
            pResource: unsafe { std::mem::transmute_copy(resource) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: plane,
            },
        }
    }

    /// Records `texels` into plane `plane` of `to`, a copy's destination.
    fn fill<T: Copy>(
        &mut self,
        to: &ID3D12Resource,
        plane: u32,
        size: [u32; 2],
        format: DXGI_FORMAT,
        texels: &[T],
    ) {
        assert_eq!(texels.len(), (size[0] * size[1]) as usize);
        let bpp = size_of::<T>();
        let pitch = (size[0] as usize * bpp).next_multiple_of(256);
        let upload = self.buffer(
            pitch * size[1] as usize,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        );
        // SAFETY: mapped for its own length and written inside it; an open list and live resources.
        unsafe {
            let mut at = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut at)).unwrap();
            for (y, row) in texels.chunks(size[0] as usize).enumerate() {
                std::ptr::copy_nonoverlapping(
                    row.as_ptr().cast::<u8>(),
                    at.cast::<u8>().add(y * pitch),
                    size_of_val(row),
                );
            }
            upload.Unmap(0, None);
            self.list.CopyTextureRegion(
                &Self::plane(to, plane),
                0,
                0,
                0,
                &Self::rows(&upload, size, format, bpp).0,
                None,
            );
        }
        self.keep.push(upload);
    }

    /// The textures one frame of `road` is given in, at rest.
    fn frame(&mut self, road: &Road, time: f32) -> [ID3D12Resource; 3] {
        let (depth, stencil, motion) = road.inputs(time);
        let depth_texture = self.texture(
            road.render,
            DXGI_FORMAT_R32G8X24_TYPELESS,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            COPIED_TO,
        );
        self.fill(
            &depth_texture,
            0,
            road.render,
            DXGI_FORMAT_R32_TYPELESS,
            &depth,
        );
        self.fill(
            &depth_texture,
            1,
            road.render,
            DXGI_FORMAT_R8_TYPELESS,
            &stencil,
        );
        let vectors = self.texture(
            road.render,
            DXGI_FORMAT_R32G32_FLOAT,
            D3D12_RESOURCE_FLAG_NONE,
            COPIED_TO,
        );
        self.fill(&vectors, 0, road.render, DXGI_FORMAT_R32G32_FLOAT, &motion);
        let picture = self.texture(
            road.picture,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_NONE,
            COPIED_TO,
        );
        self.fill(
            &picture,
            0,
            road.picture,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            &road.drawn(time),
        );
        let all = [depth_texture, vectors, picture];
        // SAFETY: an open list and live textures.
        unsafe {
            self.list
                .ResourceBarrier(&[0, 1, 2].map(|i| transition(&all[i], COPIED_TO, REST)))
        };
        self.keep.extend(all.iter().cloned());
        all
    }

    /// Runs the list, waits for it and opens it again.
    fn run(&mut self) {
        // SAFETY: a list of ours, closed, run and waited for before it is opened again.
        unsafe {
            self.list.Close().unwrap();
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast().unwrap())]);
            self.ran += 1;
            self.queue.Signal(&self.fence, self.ran).unwrap();
            // (No event: the call waits.)
            self.fence
                .SetEventOnCompletion(self.ran, windows::Win32::Foundation::HANDLE::default())
                .unwrap();
            self.device.GetDeviceRemovedReason().unwrap();
            self.allocator.Reset().unwrap();
            self.list.Reset(&self.allocator, None).unwrap();
        }
        self.keep.clear();
    }

    /// `texture`'s texels, once what is recorded has run.
    fn read<T: Copy + Default>(
        &mut self,
        texture: &ID3D12Resource,
        state: D3D12_RESOURCE_STATES,
        size: [u32; 2],
        format: DXGI_FORMAT,
    ) -> Vec<T> {
        let bpp = size_of::<T>();
        let pitch = (size[0] as usize * bpp).next_multiple_of(256);
        let back = self.buffer(
            pitch * size[1] as usize,
            D3D12_HEAP_TYPE_READBACK,
            COPIED_TO,
        );
        // SAFETY: an open list and live resources.
        unsafe {
            self.list.ResourceBarrier(&[transition(
                texture,
                state,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            self.list.CopyTextureRegion(
                &Self::rows(&back, size, format, bpp).0,
                0,
                0,
                0,
                &Self::plane(texture, 0),
                None,
            );
            self.list.ResourceBarrier(&[transition(
                texture,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                state,
            )]);
        }
        self.run();
        let mut texels = vec![T::default(); (size[0] * size[1]) as usize];
        // SAFETY: mapped for its own length, read inside it.
        unsafe {
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            for (y, row) in texels.chunks_mut(size[0] as usize).enumerate() {
                std::ptr::copy_nonoverlapping(
                    at.cast::<u8>().add(y * pitch),
                    row.as_mut_ptr().cast::<u8>(),
                    size_of_val(row),
                );
            }
            back.Unmap(0, None);
        }
        texels
    }
}

fn given_to<'a>(
    road: &Road,
    [depth, vectors, picture]: &'a [ID3D12Resource; 3],
    reset: bool,
) -> Inputs<'a> {
    Inputs {
        depth,
        vectors,
        picture,
        format: DXGI_FORMAT_R8G8B8A8_UNORM,
        part: WHOLE,
        render: road.render,
        vectors_size: road.render,
        vectors_scale: [1.0, 1.0],
        depth_inverted: true,
        fov: FOV,
        reset,
    }
}

/// What the passes hand over for `road`'s second frame.
fn handed_over(road: &Road) -> (Vec<f32>, Vec<[f32; 2]>) {
    handed_over_to(&FSR, road, 2)
}

/// What the passes hand over to the generator `to` for the last of `road`'s first `frames`.
fn handed_over_to(to: &'static For, road: &Road, frames: usize) -> (Vec<f32>, Vec<[f32; 2]>) {
    let mut warp = Warp::new();
    let fix = Fix::new(&warp.device, road.render, to).expect("the passes");
    let mut given = None;
    for time in 0..frames {
        let frame = warp.frame(road, time as f32);
        given = Some(
            fix.record(&warp.list, &given_to(road, &frame, time == 0))
                .expect("a frame that fits"),
        );
        warp.run();
    }
    let given = given.unwrap();
    let depth = warp.read(&given.depth, REST, road.render, DXGI_FORMAT_R32_FLOAT);
    (
        depth,
        warp.read(&given.vectors, REST, road.render, DXGI_FORMAT_R32G32_FLOAT),
    )
}

fn bits(motion: &[[f32; 2]]) -> Vec<[u32; 2]> {
    motion.iter().map(|m| m.map(f32::to_bits)).collect()
}

#[test]
fn without_a_car_or_with_a_still_road_all_is_handed_over_bit_for_bit() {
    for road in [
        Road {
            car: false,
            ..Road::new()
        },
        Road {
            speed: 0.0,
            ..Road::new()
        },
        Road {
            speed: 0.05,
            ..Road::new()
        },
    ] {
        let (depth, _, motion) = road.inputs(1.0);
        let (given_depth, given_motion) = handed_over(&road);
        let same = depth
            .iter()
            .zip(&given_depth)
            .all(|(a, b)| a.to_bits() == b.to_bits());
        assert!(
            same,
            "the depth, car {} at {} m a frame",
            road.car, road.speed
        );
        assert_eq!(
            bits(&motion),
            bits(&given_motion),
            "the motion vectors, car {} at {} m a frame",
            road.car,
            road.speed
        );
    }
}

/// The box of the car's body on the screen, in render pixels: least x and y, most x and y.
fn box_of(road: &Road, time: f32) -> [i32; 4] {
    let (_, stencil, _) = road.inputs(time);
    let width = road.render[0] as usize;
    stencil
        .iter()
        .enumerate()
        .filter(|(_, s)| **s == 0x42)
        .fold([i32::MAX, i32::MAX, 0, 0], |b, (i, _)| {
            let (x, y) = ((i % width) as i32, (i / width) as i32);
            [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
        })
}

#[test]
fn the_car_is_nearer_its_shadows_edge_stays_and_the_rest_is_untouched() {
    let road = Road::new();
    let (depth, stencil, motion) = road.inputs(1.0);
    let (given_depth, given_motion) = handed_over(&road);
    let [left, top, right, bottom] = box_of(&road, 1.0);
    let (wide, high) = (right - left + 1, bottom - top + 1);
    let width = road.render[0] as usize;
    let (mut car, mut stays, mut below) = (0, 0, 0);
    for i in 0..depth.len() {
        let (x, y) = ((i % width) as i32, (i / width) as i32);
        let nearer = given_depth[i] / depth[i].max(1e-12);
        let same_motion = given_motion[i].map(f32::to_bits) == motion[i].map(f32::to_bits);
        if stencil[i] != 0 {
            car += 1;
            assert!(
                nearer > 1.24 && nearer < 2.51,
                "the car at {x} {y} is {nearer} times nearer"
            );
            assert!(same_motion, "the car keeps its own motion at {x} {y}");
        } else if !same_motion {
            stays += 1;
            assert!(
                nearer > 1.02,
                "what stays at {x} {y} is nearer than the road ({nearer})"
            );
            assert!(
                given_motion[i].iter().all(|v| v.abs() < 0.1),
                "it stays: {:?} at {x} {y}",
                given_motion[i]
            );
            let zone = [left - wide, top - high, right + wide, bottom + high * 5 / 4];
            assert!(
                x >= zone[0] && x <= zone[2] && y >= zone[1] && y <= zone[3],
                "{x} {y} is far from the car"
            );
            below += i32::from(y > bottom + 2);
        } else {
            assert_eq!(
                given_depth[i].to_bits(),
                depth[i].to_bits(),
                "the depth at {x} {y}"
            );
        }
    }
    assert!(car > 5_000, "{car} pixels of the car");
    assert!(
        stays > 500 && below > 200,
        "{stays} pixels stay with it, {below} of them below it"
    );
    assert!(stays < car * 2, "{stays} pixels stay with a car of {car}");
}

/// The textures the passes write hold what their copies do.
#[test]
fn without_a_copy_the_same_is_handed_over() {
    let road = Road::new();
    let bits_of = |(depth, motion): (Vec<f32>, Vec<[f32; 2]>)| {
        let depth: Vec<u32> = depth.into_iter().map(f32::to_bits).collect();
        (depth, bits(&motion))
    };
    static UNCOPIED: For = For {
        copied: false,
        ..FSR
    };
    assert!(FSR.copied && !DLSS.copied);
    assert!(
        bits_of(handed_over_to(&FSR, &road, 3)) == bits_of(handed_over_to(&UNCOPIED, &road, 3))
    );
}

/// Of what stays with the car, DLSS is given the edges alone; and nothing at all where the road goes slowly.
#[test]
fn dlss_is_given_a_shades_edges_and_only_at_speed() {
    let road = Road {
        speed: 1.6,
        ..Road::new()
    };
    let stays = |to| {
        let was = road.inputs(1.0).2;
        let (_, given) = handed_over_to(to, &road, 2);
        let other = |i: usize| given[i].map(f32::to_bits) != was[i].map(f32::to_bits);
        (0..was.len()).filter(|&i| other(i)).collect::<Vec<_>>()
    };
    let (fsr, dlss) = (stays(&FSR), stays(&DLSS));
    assert!(
        dlss.len() > 200 && dlss.len() * 5 < fsr.len() * 4,
        "{} of {}",
        dlss.len(),
        fsr.len()
    );
    assert!(dlss.iter().all(|i| fsr.contains(i)));
    let slow = Road {
        speed: 0.3,
        ..Road::new()
    };
    let (depth, _, motion) = slow.inputs(1.0);
    assert!(handed_over_to(&DLSS, &slow, 2) == (depth.clone(), motion.clone()));
    assert!(handed_over_to(&FSR, &slow, 2) != (depth, motion));
}

/// The picture in a wider texture, bars at its sides: the same is made of it.
#[test]
fn a_picture_between_bars_is_read_where_it_is() {
    let road = Road::new();
    let whole = handed_over(&road);
    let mut warp = Warp::new();
    let fix = Fix::new(&warp.device, road.render, &FSR).expect("the passes");
    let [w, h] = road.picture;
    let bar = w / 4;
    let wide = [w + 2 * bar, h];
    let mut given = None;
    for time in 0..2 {
        let [depth, vectors, _] = warp.frame(&road, time as f32);
        let drawn = road.drawn(time as f32);
        let texels: Vec<[u8; 4]> = drawn
            .chunks(w as usize)
            .flat_map(|row| {
                let side = vec![[0, 0, 0, 255]; bar as usize];
                [side.clone(), row.to_vec(), side].concat()
            })
            .collect();
        let picture = warp.texture(
            wide,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_NONE,
            COPIED_TO,
        );
        warp.fill(&picture, 0, wide, DXGI_FORMAT_R8G8B8A8_UNORM, &texels);
        // SAFETY: an open list and a live texture.
        unsafe {
            warp.list
                .ResourceBarrier(&[transition(&picture, COPIED_TO, REST)])
        };
        warp.keep.push(picture.clone());
        let textures = [depth, vectors, picture];
        let inputs = Inputs {
            part: [
                [bar as f32 / wide[0] as f32, 0.0],
                [w as f32 / wide[0] as f32, 1.0],
            ],
            ..given_to(&road, &textures, time == 0)
        };
        given = Some(fix.record(&warp.list, &inputs).expect("a frame that fits"));
        warp.run();
    }
    let given = given.unwrap();
    let motion: Vec<[f32; 2]> =
        warp.read(&given.vectors, REST, road.render, DXGI_FORMAT_R32G32_FLOAT);
    // (The places the picture is read at are rounded another way: an edge may fall a pixel aside.)
    let other =
        |(a, b): (&[f32; 2], &[f32; 2])| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) > 0.01;
    let apart = motion.iter().zip(&whole.1).filter(|p| other(*p)).count();
    let stays = road
        .inputs(1.0)
        .2
        .iter()
        .zip(&whole.1)
        .filter(|p| other(*p))
        .count();
    assert!(
        stays > 500 && apart * 20 < stays,
        "{apart} other than {stays}"
    );
}

// ---- AMD's generator ---------------------------------------------------------------------------------------------

/// A picture as a file to look at, in the folder `LEONIDA_TEST_PICTURES` names.
fn show(name: &str, size: [u32; 2], picture: &[[u8; 4]]) {
    let Some(folder) = std::env::var_os("LEONIDA_TEST_PICTURES").map(PathBuf::from) else {
        return;
    };
    let mut file = vec![0u8; 54];
    file[..2].copy_from_slice(b"BM");
    for (at, value) in [
        (2, 54 + size[0] * size[1] * 4),
        (10, 54),
        (14, 40),
        (18, size[0]),
        (22, size[1].wrapping_neg()),
        (26, 1 | 32 << 16),
    ] {
        file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    file.extend(picture.iter().flat_map(|[r, g, b, a]| [*b, *g, *r, *a]));
    std::fs::write(folder.join(format!("{name}.bmp")), file).expect("a picture written");
}

/// The frame AMD's runtime generates between `road`'s last two of twelve (it trusts the title's motion alone in the
/// ten behind a reset), from the title's inputs or from ours; and its version.
fn generated(warp: &mut Warp, road: &Road, ours: bool) -> (Vec<[u8; 4]>, String) {
    use crate::fsrfg::{Context, Frame, flags};
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let context = Context::make_on(
        &warp.device,
        Library::Amd,
        road.picture,
        format,
        road.render,
        flags(true, false, false, format),
    )
    .expect("a context");
    assert!(
        context.sets_car_apart(),
        "version {}: {SWITCH} is off, or this is no 3.x",
        context.provider
    );
    let output = warp.texture(
        road.picture,
        format,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    );
    for k in 0..12 {
        let time = k as f32;
        let textures = warp.frame(road, time);
        let given = ours.then(|| {
            context
                .car_apart(&warp.list, &given_to(road, &textures, k == 0))
                .expect("a frame that fits")
        });
        let (depth, vectors) = given
            .as_ref()
            .map_or((&textures[0], &textures[1]), |g| (&g.depth, &g.vectors));
        let (sin, cos) = PITCH.sin_cos();
        let frame = Frame {
            swap_chain: std::ptr::null_mut(),
            depth,
            vectors,
            picture: &textures[2],
            output: &output,
            size: road.picture,
            format,
            render: road.render,
            jitter: [0.0, 0.0],
            vectors_scale: [1.0, 1.0],
            planes: [FAR, NEAR],
            fov: FOV,
            frame_ms: 33.3,
            reset: k == 0,
            position: [road.drift * time, EYE[1], road.speed * time],
            up: [0.0, cos, sin],
            right: [1.0, 0.0, 0.0],
            forward: [0.0, -sin, cos],
            hudless: None,
        };
        context.generate(&warp.list, &frame).expect("a generation");
        warp.run();
    }
    let provider = context.provider.clone();
    (
        warp.read(
            &output,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            road.picture,
            format,
        ),
        provider,
    )
}

/// How far `picture` is from `truth` on average where `there`, in steps of 255, and how many pixels that is.
fn off(picture: &[[u8; 4]], truth: &[[u8; 4]], there: impl Fn(usize) -> bool) -> (f32, usize) {
    let mut sum = (0.0, 0);
    for (_, (a, b)) in picture
        .iter()
        .zip(truth)
        .enumerate()
        .filter(|(i, _)| there(*i))
    {
        sum.0 += (0..3).map(|c| f32::from(a[c].abs_diff(b[c]))).sum::<f32>() / 3.0;
        sum.1 += 1;
    }
    (sum.0 / sum.1.max(1) as f32, sum.1)
}

/// The pixels of `picture` further than a tenth of the brightest from `truth` where `there`: what an eye takes for a
/// flash or a smear between two frames that are right.
fn astray(picture: &[[u8; 4]], truth: &[[u8; 4]], there: impl Fn(usize) -> bool) -> usize {
    let far = |i: usize| (0..3).any(|c| picture[i][c].abs_diff(truth[i][c]) > 25);
    (0..truth.len()).filter(|&i| far(i) && there(i)).count()
}

/// AMD's own generator over the road, on the software adapter: with our inputs the frame it makes is nearer the one
/// that belongs there, on the car's lower half and on the road by the car, and no worse elsewhere; and it is the same
/// without a car, but for the pixels in which two runs of it differ (some of its shaders go by who writes first).
#[test]
#[ignore = "needs AMD's runtime: LEONIDA_FSR_PATH names the folder of amd_fidelityfx_loader_dx12.dll (no card)"]
fn amds_generator_keeps_the_car_apart_from_the_road_with_our_inputs() {
    let folder = std::env::var("LEONIDA_FSR_PATH").expect("LEONIDA_FSR_PATH");
    let mut warp = Warp::new();
    crate::ffx::open(
        Library::Amd,
        &format!(r"{folder}\amd_fidelityfx_loader_dx12.dll"),
    )
    .expect("AMD's runtime");
    let plain = Road::new();
    let mut wrong = Vec::new();
    // The most the error may be, as a share of the one with the title's inputs: on the car's lower half, on the road.
    for (name, road, most) in [
        (
            "none",
            Road {
                car: false,
                ..plain
            },
            [1.0, 1.0],
        ),
        (
            "fast",
            Road {
                speed: 1.6,
                ..plain
            },
            [0.2, 0.7],
        ),
        ("shadow", plain, [0.2, 0.7]),
        (
            "slow",
            Road {
                speed: 0.4,
                ..plain
            },
            [0.2, 0.9],
        ),
        (
            "overhead",
            Road {
                sun: Some([0.05, 1.0, 0.05]),
                ..plain
            },
            [0.2, 0.9],
        ),
        (
            "turning",
            Road {
                drift: 0.25,
                ..plain
            },
            [0.2, 0.8],
        ),
        (
            "swaying",
            Road {
                sways: true,
                ..plain
            },
            [0.8, 0.8],
        ),
        ("night", Road { sun: None, ..plain }, [0.2, 1.1]),
    ] {
        let truth = road.drawn(10.5);
        let (before, provider) = generated(&mut warp, &road, false);
        let (after, _) = generated(&mut warp, &road, true);
        for (which, picture) in [("truth", &truth), ("amd", &before), ("ours", &after)] {
            show(&format!("{name}-{which}"), road.picture, picture);
        }
        println!(
            "{name} ({} m a frame, version {provider}): off the true frame, the title's inputs -> ours",
            road.speed
        );
        if !road.car {
            let (apart, _) = off(&before, &after, |_| true);
            println!("  the two are {apart:.3} apart");
            if apart > 0.02 {
                wrong.push(format!("{name}: {apart} apart"));
            }
            continue;
        }
        let most = [most[0], most[1], 1.0];
        for ((place, there), most) in places(&road, 10.5).into_iter().zip(most) {
            let ((was, count), (is, _)) =
                (off(&before, &truth, &there), off(&after, &truth, &there));
            println!("  {place}: {was:.2} -> {is:.2} ({count} pixels)");
            if is > was * most + 0.02 {
                wrong.push(format!("{name}, {place}: {was} -> {is}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// ---- NVIDIA's generator ------------------------------------------------------------------------------------------

/// What the passes take of this PC's card, in milliseconds, over frames of `road`.
fn card_time(warp: &mut Warp, road: &Road) -> f64 {
    let fix = Fix::new(&warp.device, road.render, &DLSS).expect("the passes");
    let textures = [0.0, 1.0].map(|time| warp.frame(road, time));
    warp.run();
    let mut given = Vec::new();
    timed(warp, |list, k| {
        // (Those of the time before have run.)
        if given.len() == 15 {
            given.clear();
        }
        given.push(fix.record(list, &given_to(road, &textures[k % 2], false)).expect("a frame that fits"));
    })
}

/// What `record` puts on a list takes of this PC's card, in milliseconds: the middle one of 40 (it gets their numbers).
fn timed(warp: &mut Warp, mut record: impl FnMut(&ID3D12GraphicsCommandList, usize)) -> f64 {
    let desc = D3D12_QUERY_HEAP_DESC {
        Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
        Count: 2,
        NodeMask: 0,
    };
    let mut heap: Option<ID3D12QueryHeap> = None;
    // SAFETY: plain creation.
    unsafe { warp.device.CreateQueryHeap(&desc, &mut heap) }.unwrap();
    let heap = heap.unwrap();
    // SAFETY: a live queue.
    let per_second = unsafe { warp.queue.GetTimestampFrequency() }.unwrap() as f64;
    let mut times = Vec::new();
    for k in 0..40 {
        let back = warp.buffer(16, D3D12_HEAP_TYPE_READBACK, COPIED_TO);
        // (Fourteen ahead of it: a card with nothing to do runs at a low clock.)
        for ahead in (0..15).rev() {
            if ahead == 0 {
                // SAFETY: an open list and a live heap.
                unsafe { warp.list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0) };
            }
            record(&warp.list, k + ahead);
        }
        // SAFETY: as above.
        unsafe {
            warp.list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            warp.list
                .ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &back, 0);
        }
        warp.run();
        // SAFETY: mapped for its own length and read inside it.
        let [from, to] = unsafe {
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            let read = at.cast::<[u64; 2]>().read();
            back.Unmap(0, None);
            read
        };
        times.push((to - from) as f64 / per_second * 1e3);
    }
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// The frames NGX's generator makes between those of `road` whose textures are `frames`, from the third on, from the
/// title's inputs or from ours.
fn made_by_ngx(
    warp: &mut Warp,
    road: &Road,
    frames: &[[ID3D12Resource; 3]],
    ours: bool,
) -> Vec<Vec<[u8; 4]>> {
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let mut made = Vec::new();
    let kept = warp.texture(road.picture, format, D3D12_RESOURCE_FLAG_NONE, REST);
    let output = warp.texture(
        road.picture,
        format,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    );
    let mut rig =
        crate::dlssfg::NgxRig::make(&warp.list, kept.clone(), vec![output.clone()], road.render)
            .expect("NGX's frame generation feature");
    warp.run();
    let mut car = ForDlss::default();
    for (k, textures) in frames.iter().enumerate() {
        let time = k as f32;
        let given = ours.then(|| {
            let inputs = given_to(road, textures, k == 0);
            let device = warp.device.clone();
            car.record(&device, &warp.list, &inputs)
                .expect("a frame that fits")
        });
        // SAFETY: an open list and live textures, each left as it was.
        unsafe {
            let from = D3D12_RESOURCE_STATE_COPY_SOURCE;
            warp.list.ResourceBarrier(&[
                transition(&textures[2], REST, from),
                transition(&kept, REST, COPIED_TO),
            ]);
            warp.list.CopyResource(&kept, &textures[2]);
            warp.list.ResourceBarrier(&[
                transition(&textures[2], from, REST),
                transition(&kept, COPIED_TO, REST),
            ]);
        }
        let (sin, cos) = PITCH.sin_cos();
        let camera = crate::dlssfg::Camera {
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, cos, sin, 0.0],
                [0.0, sin, -cos, 0.0],
                [road.drift * time, EYE[1], road.speed * time, 1.0],
            ],
            near: NEAR,
            far: FAR,
            fov_degrees: FOV.to_degrees(),
            aspect: road.aspect(),
        };
        let inputs = given
            .as_ref()
            .map_or([&textures[0], &textures[1]], |([d, v], _)| [d, v]);
        let results = rig.evaluate(&warp.list, camera, inputs, road.render);
        assert!(
            results.iter().all(|r| crate::dlss::succeeded(*r)),
            "{results:x?}"
        );
        let rests = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let picture = warp.read(&output, rests, road.picture, format);
        if k >= 2 {
            made.push(picture);
        }
    }
    made
}

/// NVIDIA's own generator over the road, on this PC's card, from the title's inputs and from ours, against the frames
/// that belong there: with ours far fewer pixels are far off where it draws a shard of the shadow down the road or
/// stretches the lamps' light, about as many everywhere else, and it is the same without a car.
#[test]
#[ignore = "needs an RTX 40 or 50 and LEONIDA_DLSS_PATH, the folder of nvngx_dlss.dll and nvngx_dlssg.dll"]
fn nvidias_generator_keeps_the_car_apart_from_the_road_with_our_inputs() {
    let one = crate::cardwrite::tests::one_device_test();
    println!("{}", crate::dlss::prepare().expect("NGX"));
    let host = crate::host::host().expect("a device");
    let mut warp = Warp::on(host.device.clone(), one);
    let plain = Road {
        picture: [1920, 1080],
        render: [1280, 720],
        ..Road::new()
    };
    for render in [[1280, 720], [1707, 960], [1920, 1080]] {
        let ms = card_time(&mut warp, &Road { render, ..plain });
        println!("the passes at {render:?}: {ms:.3} ms");
    }
    let wanted = std::env::var("LEONIDA_TEST_ROADS").unwrap_or_default();
    let model = || {
        let path = crate::dlssfg::loaded_from(crate::dlssfg::DLSSG_FILE)?;
        Some((crate::dlssfg::file_version_at(&path), path))
    };
    let mut wrong = Vec::new();
    for (name, road) in [
        (
            "none",
            Road {
                car: false,
                ..plain
            },
        ),
        (
            "fast",
            Road {
                speed: 1.6,
                ..plain
            },
        ),
        ("shadow", plain),
        (
            "slow",
            Road {
                speed: 0.4,
                ..plain
            },
        ),
        (
            "middling",
            Road {
                speed: 0.65,
                ..plain
            },
        ),
        (
            "faster",
            Road {
                speed: 2.2,
                ..plain
            },
        ),
        (
            "overhead",
            Road {
                sun: Some([0.05, 1.0, 0.05]),
                ..plain
            },
        ),
        (
            "turning",
            Road {
                drift: 0.25,
                ..plain
            },
        ),
        (
            "fastsway",
            Road {
                sways: true,
                speed: 1.6,
                ..plain
            },
        ),
        (
            "fastturn",
            Road {
                drift: 0.25,
                speed: 1.6,
                ..plain
            },
        ),
        (
            "sliding",
            Road {
                slides: 0.06,
                drift: 0.25,
                speed: 1.6,
                ..plain
            },
        ),
        (
            "swaying",
            Road {
                sways: true,
                ..plain
            },
        ),
        ("night", Road { sun: None, ..plain }),
    ] {
        if !wanted.is_empty() && !wanted.split(',').any(|w| w == name) {
            continue;
        }
        let frames: Vec<_> = (0..6).map(|k| warp.frame(&road, k as f32)).collect();
        warp.run();
        let before = made_by_ngx(&mut warp, &road, &frames, false);
        let after = made_by_ngx(&mut warp, &road, &frames, true);
        println!("{name}: off the true frame, the title's inputs -> ours");
        if !road.car {
            let apart = off(&before.concat(), &after.concat(), |_| true).0;
            println!("  the two are {apart:.3} apart");
            if apart > 0.02 {
                wrong.push(format!("{name}: {apart} apart"));
            }
            continue;
        }
        // The mean of the frames, and all their pixels that are far off.
        let mut sums = [("", [0.0f32; 2], [0usize; 2]); 3];
        for (k, (before, after)) in before.iter().zip(&after).enumerate() {
            let time = k as f32 + 1.5;
            let truth = road.drawn(time);
            for (which, picture) in [("truth", &truth), ("dlss", before), ("ours", after)] {
                show(&format!("{name}-{k}-{which}"), road.picture, picture);
            }
            for ((place, there), sum) in places(&road, time).into_iter().zip(&mut sums) {
                sum.0 = place;
                for (i, picture) in [before, after].into_iter().enumerate() {
                    sum.1[i] += off(picture, &truth, &there).0 / 4.0;
                    sum.2[i] += astray(picture, &truth, &there);
                }
            }
        }
        for (place, [was, is], [bad, still_bad]) in sums {
            println!("  {place}: {was:.2} -> {is:.2}, {bad} -> {still_bad} far off");
            let share = match (name, place) {
                ("fast" | "shadow" | "night", "the road by the car") => 0.8,
                _ => 1.05,
            };
            if is > was + 0.1 || still_bad as f32 > bad as f32 * share + 100.0 {
                wrong.push(format!(
                    "{name}, {place}: {was} -> {is}, {bad} -> {still_bad} far off"
                ));
            }
        }
    }
    println!("the model: {:?}", model());
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The places a frame of `road` at `time` is judged at: the car's lower half, the road by the car, and the rest.
fn places(road: &Road, time: f32) -> [(&'static str, Box<dyn Fn(usize) -> bool>); 3] {
    let scale = road.picture[0] as f32 / road.render[0] as f32;
    let [left, top, right, bottom] = box_of(road, time).map(|v| (v as f32 * scale) as i32);
    let (wide, high) = (right - left, bottom - top);
    let [w, h] = road.picture;
    let road = *road;
    let what = move |i: usize| {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let uv = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
        (road.seen(uv, time).what, x as i32, y as i32)
    };
    let near = move |x: i32, y: i32| {
        x > left - wide && x < right + wide && y > top - high / 2 && y < bottom + high * 5 / 4
    };
    [
        (
            "the car's lower half",
            Box::new(
                move |i| matches!(what(i), (What::Body | What::Wheel, _, y) if y > (top + bottom) / 2),
            ),
        ),
        (
            "the road by the car",
            Box::new(move |i| matches!(what(i), (What::Ground, x, y) if near(x, y))),
        ),
        (
            "elsewhere",
            Box::new(move |i| {
                let (_, x, y) = what(i);
                !near(x, y)
            }),
        ),
    ]
}

// ---- MVFG over the road ------------------------------------------------------------------------------------------

const PICTURE: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

/// What MVFG is given of a frame of `road` whose textures are `textures`: the title's inputs.
fn mvfg_frame<'a>(
    road: &Road,
    textures: &'a [ID3D12Resource; 3],
    outputs: &'a [ID3D12Resource],
) -> crate::mvfg::Frame<'a> {
    crate::mvfg::Frame {
        depth: &textures[0],
        vectors: &textures[1],
        picture: &textures[2],
        outputs,
        size: road.picture,
        format: PICTURE,
        render: road.render,
        depth_size: road.render,
        vectors_scale: [1.0, 1.0],
        planes: [FAR, NEAR],
        depth_inverted: true,
        reset: false,
        matches: std::env::var("LEONIDA_TEST_MATCHES").map_or(true, |v| v != "0"),
    }
}

/// What making `count` frames of `road` takes of this PC's card, in milliseconds.
fn mvfg_time(warp: &mut Warp, road: &Road, count: usize) -> f64 {
    let context = crate::mvfg::Context::make(road.picture, PICTURE, road.render).expect("a context");
    let writes = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    let outputs: Vec<_> = (0..count)
        .map(|_| warp.texture(road.picture, PICTURE, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, writes))
        .collect();
    let textures = [2.0, 3.0].map(|time| warp.frame(road, time));
    warp.run();
    timed(warp, |list, k| {
        context.generate(list, &mvfg_frame(road, &textures[k % 2], &outputs)).expect("a generation");
    })
}

/// The `count` frames MVFG makes between `road`'s last two of four, from the title's inputs or from those with the car
/// set apart as `to` has them.
fn made_by_mvfg(warp: &mut Warp, road: &Road, to: Option<&'static For>, count: usize) -> Vec<Vec<[u8; 4]>> {
    made_by_mvfg_as(warp, road, to, count, None)
}

/// The same with or without the search for a motion both frames agree on (`matches`), or as `LEONIDA_TEST_MATCHES` says (`0`: without).
fn made_by_mvfg_as(warp: &mut Warp, road: &Road, to: Option<&'static For>, count: usize, matches: Option<bool>) -> Vec<Vec<[u8; 4]>> {
    use crate::mvfg::{Context, Frame};
    let format = PICTURE;
    let writes = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    let context = Context::make(road.picture, format, road.render).expect("a context");
    let fix = to.map(|to| Fix::new(&warp.device, road.render, to).expect("the passes"));
    let outputs: Vec<_> = (0..count)
        .map(|_| warp.texture(road.picture, format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, writes))
        .collect();
    for k in 0..4 {
        let textures = warp.frame(road, k as f32);
        let given = fix.as_ref().map(|f| f.record(&warp.list, &given_to(road, &textures, k == 0)).expect("a frame that fits"));
        let (depth, vectors) = given.as_ref().map_or((&textures[0], &textures[1]), |g| (&g.depth, &g.vectors));
        let usual = mvfg_frame(road, &textures, &outputs);
        let frame = Frame { depth, vectors, reset: k == 0, matches: matches.unwrap_or(usual.matches), ..usual };
        context.generate(&warp.list, &frame).expect("a generation");
        warp.run();
    }
    outputs.iter().map(|o| warp.read(o, writes, road.picture, format)).collect()
}

/// At 20 real frames a second a post at the roadside is in one frame and past the edge of the next, and the ground comes
/// much nearer in between: the post is still in the frame made between them, and the road is in its place, not half-way.
#[test]
fn what_leaves_the_frame_and_what_comes_near_are_in_their_place_in_a_frame_mvfg_makes() {
    let one = crate::cardwrite::tests::one_device_test();
    let Some(host) = crate::host::host() else {
        eprintln!("no host GPU; skipped");
        return;
    };
    let mut warp = Warp::on(host.device.clone(), one);
    let road = Road { speed: 27.8 / 20.0, ..Road::new() };
    let made = made_by_mvfg(&mut warp, &road, None, 1).remove(0);
    let truth = road.drawn(2.5);
    show("mvfg-post-made", road.picture, &made);
    show("mvfg-post-truth", road.picture, &truth);
    let [w, h] = road.picture;
    let what = |i: usize| {
        let (x, y) = (i as u32 % w, i as u32 / w);
        road.seen([(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32], 2.5).what
    };
    let at_the_side = |i: usize| (i as u32 % w < w / 20 || i as u32 % w >= w - w / 20) && matches!(what(i), What::Post);
    let posts = (0..truth.len()).filter(|&i| at_the_side(i)).count();
    let gone = astray(&made, &truth, at_the_side);
    let [_, (_, by_the_car), _] = places(&road, 2.5);
    let (mean, far) = (off(&made, &truth, &by_the_car).0, astray(&made, &truth, &by_the_car));
    println!("{gone} of the {posts} pixels of the posts at the sides are far off; the road by the car {mean:.2} / {far}");
    // (RTX 4060: 4,733 of 16,390, 2.34 and 540; without each rule 16,143, or 3.11, or 892.)
    assert!(gone * 5 < posts * 2, "the posts at the sides are gone");
    assert!(mean < 2.7, "the road is not in its place");
    assert!(far < 700, "dark patches behind the car's shadow");
    // The road stops between the last two: what was on its way out of the frame is where it stands, and not twice.
    let road = Road { keeps: 0.0, ..road };
    let made = made_by_mvfg(&mut warp, &road, None, 1).remove(0);
    let twice = astray(&made, &road.drawn(2.5), |_| true);
    assert!(twice < 100, "{twice} pixels are off where nothing moves any more");
}

/// Where a motion is looked for that both frames agree on, too, a car has one shadow: the ground it has just bared was behind its shadow in the older frame, and showed it a second time,
/// a road's step further down.
#[test]
fn a_car_has_one_shadow_too_where_two_frames_are_matched() {
    let one = crate::cardwrite::tests::one_device_test();
    let Some(host) = crate::host::host() else {
        eprintln!("no host GPU; skipped");
        return;
    };
    let mut warp = Warp::on(host.device.clone(), one);
    let road = Road { speed: 27.8 / 25.0, ..Road::new() };
    let truth = road.drawn(2.5);
    let [_, (_, by_the_car), (_, elsewhere)] = places(&road, 2.5);
    let [usual, matched] = [false, true].map(|matches| {
        let made = made_by_mvfg_as(&mut warp, &road, None, 1, Some(matches)).remove(0);
        show(&format!("mvfg-shadow-{matches}"), road.picture, &made);
        [astray(&made, &truth, &by_the_car), astray(&made, &truth, &elsewhere)]
    });
    println!("far off by the car and elsewhere: {usual:?}, matched {matched:?}");
    assert!(matched[0] < 2 * usual[0], "the shadow is there twice");
    assert!(matched[1] < usual[1], "the rule is good for nothing elsewhere");
}

/// The light of a car's lamps goes with the car and the road under it does not. Halfway between two frames the road's motion leads to one edge of the light in one of them and to the
/// other edge in the other, which are as dark as each other: a dark band went through the light.
#[test]
fn the_light_of_a_cars_lamps_has_no_band_through_it() {
    let one = crate::cardwrite::tests::one_device_test();
    let Some(host) = crate::host::host() else {
        eprintln!("no host GPU; skipped");
        return;
    };
    let mut warp = Warp::on(host.device.clone(), one);
    let road = Road { speed: 27.8 / 25.0, picture: [1920, 1080], render: [1280, 720], sun: None, ..Road::new() };
    let truth = road.drawn(2.5);
    let [_, (_, by_the_car), _] = places(&road, 2.5);
    let made = made_by_mvfg_as(&mut warp, &road, None, 1, Some(true)).remove(0);
    show("mvfg-lamps", road.picture, &made);
    let (mean, far) = (off(&made, &truth, &by_the_car).0, astray(&made, &truth, &by_the_car));
    println!("the road by the car at night: {mean:.2} / {far}");
    // (An M4 Max: 0.74 and 810; without the rule (`LEONIDA_MVFG_OFF=nolight`) 0.95 and 7,147, and without any motion looked for 1.21 and 2,349.)
    assert!(mean < 0.9 && far < 1_600, "a band goes through the light of the car's lamps");
}

/// What the back of a car looks like says nothing of the road behind it: where the older frame shows the car, the road that has come from under it is not
/// told by the car's colours. (Its number plate stood on the road a second time: where it is as bright as the road the two frames seemed to agree,
/// and the lit road was shown in the car's shadow.)
#[test]
fn a_cars_plate_does_not_show_on_the_road_behind_it() {
    let one = crate::cardwrite::tests::one_device_test();
    let Some(host) = crate::host::host() else {
        eprintln!("no host GPU; skipped");
        return;
    };
    let mut warp = Warp::on(host.device.clone(), one);
    for rate in [20.0, 25.0, 30.0] {
        let road = Road { speed: 27.8 / rate, picture: [1920, 1080], render: [1280, 720], ..Road::new() };
        let [_, (_, by_the_car), _] = places(&road, 2.5);
        let [grey, black] = [0.40, 0.03].map(|back| {
            let made = made_by_mvfg_as(&mut warp, &Road { back: Some([back; 3]), ..road }, None, 1, Some(true)).remove(0);
            show(&format!("mvfg-plate-{rate}-{back}"), road.picture, &made);
            made
        });
        // (Not the car's own soft edge.)
        let row = 2 * road.picture[0] as usize;
        let told = astray(&grey, &black, |i| i >= row && by_the_car(i) && by_the_car(i - row));
        println!("{rate} real frames a second: {told} pixels of the road go by the car's colours");
        assert!(told < 60, "{told} pixels of the road behind the car go by what the car looks like");
    }
}

/// What MVFG makes of a car on a road at 100 km/h, at the real frame rates and factors players have, against the frames
/// that belong there: how far it is off on average, and how many pixels of a frame are far off, on the car's lower half
/// and on the road by the car. `LEONIDA_MVFG_OFF` leaves a rule out.
#[test]
#[ignore = "prints a table; needs a card"]
fn what_mvfg_makes_of_the_car_on_the_road() {
    let one = crate::cardwrite::tests::one_device_test();
    let host = crate::host::host().expect("a device");
    let mut warp = Warp::on(host.device.clone(), one);
    let list = |name: &str, usual: &str| -> Vec<String> {
        std::env::var(name).unwrap_or_else(|_| usual.into()).split(',').map(str::to_owned).collect()
    };
    for sky in list("LEONIDA_TEST_ROADS", "day,night") {
        for rate in list("LEONIDA_TEST_RATES", "20,25,30,35,40,50,60") {
            let mut road = Road { picture: [1920, 1080], render: [1280, 720], ..Road::new() };
            road.speed = 27.8 / rate.parse::<f32>().expect("a rate");
            let scene = std::env::var("LEONIDA_TEST_SCENE").unwrap_or_default();
            road.keeps = match scene.as_str() {
                "stops" => 0.0,
                "slows" => 0.3,
                _ => 1.0,
            };
            road.text = scene == "text";
            if sky == "night" {
                road.sun = None;
            }
            for factor in list("LEONIDA_TEST_FACTORS", "2,3,6") {
                let count = factor.parse::<usize>().expect("a factor") - 1;
                for (how, to) in [("title's", None), ("FSR's", Some(&FSR)), ("DLSS's", Some(&DLSS))] {
                    if !list("LEONIDA_TEST_INPUTS", "title's,FSR's,DLSS's").iter().any(|i| i == how) {
                        continue;
                    }
                    let mut line = format!("{sky} {rate} fps {factor}x, inputs {how}:");
                    let made = made_by_mvfg(&mut warp, &road, to, count);
                    let (mut sums, mut letters) = ([("", 0.0f32, 0usize); 3], 0);
                    for (k, picture) in made.iter().enumerate() {
                        let time = 2.0 + (k + 1) as f32 / (count + 1) as f32;
                        let truth = road.drawn(time);
                        let w = road.picture[0];
                        letters += astray(picture, &truth, |i| road.letter(i as u32 % w, i as u32 / w));
                        show(&format!("mvfg-{sky}-{rate}-{factor}x-{k}-{how}"), road.picture, picture);
                        show(&format!("mvfg-{sky}-{rate}-{factor}x-{k}-truth"), road.picture, &truth);
                        for ((place, there), sum) in places(&road, time).into_iter().zip(&mut sums) {
                            sum.0 = place;
                            sum.1 += off(picture, &truth, &there).0 / count as f32;
                            sum.2 += astray(picture, &truth, &there);
                        }
                    }
                    for (place, mean, far) in sums {
                        line += &format!(" {place} {mean:.2} / {};", far / count);
                    }
                    println!("{line} letters {}; {:.2} ms", letters / count, mvfg_time(&mut warp, &road, count));
                }
            }
        }
    }
}
