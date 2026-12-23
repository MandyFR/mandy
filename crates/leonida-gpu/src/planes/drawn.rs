//! The pass drawn on a device: what each of its shaders leaves in the target,
//! against the references of `crate::color` and `crate::finish`, and what the
//! filters cost.

use super::*;
use crate::color::Grade;
use crate::finish::reference::{finished, Around};
use crate::finish::{Finish, Frame, RINGS};

/// The plane of the tests: colours far apart beside each other, with flat
/// areas, 0 and 1 among them.
const SIZE: [u32; 2] = [48, 32];
/// The format its texels are read in, and the target's.
const TEXELS: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_UNORM;
const FLOATS: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;

fn plane_texels() -> Vec<[u16; 4]> {
    (0..SIZE[0] * SIZE[1])
        .map(|i| {
            let (x, y) = (i % SIZE[0], i / SIZE[0]);
            if x < 12 {
                // Flat, a level a band.
                let v = (y / 4 * 9363).min(65535) as u16;
                return [v, v, v, 65535];
            }
            let f = |n: u32| (i.wrapping_mul(n).wrapping_add(x * y * 911) % 65536) as u16;
            // Half of it a soft ground, as a texture is.
            let soft = |v: u16| if y < 16 { 20000 + v / 8 } else { v };
            [soft(f(7919)), soft(f(104_729)), soft(f(15_485_863)), 65535]
        })
        .collect()
}

fn unorm(t: [u16; 4]) -> [f32; 3] {
    [0, 1, 2].map(|i| f32::from(t[i]) / 65535.0)
}

/// The bytes of plain numbers.
fn bytes_of<T: Copy>(of: &[T]) -> &[u8] {
    // SAFETY: numbers without padding, read as bytes for as long as they live.
    unsafe { std::slice::from_raw_parts(of.as_ptr().cast::<u8>(), std::mem::size_of_val(of)) }
}

/// A pass, a plane on the card and a target to draw it into.
struct Drawing {
    pass: Pass,
    plane: ID3D12Resource,
    target: ID3D12Resource,
    targets: ID3D12DescriptorHeap,
    readback: ID3D12Resource,
    pitch: u64,
}

fn resource(
    device: &ID3D12Device,
    kind: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> ID3D12Resource {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) }
        .expect("a resource");
    made.expect("the resource")
}

fn buffer(bytes: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    }
}

fn texture(size: [u32; 2], format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    }
}

fn row_pitch(bytes: u32) -> u64 {
    u64::from(bytes.next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT))
}

/// A picture in a buffer, as a copy names it.
fn placed(buffer: &ID3D12Resource, size: [u32; 2], format: DXGI_FORMAT, pitch: u64) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: borrowed for the call the location is given to.
        pResource: unsafe { std::mem::transmute_copy(buffer) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: format,
                    Width: size[0],
                    Height: size[1],
                    Depth: 1,
                    RowPitch: pitch as u32,
                },
            },
        },
    }
}

/// A texture's one level, as a copy names it.
fn whole(texture: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as `placed`.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    }
}

