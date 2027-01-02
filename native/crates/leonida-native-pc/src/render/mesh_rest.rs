//! Where a mesh pipeline stands to the barriers around its draws (`LEONIDA_MESH_REST`, the classic renderer's switch).
//!
//! **On Intel's cards under Windows** none stays in place behind its draws. An Arc B580 stopped (`DXGI_ERROR_DEVICE_HUNG`) where a mesh pipeline was still in place while copies, clears, dispatches, barriers or the end of
//! the list were recorded behind it. So a plain pipeline, a vertex program of ours that nothing is ever drawn with, takes its place before any of
//! those, and the mesh pipeline comes back before its next draw. Mesh draws in a row with nothing between them keep theirs. The picture is the same:
//! what is in place between two pieces of work draws nothing. With other makers' cards there is no plain pipeline.
//!
//! **On RX 7000 cards under Windows** ([`Radeon::Rdna3`]: what is built like them, as with the pack's programs) a mesh pipeline is put in place behind the
//! barriers in front of its draw, and stays there. That is the order the classic renderer has on every card but Intel's. Without it the pipeline stands in
//! front of them, and where a list begins those are a wait for everything and the change of the layouts of the draw's own targets. Of the lost RX 7600s
//! whose logs name their list five of six were at one with the same mesh draw, and it was the first work of that list in four; in the classic renderer it
//! was one of 18, though the programs of both do the same. The cause is not shown: no such card was at hand. It is no call more than before. (With the plain
//! pipeline as well a frame would have half as many pipeline sets again, by 17 recorded ones.)
//!
//! What that does not change: targets are set in front of these barriers, as before, and a mesh pipeline still stands while the barriers behind its draw
//! are recorded, those in front of a next draw with the same pipeline among them, as in the classic renderer. On every other card each list is as it was.
use super::super::card::Radeon;
use super::super::desc::Stage;
use super::*;

/// Where a mesh pipeline stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    /// It is set with the arguments of its draw, in front of the barriers, and stays.
    Before,
    /// It is set behind the barriers, and stays.
    Behind,
    /// It is set behind them, and the plain one takes its place before anything else is recorded.
    Alone,
}

/// What the switch says (`asked`: `0` or `off`, `1` or `on`), else what goes for the renderer's card.
fn order_for(asked: Option<&str>, wine: bool) -> Order {
    if card::for_intel(asked, Intel::any) {
        Order::Alone
    } else if !matches!(asked.map(str::trim), Some("0" | "off")) && card::radeon() == Some(Radeon::Rdna3) && !wine {
        Order::Behind
    } else {
        Order::Before
    }
}

fn asked() -> Option<&'static str> {
    static ASKED: OnceLock<Option<String>> = OnceLock::new();
    ASKED.get_or_init(|| std::env::var("LEONIDA_MESH_REST").ok()).as_deref()
}

/// What the log says of it at the start, where it is not what every card had before or would be another by itself. (Of [`Order::Alone`]: [`pipeline`].)
fn line(order: Order, by_itself: Order) -> Option<&'static str> {
    match (order, by_itself) {
        (Order::Behind, _) => Some(
            "PC renderer: on a card like the RX 7000 a mesh pipeline is set behind the barriers in front of its draw, as in the usual engine. RX 7600s lost here had one \
             mesh draw among the pieces in doubt far more often than there; the cause is not shown (LEONIDA_MESH_REST=0: in front of them)",
        ),
        (Order::Before, Order::Behind) => Some("PC renderer: mesh pipelines are set in front of the barriers of their draws (LEONIDA_MESH_REST=0), by itself behind them on this card"),
        _ => None,
    }
}

/// Whether a mesh pipeline is set behind the barriers of its draw and stays there.
pub(super) fn behind() -> bool {
    let wine = crate::panels::on_wine();
    let order = order_for(asked(), wine);
    if let Some(line) = line(order, order_for(None, wine)) {
        tracing::info!("{line}");
    }
    order == Order::Behind
}

