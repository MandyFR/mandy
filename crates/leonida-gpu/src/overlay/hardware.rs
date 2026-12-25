//! Native offscreen proofs of the panels' pass; no window or title.
use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use leonida_menu::{gdi::GdiSmooth, settings::{self, MenuView}, style::Type};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use super::blend::Quad;
use super::oncard::{Keep, OnCard};

const OUTPUT: (u32, u32) = (1920, 1080);

/// A device of the tests' own, with a queue and a list open to record into.
pub(super) struct Bench {
    pub(super) device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    pub(super) list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    ran: Cell<u64>,
    /// The software adapter falls where two make their shaders at once. (Last: let go once the rest is.)
    _one: Option<MutexGuard<'static, ()>>,
}

impl Bench {
    /// The software adapter, for the caller alone until it lets it go.
    pub(super) fn software() -> Option<Bench> {
        let one = crate::cardwrite::tests::one_device_test();
        // SAFETY: plain creation calls on the software adapter, where there is one.
        let device = unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let adapter = factory.EnumWarpAdapter::<IDXGIAdapter>().ok()?;
            let mut device = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
            device?
        };
        Some(Bench::on(device, Some(one)))
    }

    /// An NVIDIA card, and its name.
    fn card() -> (Bench, String) {
        // SAFETY: a private local device; software adapters are not selected.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            for index in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(index) else { break };
                let desc = adapter.GetDesc1().unwrap();
                if desc.VendorId != 0x10de {
                    continue;
                }
                let mut device = None;
                if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).is_ok() {
                    let name = String::from_utf16_lossy(&desc.Description);
                    return (Bench::on(device.unwrap(), None), name.trim_matches('\0').to_owned());
                }
            }
        }
        panic!("an NVIDIA D3D12 adapter is required for this offscreen readback")
    }

    fn on(device: ID3D12Device, one: Option<MutexGuard<'static, ()>>) -> Bench {
        // SAFETY: plain creation calls on a live device.
        unsafe {
            let queue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            Bench { device, queue, allocator, list, fence, ran: Cell::new(0), _one: one }
        }
    }

    fn resource(&self, heap: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let heap = D3D12_HEAP_PROPERTIES { Type: heap, CreationNodeMask: 1, VisibleNodeMask: 1, ..Default::default() };
        let mut resource = None;
        // SAFETY: descriptors and output pointer are live through creation.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut resource) }.unwrap();
        resource.unwrap()
    }

    pub(super) fn buffer(&self, size: u64, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: size, Height: 1, DepthOrArraySize: 1,
            MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default()
        };
        self.resource(heap, &desc, state)
    }

    fn target(&self, (width, height): (u32, u32), state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: u64::from(width), Height: height,
            DepthOrArraySize: 1, MipLevels: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default()
        };
        self.resource(D3D12_HEAP_TYPE_DEFAULT, &desc, state)
    }

    /// `pixels` in the PC's memory, for the card to read.
    fn upload(&self, pixels: &[[u8; 4]]) -> ID3D12Resource {
        let upload = self.buffer(pixels.len() as u64 * 4, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: mapped for its own length, written inside it, unmapped.
        unsafe {
            let mut at = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut at)).unwrap();
            std::ptr::copy_nonoverlapping(pixels.as_ptr().cast::<u8>(), at.cast(), pixels.len() * 4);
            upload.Unmap(0, None);
        }
        upload
    }

    /// Runs the list, waits for it and opens it again.
    fn run(&self) {
        // SAFETY: one private queue and list; what the list uses is live until its fence.
        unsafe {
            self.list.Close().unwrap();
            self.queue.ExecuteCommandLists(&[Some(self.list.cast().unwrap())]);
            let value = self.ran.get() + 1;
            self.ran.set(value);
            self.queue.Signal(&self.fence, value).unwrap();
            let deadline = Instant::now() + Duration::from_secs(60);
            while self.fence.GetCompletedValue() < value {
                assert!(Instant::now() < deadline, "synthetic graphics fence timed out");
                std::thread::sleep(Duration::from_millis(1));
            }
            self.allocator.Reset().unwrap();
            self.list.Reset(&self.allocator, None).unwrap();
        }
    }

    fn view(&self, target: &ID3D12Resource) -> (ID3D12DescriptorHeap, D3D12_CPU_DESCRIPTOR_HANDLE) {
        // SAFETY: a heap of one view, kept by the caller while a list uses it.
        unsafe {
            let views: ID3D12DescriptorHeap = self.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default()
            }).unwrap();
            let rtv = views.GetCPUDescriptorHandleForHeapStart();
            self.device.CreateRenderTargetView(target, None, rtv);
            (views, rtv)
        }
    }

    /// The copy between a target and a buffer of its rows, 256 bytes a step.
    fn copy(&self, target: &ID3D12Resource, (width, height): (u32, u32), rows: &ID3D12Resource, to_target: bool) {
        assert_eq!(width * 4 % 256, 0);
        let texture = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(target.clone())), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 }
        };
        let placed = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(rows.clone())), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R8G8B8A8_UNORM, Width: width,
                    Height: height, Depth: 1, RowPitch: width * 4 }
            }}
        };
        let (from, to) = if to_target { (&placed, &texture) } else { (&texture, &placed) };
        // SAFETY: an open list; both are live until it has run.
        unsafe { self.list.CopyTextureRegion(to, 0, 0, 0, from, None) };
        // Texture copy locations borrow resources; release the explicit clones.
        drop(ManuallyDrop::into_inner(texture.pResource));
        drop(ManuallyDrop::into_inner(placed.pResource));
    }

    /// The pixels of a frame, `frame`, with `quads` laid over it.
    fn drawn_over(&self, frame: &[[u8; 4]], output: (u32, u32), quads: &[Quad<'_>]) -> Vec<[u8; 4]> {
        let target = self.target(output, D3D12_RESOURCE_STATE_COPY_DEST);
        let (_views, rtv) = self.view(&target);
        let under = self.upload(frame);
        self.copy(&target, output, &under, true);
        let _pass = super::blend::draw_offscreen(&self.device, &self.list, &target, rtv, output, quads);
        // SAFETY: an open list and the target in the state the pass left it in.
        unsafe {
            self.list.ResourceBarrier(&[crate::host::transition(
                &target, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE
            )]);
        }
        let read = self.buffer(frame.len() as u64 * 4, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        self.copy(&target, output, &read, false);
        self.run();
        // SAFETY: mapped for its own length after the list has run.
        unsafe {
            let mut at = std::ptr::null_mut();
            read.Map(0, None, Some(&mut at)).unwrap();
            let pixels = std::slice::from_raw_parts(at.cast::<[u8; 4]>(), frame.len()).to_vec();
            read.Unmap(0, None);
            pixels
        }
    }

    /// `upload` sent to the card as a panel's is, and there.
    fn sent(&self, upload: &ID3D12Resource, bytes: u64) -> OnCard {
        let (mut at, mut keep) = (OnCard::default(), Keep::default());
        at.send(&self.device, &self.list, upload, bytes, &mut None, &mut keep);
        self.run();
        drop(keep);
        at.settle();
        at
    }
}

fn noise(n: usize, seed: u32) -> Vec<[u8; 4]> {
    let mut seed = seed;
    let next = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        [(seed >> 8) as u8, (seed >> 16) as u8, (seed >> 24) as u8, (seed >> 13) as u8]
    };
    std::iter::repeat_with(next).take(n).collect()
}

