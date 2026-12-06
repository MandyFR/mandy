//! Leonida: our overlays (the F3 pill and panel, the F1 menu, the trainer menu, what the Lua mods draw) on a layer
//! of their own while frames are generated, so that frame generation does not move them with the scene.
//!
//! Drawn into the swap chain's buffer, they were part of the picture frame generation makes its frames from: a
//! generated frame blended them between two places and two contents (the pill's numbers, the menu's band) and they
//! ghosted and smeared, the title's interface being kept apart by the picture without it (`crate::fsr`,
//! `crate::fg`) but ours not. With `LEONIDA_HUD_AFTER_FG` (on; `0`: drawn into the buffer as before), while
//! generation may run they are drawn onto a transparent layer the size of the swap chain's buffer instead
//! (premultiplied alpha, as they are blended), and then:
//!
//! - FSR 3/4 frame generation (FidelityFX's swap chain): the layer is registered with the swap chain as its
//!   interface (`ffxConfigureDescFrameGenerationSwapChainRegisterUiResourceDX12`, premultiplied, copied by the swap
//!   chain at the present), which lays it over every frame it shows, made and rendered, after generation. On a
//!   present without generation the layer is laid over the buffer here, as before.
//! - DLSS Frame Generation (Streamline): its proxy shows the buffer as it is, so the layer is laid over the buffer
//!   here, and where no picture without the interface is tagged for the present it is tagged as the interface's
//!   colour and alpha (`kBufferTypeUIColorAndAlpha`). Where one is tagged (Series X's copy in front of the title's
//!   interface), our overlays are already in the buffer and not in that picture: DLSS-G keeps them apart with the
//!   title's interface.
//! - Without frame generation, and with the classic look (`LEONIDA_PANEL_STYLE=classic`, opaque boxes in the
//!   buffer's own format): drawn into the buffer as before.

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Host, HostList, transition, trainer};

/// `LEONIDA_HUD_AFTER_FG` (on; `0` off), read once.
pub(super) fn switch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switch_on(std::env::var("LEONIDA_HUD_AFTER_FG").ok().as_deref()))
}

/// [`switch`] from its value: on unless it says `0`.
fn switch_on(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// Where our overlays go this present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Path {
    /// Into the swap chain's buffer, as before.
    Buffer,
    /// Onto the layer, handed to FidelityFX's swap chain (laid over the buffer here when it is not taken).
    Fsr,
    /// Onto the layer, laid over the buffer here and tagged for DLSS-G.
    Dlss,
}

/// The path for a present: the switch, the classic look, FidelityFX's swap chain having the presents, and DLSS-G
/// generating.
pub(super) fn path(switch: bool, classic: bool, fsr_swap_chain: bool, dlss_generating: bool) -> Path {
    if !switch || classic {
        Path::Buffer
    } else if fsr_swap_chain {
        Path::Fsr
    } else if dlss_generating {
        Path::Dlss
    } else {
        Path::Buffer
    }
}

/// The layer's format for a swap chain buffer of `back`: the buffer's own where its alpha has 8 bits or more, else
/// (10-bit colour, 2-bit alpha, which would band the overlays' edges and which DLSS-G refuses for the interface)
/// half floats.
pub(super) fn layer_format(back: DXGI_FORMAT) -> DXGI_FORMAT {
    match back {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R16G16B16A16_FLOAT => back,
        _ => DXGI_FORMAT_R16G16B16A16_FLOAT,
    }
}

/// Layers taken in turn: one is drawn while the swap chains still read the ones before (FidelityFX copies it at
/// the present, Streamline reads its tag through the present).
const TURNS: usize = 3;

/// One layer and the view the blit reads it through (in a heap of its own, kept by the lists that use it).
struct Sheet {
    texture: ID3D12Resource,
    view: ID3D12DescriptorHeap,
}

/// The layers of a presenter.
pub(super) struct Layer {
    sheets: Vec<Sheet>,
    size: (u32, u32),
    format: DXGI_FORMAT,
    turn: usize,
    blit: trainer::Blit,
    /// It could not be made or drawn: the overlays go into the buffer for the rest of the run.
    failed: bool,
}

// SAFETY: free-threaded D3D12 objects, used under the presenter's lock.
unsafe impl Send for Layer {}

/// The state a layer is left in between presents (what the swap chains read it in).
pub(super) const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;

impl Layer {
    pub(super) fn new() -> Layer {
        Layer { sheets: Vec::new(), size: (0, 0), format: DXGI_FORMAT_UNKNOWN, turn: 0, blit: trainer::Blit::default(), failed: false }
    }