impl Drawing {
    /// `texels`, of `bytes` each in the format `viewed`, on the card, and a
    /// target of `format`.
    unsafe fn new(
        device: &ID3D12Device,
        size: [u32; 2],
        (texels, viewed, bytes): (&[u8], DXGI_FORMAT, u32),
        format: DXGI_FORMAT,
    ) -> Drawing {
        let height = u64::from(size[1]);
        let (from, pitch) = (row_pitch(size[0] * bytes), row_pitch(size[0] * 16));
        let (upload, rest) = (D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let upload = resource(device, upload, &buffer(from * height), rest);
        let on_card = |format, flags, state| {
            resource(device, D3D12_HEAP_TYPE_DEFAULT, &texture(size, format, flags), state)
        };
        let plane = on_card(viewed, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        let target =
            on_card(format, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_RENDER_TARGET);
        let (back, rest) = (D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        let readback = resource(device, back, &buffer(pitch * height), rest);
        // SAFETY: the caller's device; the buffer is mapped before the list
        // that reads it runs, and each row lies inside it.
        unsafe {
            let mut data = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut data)).expect("mapped");
            let row = (size[0] * bytes) as usize;
            for y in 0..size[1] as usize {
                let to = data.cast::<u8>().add(y * from as usize);
                std::ptr::copy_nonoverlapping(texels[y * row..][..row].as_ptr(), to, row);
            }
            upload.Unmap(0, None);
            crate::cardwrite::tests::run(device, &|list| {
                list.CopyTextureRegion(&whole(&plane), 0, 0, 0, &placed(&upload, size, viewed, from), None);
                list.ResourceBarrier(&[crate::host::transition(
                    &plane,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                )]);
            });
            let heap = D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 1,
                ..Default::default()
            };
            let targets: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&heap).expect("a heap");
            device.CreateRenderTargetView(&target, None, targets.GetCPUDescriptorHandleForHeapStart());
            let pass = Pass::new(device).expect("the pass");
            Drawing { pass, plane, target, targets, readback, pitch }
        }
    }

    /// Records the draw.
    unsafe fn record(&self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList, draw: &Draw) {
        // SAFETY: the caller's list; resources of ours in the states the pass wants.
        let target = unsafe { self.targets.GetCPUDescriptorHandleForHeapStart() };
        assert!(self.pass.draw(device, list, target, &self.plane, draw), "nothing drawn");
    }

    /// What the draw leaves in the target, one of [`FLOATS`].
    unsafe fn drawn(&self, device: &ID3D12Device, draw: &Draw) -> Vec<[f32; 4]> {
        let [w, h] = draw.size;
        // SAFETY: as the caller's; the readback is mapped once the list has run.
        unsafe {
            crate::cardwrite::tests::run(device, &|list| {
                self.record(device, list, draw);
                let (drawn, copied) = (D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
                list.ResourceBarrier(&[crate::host::transition(&self.target, drawn, copied)]);
                let to = placed(&self.readback, draw.size, FLOATS, self.pitch);
                list.CopyTextureRegion(&to, 0, 0, 0, &whole(&self.target), None);
                list.ResourceBarrier(&[crate::host::transition(&self.target, copied, drawn)]);
            });
            let mut data = std::ptr::null_mut();
            self.readback.Map(0, None, Some(&mut data)).expect("mapped");
            let row = |y: u32| {
                let at = data.cast::<u8>().add((u64::from(y) * self.pitch) as usize);
                std::slice::from_raw_parts(at.cast::<[f32; 4]>(), w as usize).to_vec()
            };
            let out = (0..h).flat_map(row).collect();
            self.readback.Unmap(0, None);
            out
        }
    }
}

/// The plane drawn over a whole target of its size.
fn draw(size: [u32; 2], (viewed, format): (DXGI_FORMAT, DXGI_FORMAT), grade: Option<Grade>, hdr: bool) -> Draw {
    Draw {
        size,
        format,
        viewed,
        blend: false,
        grade: grade.filter(|g| !g.is_identity()),
        exposure: 1.0,
        paper_white: 200.0,
        hdr,
        viewport: D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: size[0] as f32,
            Height: size[1] as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        },
        side_scale: 0.0,
        clear: false,
        seed: 41,
    }
}

/// The plane read as the sampler reads it, `at` in texels from the picture's
/// corner: between four texels, their mix; past an edge, the edge's.
fn read(texels: &[[u16; 4]], at: [f32; 2]) -> [f32; 3] {
    let (x, y) = (at[0] - 0.5, at[1] - 0.5);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let (x, y) = (x.floor() as i32, y.floor() as i32);
    let texel = |x: i32, y: i32| {
        let (x, y) = (x.clamp(0, SIZE[0] as i32 - 1), y.clamp(0, SIZE[1] as i32 - 1));
        unorm(texels[(y * SIZE[0] as i32 + x) as usize])
    };
    let four = [texel(x, y), texel(x + 1, y), texel(x, y + 1), texel(x + 1, y + 1)];
    let weigh = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
    [0, 1, 2].map(|c| (0..4).map(|i| four[i][c] * weigh[i]).sum())
}

fn around(texels: &[[u16; 4]], [x, y]: [u32; 2]) -> Around {
    let at = |dx: f32, dy: f32| read(texels, [x as f32 + 0.5 + dx, y as f32 + 0.5 + dy]);
    let [[a, b], [c, d]] = RINGS;
    Around {
        near: [at(1.0, 0.0), at(-1.0, 0.0), at(0.0, 1.0), at(0.0, -1.0)],
        rings: [at(a, b), at(-b, a), at(-a, -b), at(b, -a), at(c, -d), at(d, c), at(-c, d), at(-d, -c)],
    }
}

