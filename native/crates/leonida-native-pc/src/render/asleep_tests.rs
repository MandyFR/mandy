use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32_TYPELESS};
use windows::Win32::Graphics::Dxgi::*;

use super::*;
use crate::render::files::Files;
use crate::render::resources::tests::plain;
use crate::render::space::Space;
use crate::render::testgpu::{Gpu, committed};
use crate::render::textures::{DEPTH, TARGET, Textures};
use crate::render::views::{Mapped, Views, WORDS as TABLES};

const SIZE: [u32; 2] = [3840, 2160];
const PITCH: u32 = SIZE[0] * 4;

fn words(width: u32, height: u32) -> [u32; 14] {
    [3, 0, 0, 0, width, 0, height, 1 | 1 << 16, 87, 1, 0, 0, TARGET, 0]
}

/// Bytes this process has of the card's own memory, as Windows says, and how many it may have.
fn on_the_card(gpu: &Gpu) -> [u64; 2] {
    let mut said = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: plain creations and questions, with room for the answer.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("a factory");
        let adapter: IDXGIAdapter3 = factory.EnumAdapterByLuid(gpu.device.GetAdapterLuid()).expect("the card");
        adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut said).expect("an answer");
    }
    [said.CurrentUsage, said.Budget]
}

fn pattern(seed: u32) -> Vec<u8> {
    (0..SIZE[0] * SIZE[1]).flat_map(|n| (n.wrapping_mul(0x9e37_79b9) ^ seed).to_le_bytes()).collect()
}

fn write(gpu: &Gpu, t: &Tex, bytes: &[u8]) {
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&from, 0, bytes);
    gpu.copy_rows(&t.resource, &from, DXGI_FORMAT_B8G8R8A8_UNORM, SIZE, PITCH, true);
}

fn read(gpu: &Gpu, t: &Tex) -> Vec<u8> {
    let len = u64::from(PITCH * SIZE[1]);
    let to = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&t.resource, &to, DXGI_FORMAT_B8G8R8A8_UNORM, SIZE, PITCH, false);
    gpu.read_buffer(&to, 0, len)
}

/// What [`Beds::frame`] does, without a recorder.
fn goes_to_sleep(gpu: &Gpu, textures: &Textures, object: usize, t: &Arc<Tex>) -> Arc<Tex> {
    let beside = Arc::new(textures.stand_beside(t).expect("one beside the card"));
    // SAFETY: two live textures of one shape, both at home.
    gpu.run(|l| unsafe { l.CopyResource(&beside.resource, &t.resource) });
    textures.sleeps(object, t, t.used.last(), beside.clone());
    beside
}

