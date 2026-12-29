//! Fewer of the white points that flash in what shines (`reflection_sparkles`): before NVIDIA's upscaler gets the picture, a pixel that is suddenly much
//! brighter than it and those around it were is brought down to that. The engine's own upscaler does so by itself, NVIDIA's keeps such points as stars.
//!
//! The rule, its numbers and its program are the usual engine's (`crates/leonida-gpu`, firefly/temporal.rs), as is its switch, off by itself; this is
//! only how it is recorded here. Off, there is nothing of it, and the upscaler gets the engine's picture.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::passes::{Is, Pass, plain, texture, turn};
use crate::classic::firefly::temporal::{self as rule, Clamps};

/// Longer ago than this, what was there before says nothing any more.
const GAP: Duration = Duration::from_millis(250);
/// The card is through with everything recorded so long ago.
const GONE: Duration = Duration::from_secs(5);

/// The player wants fewer of them (none: as the usual engine has it by itself, which is not).
pub(crate) fn ask(on: Option<bool>) {
    rule::ask(on);
}

/// A picture of the engine's for its upscaler.
pub(super) struct Picture<'a> {
    pub(super) colour: (&'a ID3D12Resource, DXGI_FORMAT),
    pub(super) depth: &'a ID3D12Resource,
    pub(super) vectors: &'a ID3D12Resource,
    pub(super) render: [u32; 2],
    pub(super) vectors_scale: [f32; 2],
    pub(super) vectors_at_output: bool,
    pub(super) inverted: bool,
    pub(super) reset: bool,
    pub(super) pre_exposure: f32,
}

struct Kept {
    of: Clamps,
    pass: Pass,
    counts: ID3D12Resource,
    /// What the upscaler gets, and what it was made for.
    ours: ID3D12Resource,
    size: ([u32; 2], DXGI_FORMAT),
    /// What was there before and what is there now, in turn, both to be written.
    history: [ID3D12Resource; 2],
    render: [u32; 2],
    now: usize,
    last: Option<Instant>,
}

#[derive(Default)]
struct All {
    kept: Option<Kept>,
    left: Vec<(Instant, Kept)>,
    refused: bool,
}

static ALL: Mutex<Option<All>> = Mutex::new(None);

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Kept {}

impl Kept {
    fn new(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, of: Clamps, size: ([u32; 2], DXGI_FORMAT), render: [u32; 2]) -> Result<Kept, String> {
        let pass = Pass::with_buffers(device, &rule::code(&of)?, rule::WORDS as u32, 3, 3, [0, 1])?;
        let history = [texture(device, render, DXGI_FORMAT_R32_UINT)?, texture(device, render, DXGI_FORMAT_R32_UINT)?];
        history.iter().for_each(|h| turn(list, h, Is::Home, Is::Written));
        Ok(Kept { of, pass, counts: counts(device)?, ours: texture(device, size.0, size.1)?, size, history, render, now: 0, last: None })
    }
}

/// Room for the two counts its program makes. (Nobody reads them here.)
fn counts(device: &ID3D12Device) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: 256,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.map_err(crate::d3d::err("room for a count"))?;
    made.inspect(|made| super::ours::counted(super::ours::Kind::Programs, made, desc.Width)).ok_or_else(|| "no room for a count".into())
}

/// Records it into `list`, which is open. The texture the upscaler is to get in the place of the engine's, at home; none: the engine's own.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, of: &Picture) -> Option<ID3D12Resource> {
    let wanted = rule::settings();
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if wanted.is_none() && all.is_none() {
        return None;
    }
    let all = all.get_or_insert_default();
    all.left.retain(|(since, _)| since.elapsed() < GONE);
    let Some(clamps) = wanted.filter(|_| !all.refused && !of.vectors_at_output) else {
        all.left.extend(all.kept.take().map(|kept| (Instant::now(), kept)));
        return None;
    };
    // SAFETY: a plain question.
    let desc = unsafe { of.colour.0.GetDesc() };
    let size = ([desc.Width as u32, desc.Height], of.colour.1);
    let render = [0, 1].map(|i| of.render[i].min(size.0[i]).max(1));
    if !all.kept.as_ref().is_some_and(|kept| kept.of == clamps && kept.size == size && kept.render == render) {
        all.left.extend(all.kept.take().map(|kept| (Instant::now(), kept)));
        match Kept::new(device, list, clamps, size, render) {
            Ok(kept) => all.kept = Some(kept),
            Err(why) => {
                tracing::warn!("reflection_sparkles: nothing is done about them until the next start: {why}");
                all.refused = true;
                return None;
            }
        }
    }
    let kept = all.kept.as_mut()?;
    let valid = !of.reset && kept.last.replace(Instant::now()).is_some_and(|last| last.elapsed() <= GAP);
    let marks = if valid { rule::VALID } else { 0 } | if of.inverted { rule::INVERTED } else { 0 };
    let exposure = Some(of.pre_exposure).filter(|e| e.is_finite() && *e > 0.0).unwrap_or(1.0);
    let words = rule::words(&clamps, render, of.vectors_scale.map(|s| if s == 0.0 { 1.0 } else { s }), exposure, marks);
    // SAFETY: plain questions.
    let [depth, vectors] = [of.depth, of.vectors].map(|t| (t, plain(unsafe { t.GetDesc() }.Format)));
    let (before, after) = (&kept.history[kept.now], &kept.history[1 - kept.now]);
    turn(list, &kept.ours, Is::Home, Is::Written);
    // (What the run before wrote is there.)
    kept.history.iter().for_each(|h| turn(list, h, Is::Written, Is::Written));
    let writes = [(&kept.ours, size.1), (before, DXGI_FORMAT_R32_UINT), (after, DXGI_FORMAT_R32_UINT)];
    // SAFETY: a plain question.
    let counts = unsafe { kept.counts.GetGPUVirtualAddress() };
    kept.pass.run_with(device, list, &words, &[Some(of.colour), Some(depth), Some(vectors)], &writes, &[counts], render.map(|n| n.div_ceil(8)));
    turn(list, &kept.ours, Is::Written, Is::Home);
    kept.now = 1 - kept.now;
    Some(kept.ours.clone())
}

#[cfg(test)]
#[path = "sparkles_tests.rs"]
mod tests;
