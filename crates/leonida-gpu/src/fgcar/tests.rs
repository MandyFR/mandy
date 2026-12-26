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
    /// None: night, with the car's lamps on the road behind it.
    sun: Option<V3>,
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
            sun,
        }
    }

    /// How far the car is from its place at `time`.
    fn swayed(&self, time: f32) -> V3 {
        if self.sways {
            [0.0, 0.03 * (2.1 * time).sin(), 0.12 * (1.3 * time).sin()]
        } else {
            [0.0; 3]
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
        let gone = self.speed * time;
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
                let (along, across) = (z + self.speed * time, x + self.drift * time);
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
                        [hit.at[0] + self.drift, hit.at[1], hit.at[2] + self.speed]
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
        unsafe {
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
            let device = device.unwrap();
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
    let mut warp = Warp::new();
    let fix = Fix::new(&warp.device, road.render).expect("the passes");
    let mut given = None;
    for time in 0..2 {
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
        let scale = road.picture[0] as f32 / road.render[0] as f32;
        let [left, top, right, bottom] = box_of(&road, 10.5).map(|v| (v as f32 * scale) as i32);
        let (wide, high) = (right - left, bottom - top);
        let what = |i: usize| {
            let [w, h] = road.picture;
            let (x, y) = (i as u32 % w, i as u32 / w);
            (
                road.seen(
                    [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32],
                    10.5,
                )
                .what,
                x as i32,
                y as i32,
            )
        };
        let near = |x: i32, y: i32| {
            x > left - wide && x < right + wide && y > top - high / 2 && y < bottom + high * 5 / 4
        };
        let rows = |i: usize| matches!(what(i), (What::Body | What::Wheel, _, y) if y > (top + bottom) / 2);
        let beside = |i: usize| matches!(what(i), (What::Ground, x, y) if near(x, y));
        let elsewhere = |i: usize| {
            let (_, x, y) = what(i);
            !near(x, y)
        };
        let places: [(&str, &dyn Fn(usize) -> bool, f32); 3] = [
            ("the car's lower half", &rows, most[0]),
            ("the road by the car", &beside, most[1]),
            ("elsewhere", &elsewhere, 1.0),
        ];
        for (place, there, most) in places {
            let ((was, count), (is, _)) = (off(&before, &truth, there), off(&after, &truth, there));
            println!("  {place}: {was:.2} -> {is:.2} ({count} pixels)");
            if is > was * most + 0.02 {
                wrong.push(format!("{name}, {place}: {was} -> {is}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
