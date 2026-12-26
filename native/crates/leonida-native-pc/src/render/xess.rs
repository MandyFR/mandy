//! Intel's XeSS in the place of the engine's upscaler: the usual engine's way with the library ([`crate::classic::xess`]), for the pictures the engine
//! hands over in [`super::dlss`].
//!
//! The library (`libxess.dll`, the player's own: `LEONIDA_XESS_PATH`, else the folder `xess` beside `leonida.exe`) is loaded once somebody asks for XeSS
//! by its name, and not before. It wants what it reads and writes as compute programs do, moves nothing itself and keeps nothing alive: what a list
//! uses of it stays until the card is long through ([`leave`]). If it fails once it is given up until the next start, and another does it.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::generate::{self, Generator};
pub(super) use crate::classic::xess::{Given, Upscaler};
use crate::classic::{host, xess};

/// Whether it is to be had.
pub(super) fn there() -> bool {
    xess::ready()
}

/// The player asks for it. (Before there is a card nothing happens: [`install`] sees to it then.)
pub(super) fn asked() {
    xess::asked();
}

/// There is a card, which the usual engine's parts that make something on it are told of; `now`: the player has asked for it already.
pub(super) fn install(device: &ID3D12Device, now: bool) {
    host::is(device);
    // (Settled before there is a window.)
    crate::classic::xefg::latch();
    generate::offered(Generator::Mvfg, Ok(crate::classic::mvfg::MOST));
    if now {
        match xess::prepare() {
            Ok(what) => tracing::info!("XeSS: ready ({what})"),
            Err(why) => tracing::warn!("XeSS: not to be had: {why}"),
        }
    }
}

/// It failed: another does it until the next start.
pub(super) fn give_up(why: &str) {
    xess::give_up(why);
}

/// Why it does nothing though it is asked for, in the words of the usual engine's menu.
pub(crate) fn status() -> Option<String> {
    xess::status()
}

/// The card is through with everything recorded so long ago.
const GONE: Duration = Duration::from_secs(5);
static LEFT: Mutex<Vec<(Instant, Upscaler)>> = Mutex::new(Vec::new());

/// Nobody records with it any more; lists on their way may still use it.
pub(super) fn leave(upscaler: Option<Upscaler>) {
    let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    left.retain(|(since, _)| since.elapsed() < GONE);
    left.extend(upscaler.map(|upscaler| (Instant::now(), upscaler)));
}

/// Records a picture with `with`, or with a new one if that is for other sizes. `flags`: what the engine says of its pictures.
///
/// `textures`: the picture, how it moved, its depth, and where it goes; all of them lie as compute programs read and write them.
pub(super) fn record(list: &ID3D12GraphicsCommandList7, with: &mut Option<Upscaler>, flags: u32, textures: [&ID3D12Resource; 4], given: &Given) -> Result<(), String> {
    if !with.as_ref().is_some_and(|upscaler| upscaler.takes(given)) {
        leave(with.take());
        *with = Some(Upscaler::new(flags, given.render, given.upscale)?);
    }
    with.as_ref().ok_or("it is not made")?.record(list.as_raw(), textures.map(|t| t.as_raw()), given)
}

#[cfg(test)]
mod tests {
    use super::super::fsr::tests::{FLAGS, LARGE, SMALL, a_square_is_made_larger};
    use super::super::testgpu::Gpu;
    use super::*;

    /// Intel's own library, where `LEONIDA_XESS_PATH` names a folder with it: a light square is as sharp and where it was in the larger picture.
    #[test]
    fn the_library_makes_a_picture_larger() {
        if std::env::var_os("LEONIDA_XESS_PATH").is_none() {
            return;
        }
        let Some(gpu) = Gpu::get() else { return };
        host::is(&gpu.device);
        println!("{}", xess::prepare().unwrap());
        assert!(there());
        let mut with = None;
        a_square_is_made_larger(&gpu, &mut |list, [color, depth, vectors, _, _, out], n| {
            let given = Given { jitter: [0.0; 2], vectors_scale: [1.0; 2], render: SMALL, upscale: LARGE, pre_exposure: 1.0, reset: n == 0 };
            record(list, &mut with, FLAGS, [color, vectors, depth, out], &given).unwrap();
        });
    }
}
