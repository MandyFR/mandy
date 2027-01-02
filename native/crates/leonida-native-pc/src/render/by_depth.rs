//! Pixels that a program leaves out, on AMD's RX 7000 cards.
//!
//! Such a card stops for good, once in some minutes or hours, at a draw of a mesh program whose pixel program leaves pixels out and reads many values:
//! no address it could not read, and nothing comes back until Windows takes the device away (0x887A0006). `discard` and a coverage of nothing both
//! stop it; a program that gives the pixels it drops a depth of 0, which the test against the depth throws away, does not. (By players' reports to an
//! earlier port; no such card was at hand here. NOTICE.md.)
//!
//! So a pack for these cards has such a form of the seven pixel programs they were seen to stop in, scenery that fades from one level of detail to the
//! next, and of two more that such a card was lost in (`leonida_native_pack::BY_DEPTH`, `emit::with_kills_by_depth`), and it stands in the place of the usual one behind a mesh program and where the
//! pipeline allows it ([`fits`]). The test becomes *greater*: where nothing was drawn yet the depth is 0, which *greater or equal* would let pass. A
//! pipeline that only tests and does not write (glass, decals) stays as it is: there surfaces of one depth lie on each other. With *greater* a surface
//! that lies exactly on another one fails the test, so not every program can have this form.
//!
//! `LEONIDA_NATIVE_KILL_BY_DEPTH=0`: the usual forms. No other card's pack has any of these, so there nothing changes.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

use super::desc::{Graphics, Stage};
use super::pack::Pack;
use super::pipelines::{Pixel, Programs};
use super::values;

/// Whether a pixel of depth 0 fails in a pipeline with this state and does nothing there, and would be drawn with its own depth otherwise.
fn fits(g: &Graphics) -> bool {
    let d = &g.depth;
    let tests = d.DepthEnable.as_bool() && d.DepthWriteMask == D3D12_DEPTH_WRITE_MASK_ALL;
    let greater = matches!(d.DepthFunc, D3D12_COMPARISON_FUNC_GREATER | D3D12_COMPARISON_FUNC_GREATER_EQUAL);
    let quiet = !d.StencilEnable.as_bool() || [d.FrontFace, d.BackFace].iter().all(|f| f.StencilDepthFailOp == D3D12_STENCIL_OP_KEEP);
    // (A bias goes on the depth behind the program's back: what a program writes gets none.)
    let r = &g.rasterizer;
    let plain = r.DepthBias == 0 && r.SlopeScaledDepthBias == 0.0;
    let targets = &g.blend.RenderTarget[..if g.blend.IndependentBlendEnable.as_bool() { 8 } else { 1 }];
    let opaque = !g.blend.AlphaToCoverageEnable.as_bool() && targets.iter().all(|t| !t.BlendEnable.as_bool());
    tests && greater && quiet && plain && opaque && g.samples.Count <= 1
}

/// By what `LEONIDA_NATIVE_KILL_BY_DEPTH` says.
fn wanted(said: Option<&str>) -> bool {
    !said.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Puts the form by the depth into `programs` and its test into their state, where the pack has one and both allow it. Whether it did: such a pipeline is
/// kept under another name.
pub(super) fn spare(pack: &Pack, programs: &mut Programs, state: Option<&mut Graphics>) -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    let wanted = *WANTED.get_or_init(|| wanted(std::env::var("LEONIDA_NATIVE_KILL_BY_DEPTH").ok().as_deref()));
    wanted && put(pack, programs, state)
}

/// [`spare`] without its switch. (Which card it is stands in the pack.)
fn put(pack: &Pack, programs: &mut Programs, state: Option<&mut Graphics>) -> bool {
    let (Some(g), Pixel::Of(pixel)) = (state, &mut programs.pixel) else { return false };
    if programs.first.stage != Stage::Mesh || !fits(g) {
        return false;
    }
    let Some(code) = pack.by_depth(pixel.hash, pixel.stage) else { return false };
    // (Beside a mesh program that hands on too much stand the joined forms, of which there are none by the depth.)
    let both = values::handed_on(&programs.first.code).and_then(|handed| Ok((handed, values::taken(&code)?)));
    if !both.is_ok_and(|(handed, taken)| values::misfit(&handed, &taken, true).is_none()) {
        return false;
    }
    static TOLD: AtomicBool = AtomicBool::new(false);
    if !TOLD.swap(true, Relaxed) {
        tracing::info!("PC renderer: pixel {:016x} and its like leave pixels out by their depth: RX 7000 cards stop where they discard them", pixel.hash);
    }
    pixel.code = code;
    g.depth.DepthFunc = D3D12_COMPARISON_FUNC_GREATER;
    true
}

#[cfg(test)]
mod tests;
