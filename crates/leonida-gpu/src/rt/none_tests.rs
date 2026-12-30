//! What leaves the program over a top level's instances ([`super::INSTANCES`]) for those that have no structure, and whether a card builds of it.

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};

use super::nothing::{POINT, triangle};
use super::*;

/// A device, its queue, and lists that are run to their ends.
struct Card {
    device: ID3D12Device5,
    queue: ID3D12CommandQueue,
}

impl Card {
    fn new(device: &ID3D12Device) -> Card {
        // SAFETY: a plain creation.
        let queue = unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }.unwrap();
        Card { device: device.cast().unwrap(), queue }
    }

    fn buffer(&self, kind: D3D12_HEAP_TYPE, bytes: u64, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let shaders_write = kind == D3D12_HEAP_TYPE_DEFAULT;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: if shaders_write { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation; the descriptions live for the call.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.unwrap();
        made.unwrap()
    }

    fn run(&self, record: impl FnOnce(&ID3D12GraphicsCommandList4)) {
        // SAFETY: a list of the test's, run to its end before anything of it goes.
        unsafe {
            let allocator: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList4 =
                self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            record(&list);
            list.Close().unwrap();
            self.queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = self.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            self.queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).unwrap();
            self.device.GetDeviceRemovedReason().unwrap();
        }
    }

    fn read(&self, from: &ID3D12Resource, words: usize) -> Vec<u32> {
        let to = self.buffer(D3D12_HEAP_TYPE_READBACK, 4 * words as u64, D3D12_RESOURCE_STATE_COPY_DEST);
        // SAFETY: a copy inside both buffers, read when it has run.
        unsafe {
            self.run(|l| l.CopyBufferRegion(&to, 0, from, 0, 4 * words as u64));
            let mut at = std::ptr::null_mut();
            to.Map(0, None, Some(&mut at)).unwrap();
            std::slice::from_raw_parts(at.cast::<u32>(), words).to_vec()
        }
    }
}

fn gpu(b: &ID3D12Resource) -> u64 {
    // SAFETY: a live buffer.
    unsafe { b.GetGPUVirtualAddress() }
}