/// The filters alone, each strong, together with the colour filters, and the
/// colour filters alone.
fn grades() -> Vec<Grade> {
    let off = Finish::default();
    let with = |finish: Finish| Grade { finish, ..Grade::default() };
    vec![
        with(Finish { two_strip: 0.8, ..off }),
        with(Finish { clarity: 1.0, ..off }),
        with(Finish { sharpness: 1.0, ..off }),
        with(Finish { split: 1.0, shadow_hue: 215.0, light_hue: 50.0, ..off }),
        with(Finish { neutral_greys: 1.0, ..off }),
        with(Finish { grain: 1.0, ..off }),
        with(Finish { vignette: 0.7, ..off }),
        Grade {
            saturation: 1.2,
            contrast: 1.2,
            warmth: 0.4,
            tint_hue: 50.0,
            tint_strength: 0.1,
            cine: 0.5,
            finish: Finish {
                two_strip: 0.6,
                clarity: 0.5,
                sharpness: 0.4,
                split: 0.3,
                neutral_greys: 0.5,
                grain: 0.3,
                vignette: 0.3,
                ..off
            },
        },
        Grade { saturation: 1.3, contrast: 1.2, warmth: -0.4, ..Grade::default() },
    ]
}

/// On each device there is, the card's and Windows' software one: with no
/// filter the plane to the bit, with some what the references say.
#[test]
fn the_card_draws_each_filter_as_the_reference() {
    let _one = crate::cardwrite::tests::one_device_test();
    let texels = plane_texels();
    // SAFETY: devices made for the test.
    for (backend, vendor, device) in unsafe { crate::cardwrite::tests::devices() } {
        // SAFETY: that device; each list is waited for.
        let drawing = unsafe { Drawing::new(&device, SIZE, (bytes_of(&texels), TEXELS, 8), FLOATS) };
        for hdr in [false, true] {
            let shot = |grade: Option<Grade>| {
                // SAFETY: as above.
                unsafe { drawing.drawn(&device, &draw(SIZE, (TEXELS, FLOATS), grade, hdr)) }
            };
            let what = format!("{backend} (vendor {vendor:#06x}), HDR {hdr}");
            for (got, texel) in shot(None).iter().zip(&texels) {
                assert_eq!([got[0], got[1], got[2]], unorm(*texel), "{what}");
            }
            let mut worst = 0.0f32;
            for grade in grades() {
                let shown = SIZE.map(|v| v as f32);
                let frame = Frame { plane: SIZE, shown, hdr, paper_white: 200.0, seed: 41 };
                for (i, got) in shot(Some(grade)).iter().enumerate() {
                    let at = [i as u32 % SIZE[0], i as u32 / SIZE[0]];
                    let uv = [0, 1].map(|k| (at[k] as f32 + 0.5) / shown[k]);
                    let want = finished(unorm(texels[i]), &around(&texels, at), (uv, at), &grade, &frame, 1.0);
                    let off = (0..3).map(|c| (got[c] - want[c]).abs()).fold(0.0, f32::max);
                    worst = worst.max(off);
                    assert!(off < 2e-3, "{what}, {grade:?}, {at:?}: {got:?}, not {want:?}");
                }
            }
            println!("{what}: at most {worst:.6} from the reference");
        }
    }
}

/// The card's time for one picture of 2560 x 1440 with each filter, on every
/// card of the PC (Windows' software one left out). The first line is the
/// draw with no filter; a present with none is a copy, not that draw. With
/// nothing else on the card:
///
/// `cargo test --release -p leonida-gpu --lib -- --ignored --nocapture what_each_filter_costs`
#[test]
#[ignore = "a measure, on a card nothing else uses"]
fn what_each_filter_costs() {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::*;
    let _one = crate::cardwrite::tests::one_device_test();
    // SAFETY: plain DXGI and D3D12 calls on objects made here.
    unsafe {
        let dxgi: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
        for index in 0.. {
            let Ok(adapter) = dxgi.EnumAdapters1(index) else { break };
            let desc = adapter.GetDesc1().expect("its description");
            let mut device: Option<ID3D12Device> = None;
            let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            if software || D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).is_err() {
                continue;
            }
            let name = String::from_utf16_lossy(&desc.Description);
            println!("{} (vendor {:#06x}):", name.trim_end_matches('\0'), desc.VendorId);
            costs_on(&device.expect("a device"));
        }
    }
}

