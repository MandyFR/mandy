//! On the card: a series of DLSS modes changed in play, each through the steps
//! of the title's frame reset in its own order, with the layer's own surfaces.
//! It needs a card with a small budget, nothing else on it, and its own process:
//!
//! `cargo test -p leonida-gpu --lib -- --ignored --nocapture roomfirst::series`
//!
//! `SERIES_SCENE_MB`: what else is on the card (else all that leaves room for the
//! largest size). `SERIES_HOLD=1`: something goes on holding the surfaces before
//! for some frames, which are then evicted, not destroyed. `SERIES_FROM=<name>`:
//! the start is in that mode and nothing is changed: what a start leaves out. With
//! `LEONIDA_RESIZE_ROOM_FIRST=0 SERIES_HOLD=1 SERIES_FORCE=1` (a change with no
//! room for it is made all the same) it shows what went wrong.

use super::*;
use crate::object::This;
use windows::Win32::Graphics::Direct3D12::*;

const MB: u64 = 1 << 20;
/// 16 MiB: 2048 by 1024 texels of 8 bytes.
const SIDES: [u32; 2] = [2048, 1024];
const EACH: u64 = 16;
/// The modes, with the alias pool and the other targets as measured in play at
/// 1440p (MB; Ultra Quality's targets and the output's own size's are worked out
/// from the others).
const QUALITY: (&str, f32, u64, u64) = ("Quality", 2.0 / 3.0, 937, 556);
const PERFORMANCE: (&str, f32, u64, u64) = ("Performance", 0.5, 802, 454);
const BALANCED: (&str, f32, u64, u64) = ("Balanced", 0.58, 843, 502);
const ULTRA: (&str, f32, u64, u64) = ("UltraQuality", 0.77, 1117, 640);
const NATIVE: (&str, f32, u64, u64) = ("native", 1.0, 1451, 850);
const SERIES: [(&str, f32, u64, u64); 9] =
    [QUALITY, PERFORMANCE, BALANCED, QUALITY, ULTRA, NATIVE, QUALITY, PERFORMANCE, QUALITY];

/// Lists of the test's own on the layer's graphics queue.
struct Card {
    device: ID3D12Device,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    value: u64,
    /// What textures and buffers are copied to.
    texture: ID3D12Resource,
    buffer: ID3D12Resource,
}

impl Card {
    fn new(device: &ID3D12Device, texture: ID3D12Resource) -> Card {
        // SAFETY: plain creations on a live device.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let buffer = scene(device, 128);
            // (Of the test's, not of what is looked at: it stays on the card.)
            crate::residency::set_resource(device, &buffer, crate::residency::Priority::Critical);
            Card { device: device.clone(), allocator, list, fence, value: 0, texture, buffer }
        }
    }

    /// Runs what `record` records and waits for it: the time it took.
    fn run(&mut self, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> Duration {
        let began = Instant::now();
        self.value += 1;
        // SAFETY: a list and an allocator nothing runs any more; live objects.
        unsafe {
            record(&self.list);
            self.list.Close().unwrap();
            let lists = [Some(self.list.cast::<ID3D12CommandList>().unwrap())];
            crate::host::sendprep::test_graphics(|q| {
                q.ExecuteCommandLists(&lists);
                q.Signal(&self.fence, self.value).unwrap();
            });
            while self.fence.GetCompletedValue() < self.value {
                self.device.GetDeviceRemovedReason().unwrap();
                std::hint::spin_loop();
            }
            self.allocator.Reset().unwrap();
            self.list.Reset(&self.allocator, None).unwrap();
        }
        began.elapsed()
    }

    fn copy(list: &ID3D12GraphicsCommandList, to: [&ID3D12Resource; 2], what: &ID3D12Resource) {
        // SAFETY: live resources of one device, of the sizes compared here.
        unsafe {
            let desc = what.GetDesc();
            if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
                list.CopyBufferRegion(to[1], 0, what, 0, desc.Width);
            } else {
                list.CopyResource(to[0], what);
            }
        }
    }

    /// A frame that reads everything once.
    fn frame(&mut self, all: &[&[ID3D12Resource]]) -> Duration {
        let (texture, buffer) = (self.texture.clone(), self.buffer.clone());
        self.run(|list| all.iter().copied().flatten().for_each(|r| Self::copy(list, [&texture, &buffer], r)))
    }

    /// How many MB of `these` are read at less than 25 GB a second: over the bus.
    fn slow(&mut self, these: &[ID3D12Resource]) -> u64 {
        const TIMES: u64 = 4;
        let (texture, buffer) = (self.texture.clone(), self.buffer.clone());
        let mut slow = 0;
        for r in these {
            // SAFETY: a plain query.
            let desc = unsafe { r.GetDesc() };
            let mb = if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER { desc.Width / MB } else { EACH };
            let took = (0..3)
                .map(|_| self.run(|list| (0..TIMES).for_each(|_| Self::copy(list, [&texture, &buffer], r))))
                .min()
                .unwrap();
            if (mb * TIMES) as f64 / 1e3 / took.as_secs_f64() < 25.0 {
                slow += mb;
            }
        }
        slow
    }
}

