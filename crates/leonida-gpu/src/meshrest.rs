//! A mesh pipeline is never left bound behind its own dispatches (`LEONIDA_MESH_REST`), on Intel cards under Windows.
//!
//! An Arc B580 stopped (`DXGI_ERROR_DEVICE_HUNG`, a page fault among the driver's own addresses) whenever a mesh
//! pipeline stayed bound on a list while copies, clears, dispatches, barriers or the list's close were recorded behind
//! it. So such a list gets a plain pipeline of ours, a vertex shader alone that nothing is ever drawn with, before
//! anything but state is recorded into it, and the mesh pipeline again before its next dispatch. The picture is the
//! same: what is bound between two pieces of work draws nothing.
//!
//! It is done where every command of a list passes, `crate::barriers::Recorder`: whoever records needs to know nothing of
//! it but to bind a mesh pipeline as one (`Recorder::set_mesh_pipeline`). A run of mesh dispatches with nothing between
//! them keeps its one bind. On any other card no list holds the plain pipeline, and none is made.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// A vertex shader alone, with an empty root signature; its point would lie outside the picture.
const SOURCE: &str = "[RootSignature(\"\")] float4 rest() : SV_Position { return float4(2, 2, 2, 1); }";

/// The plain pipeline, made at the first list; `None` where a mesh pipeline may stay bound, before there is a host, and
/// if it cannot be made (said).
pub(crate) fn pipeline() -> Option<ID3D12PipelineState> {
    static MADE: OnceLock<Option<ID3D12PipelineState>> = OnceLock::new();
    if let Some(made) = MADE.get() {
        return made.clone();
    }
    let host = crate::host::host_if_initialized()?;
    MADE.get_or_init(|| {
        if !crate::arc::switch("LEONIDA_MESH_REST", crate::arc::any) {
            return None;
        }
        match make(&host.device) {
            Ok(made) => {
                tracing::info!("mesh pipelines: none stays bound behind its dispatches (LEONIDA_MESH_REST=0: as other cards)");
                Some(made)
            }
            Err(e) => {
                tracing::warn!(error = %e, "mesh pipelines: no plain pipeline to take their place, they stay bound");
                None
            }
        }
    })
    .clone()
}

/// The plain pipeline on `device`.
pub(crate) fn make(device: &ID3D12Device) -> windows::core::Result<ID3D12PipelineState> {
    let code = crate::host::compile(SOURCE, windows::core::s!("rest"), windows::core::s!("vs_5_1"))?;
    // SAFETY: the bytes live through the calls; `root` outlives the description that borrows it.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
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
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_POINT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        device.CreateGraphicsPipelineState(&desc)
    }
}

/// Mesh pipelines bound, and how often the plain one took the place of one, since the last line.
static COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub(crate) fn bound() {
    COUNTS[0].fetch_add(1, Relaxed);
}

pub(crate) fn rested() {
    COUNTS[1].fetch_add(1, Relaxed);
}

/// The counts a frame, beside the frame rate; nothing where no mesh pipeline was bound this way.
pub(crate) fn log(frames: f64) {
    let [bound, rested] = [&COUNTS[0], &COUNTS[1]].map(|n| n.swap(0, Relaxed) as f64 / frames.max(1.0));
    if bound > 0.0 {
        tracing::debug!("mesh pipelines a frame: {bound:.1} bound, {rested:.1} taken off behind their dispatches");
    }
}
