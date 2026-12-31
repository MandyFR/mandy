//! A shadow map as the card is given it, with the title's 16-bit depth and with that depth in 32 bits: on Windows' software
//! card, nobody's own is touched. Each form in a process of its own, for a host decides that once.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use super::*;
use crate::barriers::title_transition;
use crate::draw::State;
use crate::host::host;
use crate::object::This;
use crate::resource::latetwin::device_tests::{Card, DEPTH_WRITE, READ, UNORDERED, clear, copies, held_title_with};
use crate::resource::{family, host_copy, twin_there};

/// One of the sun's in small: four times as high as wide.
const SIZE: [u32; 2] = [64, 256];
const SLICES: u16 = 3;
const FAR: f32 = 1.0;
const MIDWAY: f32 = 0.5;

/// A triangle over the whole of the target, midway into its depth.
const SOURCE: &str = "[RootSignature(\"\")] float4 midway(uint n : SV_VertexID) : SV_Position { \
    return float4(n == 1 ? 3.0 : -1.0, n == 2 ? 3.0 : -1.0, 0.5, 1.0); }";

/// A pipeline of that program alone, as a shadow's: no pixel program, no colour target, the nearer pixel wins, into the
/// depth format `depth`.
fn casts_a_shadow(device: &ID3D12Device, depth: u32) -> (ID3D12RootSignature, ID3D12PipelineState) {
    let code = crate::host::compile(SOURCE, windows::core::s!("midway"), windows::core::s!("vs_5_1")).expect("compiled");
    // SAFETY: the bytes live through the calls; `root` outlives the description that borrows it.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code).expect("a root signature");
        let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            VS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_LESS,
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            DSVFormat: DXGI_FORMAT(depth as i32),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let pipeline = device.CreateGraphicsPipelineState(&desc).expect("a pipeline");
        (root, pipeline)
    }
}

/// The map, its depth view, a pipeline that draws into it and its colour twin are of one family in either form, and what is
/// drawn is in the map and its twin behind the copies both ways.
#[test]
fn a_shadow_map_is_of_one_kind_wherever_it_is_named_and_keeps_what_is_drawn() {
    const CHILD: &str = "LEONIDA_TEST_DEPTH_FORM";
    const NAME: &str = "depth16::device_tests::a_shadow_map_is_of_one_kind_wherever_it_is_named_and_keeps_what_is_drawn";
    if crate::cardwrite::tests::software_adapter().is_none() {
        return;
    }
    let Some(asked) = std::env::var_os(CHILD) else {
        for form in ["0", "1"] {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .envs([(CHILD, form), ("LEONIDA_DEPTH16_AS_32", form)])
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && said.contains("of one kind"), "32 bits: {form}: {said}");
        }
        return;
    };
    crate::host::ON_SOFTWARE.store(true, std::sync::atomic::Ordering::Relaxed);
    let (card, (this, _held)) = (Card::new(), held_title_with(53, SLICES, SIZE, 6));
    assert_eq!(wide(), asked == "1");
    let copy = host_copy(this as This).expect("a host copy").clone();
    let list = host().unwrap().new_list().expect("a list");

    // D16_UNORM, TEXTURE2DARRAY, no flags; mip 0, slice 1, one of them.
    let (view, mut slot) = ([55u32, 4, 0, 0, 1, 1], Box::new([0u64; 14]));
    let handle = slot.as_mut_ptr() as u64;
    crate::descriptor::create_dsv(std::ptr::null(), this as This, &view, handle);
    // SAFETY: a live texture.
    let made = unsafe { copy.texture.GetDesc() }.Format.0 as u32;
    let bound = crate::descriptor::dsv_record(handle).and_then(|r| r.depth_desc()).expect("a view").Format.0 as u32;
    let drawn = crate::pipeline::depth_format_for_test(55);
    assert_eq!((made, bound, drawn), if wide() { (39, 40, 40) } else { (53, 55, 55) }, "the map, its view, a pipeline");
    assert_eq!([bound, drawn].map(family), [made; 2]);

    (0..u32::from(SLICES)).for_each(|slice| clear(&list, &copy, bound as i32, (0, slice), FAR, None));
    copies();
    let mut state = State::default();
    state.set_targets(&list, &[], handle);
    let [width, height] = SIZE;
    let whole = D3D12_VIEWPORT { Width: width as f32, Height: height as f32, MaxDepth: 1.0, ..Default::default() };
    crate::draw::viewports(&list, &[whole]);
    crate::draw::scissors(&list, &[RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 }]);
    let (root, pipeline) = casts_a_shadow(&host().unwrap().device, drawn);
    // SAFETY: an open list with its targets set; the pipeline and its root signature live until it has run.
    unsafe {
        list.list.SetGraphicsRootSignature(&root);
        list.list.SetPipelineState(&pipeline);
        list.list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        list.list.DrawInstanced(3, 1, 0, 0);
    }
    // To its twin, as ahead of a program that writes the map, and back.
    title_transition(&list, this, u32::MAX, DEPTH_WRITE, UNORDERED);
    let twin = twin_there(this as This).expect("its twin").clone();
    // SAFETY: a live texture.
    assert_eq!(unsafe { twin.colour.texture.GetDesc() }.Format.0 as u32, made, "its twin");
    list.list.texture_written(twin.colour.texture.as_raw() as usize);
    title_transition(&list, this, u32::MAX, UNORDERED, READ);
    assert_eq!(copies(), [1, 1]);
    list.close();
    card.run(list.list.to_send().expect("a list to send"));

    let texel = |t: [u8; 4]| if wide() { f32::from_le_bytes(t) } else { f32::from(u16::from_le_bytes([t[0], t[1]])) / 65535.0 };
    for (what, texture, rest) in [("the map", &copy.texture, None), ("its twin", &twin.colour.texture, Some(D3D12_RESOURCE_STATE_UNORDERED_ACCESS))] {
        let slices: Vec<f32> = card.texels(texture, 0, usize::from(SLICES), rest).into_iter().map(texel).collect();
        assert!(slices.iter().zip([FAR, MIDWAY, FAR]).all(|(a, b)| (a - b).abs() < 1e-4), "{what}: {slices:?}");
    }
    eprintln!("of one kind");
}
