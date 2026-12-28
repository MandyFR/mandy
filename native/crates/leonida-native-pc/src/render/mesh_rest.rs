//! No mesh pipeline stays in place behind its draws, on Intel's cards under Windows (`LEONIDA_MESH_REST`, the classic renderer's switch).
//!
//! An Arc B580 stopped (`DXGI_ERROR_DEVICE_HUNG`) where a mesh pipeline was still in place while copies, clears, dispatches, barriers or the end of
//! the list were recorded behind it. So a plain pipeline, a vertex program of ours that nothing is ever drawn with, takes its place before any of
//! those, and the mesh pipeline comes back before its next draw. Mesh draws in a row with nothing between them keep theirs. The picture is the same:
//! what is in place between two pieces of work draws nothing. With other makers' cards there is no plain pipeline, and every list is as it was.
use std::sync::OnceLock;

use super::super::card::{self, Intel};
use super::super::desc::Stage;
use super::*;

fn on() -> bool {
    static ASKED: OnceLock<Option<String>> = OnceLock::new();
    card::for_intel(ASKED.get_or_init(|| std::env::var("LEONIDA_MESH_REST").ok()).as_deref(), Intel::any)
}

/// The plain pipeline; `None` where mesh pipelines may stay, or if it cannot be made (the log says so).
pub(super) fn pipeline(device: &ID3D12Device) -> Option<ID3D12PipelineState> {
    if !on() {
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
    pub(super) fn rest(&mut self) {
        if self.mesh && let Some(open) = &self.open {
            take_off(self.r.mesh_rest.as_ref(), &open.list, &mut self.mesh, &mut self.state);
        }
    }

    /// Whether the pipeline of a draw is put in place behind its barriers ([`Self::emit_for_draw`]), and not with its arguments.
    #[inline]
    pub(super) fn sets_later(&self, made: &Made) -> bool {
        self.r.mesh_rest.is_some() && made.plan.stages.first().is_some_and(|s| s.stage == Stage::Mesh)
    }

    /// Puts the barriers in front of a draw into the list, and then a mesh pipeline in place that must not stand in front of them.
    #[inline]
    pub(super) fn emit_for_draw(&mut self, list: &ID3D12GraphicsCommandList7, made: &Made) {
        if self.mesh && self.tracker.waits() {
            self.rest();
        }
        self.tracker.emit(list);
        if self.sets_later(made)
            && let Some(state) = made.state()
            && self.state != state.as_raw() as usize
        {
            (self.state, self.mesh) = (state.as_raw() as usize, true);
            made.set(list);
        }
    }
}