/// The cards' rectangle and one colour, read from the PC's memory or the card's, are the picture that was read whole.
#[test]
fn the_menu_read_from_the_card_is_the_same_picture() {
    let output = (320, 180);
    let bench = Bench::software().expect("the software adapter");
    let frame = noise(320 * 180, 3);
    for ground in [[20, 24, 31, 96], [9, 9, 9, 255], [0; 4]] {
        let sheet = super::Sheet { at: (51, 37), size: (130, 90), pixels: noise(130 * 90, 11), ground };
        let whole = bench.upload(&sheet.whole(output.0, output.1));
        let before = bench.drawn_over(&frame, output, &[Quad::solid(&whole, (0, 0), output, 1.0)]);
        let upload = bench.upload(&sheet.pixels);
        let card = bench.sent(&upload, sheet.pixels.len() as u64 * 4);
        let card = card.there().expect("on the card once its list has run");
        for (from, picture) in [("the PC", &upload), ("the card", card.resource())] {
            let quad = Quad {
                picture, pitch: sheet.size.0 * 4, at: (0, 0), size: output, opacity: 1.0, part: (sheet.at, sheet.size), ground,
            };
            let now = bench.drawn_over(&frame, output, &[quad]);
            let other = before.iter().zip(&now).filter(|(a, b)| a != b).count();
            assert_eq!(other, 0, "read from {from}, over {ground:?}");
        }
        assert_ne!(before, frame, "something was drawn");
    }
}

