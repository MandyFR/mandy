use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;

use super::*;
use crate::render::files::Files;
use crate::render::resources::tests::plain;
use crate::render::space::Space;
use crate::render::testgpu::{Gpu, committed};
use crate::render::textures::{DEPTH, Shape, TARGET, Textures, UNORDERED};
use crate::render::views::{Mapped, Views, WORDS as TABLES};

fn words(width: u32, height: u32, slices: u32, mips: u32, format: u32, flags: u32) -> [u32; 14] {
    [3, 0, 0, 0, width, 0, height, slices | mips << 16, format, 1, 0, 0, flags, 0]
}

/// Puts ones into the first texels of a part: `rows` bytes a row.
fn write(gpu: &Gpu, t: &Tex, part: u32, format: u32, size: [u32; 2]) {
    let pitch = 1024;
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(pitch * size[1]), D3D12_RESOURCE_FLAG_NONE);
    // (The last texel alone: the end of the last row.)
    let mut bytes = vec![0u8; (pitch * size[1]) as usize];
    let texel = super::super::decode::unit(format) as usize;
    let end = (pitch * (size[1] - 1)) as usize + size[0] as usize * texel;
    bytes[end - texel..end].fill(1);
    gpu.write_buffer(&from, 0, &bytes);
    let lent = |r: &ID3D12Resource| std::mem::ManuallyDrop::new(Some(r.clone()));
    let to = D3D12_TEXTURE_COPY_LOCATION {
        pResource: lent(&t.resource),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: part },
    };
    let from = D3D12_TEXTURE_COPY_LOCATION {
        pResource: lent(&from),
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(format as i32),
                    Width: size[0],
                    Height: size[1],
                    Depth: 1,
                    RowPitch: pitch,
                },
            },
        },
    };
    // SAFETY: a whole part of a texture at home, rows inside the buffer.
    gpu.run(|l| unsafe { l.CopyTextureRegion(&to, 0, 0, 0, &from, None) });
}

/// One texel in the last level of the last slice, or in the stencil alone, is something; and what stands for a texture reads as noughts all over, in every format
/// the engine has textures in but depth with a stencil, of which there is no such texture.
#[test]
fn every_texel_counts_and_what_stands_in_is_empty() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).expect("textures");
    // (The texture; the part something is written into, the format of its rows, its size.)
    let cases = [
        (words(130, 70, 1, 1, 28, TARGET | UNORDERED), (0, 28, [130, 70])),
        (words(256, 256, 1, 9, 29, TARGET | UNORDERED), (8, 28, [1, 1])),
        (words(256, 128, 3, 2, 10, TARGET), (5, 10, [128, 64])),
        (words(200, 100, 1, 1, 26, TARGET | UNORDERED), (0, 26, [200, 100])),
        (words(200, 100, 1, 1, 42, UNORDERED), (0, 42, [200, 100])),
        (words(60, 40, 1, 1, 3, UNORDERED), (0, 3, [60, 40])),
        (words(200, 100, 1, 1, 34, TARGET | UNORDERED), (0, 34, [200, 100])),
        (words(200, 100, 1, 1, 49, TARGET | UNORDERED), (0, 49, [200, 100])),
        (words(200, 100, 1, 1, 61, TARGET | UNORDERED), (0, 61, [200, 100])),
        (words(200, 100, 1, 1, 62, TARGET | UNORDERED), (0, 62, [200, 100])),
        (words(200, 100, 1, 1, 87, UNORDERED), (0, 87, [200, 100])),
        (words(128, 128, 6, 1, 53, DEPTH | UNORDERED), (5, 53, [128, 128])),
        (words(200, 100, 1, 1, 39, DEPTH), (0, 39, [200, 100])),
        (words(200, 100, 1, 1, 19, DEPTH | UNORDERED), (0, 39, [200, 100])),
        (words(200, 100, 2, 1, 19, DEPTH | UNORDERED), (3, 60, [200, 100])),
    ];
    for (n, (shape, (part, format, size))) in cases.iter().enumerate() {
        let t = all.of(0x100 + n, shape).unwrap_or_else(|| panic!("case {n}: not made"));
        assert!(is_empty(&gpu, &t), "case {n}: a new one");
        write(&gpu, &t, *part, *format, *size);
        assert!(!is_empty(&gpu, &t), "case {n}: something is in part {part}");
        if t.planes == 2 {
            assert!(all.stand_in(&t).is_err(), "case {n}: there is one after all, and it could rest");
            gpu.complaints();
            continue;
        }
        let stands = all.stand_in(&t).unwrap_or_else(|why| panic!("case {n}: {why}"));
        assert!(stands.id != t.id && stands.bytes == 0 && stands.fits(&Shape::of(shape)));
        assert!(is_empty(&gpu, &stands), "case {n}: what stands in for it");
        // SAFETY: plain questions about live textures.
        let [is, was] = [&stands, &t].map(|t| unsafe { t.resource.GetDesc() }).map(|d| (d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format));
        assert_eq!(is, was, "case {n}");
        let said = gpu.complaints();
        assert!(said.is_empty(), "case {n}: {}", said.join(" | "));
    }
}

