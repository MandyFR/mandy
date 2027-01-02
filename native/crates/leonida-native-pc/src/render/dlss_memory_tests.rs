use super::super::testgpu::Gpu;
use super::*;

/// What the library asks for it gets: a texture on the card and a buffer beside it, each with its bytes in the books until it is given back.
#[test]
fn the_library_gets_what_it_asks_for_and_it_is_counted_until_it_goes() {
    let Some(gpu) = Gpu::get() else { return };
    begins(&gpu.device);
    static BOOKS: ours::Books = ours::Books::new();
    ours::TEST_BOOKS.set(Some(&BOOKS));
    let heap = |kind| D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let texture = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 1280,
        Height: 720,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let rows = super::super::space::buffer_desc(300_000, D3D12_RESOURCE_FLAG_NONE);
    let ask = |desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES, kind| {
        let mut out = std::ptr::dangling_mut::<c_void>();
        allocate(desc, state.0, &heap(kind), &mut out);
        out
    };
    let picture = ask(&texture, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_HEAP_TYPE_DEFAULT);
    let upload = ask(&rows, D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_HEAP_TYPE_UPLOAD);
    assert!(!picture.is_null() && !upload.is_null());
    let [pictures, bytes, _] = BOOKS.of(Kind::Upscaler);
    assert!(pictures == 1 && (8 * 1280 * 720..2 * 8 * 1280 * 720).contains(&bytes), "{pictures} with {bytes}");
    assert_eq!(BOOKS.of(Kind::Written)[0], 1);
    {
        // SAFETY: a live object.
        let it = unsafe { ID3D12Resource::from_raw_borrowed(&picture) }.expect("a texture");
        // SAFETY: a plain question.
        let is = unsafe { it.GetDesc() };
        assert_eq!((is.Width, is.Height, is.Format, is.Flags), (1280, 720, texture.Format, texture.Flags));
    }
    release(picture);
    release(upload);
    release(std::ptr::null_mut());
    assert_eq!([BOOKS.of(Kind::Upscaler), BOOKS.of(Kind::Written)], [[0; 3]; 2], "given back");
    // What cannot be made is nothing, and no end of the program.
    assert!(ask(&D3D12_RESOURCE_DESC { Width: 0, ..texture }, D3D12_RESOURCE_STATE_COMMON, D3D12_HEAP_TYPE_DEFAULT).is_null());
    ours::TEST_BOOKS.set(None);
}

/// What DLSS takes of the card, by model and size, with the real library: `LEONIDA_NATIVE_TEST_DLSS=1`, and `LEONIDA_NATIVE_DLSS_PATH` names the folder with its files.
/// (It begins once in a program: by name, alone.)
#[test]
fn what_the_real_library_asks_for() {
    use super::super::{dlss, nvidia_files};
    if std::env::var("LEONIDA_NATIVE_TEST_DLSS").as_deref() != Ok("1") {
        return;
    }
    let Some(gpu) = Gpu::get() else { return };
    println!("{:?}", dlss::prepare(&gpu.device, &nvidia_files::folders()));
    static BOOKS: ours::Books = ours::Books::new();
    ours::TEST_BOOKS.set(Some(&BOOKS));
    let asks = super::super::files_card::Card::new(&gpu.device).expect("a card");
    let used = || asks.budget().map_or(0, |(_, used)| used >> 20);
    for (render, output) in [([1704, 960], [2560, 1440]), ([2560, 1440], [3840, 2160])] {
        for (model, letter) in [(11, "K"), (12, "L"), (13, "M")] {
            // (The library keeps a thing or two for the next feature: as many after the second as after the first, or each one would leave more.)
            let left = [0, 1].map(|_| {
                let before = used();
                let feature = dlss::tried(&gpu, model, render, output);
                let [n, bytes, _] = BOOKS.of(Kind::Upscaler);
                println!("{render:?} to {output:?}, model {letter}: {n} things with {} MiB through us; on the card {} MiB more", bytes >> 20, used().saturating_sub(before));
                feature();
                let [n, bytes, _] = BOOKS.of(Kind::Upscaler);
                println!("    {n} with {} KiB stay when it goes", bytes >> 10);
                n
            });
            assert_eq!(left[0], left[1], "what a feature had goes with it");
        }
    }
    ours::TEST_BOOKS.set(None);
}
