//! Intel's own library on this PC's cards: pictures made here, nothing of the
//! title's.

use super::*;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

/// A card, and a list on it.
struct Bench {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    ran: u64,
}

impl Bench {
    fn new(adapter: &IDXGIAdapter1) -> Bench {
        // SAFETY: plain creation calls.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            Bench {
                queue: device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap(),
                list: device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap(),
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(),
                allocator,
                device,
                ran: 0,
            }
        }
    }

    fn made(&self, kind: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) }.unwrap();
        made.unwrap()
    }

    fn buffer(&self, bytes: usize, kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        self.made(kind, &desc, state)
    }

    fn texture(&self, size: [u32; 2], format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: flags,
            ..Default::default()
        };
        self.made(D3D12_HEAP_TYPE_DEFAULT, &desc, state)
    }

    /// A copy between `texture`, all of it, and `buffer`, its rows of `texel` bytes.
    fn copy(&self, texture: &ID3D12Resource, buffer: &ID3D12Resource, texel: usize, into_texture: bool) {
        // SAFETY: a live resource.
        let desc = unsafe { texture.GetDesc() };
        let (width, height) = (desc.Width as u32, desc.Height);
        let on_card = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the same pointer, not counted: a copy location does not own its resource.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let in_rows = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: desc.Format,
                        Width: width,
                        Height: height,
                        Depth: 1,
                        RowPitch: pitch(width, texel) as u32,
                    },
                },
            },
        };
        let (to, from) = if into_texture { (&on_card, &in_rows) } else { (&in_rows, &on_card) };
        // SAFETY: an open list and live resources, in the states of a copy.
        unsafe { self.list.CopyTextureRegion(to, 0, 0, 0, from, None) };
    }

    fn moved(&self, texture: &ID3D12Resource, from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES) {
        let barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: the same pointer, not counted.
                    pResource: unsafe { std::mem::transmute_copy(texture) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: from,
                    StateAfter: to,
                }),
            },
        };
        // SAFETY: an open list and a live resource.
        unsafe { self.list.ResourceBarrier(&[barrier]) };
    }

    /// Runs what is recorded, waits for it, and opens the list again.
    fn run(&mut self) {
        self.ran += 1;
        // SAFETY: the bench's own objects, one after the other.
        unsafe {
            self.list.Close().unwrap();
            self.queue.ExecuteCommandLists(&[Some(self.list.cast().unwrap())]);
            self.queue.Signal(&self.fence, self.ran).unwrap();
            let began = Instant::now();
            while self.fence.GetCompletedValue() < self.ran {
                assert!(began.elapsed() < Duration::from_secs(60), "the card does not answer");
                std::thread::sleep(Duration::from_micros(200));
            }
            self.device.GetDeviceRemovedReason().expect("the card is still there");
            self.allocator.Reset().unwrap();
            self.list.Reset(&self.allocator, None).unwrap();
        }
    }
}

fn pitch(width: u32, texel: usize) -> usize {
    (width as usize * texel).next_multiple_of(256)
}

/// Writes `texels` into an upload buffer, as rows of a texture `width` wide.
fn write<T: Copy>(buffer: &ID3D12Resource, width: u32, texels: &[T]) {
    let row_bytes = pitch(width, size_of::<T>());
    // SAFETY: mapped for its length, which the rows written fit in.
    unsafe {
        let mut at = null_mut();
        buffer.Map(0, None, Some(&mut at)).unwrap();
        for (y, row) in texels.chunks(width as usize).enumerate() {
            std::ptr::copy_nonoverlapping(row.as_ptr().cast::<u8>(), at.cast::<u8>().add(y * row_bytes), size_of_val(row));
        }
        buffer.Unmap(0, None);
    }
}

fn half(v: f32) -> u16 {
    // (Of 0, and of what is from 2^-14 to 65504.)
    if v < 6.2e-5 { 0 } else { ((v.to_bits() >> 13) - (112 << 10)) as u16 }
}

fn from_half(h: u16) -> f32 {
    if h & 0x7C00 == 0 { 0.0 } else { f32::from_bits((u32::from(h) << 13) + (112 << 23)) }
}

const RENDER: [u32; 2] = [640, 368];
const SHOWN: [u32; 2] = [1280, 736];

/// A still scene, by its place in the shown picture's pixels: slanted lines
/// some 3 pixels wide, finer than a pixel of the rendered one.
fn scene(x: f32, y: f32) -> f32 {
    let a = (x * 0.83 + y * 0.31).sin();
    let b = (x * 0.19 - y * 0.71).sin();
    0.5 + 0.22 * a + 0.22 * b
}