/// A texture with nothing in it goes once nobody has written it for long while the world is drawn; its views read the same, and whoever writes it has a new one.
#[test]
fn a_texture_with_nothing_in_it_rests_until_somebody_writes_it() {
    let Some(gpu) = Gpu::get() else { return };
    let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
    let space = Arc::new(Space::new(&gpu.device).expect("space"));
    let tables = Arc::new(Mapped::new(&gpu.device, TABLES + 65536).expect("tables"));
    let v = Views::new(&gpu.device, space, textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
    let of = Arc::downgrade(&v);
    textures.on_birth(Box::new(move |object| of.upgrade().expect("the views").born(object)));
    let of = Arc::downgrade(&v);
    let stood = Arc::new(Mutex::new(Vec::new()));
    let seen = stood.clone();
    textures.on_rest(Box::new(move |object, stand_in| {
        seen.lock().unwrap().push(stand_in.id);
        of.upgrade().expect("the views").rests(object, stand_in);
    }));
    let (now, shape) = (10 * stale::OLD, words(1024, 1024, 1, 1, 28, TARGET | UNORDERED));
    let object = plain(shape, 0x5000_0000);
    let t = textures.of(object, &shape).expect("a texture");
    t.used.was(now - stale::OLD_PICTURE);
    let read = [28, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0];
    v.own(300, object, &shape, Some(&read), false);
    v.own(301, object, &shape, Some(&[28, 4, 0, 0, 0, 0, 0, 0, 0, 0]), true);
    let name = |id: u32| Some(format!("tex{id}"));
    // While no frame is drawn nobody is looked for: what is behind a menu is still read.
    assert!(textures.forgotten(now).is_none());
    let frame = words(1280, 720, 1, 1, 28, TARGET);
    for n in 0..8 {
        textures.of(0x100 + n, &frame).expect("a texture").used.was(now);
    }
    // One that is young, a small one, and one of a kind the engine does not draw into are left alone.
    let (young, small) = (textures.of(0x200, &shape).unwrap(), textures.of(0x201, &words(64, 64, 1, 1, 28, TARGET)).unwrap());
    let copied = textures.of(0x202, &words(2048, 2048, 1, 1, 28, 0)).unwrap();
    young.used.was(now - stale::OLD_PICTURE + 1);
    [&small, &copied].iter().for_each(|t| t.used.was(0));
    let (found, its, last) = textures.forgotten(now).expect("there is one");
    assert!(found == object && Arc::ptr_eq(&its, &t) && last == now - stale::OLD_PICTURE);
    assert!(textures.forgotten(now).is_none(), "it was looked through already");
    // Written since it was picked: it stays.
    t.used.was(now);
    textures.rests(object, &t, last);
    assert_eq!((textures.get(object).map(|t| t.id), textures.counts.rests.load(Relaxed)), (Some(t.id), 0));
    t.used.was(last);
    let there = textures.bytes_there();
    textures.rests(object, &t, last);
    assert!(textures.get(object).is_none() && textures.bytes_there() == there - t.bytes);
    let stands = stood.lock().unwrap()[0];
    assert_eq!([300, 301].map(|slot| v.shown(slot)), [name(stands), None]);
    // A view that comes now reads the same.
    v.own(302, object, &shape, Some(&read), false);
    assert_eq!(v.shown(302), name(stands));
    assert!(textures.line().contains("; 1 with nothing in them gave 4 MiB back (0 were written just then)"), "{}", textures.line());
    // Somebody writes it: there is a new one, and all of them show it.
    let next = textures.of(object, &shape).expect("a new one");
    assert!(next.id != t.id);
    assert_eq!([300, 301, 302].map(|slot| v.shown(slot)), [(); 3].map(|()| name(next.id)));
    // Somebody had the old one in hand and wrote it while it went: it is the object's again, with what is in it.
    next.used.was(5);
    textures.rests(object, &next, 5);
    assert!(textures.get(object).is_none());
    next.used.was(6);
    (0..8).for_each(|_| textures.frame());
    assert!(Arc::ptr_eq(&next, &textures.get(object).expect("it is back")));
    assert_eq!(([300, 302].map(|slot| v.shown(slot)), textures.counts.woken.load(Relaxed)), ([name(next.id), name(next.id)], 1));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Bytes this process has of the card's own memory, as Windows says.
fn on_the_card(gpu: &Gpu) -> u64 {
    use windows::Win32::Graphics::Dxgi::*;
    let mut said = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: plain creations and questions, with room for the answer.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("a factory");
        let adapter: IDXGIAdapter3 = factory.EnumAdapterByLuid(gpu.device.GetAdapterLuid()).expect("the card");
        adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut said).expect("an answer");
    }
    said.CurrentUsage
}

