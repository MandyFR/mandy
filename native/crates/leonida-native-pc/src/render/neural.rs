//! NVIDIA's neural rendering ("DLSS 5") over the picture DLSS just made: the usual engine's ([`crate::classic::dlssnr`]: when it is made, what it is told,
//! its passes, how it makes way on a full card), recorded where this engine has that picture ([`super::dlss`]).
//!
//! An RTX 50 has it by NVIDIA's own `nvngx_dlssnr.dll`, which the driver's part loads from the folder of the player's DLSS files or the one
//! `LEONIDA_DLSS_NR_DIR` names. An RTX 20, 30 or 40 has it by the library the launcher fetches for them, which NVIDIA did not sign: checked and loaded
//! as the usual engine does, from the folder `LEONIDA_DLSS_NR_COMPAT_DIR` names.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use leonida_native_game::settings::Neural;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::arch::{Arch, arch};
use super::dlss::Ngx;
use super::nvidia_files;
use crate::classic::dlss::{Layout, Ngx as Theirs};
use crate::classic::host::HostList;
use crate::classic::{dlssnr, draw, host};

pub(super) const DLL: &str = "nvngx_dlssnr.dll";

/// The card is through with everything recorded so long ago.
const GONE: Duration = Duration::from_secs(5);
static HELD: Mutex<Vec<(Instant, Box<dyn std::any::Any + Send>)>> = Mutex::new(Vec::new());

/// It stays until the card is through with the list that is recorded now.
pub(crate) fn hold(what: Box<dyn std::any::Any + Send>) {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).push((Instant::now(), what));
}

fn sweep() {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let (stay, go): (Vec<_>, Vec<_>) = std::mem::take(&mut *held).into_iter().partition(|(since, _)| since.elapsed() < GONE);
    *held = stay;
    drop(held);
    // (What goes asks the library, which must find nobody at the list above.)
    drop(go);
}

/// Whether the card is of the series NVIDIA made it for.
pub(crate) fn made_for_it() -> bool {
    arch() == Arch::Blackwell && !crate::panels::on_wine()
}

/// The folder with its library, or the first with DLSS's.
pub(crate) fn folder() -> Option<String> {
    let all = nvidia_files::folders();
    all.iter().find(|f| f.join(DLL).is_file()).or(all.first()).map(|f| f.display().to_string())
}

/// What DLSS made, and of what.
pub(super) struct Picture<'a> {
    /// Where compute programs write it, and where it is left.
    pub(super) output: &'a ID3D12Resource,
    pub(super) depth: &'a ID3D12Resource,
    pub(super) vectors: &'a ID3D12Resource,
    pub(super) render: [u32; 2],
    pub(super) vectors_scale: [f32; 2],
    pub(super) vectors_at_output: bool,
    pub(super) inverted: bool,
    pub(super) hdr: bool,
    pub(super) reset: bool,
}

/// Behind DLSS's in the same list, if the player wants it; if not, what it had of the card goes back. Nobody has the library now.
pub(super) fn record(device: &ID3D12Device, ngx: &Ngx, list: &ID3D12GraphicsCommandList7, of: &Picture) {
    /// Pictures so far: one that does not follow the last begins anew.
    static PICTURES: AtomicU64 = AtomicU64::new(0);
    host::is(device);
    sweep();
    let Ok(list) = list.cast::<ID3D12GraphicsCommandList>() else { return };
    let ngx = Theirs { allocate: ngx.allocate, capability: ngx.able, destroy: ngx.destroy, create: ngx.create, evaluate: ngx.evaluate, release: ngx.release, layout: Layout };
    let inputs = dlssnr::Inputs {
        output: of.output.as_raw(),
        depth: of.depth.as_raw(),
        vectors: of.vectors.as_raw(),
        render: of.render,
        vectors_scale: of.vectors_scale,
        vectors_at_output: of.vectors_at_output,
        depth_inverted: of.inverted,
        hdr: of.hdr,
        reset: of.reset,
        dispatch: PICTURES.fetch_add(1, Relaxed),
    };
    dlssnr::record(&ngx, &HostList::of(list), &mut draw::State, &inputs);
}

/// Whether [`record`] may record anything: it is wanted, and nothing it needs is missing.
pub(super) fn may_record() -> bool {
    !matches!(dlssnr::now(true), dlssnr::Now::Off | dlssnr::Now::Failed)
}

/// The player wants it, or not. (From the next picture on, as all that follows.)
pub(crate) fn ask(on: bool) {
    dlssnr::ask(on);
}

pub(crate) fn ask_strength(of: Neural, value: Option<f64>) {
    let of = match of {
        Neural::Intensity => dlssnr::INTENSITY,
        Neural::Tone => dlssnr::TONE,
        Neural::Structure => dlssnr::STRUCTURE,
        Neural::Skin => dlssnr::SKIN,
    };
    dlssnr::ask_strength(of, value.map(|v| v as f32));
}

pub(crate) use dlssnr::{ask_auto_mask, ask_force, ask_keep_lights, ask_level, ask_local_tone, ask_scale, ask_style};

/// What it does, or why not, and why it runs at a lower level than asked for: in the words of the usual engine's menu.
pub(crate) fn status() -> String {
    dlssnr::status()
}

pub(crate) fn level_status() -> String {
    dlssnr::level_status()
}
