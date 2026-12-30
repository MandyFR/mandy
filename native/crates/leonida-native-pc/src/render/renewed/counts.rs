//! How our own programs count in the title's buffers of a format (`shaders/replace/counts.hlsli`, `heap_atomics.hlsli`), through the real compiler and on the card:
//! raw as they are for every other card, and with `TYPED_COUNTS` as Intel's have them. The counts of one thread, one after the other, against the processor's.
//!
//! The programs themselves want waves of 32 lanes, which the software card has not, and rays, so none of the 21 runs here: this is the file they all count by.
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R32_SINT, DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_UINT};

use super::super::pipelines::tests::compiled;
use super::super::testgpu::{Gpu, committed};

const COUNTS: &str = include_str!("../../../../../pack/shaders/replace/counts.hlsli");
const HEAP_ATOMICS: &str = include_str!("../../../../../pack/shaders/replace/heap_atomics.hlsli");

/// Elements of the buffer, and of the one behind it in the heap, which nothing but the raw way of the test's own copy reaches.
const ELEMENTS: u32 = 64;
/// The marks of a typed view of whole numbers, unsigned and signed, and what a raw view has (`SLOT_STRIDES`).
const MARKS: [u32; 3] = [4 | 1 << 31, 4 | 3 << 30, 4];

/// A program that does each of `count` counts (add or the larger; the element; the value), one after the other, and writes what each found.
fn program(typed: bool, count: usize) -> Option<Vec<u8>> {
    // The raw way of `counts.hlsli` looks one place further here: so it shows which way was gone. (No card at hand tells them apart else.)
    const RAW: &str = "RWByteAddressBuffer raw = ResourceDescriptorHeap[slot];";
    assert_eq!(COUNTS.matches(RAW).count(), 1);
    let counts = COUNTS.replace(RAW, "RWByteAddressBuffer raw = ResourceDescriptorHeap[slot + 1u];");
    let atomics = HEAP_ATOMICS.replace("#include \"counts.hlsli\"", &counts);
    assert!(atomics.contains("LEONIDA_NATIVE_COUNT(counted_add"));
    let word = if typed { "#define TYPED_COUNTS\n" } else { "" };
    compiled(
        "cs_6_6",
        &format!(
            "{word}{atomics}
            RWByteAddressBuffer raw_view(uint i) {{ RWByteAddressBuffer r = ResourceDescriptorHeap[i]; return r; }}
            ByteAddressBuffer asked : register(t0);
            RWByteAddressBuffer said : register(u0);
            [RootSignature(\"RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), SRV(t0), SRV(t255, space = 1), UAV(u0)\")] [numthreads(1, 1, 1)] void main() {{
                for (uint n = 0; n < {count}u; ++n) {{
                    uint3 what = asked.Load3(12 * n);
                    uint was;
                    HEAP_ATOMICS_VIEW view = HEAP_ATOMICS(raw_view, 0u);
                    if (what.x == 0u) view.InterlockedAdd(4 * what.y, what.z, was); else view.InterlockedMax(4 * what.y, what.z, was);
                    said.Store(4 * n, was);
                }}
            }}"
        ),
    )
}

