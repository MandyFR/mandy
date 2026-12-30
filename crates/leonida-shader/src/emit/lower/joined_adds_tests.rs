//! Counters end the same whether each lane adds for itself or those of a wave do it together: for every way threads may fall on them.
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use super::super::{Attr, Bin, Term, V, pred};
use super::{ADD, add_together};
use crate::emit::host::{GPU_TEST_LOCK, Host};
use crate::emit::shader::{Shader, recording};
use crate::emit::{HostShader, UserData};
use crate::native::{HwStage, RootType};

/// Threads of a dispatch, and of a group in turn: a group smaller than a wave leaves lanes of it empty, so that a wave of 32 runs with 8 or 16.
const THREADS: u32 = 640;
const GROUPS_OF: [u32; 4] = [8, 16, 32, 128];
const COUNTERS: usize = 256;

/// Which threads add, and to which counter: thread `n` to `n >> shift & mask`, if it is below `limit` and has none of `skip`'s bits.
#[derive(Clone, Copy, Debug)]
struct Pattern {
    shift: u32,
    mask: u32,
    skip: u32,
    limit: u32,
}

/// What thread `n` adds: large ones too, so that a sum goes round.
fn amount(n: u32) -> u32 {
    n.wrapping_mul(0x0932_4C35) | 1
}

impl Pattern {
    /// The counters after a dispatch.
    fn counters(self) -> Vec<u32> {
        let mut all = vec![0u32; COUNTERS];
        for n in (0..THREADS).filter(|n| *n < self.limit && n & self.skip == 0) {
            let at = &mut all[(n >> self.shift & self.mask) as usize];
            *at = at.wrapping_add(amount(n));
        }
        all
    }
}

fn patterns() -> Vec<Pattern> {
    // All to one, in turn, in runs of a lane's neighbours of every length, and all apart.
    let falls = [(0, 0), (0, 1), (0, 7), (1, 7), (2, 7), (3, 7), (4, 7), (5, 7), (6, 3), (0, 31), (0, 127), (2, 255)];
    // Everybody, every other, a few, half a wave, one alone, some at the end of none, nobody.
    let who = [(0, u32::MAX), (1, u32::MAX), (6, u32::MAX), (0x10, u32::MAX), (0x60, u32::MAX), (0, 1), (0, 5), (0, 137), (0x55, u32::MAX), (0, 0)];
    falls.into_iter().flat_map(|(shift, mask)| who.map(|(skip, limit)| Pattern { shift, mask, skip, limit })).collect()
}

/// A program whose threads, `group` a group, add as the pattern in its user data says, each for itself or `together`, in waves of `wave` lanes.
fn program(together: bool, wave: Option<u32>, group: u32) -> (HostShader, Vec<String>) {
    let (dxil, ops) = recording(|| {
        let mut s = Shader::new(false);
        (s.threads, s.wave_size, s.user_data) = (Some([group, 1, 1]), wave, 4);
        let (c, i32t) = (s.entry, s.t.i32);
        let zero = s.m.i32(0);
        let (said, counters) = (s.user_data_handle(), s.root_uav_handle(0));
        let row = s.op(c, "cbufferLoadLegacy.i32", Attr::ReadOnly, s.t.cbuf_ret, 59, &[said, zero]);
        let [shift, mask, skip, limit]: [V; 4] = std::array::from_fn(|k| s.m.extract(c, row, k as u32));
        let n = s.op(c, "threadId.i32", Attr::ReadNone, i32t, 93, &[zero]);
        let (two, one, factor) = (s.m.i32(2), s.m.i32(1), s.m.i32(0x0932_4C35));
        let at = s.m.bin(c, Bin::LShr, n, shift);
        let at = s.m.bin(c, Bin::And, at, mask);
        let at = s.m.bin(c, Bin::Shl, at, two);
        let value = s.m.bin(c, Bin::Mul, n, factor);
        let value = s.m.bin(c, Bin::Or, value, one);
        let below = s.m.cmp(c, pred::IULT, n, limit);
        let skipped = s.m.bin(c, Bin::And, n, skip);
        let kept = s.m.cmp(c, pred::EQ, skipped, zero);
        let runs = s.m.bin(c, Bin::And, below, kept);
        let (adds, out) = (s.m.new_block(), s.m.new_block());
        s.m.terminate(c, Term::CondBr(runs, adds, out));
        let none = s.m.undef(i32t);
        let end = if together {
            add_together(&mut s, adds, counters, [at, none, none], value)
        } else {
            let add = s.m.i32(ADD);
            s.op(adds, "atomicBinOp.i32", Attr::NoUnwind, i32t, 78, &[counters, add, at, none, none, value]);
            adds
        };
        s.m.terminate(end, Term::Br(out));
        s.m.terminate(out, Term::Ret);
        s.finish()
    });
    let shader = HostShader {
        stage: HwStage::Cs,
        dxil,
        user_data: (0..4).map(|i| UserData { index: i, slot: 0, root: RootType::Constants, dword: i }).collect(),
        static_samplers: Vec::new(),
        samplers: Vec::new(),
        root_cbvs: Vec::new(),
        table_lists: Default::default(),
        root_constants: Default::default(),
        root_srvs: Vec::new(),
        root_uavs: vec![0],
        root_indexed_views: Vec::new(),
        half_views: Default::default(),
        half_accesses: 0,
        lds_meetings: Default::default(),
        constant_reads: Default::default(),
        slot_views: Default::default(),
        packed_outputs: Default::default(),
    };
    (shader, ops)
}

