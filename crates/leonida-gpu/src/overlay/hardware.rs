//! Native offscreen proof for the settings picture; no window or title.
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use leonida_menu::{gdi::GdiSmooth, settings::{self, MenuView}, style::Type};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIFactory4};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::Interface;

const OUTPUT: (u32, u32) = (1920, 1080);

fn adapter() -> (ID3D12Device, String) {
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
                return (device.unwrap(), name.trim_matches('\0').to_owned());
            }
        }
    }
    panic!("an NVIDIA D3D12 adapter is required for this offscreen readback")
}

fn resource(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> ID3D12Resource {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap, CreationNodeMask: 1, VisibleNodeMask: 1, ..Default::default()
    };
    let mut resource = None;
    // SAFETY: descriptors and output pointer are live through creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut resource) }.unwrap();
    resource.unwrap()
}

fn buffer(device: &ID3D12Device, size: u64, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: size, Height: 1, DepthOrArraySize: 1,
        MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default()
    };
    resource(device, heap, &desc, state)
}

#[test]
#[ignore = "requires an NVIDIA D3D12 adapter"]
fn modern_cards_blend_and_read_back_on_rtx() {
    let (device, adapter) = adapter();
    let (width, height) = OUTPUT;
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let view = MenuView {
        pages: vec!["Display".to_owned(), "Controls".to_owned()],
        lead: "Synthetic rendering check".to_owned(),
        ..Default::default()
    };
    let mut fonts = Type::new(Box::new(GdiSmooth));
    let (cards, _, layout) = settings::paint_scaled(&view, settings::scale_for(width, height), &mut fonts);
    let size = (cards.w as u32, cards.h as u32);
    let at = settings::origin(width, height, size);
    let at = (u32::try_from(at.0).unwrap(), u32::try_from(at.1).unwrap());
    assert_eq!(size, layout.size);
    let pitch = width * 4;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: u64::from(width), Height: height,
        DepthOrArraySize: 1, MipLevels: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default()
    };
    let target = resource(&device, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_RENDER_TARGET);
    let upload = buffer(&device, cards.px.len() as u64, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
    let read = buffer(&device, u64::from(pitch * height), D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
    let mut changed = 0;
    // SAFETY: one private queue and list. Resources and descriptors remain live until the fence completes.
    unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default()
        }).unwrap();
        let rtv = views.GetCPUDescriptorHandleForHeapStart();
        device.CreateRenderTargetView(&target, None, rtv);
        let backdrop = [16u8, 32, 64, 255];
        list.ClearRenderTargetView(rtv, &backdrop.map(|v| f32::from(v) / 255.0), None);
        list.ResourceBarrier(&[crate::host::transition(
            &target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST
        )]);
        let mut mapped = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut mapped)).unwrap();
        let rgba = std::slice::from_raw_parts_mut(mapped.cast::<u8>(), cards.px.len());
        rgba.copy_from_slice(&cards.px);
        for p in rgba.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            if a > 0 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        upload.Unmap(0, None);
        let _keep_pipeline = super::blend::draw_offscreen(&device, &list, &target, &upload, rtv, OUTPUT, at, size);
        list.ResourceBarrier(&[crate::host::transition(
            &target, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE
        )]);
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(target.clone())), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 }
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(read.clone())), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: width,
                    Height: height, Depth: 1, RowPitch: pitch }
            }}
        };
        list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        // Texture copy locations borrow resources; release the fixture's explicit clones.
        drop(ManuallyDrop::into_inner(from.pResource));
        drop(ManuallyDrop::into_inner(to.pResource));
        list.Close().unwrap();
        queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
        queue.Signal(&fence, 1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while fence.GetCompletedValue() < 1 {
            assert!(Instant::now() < deadline, "synthetic graphics fence timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut p = std::ptr::null_mut();
        read.Map(0, None, Some(&mut p)).unwrap();
        let pixels = std::slice::from_raw_parts(p.cast::<u8>(), (pitch * height) as usize);
        assert_eq!(&pixels[..4], &backdrop);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let i = (((at.1 + y) * width + at.0 + x) * 4) as usize;
                if pixels[i..i+4] != backdrop {
                    changed += 1;
                }
            }
        }
        read.Unmap(0, None);
    }
    assert!(changed > 10_000, "the native alpha blend did not draw the cards");
    println!("HUD RTX readback {width}x{height} adapter={adapter} changed_pixels={changed}");
}
