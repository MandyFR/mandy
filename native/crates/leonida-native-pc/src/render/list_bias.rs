//! A pipeline's depth bias, set in the list and not made into the pipeline (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! The engine makes a pipeline for every depth bias, clamp and slope it draws a shadow's shape with, twenty for each shape: every level of the shadows'
//! quality has some of its own. They are a quarter of all that draw, and a twentieth of that in shapes. D3D12 takes the three values from the list where a
//! pipeline is made for it (`D3D12_PIPELINE_STATE_FLAG_DYNAMIC_DEPTH_BIAS`, `RSSetDepthBias`), so one of the card's serves all twenty:
//!
//! * [`super::pipelines`] makes, keeps and holds a shape once, with three noughts and the flag, under a name of its own;
//! * [`super::programs`] knows what the engine's object asked for ([`of`]);
//! * [`super::recorder`] tells the list, behind the pipeline. (Setting one sets what it was made with, noughts here. So they follow each time one is set,
//!   and alone where the next object has the same pipeline and other values.)
//!
//! Only a bias with a clamp goes this way: that is every shadow's. Of the others each is the only one of its shape, so there is nothing to share, and what is
//! kept of it stays good.
//!
//! A card or a Windows without it has its pipelines as they were, and so does `LEONIDA_NATIVE_BIAS_IN_LISTS=0`: both kinds have names of their own on disk.
//! (Origin: NOTICE.md.)
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::depth16;
use super::desc::Graphics;

/// The three values as `RSSetDepthBias` takes them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bias {
    bias: f32,
    clamp: f32,
    slope: f32,
}

/// By the bits: what the list was told, not what compares equal.
impl PartialEq for Bias {
    fn eq(&self, other: &Bias) -> bool {
        let bits = |b: &Bias| [b.bias, b.clamp, b.slope].map(f32::to_bits);
        bits(self) == bits(other)
    }
}

/// The bias of a pipeline whose list is to set it. None: it is made into the pipeline.
pub(super) fn of(g: &Graphics) -> Option<Bias> {
    let r = &g.rasterizer;
    let (clamp, slope) = (r.DepthBiasClamp, r.SlopeScaledDepthBias);
    let steps = if depth16::changes(g.depth_format.0 as u32) { depth16::bias(r.DepthBias) } else { r.DepthBias };
    // (Whole numbers a float does not hold would be another bias.)
    let bias = steps as f32;
    let same = f64::from(bias) == f64::from(steps) && clamp.is_finite() && slope.is_finite();
    (clamp != 0.0 && (steps != 0 || slope != 0.0) && same).then_some(Bias { bias, clamp, slope })
}

/// The rasterizer of the pipeline all of them share.
pub(super) fn without(r: D3D12_RASTERIZER_DESC) -> D3D12_RASTERIZER_DESC {
    D3D12_RASTERIZER_DESC { DepthBias: 0, DepthBiasClamp: 0.0, SlopeScaledDepthBias: 0.0, ..r }
}

/// Whether anybody wants it. (What the card can do is another matter: [`on`].)
pub(super) fn wanted() -> bool {
    super::stays_on("LEONIDA_NATIVE_BIAS_IN_LISTS")
}

/// Whether lists set it on this device.
pub(super) fn on(device: &ID3D12Device) -> bool {
    wanted() && can(device)
}

/// What the device says, and whether a list of its really has the call: one that is not there would only be missed at the first shadow.
pub(super) fn can(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
    // SAFETY: a plain query into our own structure; plain creations, gone at the end of this.
    unsafe {
        let asked = device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, (&raw mut options).cast(), size_of_val(&options) as u32);
        if asked.is_err() || !options.DynamicDepthBiasSupported.as_bool() {
            return false;
        }
        let Ok(memory) = device.CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_DIRECT) else { return false };
        let list = device.CreateCommandList::<_, _, ID3D12GraphicsCommandList>(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &memory, None);
        let has = list.is_ok_and(|list| {
            super::ours::recording(&memory, &list);
            list.cast::<ID3D12GraphicsCommandList9>().is_ok() && list.Close().is_ok()
        });
        // (Only behind the list: it does not hold its memory, and under Wine it ends the program to close one whose memory is gone.)
        drop(memory);
        has
    }
}

/// What a recorder has told its list, and the list's interface for it.
#[derive(Default)]
pub(super) struct Told {
    /// Since a pipeline was set last.
    last: Option<Bias>,
    /// (It holds the list, so nobody else's has its address.)
    list: Option<ID3D12GraphicsCommandList9>,
}

impl Told {
    /// A pipeline was set: the list has that one's own values now.
    #[inline]
    pub(super) fn forget(&mut self) {
        self.last = None;
    }

    /// Whether the list holds exactly this.
    #[inline]
    pub(super) fn has(&self, bias: Bias) -> bool {
        self.last == Some(bias)
    }

    /// Tells the list. `false`: it has no such call.
    pub(super) fn tell(&mut self, list: &ID3D12GraphicsCommandList7, bias: Bias) -> bool {
        if self.list.as_ref().is_none_or(|l| l.as_raw() != list.as_raw()) {
            self.list = list.cast().ok();
        }
        let Some(list) = &self.list else { return false };
        // SAFETY: the recorder's own open list.
        unsafe { list.RSSetDepthBias(bias.bias, bias.clamp, bias.slope) };
        self.last = Some(bias);
        true
    }
}

#[cfg(test)]
#[path = "list_bias_tests.rs"]
mod tests;