/// The software adapter, or the PC's card; its name, and the least and the most lanes of its waves.
fn device(software: bool) -> Result<(Host, String, [u32; 2]), String> {
    let err = |e: windows::core::Error| e.message().to_string();
    // SAFETY: plain DXGI and D3D12 calls with valid places for what they give.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(err)?;
        let mut device: Option<ID3D12Device> = None;
        if software {
            let adapter: IDXGIAdapter = factory.EnumWarpAdapter().map_err(err)?;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).map_err(err)?;
        } else {
            D3D12CreateDevice(crate::emit::host::asked_adapter(&factory).as_ref(), D3D_FEATURE_LEVEL_12_0, &mut device).map_err(err)?;
        }
        let device = device.ok_or("no device")?;
        let said = factory.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid()).and_then(|a| a.GetDesc1()).map_err(err)?;
        if !software && said.VendorId == 0x1414 {
            return Err("the default device is the software adapter".to_owned());
        }
        let mut lanes = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS1, (&raw mut lanes).cast(), size_of_val(&lanes) as u32).map_err(err)?;
        let name = String::from_utf16_lossy(&said.Description);
        let name = format!("{} ({:#06x})", name.trim_end_matches('\0'), said.VendorId);
        Ok((Host { device }, name, [lanes.WaveLaneCountMin, lanes.WaveLaneCountMax]))
    }
}