/// Top levels of instances as the title writes them, through the program, built and updated: one of a structure that is there, one that names none by the
/// title's own word, one of a structure the layer does not have. The last two leave with the bottom level that has nothing in it, at the eye whatever their rows
/// were, and no ray looks for them. How many there were is with the processor, in memory that is there without the device, before anything is built of them.
fn none_leaves_without_a_structure(device: &ID3D12Device) {
    const TITLE: u64 = 0x12_3400_0000;
    const COPY_AT: u32 = 77;
    let card = Card::new(device);
    let pass = pass(device, "instances with their copies", INSTANCES, &INSTANCES_ROOT).expect("the program");
    let input = card.buffer(D3D12_HEAP_TYPE_UPLOAD, 16384, D3D12_RESOURCE_STATE_GENERIC_READ);
    let mut data = std::ptr::null_mut();
    // SAFETY: a mapping of the test's that stays as long as its buffer; everything below is written inside it, while no list runs.
    let write = unsafe {
        input.Map(0, None, Some(&mut data)).unwrap();
        move |at: usize, words: &[u32]| std::ptr::copy_nonoverlapping(words.as_ptr(), data.cast::<u8>().add(at).cast::<u32>(), words.len())
    };
    write(0, &[0.0f32, 0.0, 5.0, 1.0, 0.0, 5.0, 0.0, 1.0, 5.0].map(f32::to_bits));
    write(64, &POINT.map(f32::to_bits));
    const STRUCTURE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE;
    const WRITTEN: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    let [good, none, top] = [(); 3].map(|()| card.buffer(D3D12_HEAP_TYPE_DEFAULT, 1 << 16, STRUCTURE));
    let [notes, out, array, counts] = [1 << 16, 8192, 4096, 256].map(|bytes| card.buffer(D3D12_HEAP_TYPE_DEFAULT, bytes, WRITTEN));
    let build = |l: &ID3D12GraphicsCommandList4, to: u64, from: u64, kind, flags: i32, count: u32, what| {
        let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
            DestAccelerationStructureData: to,
            Inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                Type: kind,
                Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(flags),
                NumDescs: count,
                DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                Anonymous: what,
            },
            SourceAccelerationStructureData: from,
            ScratchAccelerationStructureData: gpu(&notes),
        };
        // SAFETY: an open list; buffers of the test's that are large enough for so little.
        unsafe {
            l.BuildRaytracingAccelerationStructure(&desc, None);
            l.ResourceBarrier(&[uav_barrier()]);
        }
    };
    card.run(|l| {
        for (at, to) in [(gpu(&input), &good), (gpu(&input) + 64, &none)] {
            let geometry = triangle(at);
            let what = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &geometry };
            build(l, gpu(to), 0, D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL, 0, 1, what);
        }
    });
    let halves = |a: u64| [a as u32, (a >> 32) as u32];
    write(256, &[halves(TITLE), halves(gpu(&good))].concat());
    write(512, &[COPY_AT]);
    let instance = |of: u64| {
        let rows = [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
        // (Its number, seen by all rays; flags the console has and D3D12 has not.)
        [&rows[..], &[0xff << 24 | 7, 0xc1 << 24 | 3], &halves(of)].concat()
    };
    let (there, no_name, unknown) = (instance(TITLE), instance(0), instance(TITLE + 256));
    // One of nothing but noughts, and one with what is left of something else in its rows. (Such rows took every good one away on the software card.)
    let (blank, far) = (vec![0; 16], [&[3e38f32.to_bits(); 12][..], &unknown[12..]].concat());
    // Of the structure that is there, with one of the twelve numbers of its rows none, without end, or too large for any world: each lies nowhere.
    let lost: Vec<Vec<u32>> = (0..12)
        .flat_map(|n| [f32::NAN, f32::NEG_INFINITY, 3e38, -2e10].map(|with| (n, with)))
        .map(|(n, with)| {
            let mut i = there.clone();
            i[n] = with.to_bits();
            i
        })
        .collect();
    let mut counted = card.read(&counts, 4);
    let (seen, _heap, seen_by) = crate::standing::memory(device, SEEN as usize).expect("memory of the process");
    // SAFETY: four words of it, that stay.
    let told = || [0, 1, 2, 3].map(|n| unsafe { (*seen.add(n)).load(Ordering::Relaxed) });
    for (what, all, [not_there, of_none, nowhere]) in [
        ("one that is there", vec![&there], [0, 0, 0]),
        ("one the layer does not have", vec![&there, &unknown], [1, 0, 0]),
        ("one that names none", vec![&no_name, &there], [0, 1, 0]),
        ("nothing but those", vec![&no_name, &unknown, &no_name], [1, 2, 0]),
        ("rows that are none", vec![&blank, &there, &far], [1, 1, 0]),
        ("one number of twelve", lost.iter().chain([&there]).collect(), [0, 0, 48]),
        // (More than one group of the program takes.)
        ("a hundred", [vec![&no_name; 99], vec![&there]].concat(), [0, 99, 0]),
    ] {
        println!("{what}");
        let count = all.len() as u32;
        write(1024, &all.iter().flat_map(|i| i.iter().copied()).collect::<Vec<_>>());
        for again in [false, true] {
            card.run(|l| {
                let [low, high] = halves(gpu(&none));
                let constants = [count, 1, 0, 0, low, high];
                // SAFETY: an open list; the program with its parameters, over buffers of the test's.
                unsafe {
                    l.SetComputeRootSignature(&pass.root);
                    l.SetPipelineState(&pass.pso);
                    l.SetComputeRoot32BitConstants(0, INSTANCES_ROOT.constants, constants.as_ptr().cast(), 0);
                    [1024, 256, 512].into_iter().zip(1..).for_each(|(at, n)| l.SetComputeRootShaderResourceView(n, gpu(&input) + at));
                    [&out, &counts, &array].into_iter().zip(4..).for_each(|(b, n)| l.SetComputeRootUnorderedAccessView(n, gpu(b)));
                    l.Dispatch(count.div_ceil(64), 1, 1);
                    let read = [transition(&out, WRITTEN, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)];
                    passes_end(l, &read, 1, &counts, Some(&seen_by));
                }
                let what = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: gpu(&out) };
                let (from, flags) = if again { (gpu(&top), 1 | PERFORM_UPDATE as i32) } else { (0, 1) };
                build(l, gpu(&top), from, D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL, flags, count, what);
                // SAFETY: as above.
                unsafe { l.ResourceBarrier(&[transition(&out, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, WRITTEN)]) };
            });
            let (words, copies) = (card.read(&out, 16 * all.len()), card.read(&array, all.len()));
            for (n, i) in all.iter().enumerate() {
                let is_there = **i == there;
                let of = if is_there { gpu(&good) } else { gpu(&none) };
                let last = [if is_there { 0xff << 24 | 7 } else { 7 }, 1 << 24 | 3, halves(of)[0], halves(of)[1]];
                let number = [i[12] & 0xff_ffff, i[13] & 0xfff_ffff];
                let last = if is_there { last } else { [number[0], number[1], last[2], last[3]] };
                let at_the_eye = [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
                assert_eq!(words[16 * n..][..16], [if is_there { &i[..12] } else { &at_the_eye }, &last].concat(), "{what}, {n}, again {again}");
                assert_eq!(copies[n], if is_there { COPY_AT } else { NONE }, "{what}, {n}: where its triangles are");
            }
            counted[0] += not_there;
            counted[1] += of_none;
            counted[2] += nowhere;
            counted[3] += count;
            assert_eq!(card.read(&counts, 4), counted, "{what}: those the layer does not have, those that name none, those that lie nowhere, and all");
            assert_eq!(told(), counted[..], "{what}: the same in the process's own memory");
        }
    }
    // A call with bottom levels alone, whose indices a pass of ours decodes, comes to the same place and looks no instance up. Nobody has written the
    // counts on its list, so they are in no state to be taken from, and are left alone.
    // SAFETY: four words of it, that stay.
    (0..4).for_each(|n| unsafe { (*seen.add(n)).store(0, Ordering::Relaxed) });
    // SAFETY: an open list, over buffers of the test's.
    card.run(|l| unsafe { passes_end(l, &[uav_barrier()], 0, &counts, Some(&seen_by)) });
    assert_eq!(told(), [0; 4], "a call without a top level tells of the counts");
}

