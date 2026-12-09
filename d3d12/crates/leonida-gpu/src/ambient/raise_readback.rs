use super::source;
use crate::host::{compile, host, transition};
use std::mem::{size_of, transmute_copy};
use std::ptr::null_mut;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

const PROBE: &str = r#"
ByteAddressBuffer fixture : register(t1);
RWByteAddressBuffer result : register(u0);

[RootSignature("SRV(t1), UAV(u0)")]
[numthreads(1, 1, 1)]
void scrub_probe(uint3 at : SV_DispatchThreadID) {
    float3 value = asfloat(fixture.Load3(at.x * 12));
    float3 legacy = any((asuint(value) & 0x7f800000u) == 0x7f800000u) ? 0.0 : max(value, 0.0);
    float3 cleaned = clean_light(value);
    uint offset = at.x * 32;
    result.Store3(offset, asuint(legacy));
    result.Store3(offset + 12, asuint(cleaned));
    result.Store2(offset + 24, uint2(pack(legacy), pack(cleaned)));
}
"#;

#[test]
#[ignore = "requires a D3D12 device"]
fn raise_preserves_other_channels() {
    let normal = [0.125_f32.to_bits(), 0.5_f32.to_bits(), 2.0_f32.to_bits()];
    let bad_channels = [0x7fc0_0001, f32::INFINITY.to_bits(), f32::NEG_INFINITY.to_bits(), (-1.0_f32).to_bits()];
    let mut inputs = vec![normal, [0.0_f32.to_bits(), 1.0_f32.to_bits(), 4.0_f32.to_bits()]];
    let mut expected = inputs.clone();
    for bad in bad_channels {
        for lane in 0..3 {
            let mut input = normal;
            input[lane] = bad;
            inputs.push(input);
            let mut clean = normal;
            clean[lane] = 0;
            expected.push(clean);
        }
    }

    let host = host().expect("D3D12 test device");

    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4};
    // SAFETY: the live device LUID selects the same adapter that runs the fixture.
    let adapter = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI factory");
        factory.EnumAdapterByLuid::<IDXGIAdapter1>(host.device.GetAdapterLuid())
            .expect("test device adapter").GetDesc1().expect("test adapter description")
    };
    let software = adapter.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    let want_warp = cfg!(feature = "diagnostics") && crate::switch::on("LEONIDA_D3D12_WARP");
    assert_eq!(software, want_warp, "actual test adapter class");
    eprintln!("readback adapter vendor={:#06x} software={software}", adapter.VendorId);
    let shader = compile(&(source("LIGHT_TEST", [false; 5]) + PROBE), s!("scrub_probe"), s!("cs_5_1"))
        .expect("ambient cleanup probe shader");
    let input_bytes = (inputs.len() * size_of::<[u32; 3]>()) as u64;
    let output_bytes = (inputs.len() * size_of::<[u32; 8]>()) as u64;
    let (upload, mapped) = host.upload_buffer(input_bytes).expect("fixture upload");
    let output = host.uav_buffer(output_bytes).expect("fixture UAV");
    let readback = host.read_back_buffer(output_bytes).expect("fixture readback");
    let list = host.new_list().expect("fixture command list");
    // SAFETY: the upload and all recording arguments stay live until the list finishes.
    unsafe {
        mapped.copy_from_nonoverlapping(inputs.as_ptr().cast::<u8>(), input_bytes as usize);
        let root: Option<ID3D12RootSignature> =
            Some(host.device.CreateRootSignature(0, &shader).expect("probe root signature"));
        let pipeline: ID3D12PipelineState = host.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: shader.as_ptr().cast(), BytecodeLength: shader.len() },
            ..Default::default()
        }).expect("probe pipeline");
        let commands = &list.list;
        commands.ResourceBarrier(&[transition(&output, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
        commands.SetComputeRootSignature(root.as_ref().unwrap());
        commands.SetPipelineState(&pipeline);
        commands.SetComputeRootShaderResourceView(0, upload.GetGPUVirtualAddress());
        commands.SetComputeRootUnorderedAccessView(1, output.GetGPUVirtualAddress());
        commands.Dispatch(inputs.len() as u32, 1, 1);
        commands.ResourceBarrier(&[transition(&output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        commands.CopyBufferRegion(&readback, 0, &output, 0, output_bytes);
        list.close();
        host.execute(&[&list]);
    }
    let mut mapped = null_mut();
    let range = D3D12_RANGE { Begin: 0, End: output_bytes as usize };
    // SAFETY: the command list's fence completed, and we read only the bytes we copied.
    let actual = unsafe {
        readback.Map(0, Some(&range), Some(&mut mapped)).expect("map fixture readback");
        assert!(!mapped.is_null());
        let rows = std::slice::from_raw_parts(mapped.cast::<[u32; 8]>(), inputs.len()).to_vec();
        readback.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        rows
    };

    for (i, ((input, clean), row)) in inputs.iter().zip(&expected).zip(&actual).enumerate() {
        let legacy = if input.iter().any(|bits| bits & 0x7f80_0000 == 0x7f80_0000) { [0; 3] } else { *clean };
        assert_eq!(&row[..3], &legacy, "legacy control {i}: {input:08x?}");
        assert_eq!(&row[3..6], clean, "cleanup {i}: {input:08x?}");
        if legacy == *clean {
            assert_eq!(row[6], row[7], "packed control {i}: {input:08x?}");
        } else {
            assert_eq!(row[6], 0, "legacy black output {i}");
            for (lane, bits) in clean.iter().enumerate() {
                let mantissa = (row[7] >> (9 * lane)) & 0x1ff;
                assert_eq!(mantissa == 0, *bits == 0, "packed channel {lane} in case {i}");
            }
        }
    }
    eprintln!("ambient cleanup: {} GPU-readback vectors, with production R9G9B9E5 packing", actual.len());
}
