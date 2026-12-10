//! Native synthetic BC7 shader readback through the production upload and list fences.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::Graphics::Direct3D::{Fxc::D3DCompile, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, Common::{DXGI_FORMAT_BC7_UNORM, DXGI_SAMPLE_DESC}};
use windows::core::s;

use super::{Host, Pool, host, transition};
use crate::resource::HostTexture;
use crate::texevents::ObjectUpload;

#[derive(Clone, Copy)]
enum RootSlot {
    SrvTable,
    Uav(u32),
}

fn serialize_root(device: &ID3D12Device, slots: &[RootSlot]) -> ID3D12RootSignature {
    let range = |kind, base, offset| D3D12_DESCRIPTOR_RANGE {
        RangeType: kind,
        NumDescriptors: 1,
        BaseShaderRegister: base,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: offset,
    };
    let r_srv = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0, 0)];
    let table = |ranges: &[D3D12_DESCRIPTOR_RANGE]| D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: ranges.len() as u32,
                pDescriptorRanges: ranges.as_ptr(),
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let params: Vec<D3D12_ROOT_PARAMETER> = slots
        .iter()
        .map(|&slot| match slot {
            RootSlot::SrvTable => table(&r_srv),
            RootSlot::Uav(reg) => D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: reg, RegisterSpace: 0 },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        })
        .collect();
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_POINT,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: f32::MAX,
        ShaderRegister: 0,
        RegisterSpace: 0,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        ..Default::default()
    };
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        NumStaticSamplers: 1,
        pStaticSamplers: &sampler,
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    let (mut blob, mut err): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: `params`, the descriptor-range slice and `sampler` live through serialization;
    // `blob` owns the serialized bytes while passed to `CreateRootSignature`.
    unsafe {
        if let Err(e) = D3D12SerializeRootSignature(
            &desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut err),
        ) {
            let msg = err.map_or_else(String::new, |b| {
                // SAFETY: the blob owns the bytes and is alive here; `GetBufferSize` says how many.
                let bytes = unsafe {
                    std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())
                };
                String::from_utf8_lossy(bytes).into_owned()
            });
            panic!("D3D12SerializeRootSignature failed ({e}): {msg}");
        }
        let blob = blob.unwrap();
        let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        device.CreateRootSignature(0, bytes).unwrap()
    }
}

const SAMPLE_HLSL: &str = "
    Texture2D<float4> texture_under_test : register(t0);
    RWByteAddressBuffer output : register(u0);
    [numthreads(1, 1, 1)]
    void main() {
        output.Store(0, asuint(texture_under_test.Load(int3(0, 0, 0)).r));
    }
";

fn compile_cs(host: &crate::host::Host) -> (ID3D12RootSignature, ID3D12PipelineState) {
    let slots = [RootSlot::SrvTable, RootSlot::Uav(0)];
    let root = serialize_root(&host.device, &slots);
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: a valid HLSL slice and entry/target strings.
    let compiled = unsafe {
        D3DCompile(
            SAMPLE_HLSL.as_ptr().cast(),
            SAMPLE_HLSL.len(),
            s!("texture_first_use_fixture"),
            None,
            None,
            s!("main"),
            s!("cs_5_0"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        let msg = errors.map_or_else(String::new, |b| {
            // SAFETY: the blob owns the bytes and is alive here; `GetBufferSize` says how many.
            let bytes = unsafe {
                std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())
            };
            String::from_utf8_lossy(bytes).into_owned()
        });
        panic!("D3DCompile failed ({e}): {msg}");
    }
    let code = code.unwrap();
    // SAFETY: an explicit `root` and live `code` bytecode outlive PSO creation.
    unsafe {
        let bytes = std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        let pso: ID3D12PipelineState = host
            .device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: bytes.as_ptr().cast(),
                    BytecodeLength: bytes.len(),
                },
                ..Default::default()
            })
            .unwrap();
        (root, pso)
    }
}

fn red_block(red: u8) -> [u8; 16] {
    // BC7 mode 6 with identical 7-bit endpoints, P bits zero and index zero.
    let r = u128::from(red >> 1);
    ((1u128 << 6) | (r << 7) | (r << 14) | (127u128 << 49) | (127u128 << 56)).to_le_bytes()
}

#[derive(Clone, Default)]
struct TraceCount(Arc<AtomicUsize>);