/// Memory of the rest of the title's, on the card.
fn scene(device: &ID3D12Device, mb: u64) -> ID3D12Resource {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: mb * MB,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
    }
    .unwrap();
    made.unwrap()
}

/// The title's surfaces of one size: its objects and their host copies.
#[derive(Default)]
struct Surfaces {
    objects: Vec<This>,
    copies: Vec<ID3D12Resource>,
}

impl Surfaces {
    /// `mb` of targets at `base` on, made as the title makes them, and their host
    /// copies, as its views make them.
    fn made(base: u64, mb: u64) -> Surfaces {
        let mut s = Surfaces::default();
        let mut at = base;
        for _ in 0..mb.div_ceil(EACH) {
            let (object, bytes) = crate::resource::test_texture(at, SIDES, 10, 1);
            assert_eq!(bytes, EACH * MB);
            at += bytes;
            s.objects.push(object);
        }
        s.copies = s.objects.iter().map(|&o| crate::resource::host_resource(o).expect("a host copy").clone()).collect();
        s
    }

    /// The title releases them; the copies live on, as slots and staged views
    /// keep them.
    fn released(self, hold: bool) -> Vec<ID3D12Resource> {
        let copies = if hold { self.copies } else { Vec::new() };
        self.objects.into_iter().for_each(crate::resource::test_texture_ends);
        copies
    }
}

/// What every program has on the card, by the driver.
fn whole_card(when: &str) {
    let asked = std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used,memory.free", "--format=csv,noheader"]).output();
    eprintln!("{when:>32}: the whole card {}", asked.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default());
}

/// Addresses that hold nothing: the layer reads none of a target's.
fn addresses(bytes: u64) -> u64 {
    use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};
    // SAFETY: a reservation, for the life of the process.
    let at = unsafe { VirtualAlloc(std::ptr::null(), bytes as usize + (1 << 21), MEM_RESERVE, PAGE_NOACCESS) } as u64;
    assert_ne!(at, 0);
    at.next_multiple_of(1 << 21)
}

fn pool_reserved(mb: u64) -> u64 {
    let len = mb.next_multiple_of(EACH) * MB;
    let at = addresses(len);
    crate::regions::reserved(at as usize, len as usize, 0x2040_2000, 0x23, 0x2404, false);
    at
}