/// How many top levels a call looked through is what [`record_jobs`] says, not that a pass of ours ran.
#[test]
fn the_counts_are_told_by_calls_with_a_top_level() {
    let source = include_str!("../rt.rs");
    let calls: Vec<&str> = source.lines().filter(|l| l.contains("passes_end(&l.list")).collect();
    assert!(calls.len() == 1 && calls[0].contains("passes_end(&l.list, &barriers, tables.len(), "), "{calls:?}");
}

/// An instance without a structure is legal, and Windows' own software card reads at its address nevertheless: the process ends (0xC0000005). Whether any
/// driver does the like is not known. (In a process of its own, which is the one that ends.)
#[test]
fn the_software_card_builds_a_top_level_of_instances_without_a_structure() {
    const CHILD: &str = "LEONIDA_TEST_NONE_NAMED";
    if std::env::var_os(CHILD).is_some() {
        let _one = crate::cardwrite::tests::one_device_test();
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a device of the test's own.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let adapter: IDXGIAdapter = factory.EnumWarpAdapter().unwrap();
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
        }
        none_leaves_without_a_structure(&device.unwrap());
        println!("all built");
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "rt::none_tests::the_software_card_builds_a_top_level_of_instances_without_a_structure", "--nocapture"]);
    let ended = child.env(CHILD, "1").output().unwrap();
    let said = String::from_utf8_lossy(&ended.stdout);
    let last = said.lines().rev().take(3).collect::<Vec<_>>();
    let errors = String::from_utf8_lossy(&ended.stderr);
    assert!(ended.status.success() && said.contains("all built"), "{:#x?}, the last: {last:?} {errors}", ended.status.code());
}

/// What a report on a lost card says of them, and that it says nothing where no top level was ever looked through.
#[test]
fn the_report_says_how_many_instances_had_nothing_in_them() {
    let words = "; instances of top levels with nothing in them: 2 of a structure the layer does not have, 3 the title gave none, 4 lie nowhere, of 70 looked up";
    assert_eq!(words_of([2, 3, 4, 70]), words);
    assert_eq!(told_of_instances(), "", "no host ray tracing in this process");
}

#[test]
#[ignore = "requires D3D12 with ray tracing (device test)"]
fn the_card_builds_a_top_level_of_instances_without_a_structure() {
    let _one = crate::cardwrite::tests::one_device_test();
    none_leaves_without_a_structure(&crate::host::host().expect("a D3D12 host").device);
}