fn halton(mut index: u32, base: u32) -> f32 {
    let (mut f, mut r) = (1.0, 0.0);
    while index > 0 {
        f /= base as f32;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

/// Upscales the still scene over 64 jittered frames, the jitter told times
/// `sign`: how far the last picture is from the scene (a mean square).
fn error_with(bench: &mut Bench, api: &'static Api, sign: f32, states: [D3D12_RESOURCE_STATES; 2]) -> f64 {
    let none = D3D12_RESOURCE_FLAG_NONE;
    let copied = D3D12_RESOURCE_STATE_COPY_DEST;
    let colour = bench.texture(RENDER, DXGI_FORMAT_R16G16B16A16_FLOAT, none, copied);
    let vectors = bench.texture(RENDER, DXGI_FORMAT_R16G16_FLOAT, none, copied);
    let depth = bench.texture(RENDER, DXGI_FORMAT_R32_FLOAT, none, copied);
    let output = bench.texture(SHOWN, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, states[1]);
    let rows = RENDER[1] as usize;
    let upload = |bench: &Bench, texel| bench.buffer(pitch(RENDER[0], texel) * rows, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
    let (up_colour, up_vectors, up_depth) = (upload(bench, 8), upload(bench, 4), upload(bench, 4));
    let texels = (RENDER[0] * RENDER[1]) as usize;
    write(&up_vectors, RENDER[0], &vec![[0u16; 2]; texels]);
    write(&up_depth, RENDER[0], &vec![0.5f32; texels]);
    bench.copy(&vectors, &up_vectors, 4, true);
    bench.copy(&depth, &up_depth, 4, true);
    bench.moved(&vectors, copied, states[0]);
    bench.moved(&depth, copied, states[0]);
    let runtime = Runtime::make(api, bench.device.as_raw(), TITLE, RENDER, SHOWN).expect("a context");
    let ratio = [0, 1].map(|i| SHOWN[i] as f32 / RENDER[i] as f32);
    for frame in 0..64u32 {
        let jitter = [halton(frame % 32 + 1, 2) - 0.5, halton(frame % 32 + 1, 3) - 0.5];
        // The projection moved by the jitter moves the scene by as much: a pixel sees what was that much before it.
        let picture: Vec<[u16; 4]> = (0..RENDER[1])
            .flat_map(|y| (0..RENDER[0]).map(move |x| (x, y)))
            .map(|(x, y)| {
                let at = |i: usize, p: u32| (p as f32 + 0.5 - jitter[i]) * ratio[i];
                let v = half(scene(at(0, x), at(1, y)));
                [v, v, v, half(1.0)]
            })
            .collect();
        write(&up_colour, RENDER[0], &picture);
        bench.copy(&colour, &up_colour, 8, true);
        bench.moved(&colour, copied, states[0]);
        let given = Given {
            jitter: jitter.map(|j| j * sign),
            vectors_scale: [1.0, 1.0],
            render: RENDER,
            upscale: SHOWN,
            pre_exposure: 1.0,
            reset: frame == 0,
        };
        let textures = [&colour, &vectors, &depth, &output].map(|t| t.as_raw());
        let reset = runtime.record(bench.list.as_raw(), textures, &given, Instant::now()).expect("recorded");
        assert_eq!(reset, frame == 0);
        bench.moved(&colour, states[0], copied);
        bench.run();
    }
    let back = bench.buffer(pitch(SHOWN[0], 8) * SHOWN[1] as usize, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
    bench.moved(&output, states[1], D3D12_RESOURCE_STATE_COPY_SOURCE);
    bench.copy(&output, &back, 8, false);
    bench.run();
    let (mut sum, mut count) = (0.0f64, 0u32);
    // SAFETY: mapped for its length, read inside it.
    unsafe {
        let mut at = null_mut();
        back.Map(0, None, Some(&mut at)).unwrap();
        for y in 32..SHOWN[1] - 32 {
            let row = at.cast::<u8>().add(y as usize * pitch(SHOWN[0], 8)).cast::<[u16; 4]>();
            for x in 32..SHOWN[0] - 32 {
                let v = from_half(row.add(x as usize).read()[0]);
                sum += f64::from(v - scene(x as f32 + 0.5, y as f32 + 0.5)).powi(2);
                count += 1;
            }
        }
        back.Unmap(0, None);
    }
    sum / f64::from(count)
}

/// Memory of the card's own in use by this process, in MB.
fn in_use(adapter: &IDXGIAdapter1) -> i64 {
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    let adapter: IDXGIAdapter3 = adapter.cast().unwrap();
    // SAFETY: room for the answer.
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.unwrap();
    (info.CurrentUsage >> 20) as i64
}

/// On each card of this PC, with Intel's own library: the sizes each quality
/// setting takes, a context for each of the menu's modes at 2560 x 1440 and
/// 1920 x 1080 (its time, its memory), and a still scene that comes out sharp
/// with the jitter as the title states it and not with its opposite.
/// `LEONIDA_XESS_TEST_DEBUG=1`: under D3D12's debug layer (Windows' Graphics
/// Tools), which stops at a texture in a state it is not to be in.
#[test]
#[ignore = "needs a card and Intel's libxess.dll: LEONIDA_XESS_PATH names its folder"]
fn intels_library_upscales_with_the_titles_conventions() {
    let file = PathBuf::from(std::env::var_os("LEONIDA_XESS_PATH").expect("LEONIDA_XESS_PATH")).join(LIBRARY);
    crate::slfg::authenticode(&file).expect("signed");
    let (api, version) = calls(&file).expect("loaded");
    let api: &'static Api = Box::leak(Box::new(api));
    println!("XeSS {version}");
    let debug = std::env::var("LEONIDA_XESS_TEST_DEBUG").is_ok_and(|v| v == "1");
    if debug {
        let mut layer: Option<ID3D12Debug> = None;
        // SAFETY: before any device is made.
        unsafe {
            D3D12GetDebugInterface(&mut layer).expect("Windows' Graphics Tools");
            layer.unwrap().EnableDebugLayer();
        }
    }
    // SAFETY: plain enumeration.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.unwrap();
    let mut cards = 0;
    // SAFETY: as above.
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(cards) } {
        cards += 1;
        // SAFETY: a live adapter.
        let desc = unsafe { adapter.GetDesc1() }.unwrap();
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let name = String::from_utf16_lossy(&desc.Description);
        println!("== {} ({:#06x})", name.trim_end_matches('\0'), desc.VendorId);
        let mut bench = Bench::new(&adapter);
        let mut barriers = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
        // SAFETY: room for the answer. (What the title's host device asks of a card besides.)
        let _ = unsafe {
            bench.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS12,
                (&raw mut barriers).cast(),
                size_of_val(&barriers) as u32,
            )
        };
        println!("enhanced barriers: {}", barriers.EnhancedBarriersSupported.as_bool());
        let probe = match Runtime::new(api, bench.device.as_raw()) {
            Ok(probe) => probe,
            Err(why) => {
                println!("no context: {why}");
                continue;
            }
        };
        // SAFETY: the context just made.
        println!("driver: {}", result_text(unsafe { (api.driver)(probe.handle) }));
        for output in [[2560, 1440], [1920, 1080]] {
            for (quality, called) in QUALITIES {
                let (mut best, mut least, mut most) = ([0; 2], [0; 2], [0; 2]);
                // SAFETY: the context and sizes of ours.
                let result = unsafe { (api.sizes)(probe.handle, &output, quality, &mut best, &mut least, &mut most) };
                println!("{output:?} {called}: best {best:?}, from {least:?} to {most:?} ({result})");
            }
        }
        drop(probe);
        for output in [[2560u32, 1440u32], [1920, 1080]] {
            for scale in [1.0, 0.77, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0] {
                let render = output.map(|side| crate::dlss::render_side(side as i32, scale, true) as u32);
                let (before, began) = (in_use(&adapter), Instant::now());
                let made = Runtime::make(api, bench.device.as_raw(), TITLE, render, output);
                let (took, ms) = (in_use(&adapter) - before, began.elapsed().as_millis());
                let made = made.unwrap_or_else(|why| panic!("{render:?} to {output:?}: {why}"));
                println!("{render:?} to {output:?}: {ms} ms, {took} MB, takes {:?}", made.range);
            }
        }
        let states = [D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS];
        let (as_stated, negated) = (error_with(&mut bench, api, 1.0, states), error_with(&mut bench, api, -1.0, states));
        println!("a still scene's error: jitter as stated {as_stated:.6}, negated {negated:.6}");
        assert!(as_stated * 2.0 < negated, "the jitter is told the other way");
        if debug {
            let said: ID3D12InfoQueue = bench.device.cast().unwrap();
            // SAFETY: the device's own message queue, read into memory of the length it asks.
            unsafe {
                for i in 0..said.GetNumStoredMessages() {
                    let mut bytes = 0;
                    said.GetMessage(i, None, &mut bytes).unwrap();
                    let mut room = vec![0u64; bytes.div_ceil(8)];
                    let message = room.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    said.GetMessage(i, Some(message), &mut bytes).unwrap();
                    let text = CStr::from_ptr((*message).pDescription.cast()).to_string_lossy().into_owned();
                    let severity = (*message).Severity;
                    println!("{severity:?}: {text}");
                    assert!(severity.0 > D3D12_MESSAGE_SEVERITY_ERROR.0, "{text}");
                }
            }
        }
    }
    assert!(cards > 0);
}