#[test]
#[ignore = "needs an 8 GB card with nothing else on it, and its own process"]
fn a_series_of_modes_leaves_no_surface_in_the_pcs_memory() {
    let host = crate::host::host().expect("a D3D12 device");
    // Every page of the pool its own.
    crate::regions::mapped_pages_from(|from, to, out| {
        out.extend((from & !0xffff..to).step_by(1 << 16).map(|at| (at, [at, 0])));
        true
    });
    // SAFETY: a plain query.
    let adapter = unsafe { host.device.GetAdapterLuid() };
    let group = || settled(|| crate::demoted::now(adapter), Duration::from_secs(1)).expect("the kernel's figures");
    let budget = group().budget / MB;
    let hold = std::env::var_os("SERIES_HOLD").is_some();
    let commit = || crate::ram::commit_free().unwrap_or(0) / MB;
    let room = budget - NATIVE.2 - NATIVE.3 - 2 * SPARE / MB - 192;
    let scene_mb = std::env::var("SERIES_SCENE_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(room);
    eprintln!("budget {budget} MB, scene {scene_mb} MB, room first {}", crate::perf_flags::resize_room_first());

    let scratch = Surfaces::made(addresses(EACH * MB), EACH);
    let mut card = Card::new(&host.device, scratch.copies[0].clone());
    // The scene, with holes in it as streaming leaves them.
    let mut rest = Vec::new();
    let mut holes = Vec::new();
    let mut have = 0;
    for n in 0.. {
        if have >= scene_mb {
            break;
        }
        let mb = [32, 64, 32, 128][n % 4];
        let made = scene(&host.device, mb);
        if n % 4 == 2 {
            holes.push(made);
        } else {
            rest.push(made);
            have += mb;
        }
    }
    drop(holes);

    let (first, others) = SERIES.split_first().unwrap();
    let from = std::env::var("SERIES_FROM").ok().and_then(|name| SERIES.iter().find(|s| s.0 == name));
    let (first, others) = from.map_or((first, others), |only| (only, &[]));
    let mut pool = Surfaces::made(pool_reserved(first.2), first.2);
    // The other targets, eight owners of them.
    let owners = |mb: u64| -> Vec<u64> { (0..8).map(|n| (mb / EACH + n) / 8 * EACH).collect() };
    let mut targets: Vec<Surfaces> = owners(first.3).into_iter().map(|mb| Surfaces::made(addresses(mb * MB), mb)).collect();
    let mut failed = Vec::new();
    let mut taken = *first;
    let play = |card: &mut Card, pool: &Surfaces, targets: &[Surfaces], frames: usize| -> Vec<Duration> {
        (0..frames)
            .map(|_| {
                crate::poolheap::send(host);
                let mut all: Vec<&[ID3D12Resource]> = vec![&rest, &pool.copies];
                all.extend(targets.iter().map(|t| t.copies.as_slice()));
                let took = card.frame(&all);
                frame_begins();
                took
            })
            .collect()
    };
    let start = play(&mut card, &pool, &targets, 40);
    let slow = [card.slow(&pool.copies), targets.iter().map(|t| card.slow(&t.copies)).sum(), card.slow(&rest)];
    eprintln!("start: slow MB pool {} targets {} scene {}", slow[0], slow[1], slow[2]);
    let usual = start[20..].iter().sum::<Duration>() / 20;
    let g = group();
    whole_card("start");
    eprintln!(
        "start: {}, a frame {:.1} ms, on the card {} of {} MB asked, out {:?}",
        first.0,
        usual.as_secs_f64() * 1e3,
        g.used / MB,
        g.asked / MB,
        g.demoted.map(|b| b / MB)
    );
    for next in others {
        std::thread::sleep(Duration::from_millis(1100));
        let commit_before = commit();
        let choice = Choice { id: 0, from: taken.1, to: next.1, besides: 0 };
        if super::room(choice, false) != ask::Room::There && std::env::var_os("SERIES_FORCE").is_none() {
            eprintln!("{:>13} -> {:<13} no room: waits for the next start", taken.0, next.0);
            continue;
        }
        let began = Instant::now();
        // The title's order: the pool ends, the sizes are set, each owner lets
        // go of its targets and makes them again, the next pool is made.
        let mut old = pool.released(hold);
        reset_begins(next.1 > taken.1);
        let used = || crate::demoted::now(adapter).map_or(0, |g| g.used / MB);
        let mut stages = vec![used()];
        for (owner, mb) in targets.iter_mut().zip(owners(next.3)) {
            old.extend(std::mem::take(owner).released(hold));
            *owner = Surfaces::made(addresses(mb * MB), mb);
        }
        stages.push(used());
        pool = Surfaces::made(pool_reserved(next.2), next.2);
        stages.push(used());
        let steps: Vec<String> = reset().iter().flat_map(|r| r.steps.clone()).chain(past().steps.clone()).collect();
        frame_begins();
        crate::poolheap::send(host);
        let reset = began.elapsed();
        let commit_after = commit();
        let mut frames = play(&mut card, &pool, &targets, 6);
        drop(old);
        frames.extend(play(&mut card, &pool, &targets, 40));
        let soon = group();
        // What Windows brings back by itself, in some seconds of play.
        let later = Instant::now();
        let mut last = frames[45];
        while later.elapsed() < Duration::from_secs(8) {
            last = play(&mut card, &pool, &targets, 10).into_iter().sum::<Duration>() / 10;
        }
        let slow_targets: u64 = targets.iter().map(|t| card.slow(&t.copies)).sum();
        let slow = [card.slow(&pool.copies), slow_targets, card.slow(&rest)];
        let after = frames[26..].iter().sum::<Duration>() / 20;
        let g = group();
        let worst = frames.iter().max().unwrap();
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        eprintln!(
            "{:>13} -> {:<13} reset {:.0} ms, first frame {:.0} ms, worst {:.0} ms, then {:.1} ms (out {:?}), after 8 s {:.1} ms; slow MB pool {} targets {} scene {}; \
             on the card {} of {} MB asked, out {:?}, commit left {commit_before} -> {commit_after} MB",
            taken.0,
            next.0,
            ms(reset),
            ms(frames[0]),
            ms(*worst),
            ms(after),
            soon.demoted.map(|b| b / MB),
            ms(last),
            slow[0],
            slow[1],
            slow[2],
            g.used / MB,
            g.asked / MB,
            g.demoted.map(|b| b / MB)
        );
        eprintln!("{:>32}used at its begin, after the targets, after the pool {stages:?}; {}", "", steps.join("; "));
        whole_card(next.0);
        let out = (g.demoted[3] + g.demoted[4]) / MB;
        if slow[0] + slow[1] > 0 || out >= 32 || reset + frames[0] > Duration::from_millis(1000) || after > usual * 3 / 2 {
            failed.push(format!("{} -> {}", taken.0, next.0));
        }
        taken = *next;
    }
    // SAFETY: a plain query.
    unsafe { host.device.GetDeviceRemovedReason() }.unwrap();
    assert!(failed.is_empty(), "{failed:?}");
}