/// Runs it on a buffer seen by a view of `format` (raw where typeless) with `mark`, and another raw one behind it: both at the end, and what was found.
fn counted(gpu: &Gpu, code: &[u8], format: DXGI_FORMAT, mark: u32, asked: &[[u32; 3]]) -> [Vec<u32>; 3] {
    let upload = |words: &[u32]| {
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_UPLOAD, 4 * words.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&buffer, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        buffer
    };
    let written = |words: u32| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 4 * u64::from(words), D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let (list, marks) = (upload(&asked.concat()), upload(&[mark, 4, 0, 0]));
    let (counts, decoy, said) = (written(ELEMENTS), written(ELEMENTS), written(asked.len() as u32));
    // SAFETY: plain creations out of a program that says itself what it binds, all of which is bound; the list has run before what it uses goes.
    unsafe {
        let heap: ID3D12DescriptorHeap = gpu
            .device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 2,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .unwrap();
        let step = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        for (place, buffer, format) in [(0, &counts, format), (1, &decoy, DXGI_FORMAT_R32_TYPELESS)] {
            let flags = if format == DXGI_FORMAT_R32_TYPELESS { D3D12_BUFFER_UAV_FLAG_RAW } else { D3D12_BUFFER_UAV_FLAG_NONE };
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV { NumElements: ELEMENTS, Flags: flags, ..Default::default() } },
            };
            let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + place * step };
            gpu.device.CreateUnorderedAccessView(buffer, None, Some(&desc), at);
        }
        let root: ID3D12RootSignature = gpu.device.CreateRootSignature(0, code).unwrap();
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pipeline: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).unwrap();
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        gpu.run(|l| {
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&root);
            l.SetPipelineState(&pipeline);
            l.SetComputeRootShaderResourceView(0, list.GetGPUVirtualAddress());
            l.SetComputeRootShaderResourceView(1, marks.GetGPUVirtualAddress());
            l.SetComputeRootUnorderedAccessView(2, said.GetGPUVirtualAddress());
            l.Dispatch(1, 1, 1);
        });
    }
    [(&counts, ELEMENTS), (&decoy, ELEMENTS), (&said, asked.len() as u32)]
        .map(|(buffer, words)| gpu.read_buffer(buffer, 0, 4 * u64::from(words)).as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect())
}

/// Through a view marked as one of whole numbers the typed way is gone, unsigned or signed, through any other the raw one, and both leave the memory and give
/// the old values the processor has. Without the word the file is a raw count and nothing else. A count past the end changes nothing in any of them.
#[test]
fn our_own_programs_count_by_the_views_mark() {
    let mut seed = 0x3012u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 9
    };
    let mut asked: Vec<[u32; 3]> = (0..300).map(|_| [next() % 2, next() % ELEMENTS, next()]).collect();
    // (The first past the end, and one far from it. What comes back of those is nobody's to say.)
    asked.extend([[0, ELEMENTS, 77], [1, 5 * ELEMENTS, 77], [0, ELEMENTS - 1, 1]]);
    let mut right = vec![0u32; ELEMENTS as usize];
    let found: Vec<Option<u32>> = asked
        .iter()
        .map(|&[larger, at, value]| {
            let word = right.get_mut(at as usize)?;
            Some(std::mem::replace(word, if larger == 1 { value.max(*word) } else { word.wrapping_add(value) }))
        })
        .collect();
    let none = vec![0u32; ELEMENTS as usize];
    for typed in [true, false] {
        let (Some(gpu), Some(code)) = (Gpu::get(), program(typed, asked.len())) else { return };
        for (format, mark) in [(DXGI_FORMAT_R32_UINT, MARKS[0]), (DXGI_FORMAT_R32_SINT, MARKS[1]), (DXGI_FORMAT_R32_TYPELESS, MARKS[2])] {
            if !typed && format != DXGI_FORMAT_R32_TYPELESS {
                continue;
            }
            let [counts, decoy, said] = counted(&gpu, &code, format, mark, &asked);
            let (here, there) = if typed && format == DXGI_FORMAT_R32_TYPELESS { (&decoy, &counts) } else { (&counts, &decoy) };
            assert!(*here == right && *there == none, "{format:?}, typed {typed}: {counts:x?} and one place further {decoy:x?}");
            for (n, (said, found)) in said.iter().zip(&found).enumerate() {
                assert!(found.is_none_or(|found| *said == found), "{format:?}, typed {typed}: count {n}, {:?}, found {said:x}, not {found:x?}", asked[n]);
            }
        }
        let complaints = gpu.complaints();
        assert!(complaints.is_empty(), "{}", complaints.join(" | "));
    }
}