/// The counters after `shader`, of `group` threads a group, ran once for each of `patterns`, from noughts each time.
fn counted(host: &Host, shader: &HostShader, group: u32, patterns: &[Pattern]) -> Result<Vec<Vec<u32>>, String> {
    let (root, pipeline) = host.compute_pipeline(shader)?;
    let device = &host.device;
    let err = |e: windows::core::Error| e.message().to_string();
    let bytes = 4 * COUNTERS as u64;
    let buffer = |bytes: u64, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES| {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: if heap == D3D12_HEAP_TYPE_DEFAULT { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        // SAFETY: a plain creation.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.map_err(err)?;
        made.ok_or_else(|| "no buffer".to_owned())
    };
    let counters = buffer(bytes, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COPY_DEST)?;
    // (An upload buffer begins as noughts.)
    let noughts = buffer(bytes, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ)?;
    let back = buffer(bytes * patterns.len() as u64, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST)?;
    // SAFETY: plain calls on what lives until the list has run, which is waited for.
    unsafe {
        let queue: ID3D12CommandQueue =
            device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).map_err(err)?;
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err)?;
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).map_err(err)?;
        let turn = |from, to| D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // (A borrowed pointer that the barrier never gives back.)
                    pResource: std::mem::transmute_copy(&counters),
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: from,
                    StateAfter: to,
                }),
            },
            ..Default::default()
        };
        list.SetComputeRootSignature(&root);
        list.SetPipelineState(&pipeline);
        list.SetComputeRootUnorderedAccessView(1, counters.GetGPUVirtualAddress());
        for (n, p) in patterns.iter().enumerate() {
            list.CopyBufferRegion(&counters, 0, &noughts, 0, bytes);
            list.ResourceBarrier(&[turn(D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
            list.SetComputeRoot32BitConstants(0, 4, [p.shift, p.mask, p.skip, p.limit].as_ptr().cast(), 0);
            list.Dispatch(THREADS / group, 1, 1);
            list.ResourceBarrier(&[turn(D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&back, n as u64 * bytes, &counters, 0, bytes);
            list.ResourceBarrier(&[turn(D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
        }
        list.Close().map_err(err)?;
        queue.ExecuteCommandLists(&[Some(list.cast().map_err(err)?)]);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err)?;
        queue.Signal(&fence, 1).map_err(err)?;
        let began = std::time::Instant::now();
        while fence.GetCompletedValue() < 1 {
            device.GetDeviceRemovedReason().map_err(|e| format!("the device is gone: {e}"))?;
            if began.elapsed().as_secs() > 60 {
                return Err("the dispatches do not end".to_owned());
            }
            std::thread::yield_now();
        }
        let mut at = std::ptr::null_mut();
        back.Map(0, None, Some(&mut at)).map_err(err)?;
        let all = std::slice::from_raw_parts(at.cast::<u32>(), COUNTERS * patterns.len()).chunks(COUNTERS).map(<[u32]>::to_vec).collect();
        back.Unmap(0, None);
        Ok(all)
    }
}

/// On the software adapter and on the PC's card, in waves of 8, 16 and 32 lanes where the device has them and of its own choice: what each lane adds for
/// itself, what a wave adds together, and what the processor makes of it. (`LEONIDA_WARP=1`: the software adapter alone.)
#[test]
fn counters_end_the_same_when_a_wave_adds_together() {
    let _one = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let patterns = patterns();
    let wanted: Vec<_> = patterns.iter().map(|p| p.counters()).collect();
    let software_alone = std::env::var("LEONIDA_WARP").is_ok_and(|v| v == "1");
    for software in [true, false].into_iter().filter(|software| *software || !software_alone) {
        let (host, name, [least, most]) = match device(software) {
            Ok(made) => made,
            Err(why) => {
                eprintln!("skipped: {} ({why})", if software { "the software adapter" } else { "no card" });
                continue;
            }
        };
        let waves = [None, Some(8), Some(16), Some(32), Some(64)].into_iter().filter(|wave| wave.is_none_or(|w| (least..=most).contains(&w)));
        for wave in waves {
            for (group, together) in GROUPS_OF.into_iter().flat_map(|group| [(group, false), (group, true)]) {
                let shader = program(together, wave, group).0;
                let got = counted(&host, &shader, group, &patterns).unwrap_or_else(|why| panic!("{name}, waves of {wave:?}: {why}"));
                for ((pattern, wanted), got) in patterns.iter().zip(&wanted).zip(&got) {
                    let off = got.iter().zip(wanted).position(|(got, wanted)| got != wanted);
                    assert!(off.is_none(), "{name}, waves of {wave:?}, groups of {group}, together {together}, {pattern:?}: counter {off:?} is another");
                }
            }
            let lanes = wave.map_or("its own".to_owned(), |w| w.to_string());
            println!("{name}: {} patterns, waves of {lanes} lanes ({least} to {most} there), groups of {GROUPS_OF:?}", patterns.len());
        }
    }
}

/// One addition stands in the program either way; together it is the first lane's alone, behind the sum of those that aim where it does.
#[test]
fn a_wave_adds_the_sum_once() {
    let ops = |together| {
        let of_waves = |op: &String| op.starts_with("wave") || op.starts_with("atomic");
        program(together, None, 32).1.into_iter().filter(of_waves).collect::<Vec<_>>()
    };
    assert_eq!(ops(false), ["atomicBinOp.i32"]);
    assert_eq!(ops(true), ["waveReadLaneFirst.i32", "waveActiveOp.i32", "waveIsFirstLane", "atomicBinOp.i32"]);
}