/// For people: what a street's depth textures take with and without twins, and what the textures with nothing in them do; and how long it all takes.
#[test]
#[ignore = "a measurement"]
fn what_a_streets_textures_take() {
    let Some(gpu) = Gpu::get() else { return };
    let mib = |bytes: u64| bytes as f64 / (1 << 20) as f64;
    let ms = |began: std::time::Instant| began.elapsed().as_secs_f64() * 1e3;
    let depths = [
        ([1024, 1024, 1], 53, 36), ([2048, 2048, 1], 53, 6), ([512, 512, 3], 53, 32), ([3840, 2160, 1], 19, 1), ([512, 512, 1], 53, 55),
        ([256, 256, 6], 53, 29), ([2048, 2048, 1], 19, 1), ([1024, 1024, 3], 53, 3), ([1024, 4096, 1], 53, 2), ([1704, 960, 1], 19, 3),
        ([2560, 1440, 1], 39, 1), ([256, 256, 3], 53, 27), ([1024, 1024, 1], 19, 2), ([1728, 960, 1], 19, 1),
    ];
    let all = Textures::new(&gpu.device).expect("textures");
    let before = on_the_card(&gpu);
    let mut there = Vec::new();
    let began = std::time::Instant::now();
    for ([w, h, slices], format, count) in depths {
        for _ in 0..count {
            let object = 0x100 + there.len();
            there.push((object, all.of(object, &words(w, h, slices, 1, format, DEPTH | UNORDERED)).expect("a texture")));
        }
    }
    let (made, own) = (ms(began), on_the_card(&gpu) - before);
    let began = std::time::Instant::now();
    there.iter().for_each(|(object, t)| all.to_be_written(*object, t));
    let (twins, both) = (ms(began), on_the_card(&gpu) - before);
    println!("{} depth textures: {:.0} MiB made in {made:.1} ms; with twins {:.0} MiB, those made in {twins:.1} ms, {:.3} ms each", there.len(), mib(own), mib(both), twins / there.len() as f64);
    println!("{}", all.line());
    drop((there, all));

    // Those a sample found nothing but noughts in, of at least 1 MiB.
    let sheets = [
        ([2048, 2048, 12], 28, TARGET | UNORDERED, 4), ([1728, 960, 1], 28, TARGET | UNORDERED, 6), ([1728, 960, 1], 26, TARGET, 3),
        ([1728, 960, 1], 42, TARGET, 1), ([1704, 960, 1], 10, UNORDERED, 2), ([1704, 960, 1], 26, TARGET | UNORDERED, 2), ([1704, 960, 1], 49, UNORDERED, 1),
        ([2048, 2048, 1], 49, TARGET | UNORDERED, 2), ([1024, 1024, 1], 28, TARGET | UNORDERED, 1), ([1280, 720, 1], 26, TARGET | UNORDERED, 1),
    ];
    let all = Textures::new(&gpu.device).expect("textures");
    let before = on_the_card(&gpu);
    let mut there = Vec::new();
    for ([w, h, mips], format, flags, count) in sheets {
        for _ in 0..count {
            let shape = words(w, h, 1, mips, format, flags);
            let object = plain(shape, 0x5000_0000);
            there.push((object, all.of(object, &shape).expect("a texture")));
        }
    }
    let took = on_the_card(&gpu) - before;
    let program = Program::new(&gpu.device).expect("the program");
    let empty = (0..9).map(|_| { let began = std::time::Instant::now(); gpu.run(|_| {}); ms(began) }).fold(f64::MAX, f64::min);
    let (mut looks, mut longest, mut goes) = (0f64, 0f64, 0f64);
    for (object, t) in &there {
        let (on_card, back, heap, runs) = Program::look(&gpu.device, t).expect("views");
        let took = (0..5).map(|_| { let began = std::time::Instant::now(); gpu.run(|l| program.record(l, &on_card, &back, &heap, &runs)); ms(began) }).fold(f64::MAX, f64::min) - empty;
        (looks, longest) = (looks + took, longest.max(took));
        assert!(nothing_there(&back).expect("an answer"));
        let began = std::time::Instant::now();
        all.rests(*object, t, t.used.last());
        goes = goes.max(ms(began));
    }
    // (What stands in for them is kept by the views in the game; here it is gone at once.)
    let stand_ins: Vec<Tex> = there.iter().map(|(_, t)| all.stand_in(t).expect("one")).collect();
    let count = there.len();
    drop(there);
    (0..8).for_each(|_| all.frame());
    let left = on_the_card(&gpu).saturating_sub(before);
    println!("{count} textures with nothing in them: {:.0} MiB, {:.0} left with {} that stand in; the card looks {looks:.2} ms for all, {longest:.2} for one; letting one go {goes:.2} ms at the most", mib(took), mib(left), stand_ins.len());
    println!("{}", all.line());
}
