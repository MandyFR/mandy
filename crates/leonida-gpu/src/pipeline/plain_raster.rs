//! `LEONIDA_MESH_PLAIN_RASTER`: on an RX 7000 under Windows, a mesh pipeline draws without conservative rasterization.
//!
//! The title turns it on for a few of its mesh pipelines (thin things far away, such as power lines). On those cards
//! AMD's driver was seen to hang with it: a player's games on an RX 7900 XT ended after 1 to 7.5 minutes, and one ran for
//! more than two hours without it. Three other ports have it off there. What changes in the picture: a triangle
//! narrower than a pixel is drawn where it covers a pixel's middle alone, so a wire far away is a little thinner.
//!
//! The state is changed before anything of the host's is made of it, so that the pipeline's name on disk says what it is.
//! The title's own key of the pipeline stays, and with it the lists.

use std::borrow::Borrow;
use std::ops::Deref;
use std::sync::Arc;

use leonida_shader::emit::amd::MESH_PLAIN_RASTER;
use windows::Win32::Graphics::Direct3D12::D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF;

use super::Shader;
use super::host::GraphicsState;

/// A state as the title has it, or one of ours in its place.
pub(super) enum State<'a> {
    Title(&'a GraphicsState),
    Ours(Box<GraphicsState>),
}

impl Deref for State<'_> {
    type Target = GraphicsState;
    fn deref(&self) -> &GraphicsState {
        match self {
            State::Title(g) => g,
            State::Ours(g) => g,
        }
    }
}

/// Whether the mesh pipelines are drawn so on this card.
pub(super) fn on() -> bool {
    MESH_PLAIN_RASTER.on()
}

/// The state the pipeline of `shaders` is made with, the title's being `g`.
pub(super) fn state<'a>(shaders: &[Arc<Shader>], g: Option<&'a GraphicsState>) -> Option<State<'a>> {
    state_for(shaders.iter().map(|s| s.stage), g, on())
}

fn state_for<'a>(stages: impl IntoIterator<Item = impl Borrow<str>>, g: Option<&'a GraphicsState>, on: bool) -> Option<State<'a>> {
    let g = g?;
    let conservative = g.rasterizer.ConservativeRaster != D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF;
    if !(on && conservative && stages.into_iter().any(|stage| stage.borrow() == "mesh")) {
        return Some(State::Title(g));
    }
    let mut rasterizer = g.rasterizer;
    rasterizer.ConservativeRaster = D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF;
    // (A mesh pipeline has no input layout: nothing points into the title's names.)
    Some(State::Ours(Box::new(GraphicsState {
        blend: g.blend,
        sample_mask: g.sample_mask,
        rasterizer,
        depth: g.depth,
        depth_bounds: g.depth_bounds,
        inputs: Vec::new(),
        names: Vec::new(),
        strip_cut: g.strip_cut,
        topology: g.topology,
        targets: g.targets,
        depth_format: g.depth_format,
        samples: g.samples,
        title_bias: g.title_bias,
        title_depth: g.title_depth,
    })))
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D12::D3D12_CONSERVATIVE_RASTERIZATION_MODE_ON;

    use super::*;

    fn conservative() -> GraphicsState {
        let mut g = GraphicsState { sample_mask: 0x5a5a, title_bias: 7, ..Default::default() };
        g.rasterizer.ConservativeRaster = D3D12_CONSERVATIVE_RASTERIZATION_MODE_ON;
        g
    }

    #[test]
    fn a_mesh_pipeline_alone_loses_it_and_nothing_else_of_its_state() {
        let title = conservative();
        let ours = state_for(["mesh", "pixel"], Some(&title), true).unwrap();
        assert!(matches!(ours, State::Ours(_)));
        assert_ne!(ours.describe(), title.describe(), "another name on disk");
        let mut back = ours;
        if let State::Ours(g) = &mut back {
            g.rasterizer.ConservativeRaster = D3D12_CONSERVATIVE_RASTERIZATION_MODE_ON;
        }
        assert_eq!(back.describe(), title.describe());
        assert_eq!((back.title_bias, back.title_depth), (title.title_bias, title.title_depth));
    }

    #[test]
    fn every_other_pipeline_keeps_the_titles_own_state() {
        let (title, plain) = (conservative(), GraphicsState::default());
        for (stages, g, on) in [
            (["mesh", "pixel"], &title, false),
            (["vertex", "pixel"], &title, true),
            (["mesh", "pixel"], &plain, true),
        ] {
            assert!(matches!(state_for(stages, Some(g), on), Some(State::Title(same)) if std::ptr::eq(same, g)), "{stages:?} {on}");
        }
        assert!(state_for(["compute"], None, true).is_none());
    }
}