/// The menu's cards at the crate's scale for `output`, as the overlay is given them: their place, size and pixels.
fn cards(output: (u32, u32)) -> ((u32, u32), (u32, u32), Vec<[u8; 4]>) {
    let view = MenuView {
        pages: vec!["Display".to_owned(), "Controls".to_owned()],
        lead: "Synthetic rendering check".to_owned(),
        ..Default::default()
    };
    let mut fonts = Type::new(Box::new(GdiSmooth));
    let (cards, _, layout) = settings::paint_scaled(&view, settings::scale_for(output.0, output.1), &mut fonts);
    let size = (cards.w as u32, cards.h as u32);
    assert_eq!(size, layout.size);
    let at = settings::origin(output.0, output.1, size);
    ((u32::try_from(at.0).unwrap(), u32::try_from(at.1).unwrap()), size, super::pill::straight(&cards.px))
}

#[test]
#[ignore = "requires an NVIDIA D3D12 adapter"]
fn modern_cards_blend_and_read_back_on_rtx() {
    let (bench, adapter) = Bench::card();
    let (width, height) = OUTPUT;
    let (at, size, pixels) = cards(OUTPUT);
    let upload = bench.upload(&pixels);
    let backdrop = [16u8, 32, 64, 255];
    let frame = vec![backdrop; (width * height) as usize];
    let drawn = bench.drawn_over(&frame, OUTPUT, &[Quad::solid(&upload, at, size, 1.0)]);
    assert_eq!(drawn[0], backdrop);
    let changed = drawn.iter().filter(|p| **p != backdrop).count();
    assert!(changed > 10_000, "the native alpha blend did not draw the cards");
    println!("HUD RTX readback {width}x{height} adapter={adapter} changed_pixels={changed}");
}

/// What the card takes to lay the open menu over one frame, as it was read and as it is:
/// `cargo test --release -p leonida-gpu --lib menu_over_a_frame -- --ignored --nocapture`.
#[test]
#[ignore = "requires an NVIDIA D3D12 adapter; a measure"]
fn what_the_card_takes_to_lay_the_menu_over_a_frame() {
    const DRAWS: u32 = 64;
    let (bench, adapter) = Bench::card();
    // SAFETY: a private queue.
    let hz = unsafe { bench.queue.GetTimestampFrequency() }.unwrap() as f64;
    for output in [(2560, 1440), (3840, 2160)] {
        let (at, size, pixels) = cards(output);
        let ground = [20, 24, 31, 96];
        let sheet = super::Sheet { at, size, pixels, ground };
        let whole = bench.upload(&sheet.whole(output.0, output.1));
        let upload = bench.upload(&sheet.pixels);
        let card = bench.sent(&upload, sheet.pixels.len() as u64 * 4);
        let card = card.there().expect("on the card");
        let target = bench.target(output, D3D12_RESOURCE_STATE_COPY_DEST);
        let (_views, rtv) = bench.view(&target);
        let part = |picture| Quad { picture, pitch: size.0 * 4, at: (0, 0), size: output, opacity: 1.0, part: (at, size), ground };
        let ways = [
            ("all of it from the PC's memory", Quad::solid(&whole, (0, 0), output, 1.0)),
            ("the cards from the PC's memory", part(&upload)),
            ("the cards from the card's memory", part(card.resource())),
        ];
        for (way, quad) in ways {
            // SAFETY: query heap and buffer of the test's own, kept until the list has run.
            let ms = unsafe {
                let mut heap: Option<ID3D12QueryHeap> = None;
                let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: DRAWS + 1, NodeMask: 0 };
                bench.device.CreateQueryHeap(&desc, &mut heap).unwrap();
                let heap = heap.unwrap();
                let read = bench.buffer(u64::from(DRAWS + 1) * 8, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
                bench.list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                let mut passes = Vec::new();
                for i in 0..DRAWS {
                    passes.push(super::blend::draw_offscreen(&bench.device, &bench.list, &target, rtv, output, std::slice::from_ref(&quad)));
                    bench.list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, i + 1);
                }
                bench.list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, DRAWS + 1, &read, 0);
                bench.run();
                let mut p = std::ptr::null_mut();
                read.Map(0, None, Some(&mut p)).unwrap();
                let ticks = std::slice::from_raw_parts(p.cast::<u64>(), DRAWS as usize + 1).to_vec();
                read.Unmap(0, None);
                let mut each: Vec<f64> = ticks.windows(2).map(|t| (t[1] - t[0]) as f64 * 1e3 / hz).collect();
                each.sort_by(f64::total_cmp);
                each[each.len() / 2]
            };
            println!("{}x{}, cards {}x{}: {way}: {ms:.3} ms a picture ({adapter})", output.0, output.1, size.0, size.1);
        }
    }
}