/// The plain pipeline; `None` where mesh pipelines may stay, or if it cannot be made (the log says so).
pub(super) fn pipeline(device: &ID3D12Device) -> Option<ID3D12PipelineState> {
    if order_for(asked(), crate::panels::on_wine()) != Order::Alone {
        return None;
    }
    match super::super::screen::draws_nothing(device) {
        Ok(made) => {
            tracing::info!("PC renderer: no mesh pipeline stays in place behind its draws (LEONIDA_MESH_REST=0: as on other cards)");
            Some(made)
        }
        Err(why) => {
            tracing::warn!("PC renderer: mesh pipelines stay in place behind their draws: {why}");
            None
        }
    }
}

/// Puts the plain pipeline in the place of a mesh pipeline, if one is there.
#[inline]
pub(super) fn take_off(plain: Option<&ID3D12PipelineState>, list: &ID3D12GraphicsCommandList7, mesh: &mut bool, state: &mut usize) {
    if *mesh && let Some(plain) = plain {
        (*mesh, *state) = (false, 0);
        // SAFETY: a list that is being recorded, a pipeline that lives as long as the renderer.
        unsafe { list.SetPipelineState(plain) };
    }
}

impl Recorder {
    /// Something other than a draw is recorded next, or the list ends.
    #[inline]
    pub(in crate::render) fn rest(&mut self) {
        if self.mesh && let Some(open) = &self.open {
            take_off(self.r.mesh_rest.as_ref(), &open.list, &mut self.mesh, &mut self.state);
        }
    }

    /// Whether the pipeline of a draw is put in place behind its barriers ([`Self::emit_for_draw`]), and not with its arguments.
    #[inline]
    pub(super) fn sets_later(&self, made: &Made) -> bool {
        (self.r.mesh_behind || self.r.mesh_rest.is_some()) && made.plan.stages.first().is_some_and(|s| s.stage == Stage::Mesh)
    }

    /// Whether something comes in front of the next draw behind which no mesh pipeline may stand: barriers, or the card's note of what it is
    /// ([`stood`]).
    #[inline]
    pub(super) fn rests_for_draw(&self) -> bool {
        self.mesh && (self.tracker.waits() || self.open.as_ref().is_some_and(stood::is_due))
    }