/// An old picture leaves the card with all that is in it: whoever reads it finds the same, and whoever writes it has the very same one back.
#[test]
fn an_old_picture_sleeps_beside_the_card_and_comes_back_whole() {
    // (Alone, for it asks how much of the card this process has.)
    let Some(gpu) = Gpu::alone() else { return };
    let books = crate::render::ours::tests::own_books();
    let textures = Arc::new(Textures::new(&gpu.device).expect("textures"));
    let space = Arc::new(Space::new(&gpu.device).expect("space"));
    let tables = Arc::new(Mapped::new(&gpu.device, TABLES + 65536).expect("tables"));
    let v = Views::new(&gpu.device, space, textures.clone(), tables, Files::new(&gpu.device).expect("the books")).expect("views");
    let of = Arc::downgrade(&v);
    textures.on_birth(Box::new(move |object| of.upgrade().expect("the views").born(object)));
    let of = Arc::downgrade(&v);
    let stood = Arc::new(Mutex::new(0));
    let seen = stood.clone();
    textures.on_rest(Box::new(move |object, beside| {
        *seen.lock().unwrap() += 1;
        of.upgrade().expect("the views").rests(object, beside);
    }));
    let (now, shape) = (10 * stale::OLD, words(SIZE[0], SIZE[1]));
    let object = plain(shape, 0x5000_0000);
    let t = textures.of(object, &shape).expect("a texture");
    let texels = pattern(7);
    write(&gpu, &t, &texels);
    v.own(300, object, &shape, Some(&[87, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0]), false);
    let name = |id: u32| Some(format!("tex{id}"));
    assert_eq!(v.shown(300), name(t.id));

    // Only while the world is drawn, and only one that is old.
    t.used.was(now - stale::OLD);
    assert!(textures.over_with(now).is_none(), "nothing is drawn");
    let frame = words(1920, 1080);
    (0..8).for_each(|n| textures.of(0x100 + n, &frame).expect("a texture").used.was(now));
    t.used.was(now - stale::OLD + 1);
    assert!(textures.over_with(now).is_none(), "it is young");
    t.used.was(now - stale::OLD);
    let (found, its, last) = textures.over_with(now).expect("there is one");
    assert!(found == object && Arc::ptr_eq(&its, &t) && last == now - stale::OLD);
    drop(its);

    let [before, _] = on_the_card(&gpu);
    let there = textures.bytes_there();
    let beside = goes_to_sleep(&gpu, &textures, object, &t);
    assert!(textures.get(object).is_none() && textures.bytes_there() == there - t.bytes && *stood.lock().unwrap() == 1);
    assert_eq!(v.shown(300), name(beside.id));
    assert!(read(&gpu, &beside) == texels, "whoever reads it finds the same");
    assert_eq!(books.of(crate::render::ours::Kind::Asleep), [1, t.bytes, 0], "the log's line of what lies beside the card has it");
    (0..8).for_each(|_| textures.frame());
    assert_eq!(crate::render::limit::asleep(), t.bytes, "nobody else has less room for it");
    let drawn = || books.of(crate::render::ours::Kind::Drawn)[1];
    assert_eq!(drawn(), textures.bytes_there(), "the line of what is on the card is without it");
    let [after, _] = on_the_card(&gpu);
    assert!(before - after >= t.bytes / 2, "{} MiB before and {} after: it is still on the card", before >> 20, after >> 20);
    assert!(textures.line().contains("; 1 old pictures with ") && textures.line().contains(" left a full card, 0 came back"), "{}", textures.line());

    // Somebody writes it: it is the same one, with what was in it.
    let back = textures.of(object, &shape).expect("it is back");
    assert!(Arc::ptr_eq(&back, &t) && textures.bytes_there() == there);
    assert_eq!(drawn(), there, "and has it again");
    assert_eq!(v.shown(300), name(t.id));
    assert!(read(&gpu, &back) == texels, "nothing of it is lost");
    assert!(textures.line().contains(" left a full card, 1 came back"));
    textures.frame();
    assert_eq!(crate::render::limit::asleep(), 0);

    // Somebody had it in hand and wrote it while it went: it is the object's again.
    goes_to_sleep(&gpu, &textures, object, &t);
    let other = pattern(9);
    write(&gpu, &t, &other);
    t.used.was(now);
    (0..8).for_each(|_| textures.frame());
    assert!(Arc::ptr_eq(&textures.get(object).expect("it is back"), &t));
    assert_eq!(v.shown(300), name(t.id));
    assert!(read(&gpu, &t) == other);

    // Written since it was picked: it stays. And one of another shape at the same object is a new one.
    let beside = Arc::new(textures.stand_beside(&t).expect("one"));
    textures.sleeps(object, &t, now - 1, beside);
    assert!(textures.get(object).is_some());
    goes_to_sleep(&gpu, &textures, object, &t);
    (0..8).for_each(|_| textures.frame());
    assert!(textures.of(object, &frame).expect("a new one").id != t.id);

    // The engine gives up one that sleeps, before and after the card is rid of it.
    for frames in [0, 8] {
        let object = 0x900 + frames;
        let t = textures.of(object, &shape).expect("a texture");
        let there = textures.bytes_there();
        goes_to_sleep(&gpu, &textures, object, &t);
        (0..frames).for_each(|_| textures.frame());
        textures.let_go(object, 0);
        (0..8).for_each(|_| textures.frame());
        assert_eq!((textures.bytes_there(), Arc::strong_count(&t)), (there - t.bytes, 1), "after {frames} frames");
        assert!(textures.of(object, &shape).expect("a new one").id != t.id);
        textures.let_go(object, 0);
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Depth goes and comes back like any other picture, with a stencil beside it and without: the interface's own, 63 MiB of it, is hardly ever written.
#[test]
fn old_depth_sleeps_too() {
    let Some(gpu) = Gpu::get() else { return };
    let textures = Textures::new(&gpu.device).expect("textures");
    let texels: Vec<u8> = (0..SIZE[0] * SIZE[1]).flat_map(|n| ((n % 9973) as f32 / 9973.0).to_le_bytes()).collect();
    let len = texels.len() as u64;
    for (n, format) in [19, 39].into_iter().enumerate() {
        let mut shape = words(SIZE[0], SIZE[1]);
        (shape[8], shape[12]) = (format, DEPTH);
        let object = 0x700 + n;
        let t = textures.of(object, &shape).expect("a texture");
        assert!(t.depth() && t.planes == if format == 19 { 2 } else { 1 });
        let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&from, 0, &texels);
        gpu.copy_rows(&t.resource, &from, DXGI_FORMAT_R32_TYPELESS, SIZE, PITCH, true);
        let of = |t: &Tex| {
            let to = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_FLAG_NONE);
            gpu.copy_rows(&t.resource, &to, DXGI_FORMAT_R32_TYPELESS, SIZE, PITCH, false);
            gpu.read_buffer(&to, 0, len)
        };
        let now = 10 * stale::OLD;
        let frame = words(1920, 1080);
        (0..8).for_each(|n| textures.of(0x100 + n, &frame).expect("a texture").used.was(now));
        t.used.was(now - stale::OLD);
        assert_eq!(textures.over_with(now).expect("there is one").0, object);
        let beside = goes_to_sleep(&gpu, &textures, object, &t);
        (0..8).for_each(|_| textures.frame());
        assert!(textures.get(object).is_none() && of(&beside) == texels, "whoever reads it finds the same");
        // Whoever reads it sees it as depth: in the formats of one, each half by its own.
        for (asked, plane) in [(41, 0), (62, 1)].into_iter().take(t.planes as usize) {
            let view = |t: &Tex| t.view(Some(&[asked, 4, 0x1688, 0, 0, 1, plane, 0, 0, 0]), false).map(|(w, part)| (w, part.plane));
            assert!(view(&t).is_some() && view(&beside) == view(&t), "{asked}");
        }
        let back = textures.of(object, &shape).expect("it is back");
        assert!(Arc::ptr_eq(&back, &t) && of(&back) == texels, "nothing of it is lost");
        textures.let_go(object, 0);
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// For people: what a pass over all the rest takes on a card that has 800 MiB too much, 160 of them old pictures, before and after those sleep.
#[test]
#[ignore = "a measurement"]
fn what_a_full_card_gains() {
    const PIECE: u64 = 32 << 20;
    let Some(gpu) = Gpu::get() else { return };
    let textures = Textures::new(&gpu.device).expect("textures");
    let shape = words(SIZE[0], SIZE[1]);
    let old: Vec<_> = (0..5).map(|n| textures.of(0x100 + n, &shape).expect("a texture")).collect();
    old.iter().for_each(|t| write(&gpu, t, &pattern(t.id)));
    let to = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, PIECE, D3D12_RESOURCE_FLAG_NONE);
    let [used, room] = on_the_card(&gpu);
    let rest: Vec<_> = (0..(room + (800 << 20)).saturating_sub(used) / PIECE).map(|_| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, PIECE, D3D12_RESOURCE_FLAG_NONE)).collect();
    let pass = |what: &str| {
        let began = std::time::Instant::now();
        let mut took = Vec::new();
        while began.elapsed().as_secs() < 12 {
            let one = std::time::Instant::now();
            // SAFETY: live buffers of this size.
            gpu.run(|l| rest.iter().for_each(|f| unsafe { l.CopyBufferRegion(&to, 0, f, 0, PIECE) }));
            took.push(one.elapsed().as_secs_f64() * 1e3);
        }
        let mut late = took.split_off(took.len() / 2);
        late.sort_by(f64::total_cmp);
        let [used, room] = on_the_card(&gpu);
        println!("measured: {what}: median {:.1} ms, longest {:.1}; {} of {} MiB on the card", late[late.len() / 2], late[late.len() - 1], used >> 20, room >> 20);
    };
    pass("as they are");
    for (n, t) in old.iter().enumerate() {
        goes_to_sleep(&gpu, &textures, 0x100 + n, t);
    }
    (0..8).for_each(|_| textures.frame());
    pass("asleep");
    let began = std::time::Instant::now();
    assert!(textures.of(0x100, &shape).is_some_and(|t| t.id == old[0].id));
    println!("measured: one came back in {:.1} ms", began.elapsed().as_secs_f64() * 1e3);
    assert_eq!(textures.counts.awake.load(Relaxed), 1);
}