/// [`what_each_filter_costs`] on one card.
unsafe fn costs_on(device: &ID3D12Device) {
    use windows::core::Interface;
    const PICTURE: [u32; 2] = [2560, 1440];
    const TEN_BITS: DXGI_FORMAT = DXGI_FORMAT_R10G10B10A2_UNORM;
    const DRAWS: u32 = 200;
    let off = Finish::default();
    let with = |finish: Finish| Some(Grade { finish, ..Grade::default() });
    let colours = Grade { saturation: 1.2, cine: 0.5, tint_strength: 0.1, ..Grade::default() };
    let all = Finish {
        two_strip: 0.6,
        clarity: 0.5,
        sharpness: 0.4,
        split: 0.3,
        neutral_greys: 0.5,
        grain: 0.3,
        vignette: 0.3,
        ..off
    };
    let cases = [
        ("none (the draw itself)", None),
        ("the colour filters alone", Some(colours)),
        ("early colour film", with(Finish { two_strip: 0.6, ..off })),
        ("local contrast", with(Finish { clarity: 0.5, ..off })),
        ("sharpening", with(Finish { sharpness: 0.4, ..off })),
        ("both of these", with(Finish { clarity: 0.5, sharpness: 0.4, ..off })),
        ("two tones", with(Finish { split: 0.3, ..off })),
        ("greys without pink", with(Finish { neutral_greys: 0.5, ..off })),
        ("grain", with(Finish { grain: 0.3, ..off })),
        ("vignette", with(Finish { vignette: 0.3, ..off })),
        ("every filter", Some(Grade { finish: all, ..colours })),
    ];
    let texels: Vec<u32> =
        (0..PICTURE[0] * PICTURE[1]).map(|i| i.wrapping_mul(2_654_435_761) | 0xC000_0000).collect();
    // SAFETY: the caller's device; every list is waited for before what it
    // uses is dropped, and the clock's buffer is read after.
    unsafe {
        let drawing = Drawing::new(device, PICTURE, (bytes_of(&texels), TEN_BITS, 4), TEN_BITS);
        let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() })
            .expect("a queue");
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).expect("an allocator");
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, kind, &allocator, None).expect("a list");
        list.Close().expect("closed");
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
        let mut stamps: Option<ID3D12QueryHeap> = None;
        let two = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 };
        device.CreateQueryHeap(&two, &mut stamps).expect("a query heap");
        let stamps = stamps.expect("the heap");
        let times =
            resource(device, D3D12_HEAP_TYPE_READBACK, &buffer(16), D3D12_RESOURCE_STATE_COPY_DEST);
        let ticks = queue.GetTimestampFrequency().expect("the clock's rate") as f64;
        for shader in [Shader::Plain, Shader::Graded, Shader::Finished] {
            let since = std::time::Instant::now();
            drawing.pass.pipeline(device, TEN_BITS, false, shader).expect("its pipeline");
            println!("  {shader:?}, made at its first use in {:.0} ms", since.elapsed().as_secs_f64() * 1000.0);
        }
        let mut sent = 0u64;
        for hdr in [false, true] {
            for (what, grade) in &cases {
                let d = draw(PICTURE, (TEN_BITS, TEN_BITS), *grade, hdr);
                // The card raises its clock as it works: the last turns count.
                let mut took = [0.0f64; 5];
                for turn in 0..15 {
                    allocator.Reset().expect("reset");
                    list.Reset(&allocator, None).expect("reset");
                    list.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                    for _ in 0..DRAWS {
                        drawing.record(device, &list, &d);
                    }
                    list.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                    list.ResolveQueryData(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
                    list.Close().expect("closed");
                    queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
                    sent += 1;
                    queue.Signal(&fence, sent).expect("a signal");
                    while fence.GetCompletedValue() < sent {
                        std::thread::yield_now();
                    }
                    let mut data = std::ptr::null_mut();
                    times.Map(0, None, Some(&mut data)).expect("mapped");
                    let at = std::slice::from_raw_parts(data.cast::<u64>(), 2);
                    took[turn % 5] = (at[1] - at[0]) as f64 / ticks * 1000.0 / f64::from(DRAWS);
                    times.Unmap(0, None);
                }
                took.sort_by(f64::total_cmp);
                println!("  {:<4} {what:<26} {:.3} ms", if hdr { "HDR" } else { "SDR" }, took[2]);
            }
        }
    }
}