impl tracing::Subscriber for TraceCount {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == "leonida_gpu::texture_first_use" && *metadata.level() == tracing::Level::INFO
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if self.enabled(event.metadata()) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
#[ignore = "requires a native RTX D3D12 adapter"]
fn rtx_bc7_first_use_fixture() {
    assert!(crate::texture_first_use::enabled(), "set LEONIDA_TEXTURE_FIRST_USE=1");
    let host = host().expect("native D3D12 host");
    // SAFETY: the live selected adapter belongs to this host.
    let desc = unsafe { host.adapter.as_ref().unwrap().GetDesc1() }.unwrap();
    let adapter = String::from_utf16_lossy(&desc.Description);
    let adapter = adapter.trim_end_matches(char::from(0)).trim();
    assert_eq!(desc.VendorId, 0x10de);
    assert_eq!(desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32, 0);
    assert!(adapter.contains("RTX"));
    let driver = host.nvidia_driver_version().unwrap();

    let texture_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 16,
        Height: 16,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_BC7_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        ..Default::default()
    };
    let properties = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let mut native: Option<ID3D12Resource> = None;
    // SAFETY: the descriptors and out pointer are valid through creation.
    unsafe {
        host.device.CreateCommittedResource(
            &properties, D3D12_HEAP_FLAG_NONE, &texture_desc, D3D12_RESOURCE_STATE_COMMON,
            None, &mut native,
        )
    }.unwrap();
    let copy = HostTexture::first_use_fixture(native.unwrap());
    let heap: ID3D12DescriptorHeap = unsafe {
        host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })
    }.unwrap();
    unsafe {
        host.device.CreateShaderResourceView(&copy.texture, None, heap.GetCPUDescriptorHandleForHeapStart());
    }
    let (root, pipeline) = compile_cs(host);
    let (out, mapped) = host.shared_buffer(Pool::ReadBack, 4096).expect("mapped fixture output");
    let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
        Offset: 0,
        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
            Format: DXGI_FORMAT_BC7_UNORM, Width: 16, Height: 16, Depth: 1, RowPitch: 256,
        },
    };
    let count = TraceCount::default();
    let mut generations = Vec::new();
    for (i, red) in [32u8, 160].into_iter().enumerate() {
        let (upload, dst) = host.upload_buffer(Pool::Bind, 1024).expect("mapped upload");
        let block = red_block(red);
        // SAFETY: this is the freshly-mapped upload buffer, kept until the copy completes.
        let bytes = unsafe { std::slice::from_raw_parts_mut(dst, 1024) };
        bytes.fill(0);
        for row in bytes.chunks_exact_mut(256) {
            for target in row[..64].chunks_exact_mut(16) {
                target.copy_from_slice(&block);
            }
        }
        let full = copy.first_use_full_copy(std::iter::once(0));
        assert!(full);
        crate::texevents::queue_first_use_fixture(ObjectUpload {
            host: copy.clone(), buffer: upload, copies: vec![(0, footprint)], full,
        });

        let list = host.new_list().unwrap();
        list.first_use_begin();
        list.first_use_candidate(copy.first_use_id);
        // SAFETY: all resources and the descriptor heap are live through synchronous execute.
        unsafe {
            list.list.ResourceBarrier(&[transition(
                &copy.texture, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            list.list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.list.SetComputeRootSignature(&root);
            list.list.SetPipelineState(&pipeline);
            list.list.SetComputeRootDescriptorTable(0, heap.GetGPUDescriptorHandleForHeapStart());
            list.list.SetComputeRootUnorderedAccessView(1, out.GetGPUVirtualAddress());
            list.list.Dispatch(1, 1, 1);
            list.list.ResourceBarrier(&[transition(
                &copy.texture, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON,
            )]);
        }
        list.first_use_end(true);
        list.close();
        host.execute(&[&list]);
        let read_fence = unsafe { host.fences[0].GetCompletedValue() };
        let observed = unsafe { mapped.cast::<f32>().read_volatile() };
        assert!((observed - f32::from(red) / 255.0).abs() < 0.001, "red {red}, read {observed}");
        unsafe { host.device.GetDeviceRemovedReason() }.unwrap();

        // The second native signal stands in for the present-copy signal.
        // Capture the same production reporting with synthetic DXGI acceptance.
        let present_copy = host.new_list().unwrap();
        present_copy.close();
        let cutoffs = if i == 0 {
            host.execute_present_copy(&present_copy)
        } else {
            let (_, marks) = host.execute_own(&present_copy, std::iter::empty());
            marks
        };
        // Model another sender arriving after the exact present-copy mark
        // was captured. A later signal cannot move the earlier copy mark.
        let other_sender = host.new_list().unwrap();
        other_sender.close();
        host.execute(&[&other_sender]);
        assert!(host.signalled[0].load(Ordering::Acquire) > cutoffs[0]);
        let completed = host.fences.each_ref().map(|f| unsafe { f.GetCompletedValue() });
        let frame = i as u64 + 1;
        let reports = tracing::subscriber::with_default(count.clone(), || {
            crate::texture_first_use::presented(frame, true, cutoffs, completed)
        });
        assert_eq!(reports.len(), 1);
        let proof = reports[0];
        assert_eq!(proof.texture, copy.first_use_id);
        assert_eq!((proof.upload_queue, proof.reading_queue), (0, 0));
        assert!(0 < proof.upload_fence && proof.upload_fence < read_fence);
        assert_eq!(proof.fence, read_fence);
        assert_eq!((proof.present_frame, proof.present_fence), (frame, cutoffs[0]));
        assert!(proof.present_fence > read_fence);
        generations.push(proof.generation);
        println!(
            "texture_first_use BC7 adapter={adapter} driver={driver} red={red} upload_queue=0 upload_fence={} draw_queue=0 draw_fence={} frame={frame} present_fence={} simulated_present=true",
            proof.upload_fence, proof.fence, proof.present_fence,
        );
    }
    assert!(generations[1] > generations[0]);
    assert_eq!(count.0.load(Ordering::Relaxed), 2, "one INFO diagnostic per accepted generation");
}
