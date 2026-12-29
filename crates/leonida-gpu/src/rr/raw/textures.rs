//! The textures of ours the raw reflections need ([`super`]): one of each for every frame of a size, on
//! one queue, in [`hit::REST`] between passes. Made where a frame that is raw first needs one, and let
//! go when they are not raw any more; none is ever made otherwise.

use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::rr::hit::{self, Copied};
use crate::rr::pool::{Kind, Slot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Which {
    /// How far the scene's rays went, and the water's.
    Scene,
    Water,
    /// The panes of glass, and how far theirs went.
    Panes,
    PaneRays,
    /// The scene's light between its two averages, as the title packs it.
    Average,
}

pub(super) const ALL: [Which; 5] = [Which::Scene, Which::Water, Which::Panes, Which::PaneRays, Which::Average];

impl Which {
    /// Its format, and the bytes of a pixel.
    fn format(self) -> (DXGI_FORMAT, u64) {
        if matches!(self, Which::Panes | Which::Average) { (DXGI_FORMAT_R32_UINT, 4) } else { (DXGI_FORMAT_R16_FLOAT, 2) }
    }
}

pub(super) struct Textures([Option<Copied>; ALL.len()]);

impl Textures {
    pub(super) const fn new() -> Self {
        Textures([const { None }; ALL.len()])
    }

    /// The texture `which` for a frame of `size`, made with `make` if there is none like it; none, and
    /// nothing made, where the frame is not raw (`live`).
    pub(super) fn take(
        &mut self,
        live: bool,
        which: Which,
        size: [u32; 2],
        make: impl FnOnce(Kind) -> Option<ID3D12Resource>,
    ) -> Option<Copied> {
        if !live {
            return None;
        }
        let kind = Kind { size, format: which.format().0 };
        let held = &mut self.0[which as usize];
        if held.as_ref().is_none_or(|t| t.kind != kind) {
            // (The old one first: its memory goes once the lists that name it have run.)
            *held = None;
            *held = Some(Arc::new(Slot { kind, of: make(kind)? }));
        }
        held.clone()
    }

    pub(super) fn held(&self, which: Which, size: [u32; 2]) -> Option<Copied> {
        self.0[which as usize].clone().filter(|t| t.kind.size == size)
    }

    pub(super) fn bytes(&self) -> u64 {
        let of = |which: Which| {
            let size = self.0[which as usize].as_ref()?.kind.size;
            Some(u64::from(size[0]) * u64::from(size[1]) * which.format().1)
        };
        ALL.into_iter().filter_map(of).sum()
    }

    /// Lets go of them all; a list that names one holds its own share.
    pub(super) fn clear(&mut self) -> [Option<Copied>; ALL.len()] {
        std::mem::replace(&mut self.0, [const { None }; ALL.len()])
    }
}

static TEXTURES: Mutex<Textures> = Mutex::new(Textures::new());

fn textures() -> std::sync::MutexGuard<'static, Textures> {
    TEXTURES.lock().unwrap_or_else(|e| e.into_inner())
}

/// [`Textures::take`] of the run's, for the frame being recorded.
pub(super) fn take(which: Which, size: [u32; 2]) -> Option<Copied> {
    textures().take(super::live(), which, size, |kind| {
        let device = &crate::host::host()?.device;
        let made = made(device, kind)?;
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
        Some(made)
    })
}

/// A texture of `kind` that passes write.
pub(super) fn made(device: &ID3D12Device, kind: Kind) -> Option<ID3D12Resource> {
    hit::texture(device, kind, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, hit::REST)
}

/// The run's texture `which`, if there is one of `size`.
pub(super) fn held(which: Which, size: [u32; 2]) -> Option<Copied> {
    textures().held(which, size)
}

/// The bytes of the card the run's take.
pub(super) fn bytes() -> u64 {
    textures().bytes()
}

/// Lets go of the run's.
pub(super) fn release() {
    let mut textures = textures();
    let mb = textures.bytes() >> 20;
    let old = textures.clear();
    drop(textures);
    if old.iter().any(Option::is_some) {
        drop(old);
        tracing::info!(mb, "raw reflections: the memory of their textures is given back");
    }
}