    /// Puts the barriers in front of a draw into the list, and then a mesh pipeline in place that is not to stand in front of them.
    #[inline]
    pub(super) fn emit_for_draw(&mut self, list: &ID3D12GraphicsCommandList7, made: &Made) {
        if self.rests_for_draw() {
            self.rest();
        }
        self.emit(list);
        if self.sets_later(made)
            && let Some(state) = made.state()
            && self.state != state.as_raw() as usize
        {
            // (Without a plain one it may stay.)
            (self.state, self.mesh) = (state.as_raw() as usize, self.r.mesh_rest.is_some());
            self.units += mesh_length() - mesh_again();
            made.set(list);
            self.told.forget();
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Dxgi::*;

    use super::super::super::pipelines::tests::compiled;
    use super::super::super::testgpu::Gpu;
    use super::*;

    const MESH: &str = "cbuffer W : register(b0) { uint4 w; }; struct V { float4 at : SV_Position; };
        [RootSignature(\"RootConstants(num32BitConstants=4, b0), CBV(b1), CBV(b2), CBV(b3), CBV(b4), CBV(b5), CBV(b6), CBV(b7), CBV(b8)\")]
        [outputtopology(\"triangle\")] [numthreads(1, 1, 1)] void main(out vertices V v[3], out indices uint3 t[1]) {
            SetMeshOutputCounts(3, 1); t[0] = uint3(0, 1, 2);
            for (uint n = 0; n < 3; ++n) v[n].at = float4(n == 2 ? 3 : -1, n == 1 ? -3 : 1, asfloat(w.y), 1); }";
    const COLOUR: &str = "cbuffer C : register(b5) { float4 c; }; float4 main() : SV_Target { return c; }";
    const COMPUTE: &str = "RWByteAddressBuffer o : register(u0); cbuffer W : register(b0) { uint4 w; };
        [RootSignature(\"RootConstants(num32BitConstants=4, b0), UAV(u0)\")] [numthreads(1, 1, 1)] void main() { o.Store(w.x, w.y); }";

    /// By itself a mesh pipeline goes behind the barriers of its draw on an RX 7000 with AMD's own driver, and leaves the list as well on Intel's cards. What
    /// the switch says goes for every card.
    #[test]
    fn where_a_mesh_pipeline_stands_goes_by_the_card_and_its_switch() {
        use super::super::super::card::{TEST_INTEL, TEST_RADEON};
        let said = |wine| [None, Some("?"), Some("0"), Some(" off "), Some("1"), Some("on")].map(|asked| order_for(asked, wine));
        let by_itself = |usual| [usual, usual, Order::Before, Order::Before, Order::Alone, Order::Alone];
        assert_eq!([said(false), said(true)], [by_itself(Order::Before); 2], "neither AMD's nor Intel's");
        for (card, usual) in [(Radeon::Rdna2, Order::Before), (Radeon::Rdna3, Order::Behind), (Radeon::Later, Order::Before)] {
            TEST_RADEON.set(Some(card));
            assert_eq!([said(false), said(true)], [by_itself(usual), by_itself(Order::Before)], "{card:?}");
        }
        TEST_RADEON.set(None);
        for card in [Intel::First, Intel::Second, Intel::Other] {
            TEST_INTEL.set(Some(card));
            assert_eq!(said(false), by_itself(Order::Alone), "{card:?}");
        }
        TEST_INTEL.set(None);
    }

    /// A log tells a card that was lost with the new order from one that was lost without it.
    #[test]
    fn the_log_says_where_a_mesh_pipeline_stands_if_it_is_not_as_it_always_was() {
        let has = |order, by_itself, words: [&str; 2]| line(order, by_itself).is_some_and(|line| words.iter().all(|word| line.contains(word)));
        assert!(has(Order::Behind, Order::Behind, ["set behind the barriers in front of its draw", "the cause is not shown"]));
        assert!(has(Order::Before, Order::Behind, ["set in front of the barriers of their draws (LEONIDA_MESH_REST=0)", "by itself behind them on this card"]));
        for (order, by_itself) in [(Order::Before, Order::Before), (Order::Alone, Order::Before), (Order::Alone, Order::Behind), (Order::Alone, Order::Alone), (Order::Before, Order::Alone)] {
            assert_eq!(line(order, by_itself), None, "{order:?} {by_itself:?}");
        }
    }

    /// A mesh pipeline; two that differ by how they cull.
    fn mesh_pipeline(gpu: &Gpu, [code, colour]: [&[u8]; 2], root: &ID3D12RootSignature, cull: D3D12_CULL_MODE) -> ID3D12PipelineState {
        #[repr(C, align(8))]
        struct Part<T>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, T);
        #[repr(C)]
        struct All {
            root: Part<*mut std::ffi::c_void>,
            mesh: Part<D3D12_SHADER_BYTECODE>,
            pixel: Part<D3D12_SHADER_BYTECODE>,
            targets: Part<D3D12_RT_FORMAT_ARRAY>,
            raster: Part<D3D12_RASTERIZER_DESC>,
            depth: Part<D3D12_DEPTH_STENCIL_DESC>,
            topology: Part<D3D12_PRIMITIVE_TOPOLOGY_TYPE>,
        }
        let mut all = All {
            root: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
            mesh: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() }),
            pixel: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, D3D12_SHADER_BYTECODE { pShaderBytecode: colour.as_ptr().cast(), BytecodeLength: colour.len() }),
            targets: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, D3D12_RT_FORMAT_ARRAY { NumRenderTargets: 4, RTFormats: [28, 28, 28, 28, 0, 0, 0, 0].map(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT) }),
            raster: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: cull, DepthClipEnable: true.into(), ..Default::default() }),
            depth: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL, D3D12_DEPTH_STENCIL_DESC::default()),
            topology: Part(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE),
        };
        let desc = D3D12_PIPELINE_STATE_STREAM_DESC { SizeInBytes: size_of::<All>(), pPipelineStateSubobjectStream: (&raw mut all).cast() };
        // SAFETY: a description that is whole while this is asked.
        unsafe { gpu.device.cast::<ID3D12Device2>().unwrap().CreatePipelineState(&desc) }.unwrap()
    }

    /// What a mesh draw costs whose number of groups the card reads: with none and with one, by itself, with that number as the count of the calls,
    /// and drawn directly with as many groups as there may be, of which those past the number draw nothing.
    #[test]
    #[ignore = "a measurement"]
    fn what_mesh_draws_cost_whose_groups_the_card_reads() {
        const EACH: u64 = 4000;
        const LIMITED: &str = "cbuffer W : register(b0) { uint4 w; }; ByteAddressBuffer most : register(t0); struct V { float4 at : SV_Position; };
            [RootSignature(\"RootConstants(num32BitConstants=4, b0), SRV(t0), CBV(b5)\")]
            [outputtopology(\"triangle\")] [numthreads(64, 1, 1)] void main(uint g : SV_GroupID, uint i : SV_GroupIndex, out vertices V v[64], out indices uint3 t[64]) {
                bool some = g < (w.x ? most.Load(0) : ~0u); SetMeshOutputCounts(some ? 64 : 0, some ? 64 : 0);
                if (some) { t[i] = uint3(i, (i + 1) & 63, (i + 2) & 63); v[i].at = float4(i & 7, i >> 3, asfloat(w.y), 1); } }";
        let Some(gpu) = Gpu::get() else { return };
        let (Some(mesh), Some(colour)) = (compiled("ms_6_5", LIMITED), compiled("ps_6_0", COLOUR)) else { return };
        // SAFETY: plain creations and lists of our own, run to their end; the buffers hold what the calls read.
        unsafe {
            let root: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &mesh).unwrap();
            let states = [D3D12_CULL_MODE_NONE, D3D12_CULL_MODE_BACK].map(|cull| mesh_pipeline(&gpu, [&mesh, &colour], &root, cull));
            let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, ..Default::default() };
            let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &raw const argument, NodeMask: 0 };
            let mut calls: Option<ID3D12CommandSignature> = None;
            gpu.device.CreateCommandSignature(&desc, None, &mut calls).unwrap();
            let calls = calls.unwrap();
            let numbers = super::super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, EACH * 24, D3D12_RESOURCE_FLAG_NONE);
            // (The first half says nought, the second one group.)
            let words: Vec<u8> = (0..EACH * 2).flat_map(|i| [u32::from(i >= EACH), 1, 1]).flat_map(u32::to_le_bytes).collect();
            gpu.write_buffer(&numbers, 0, &words);
            let mut queries: Option<ID3D12QueryHeap> = None;
            gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut queries).unwrap();
            let (queries, times) = (queries.unwrap(), super::super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE));
            let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;
            // Read by the card, with the count of calls, or this many groups directly.
            enum How { Read, Counted, Directly(u32) }
            use How::*;
            for (what, how) in [("read by the card", Read), ("the same, counted by it", Counted), ("1 directly", Directly(1)), ("16 directly", Directly(16)), ("32 directly", Directly(32)), ("64 directly", Directly(64))] {
                for one in [0, 1u64] {
                    let least = [false, true].map(|turns| {
                        (0..5).fold(f64::MAX, |least, _| {
                            gpu.run(|l| {
                                l.SetGraphicsRootSignature(&root);
                                l.SetPipelineState(&states[0]);
                                l.SetGraphicsRootConstantBufferView(2, numbers.GetGPUVirtualAddress());
                                l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                                for i in 0..EACH {
                                    let at = (one * EACH + i) * 12;
                                    if turns {
                                        l.SetPipelineState(&states[i as usize & 1]);
                                    }
                                    l.SetGraphicsRoot32BitConstants(0, 4, [u32::from(matches!(how, Directly(_))), i as u32, 0, 0].as_ptr().cast(), 0);
                                    l.SetGraphicsRootShaderResourceView(1, numbers.GetGPUVirtualAddress() + at);
                                    match how {
                                        Read => l.ExecuteIndirect(&calls, 1, &numbers, at, None, 0),
                                        Counted => l.ExecuteIndirect(&calls, 1, &numbers, at, &numbers, at),
                                        Directly(groups) => l.DispatchMesh(groups, 1, 1),
                                    }
                                }
                                l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                                l.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
                            });
                            let t: Vec<u64> = gpu.read_buffer(&times, 0, 16).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                            least.min((t[1] - t[0]) as f64 / rate * 1e6 / EACH as f64)
                        })
                    });
                    println!("  {:7.3} us, {:7.3} with another state before each: {what}, {one} in the number", least[0], least[1]);
                }
            }
        }
        let said = gpu.complaints();
        println!("{} complaints{}", said.len(), said.first().map_or(String::new(), |s| format!(": {s}")));
    }

    /// What this process has of the card's memory and of what the card uses beside it.
    fn memory(gpu: &Gpu) -> u64 {
        // SAFETY: plain questions, each with room for its answer.
        unsafe {
            let adapter: IDXGIAdapter3 = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap().EnumAdapterByLuid(gpu.device.GetAdapterLuid()).unwrap();
            let of = |kind| {
                let mut said = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                adapter.QueryVideoMemoryInfo(0, kind, &mut said).unwrap();
                said.CurrentUsage
            };
            of(DXGI_MEMORY_SEGMENT_GROUP_LOCAL) + of(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)
        }
    }

    /// After how much work of each kind a list goes past the first piece of its memory: nothing is run, the lists are only recorded.
    /// (`LEONIDA_NATIVE_TEST_CARD=intel`.)
    #[test]
    #[ignore = "a measurement"]
    fn how_much_work_the_first_piece_of_a_lists_memory_holds() {
        const LISTS: usize = 16;
        const MOST: u32 = 4096;
        let Some(gpu) = Gpu::get() else { return };
        let (Some(mesh), Some(colour), Some(compute)) = (compiled("ms_6_5", MESH), compiled("ps_6_0", COLOUR), compiled("cs_6_0", COMPUTE)) else { return };
        // SAFETY: plain creations, and lists that are recorded and never run.
        unsafe {
            let root: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &mesh).unwrap();
            let own: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &compute).unwrap();
            let [a, b] = [D3D12_CULL_MODE_NONE, D3D12_CULL_MODE_BACK].map(|cull| mesh_pipeline(&gpu, [&mesh, &colour], &root, cull));
            let plain = super::super::super::screen::draws_nothing(&gpu.device).unwrap();
            let work: ID3D12PipelineState = gpu
                .device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&own),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: compute.as_ptr().cast(), BytecodeLength: compute.len() },
                    ..Default::default()
                })
                .unwrap();
            let to = super::super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 1 << 16, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            let wait = |l: &ID3D12GraphicsCommandList7| {
                let all = D3D12_GLOBAL_BARRIER { SyncBefore: D3D12_BARRIER_SYNC_ALL, SyncAfter: D3D12_BARRIER_SYNC_ALL, AccessBefore: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, AccessAfter: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS };
                l.Barrier(&[D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &raw const all } }]);
            };
            let word = |l: &ID3D12GraphicsCommandList7, n: u32| l.SetGraphicsRoot32BitConstants(0, 4, [n, n, n, n].as_ptr().cast(), 0);
            let full = |l: &ID3D12GraphicsCommandList7, n: u32| {
                word(l, n);
                (1..9).for_each(|c| l.SetGraphicsRootConstantBufferView(c, to.GetGPUVirtualAddress() + u64::from((n + c) % 256) * 256));
            };
            type Kind<'a> = (&'a str, &'a dyn Fn(&ID3D12GraphicsCommandList7, u32));
            let copies = |l: &ID3D12GraphicsCommandList7, n: u32| l.CopyBufferRegion(&to, u64::from(n % 64) * 256, &to, 32 << 10, 256);
            use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
            let picture = |format, flags| {
                let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                let desc = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 256, Height: 256, DepthOrArraySize: 1, MipLevels: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: flags, ..Default::default() };
                let mut made: Option<ID3D12Resource> = None;
                gpu.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).unwrap();
                made.unwrap()
            };
            let [one, two] = [(); 2].map(|()| picture(DXGI_FORMAT_R8G8B8A8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET));
            let depth = picture(DXGI_FORMAT_D32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
            let heap = |kind| -> ID3D12DescriptorHeap { gpu.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 1, ..Default::default() }).unwrap() };
            let (colours, depths) = (heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV));
            let (colours_at, depth_at) = (colours.GetCPUDescriptorHandleForHeapStart(), depths.GetCPUDescriptorHandleForHeapStart());
            gpu.device.CreateRenderTargetView(&one, None, colours_at);
            gpu.device.CreateDepthStencilView(&depth, None, depth_at);
            let whole = |of: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(of), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 } };
            let (from, into) = (whole(&one), whole(&two));
            let rows = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&to),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R8G8B8A8_UNORM, Width: 64, Height: 64, Depth: 1, RowPitch: 256 } } },
            };
            // (A triangle's structure, and one brought up to date. Never run: the addresses need only be some.)
            let build = |l: &ID3D12GraphicsCommandList7, update: bool| {
                let at = to.GetGPUVirtualAddress();
                let of = D3D12_RAYTRACING_GEOMETRY_DESC {
                    Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                    Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
                    Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                        Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                            VertexFormat: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32_FLOAT,
                            VertexCount: 3,
                            VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: at, StrideInBytes: 12 },
                            ..Default::default()
                        },
                    },
                };
                let how = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE | D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_BUILD;
                let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: at + (16 << 10),
                    Inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                        Flags: if update { how | D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PERFORM_UPDATE } else { how },
                        NumDescs: 1,
                        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &raw const of },
                    },
                    SourceAccelerationStructureData: if update { at + (16 << 10) } else { 0 },
                    ScratchAccelerationStructureData: at + (32 << 10),
                };
                l.BuildRaytracingAccelerationStructure(&desc, None);
            };
            // (Runs of numbers a buffer holds, as the title's culling writes them.)
            let calls = |kind, stride| {
                let one = D3D12_INDIRECT_ARGUMENT_DESC { Type: kind, ..Default::default() };
                let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: stride, NumArgumentDescs: 1, pArgumentDescs: &raw const one, NodeMask: 0 };
                let mut made: Option<ID3D12CommandSignature> = None;
                gpu.device.CreateCommandSignature(&desc, None, &mut made).unwrap();
                made.unwrap()
            };
            let (meshes, groups) = (calls(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, 12), calls(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, 12));
            let runs = |l: &ID3D12GraphicsCommandList7, of: &ID3D12CommandSignature, most: u32, counted: bool, n: u32| {
                l.ExecuteIndirect(of, most, &to, u64::from(n % 256) * 12, counted.then_some(&to), if counted { 32 << 10 } else { 0 });
            };
            let kinds: [Kind; 27] = [
                ("mesh runs of one", &|l, n| { word(l, n); runs(l, &meshes, 1, false, n) }),
                ("mesh runs of one, constants too, each with the plain one behind it", &|l, n| { l.SetPipelineState(&a); full(l, n); runs(l, &meshes, 1, false, n); l.SetPipelineState(&plain) }),
                ("mesh runs of one, counted", &|l, n| { word(l, n); runs(l, &meshes, 1, true, n) }),
                ("mesh runs of up to 64, counted", &|l, n| { word(l, n); runs(l, &meshes, 64, true, n) }),
                ("mesh runs of up to 1024, counted", &|l, n| { word(l, n); runs(l, &meshes, 1024, true, n) }),
                ("a dispatch, a wait and a mesh run in turn", &|l, n| { l.SetPipelineState(&work); l.SetComputeRoot32BitConstants(0, 4, [n; 4].as_ptr().cast(), 0); l.Dispatch(1, 1, 1); wait(l); l.SetPipelineState(&a); full(l, n); runs(l, &meshes, 1, false, n); l.SetPipelineState(&plain) }),
                ("runs of one dispatch", &|l, n| { l.SetComputeRoot32BitConstants(0, 4, [n; 4].as_ptr().cast(), 0); runs(l, &groups, 1, false, n) }),
                ("runs of up to 64 dispatches, counted", &|l, n| { l.SetComputeRoot32BitConstants(0, 4, [n; 4].as_ptr().cast(), 0); runs(l, &groups, 64, true, n) }),
                ("clears of a colour", &|l, n| l.ClearRenderTargetView(colours_at, &[n as f32, 0.0, 0.0, 1.0], None)),
                ("clears of a depth", &|l, n| l.ClearDepthStencilView(depth_at, D3D12_CLEAR_FLAG_DEPTH, (n % 2) as f32, 0, None)),
                ("copies of textures", &|l, _| l.CopyTextureRegion(&into, 0, 0, 0, &from, None)),
                ("rows into a texture", &|l, _| l.CopyTextureRegion(&into, 0, 0, 0, &rows, None)),
                ("a copy and a dispatch in turn", &|l, n| { copies(l, n); l.SetComputeRoot32BitConstants(0, 4, [n; 4].as_ptr().cast(), 0); l.Dispatch(1, 1, 1) }),
                ("a clear and a mesh draw in turn", &|l, n| { l.ClearRenderTargetView(colours_at, &[n as f32, 0.0, 0.0, 1.0], None); l.SetPipelineState(&a); full(l, n); l.DispatchMesh(1, 1, 1); l.SetPipelineState(&plain) }),
                ("targets and a mesh draw in turn", &|l, n| { l.OMSetRenderTargets(1, Some(&colours_at), false, [None, Some(&raw const depth_at)][n as usize & 1]); l.SetPipelineState(&a); full(l, n); l.DispatchMesh(1, 1, 1); l.SetPipelineState(&plain) }),
                ("copies", &|l, n| copies(l, n)),
                ("structures built", &|l, _| build(l, false)),
                ("structures brought up to date", &|l, _| build(l, true)),
                ("mesh draws of one pipeline", &|l, n| { word(l, n); l.DispatchMesh(1, 1, 1) }),
                ("mesh draws of two pipelines in turn", &|l, n| { l.SetPipelineState([&a, &b][n as usize & 1]); word(l, n); l.DispatchMesh(1, 1, 1) }),
                ("mesh draws of two pipelines in turn, constants too", &|l, n| { l.SetPipelineState([&a, &b][n as usize & 1]); full(l, n); l.DispatchMesh(1, 1, 1) }),
                ("the same, each with the plain one behind it", &|l, n| { l.SetPipelineState([&a, &b][n as usize & 1]); full(l, n); l.DispatchMesh(1, 1, 1); l.SetPipelineState(&plain) }),
                ("one pipeline, constants too, each with the plain one behind it", &|l, n| { l.SetPipelineState(&a); full(l, n); l.DispatchMesh(1, 1, 1); l.SetPipelineState(&plain) }),
                ("the same with a wait too", &|l, n| { l.SetPipelineState([&a, &b][n as usize & 1]); full(l, n); l.DispatchMesh(1, 1, 1); l.SetPipelineState(&plain); wait(l) }),
                ("dispatches", &|l, n| { l.SetComputeRoot32BitConstants(0, 4, [n; 4].as_ptr().cast(), 0); l.Dispatch(1, 1, 1) }),
                ("dispatches with waits", &|l, n| { l.SetComputeRoot32BitConstants(0, 4, [n; 4].as_ptr().cast(), 0); l.Dispatch(1, 1, 1); wait(l) }),
                ("waits", &|l, _| wait(l)),
            ];
            // (All stay: what is let go would be used again, and seem to cost nothing.)
            let mut all = Vec::new();
            let mut takes = |name: &str, f: &dyn Fn(&ID3D12GraphicsCommandList7, u32), times: u32| {
                let before = memory(&gpu);
                for _ in 0..LISTS {
                    let allocator: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                    let l: ID3D12GraphicsCommandList = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                    let l: ID3D12GraphicsCommandList7 = l.cast().unwrap();
                    l.SetGraphicsRootSignature(&root);
                    l.SetComputeRootSignature(&own);
                    l.SetComputeRootUnorderedAccessView(1, to.GetGPUVirtualAddress());
                    l.RSSetViewports(&[D3D12_VIEWPORT { Width: 64.0, Height: 64.0, MaxDepth: 1.0, ..Default::default() }]);
                    l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: 64, bottom: 64 }]);
                    l.SetPipelineState(if name.contains("dispatch") || name == "waits" { &work } else { &a });
                    (0..times).for_each(|n| f(&l, n));
                    l.Close().unwrap();
                    all.push((allocator, l));
                }
                memory(&gpu).saturating_sub(before) >> 10
            };
            for (name, f) in kinds {
                let (least, most) = (takes(name, f, 1), takes(name, f, MOST));
                if most <= least + 32 * LISTS as u64 {
                    println!("  {name}: {MOST} fit ({} KiB a list)", least / LISTS as u64);
                    continue;
                }
                let (mut fits, mut not) = (1, MOST);
                while not - fits > fits / 32 + 1 {
                    let half = (fits + not) / 2;
                    if takes(name, f, half) <= least + 32 * LISTS as u64 { fits = half } else { not = half }
                }
                println!("  {name}: {fits} fit, then it grows ({} KiB a list, {} with {MOST}); {} bytes each if the piece has 64 KiB", least / LISTS as u64, most / LISTS as u64, 65536 / fits);
            }
        }
    }
}