    /// The next layer for a buffer of `size` and format `back`, cleared on `list` and left in the copy-destination
    /// state (what the overlays take and leave their target in); `None` once the layers cannot be made.
    pub(super) fn begin(&mut self, host: &Host, list: &HostList, size: (u32, u32), back: DXGI_FORMAT) -> Option<ID3D12Resource> {
        if self.failed {
            return None;
        }
        let format = layer_format(back);
        if self.sheets.is_empty() || self.size != size || self.format != format {
            // (Lists that used the old ones keep them until they have run.)
            self.sheets = match (0..TURNS).map(|_| sheet(&host.device, size, format)).collect::<Option<Vec<_>>>() {
                Some(s) => s,
                None => {
                    tracing::warn!(?size, format = format.0, "our overlays' layer could not be made; they are drawn into the picture under frame generation");
                    self.failed = true;
                    return None;
                }
            };
            (self.size, self.format, self.turn) = (size, format, 0);
            tracing::info!(?size, format = format.0, "our overlays are drawn on a layer of their own under frame generation (LEONIDA_HUD_AFTER_FG=0: into the picture)");
        }
        self.turn = (self.turn + 1) % self.sheets.len();
        let texture = self.sheets[self.turn].texture.clone();
        list.keep(&texture);
        // SAFETY: an open list; the layer is in `READ` between presents.
        unsafe {
            list.list.ResourceBarrier(&[transition(&texture, READ, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            list.list.ClearRenderTargetView(host.rtv(Some(&texture), None), &[0.0; 4], None);
            list.list.ResourceBarrier(&[transition(&texture, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST)]);
        }
        Some(texture)
    }

    /// The overlays are drawn onto `layer` ([`Layer::begin`]'s): back to [`READ`].
    pub(super) fn end(&self, list: &HostList, layer: &ID3D12Resource) {
        // SAFETY: an open list; the overlays leave their target in the copy-destination state.
        unsafe { list.list.ResourceBarrier(&[transition(layer, D3D12_RESOURCE_STATE_COPY_DEST, READ)]) };
    }

    /// Lays `layer` (in [`READ`]) over `back`, a swap chain buffer of `size` and `format` in `state`, left in it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lay_over(
        &mut self,
        host: &Host,
        list: &HostList,
        layer: &ID3D12Resource,
        back: &ID3D12Resource,
        size: (u32, u32),
        format: DXGI_FORMAT,
        state: D3D12_RESOURCE_STATES,
    ) {
        let Some(sheet) = self.sheets.iter().find(|s| s.texture == *layer) else { return };
        let view = sheet.view.clone();
        // Not the title's: the frame recorder leaves it out.
        #[cfg(feature = "diagnostics")]
        let _ours = crate::replay::record::unrecorded();
        // SAFETY: an open list; `back` is in `state`.
        unsafe { list.list.ResourceBarrier(&[transition(back, state, D3D12_RESOURCE_STATE_RENDER_TARGET)]) };
        let target = host.rtv(Some(back), None);
        let drawn = self.blit.record(&host.device, &list.list, &|object| list.keep(object), (layer, &view), target, size, format);
        // SAFETY: as above.
        unsafe { list.list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_RENDER_TARGET, state)]) };
        if let Err(e) = drawn {
            tracing::warn!(error = %e, "our overlays' layer could not be laid over the picture; they are drawn into it from now on");
            self.failed = true;
        }
    }
}

/// A transparent layer of `size` and `format` in [`READ`], and its view.
fn sheet(device: &ID3D12Device, (width, height): (u32, u32), format: DXGI_FORMAT) -> Option<Sheet> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width.max(1)),
        Height: height.max(1),
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let clear = D3D12_CLEAR_VALUE { Format: format, Anonymous: D3D12_CLEAR_VALUE_0 { Color: [0.0; 4] } };
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture, a heap of one view and that view.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, READ, Some(&clear), &mut texture).ok()?;
        let texture = texture?;
        let view: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 1,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .ok()?;
        device.CreateShaderResourceView(&texture, None, view.GetCPUDescriptorHandleForHeapStart());
        Some(Sheet { texture, view })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_on_unless_zero() {
        for on in [None, Some(""), Some("1"), Some("yes")] {
            assert!(switch_on(on), "{on:?}");
        }
        assert!(!switch_on(Some("0")));
        assert!(!switch_on(Some(" 0 ")));
    }

    #[test]
    fn the_layer_is_used_only_under_frame_generation() {
        // Off, or the classic look: into the buffer whatever runs.
        for (fsr, dlss) in [(false, false), (true, false), (false, true), (true, true)] {
            assert_eq!(path(false, false, fsr, dlss), Path::Buffer);
            assert_eq!(path(true, true, fsr, dlss), Path::Buffer);
        }
        assert_eq!(path(true, false, false, false), Path::Buffer);
        assert_eq!(path(true, false, true, false), Path::Fsr);
        assert_eq!(path(true, false, false, true), Path::Dlss);
        // (The two do not run together; FidelityFX's swap chain would have the presents.)
        assert_eq!(path(true, false, true, true), Path::Fsr);
    }

    #[test]
    fn the_layer_has_an_alpha_of_eight_bits_or_more() {
        assert_eq!(layer_format(DXGI_FORMAT_R8G8B8A8_UNORM), DXGI_FORMAT_R8G8B8A8_UNORM);
        assert_eq!(layer_format(DXGI_FORMAT_B8G8R8A8_UNORM), DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(layer_format(DXGI_FORMAT_R16G16B16A16_FLOAT), DXGI_FORMAT_R16G16B16A16_FLOAT);
        assert_eq!(layer_format(DXGI_FORMAT_R10G10B10A2_UNORM), DXGI_FORMAT_R16G16B16A16_FLOAT);
    }
}
