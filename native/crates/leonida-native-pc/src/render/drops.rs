//! Drops of rain with far fewer small crosses: DLSS gets how the points of the picture moved with each drop going as what is around it does.
//!
//! The engine draws a drop with the way it fell, from a few points to hundreds of them in a frame, on lone points of a picture that may stand still.
//! Models J and K look for each of them where it says it was and leave small crosses, dark and light, on whatever is behind: the sky, a white car, the
//! ground. The rule is in `shaders/drops.hlsl`. Model M has no such crosses and gets the engine's own. While no drops fall there is nothing to do, whoever
//! chose the weather; where that is not known, it is done. The program is made beside the game as soon as DLSS has such a model, for no frame waits for
//! it: rain that falls before it is there leaves its crosses. The texture DLSS gets goes back once it is dry, or when the engine ends its upscaler.
//!
//! Only DLSS gets this (Ray Reconstruction, FSR and XeSS have the engine's own), and nothing else does: the engine's texture is not written, and generated
//! frames are made from that. `LEONIDA_NATIVE_DLSS_DROPS=0`: DLSS has the engine's own too.
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::left::Left;
use super::passes::{Is, Pass, Seen, texture, turn};

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/drops.dxil"));
/// The last drops are down so long after it has stopped to rain.
const LAST: Duration = Duration::from_secs(3);
/// After a texture could not be made, how long before another try: not once a frame.
const TEXTURE_AGAIN: Duration = Duration::from_secs(10);

#[derive(Default)]
enum Program {
    #[default]
    NotAsked,
    /// A thread makes it.
    Comes,
    There(Pass),
    Refused,
}

/// What DLSS gets, and what it was made for.
struct Ours {
    texture: ID3D12Resource,
    of: ([u32; 2], DXGI_FORMAT),
}

#[derive(Default)]
struct All {
    program: Program,
    ours: Option<Ours>,
    /// When drops were last known to fall.
    fell: Option<Instant>,
    /// When making the texture last failed; another try waits for [`TEXTURE_AGAIN`].
    texture_at: Option<Instant>,
}

impl All {
    fn refuse(&mut self, why: &str) {
        tracing::warn!("PC renderer: rain may leave small crosses with DLSS until the next start: {why}");
        self.program = Program::Refused;
    }

    /// Whether another try at the texture is due at `now`: at once until a try fails, then no more often than [`TEXTURE_AGAIN`].
    fn texture_due(&self, now: Instant) -> bool {
        self.texture_at.is_none_or(|at| now.saturating_duration_since(at) >= TEXTURE_AGAIN)
    }

    /// The texture was made: the pause is over.
    fn texture_made(&mut self) {
        self.texture_at = None;
    }

    /// The texture was not made. Unlike the program itself, that may pass, so the program is not refused; another try waits for [`TEXTURE_AGAIN`].
    fn texture_failed(&mut self, now: Instant, why: &str) {
        if self.texture_at.is_none() {
            tracing::warn!("PC renderer: rain may leave small crosses with DLSS for a while: its texture could not be made ({why}); it is tried again later");
        }
        self.texture_at = Some(now);
    }

    /// The texture is not wanted now.
    fn leave(&mut self) {
        LEFT.put(self.ours.take());
    }
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Ours {}
// SAFETY: as above.
unsafe impl Send for All {}

static ALL: Mutex<Option<All>> = Mutex::new(None);

/// Those that lists on their way may still use.
static LEFT: Left<Ours> = Left::new("rain");

/// The engine ends its upscaler: the next one may not come by here.
pub(super) fn leave() {
    if let Some(all) = super::dlss::held(&ALL).as_mut() {
        all.leave();
    }
}

/// Those the card is through with go.
pub(super) fn sweep() {
    drop(LEFT.done());
}

pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_DLSS_DROPS"))
}

/// Whether DLSS is to get ours: Super Resolution with a model that makes crosses of them, from ways that are kept at the size of what is drawn.
pub(super) fn wanted(rays: bool, at_output: bool, crosses: bool) -> bool {
    !rays && !at_output && crosses && on()
}

/// Whether there may be drops in the picture: they fall, fell so long ago (`since`), or nobody knows. (Indoors they still count as falling.)
fn may_be_there(fall: Option<bool>, since: Option<Duration>) -> bool {
    fall != Some(false) || since.is_some_and(|since| since < LAST)
}

/// [`may_be_there`] for this frame, by the game's own weather, if ours is `wanted` at all. If so the program is made ready, whatever the weather.
pub(super) fn rains(device: &ID3D12Device, wanted: bool) -> bool {
    let fall = if wanted { leonida_native_usual::drops_fall() } else { Some(false) };
    let now = Instant::now();
    let mut all = super::dlss::held(&ALL);
    let all = all.get_or_insert_default();
    if wanted {
        soon(device, all);
    }
    if fall == Some(true) {
        all.fell = Some(now);
    }
    let rains = wanted && may_be_there(fall, all.fell.map(|fell| now.saturating_duration_since(fell)));
    if !rains {
        all.leave();
    }
    rains
}

/// The program is made on a thread of its own, once.
fn soon(device: &ID3D12Device, all: &mut All) {
    if !matches!(all.program, Program::NotAsked) {
        return;
    }
    all.program = Program::Comes;
    let device = device.clone();
    let makes = move || {
        let made = Pass::new(&device, PROGRAM, 6, 1, 1);
        let mut all = super::dlss::held(&ALL);
        let all = all.get_or_insert_default();
        match made {
            Ok(pass) => all.program = Program::There(pass),
            Err(why) => all.refuse(&why),
        }
    };
    if let Err(why) = std::thread::Builder::new().name("pc-drops".into()).spawn(makes) {
        all.refuse(&format!("no thread to make its program: {why}"));
    }
}

/// Records it into `list`, which is open, if the program is there. The texture DLSS is to get in the place of `ways`, at home as `ways` is; none: that one.
/// (`scale`: what a way is times to be in points of the picture, `render`: the part of the textures that is the picture.)
pub(super) fn record(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList7,
    ways: Seen,
    scale: [f32; 2],
    render: [u32; 2],
) -> Option<ID3D12Resource> {
    let mut all = super::dlss::held(&ALL);
    let all = all.get_or_insert_default();
    if !matches!(all.program, Program::There(_)) {
        return None;
    }
    // SAFETY: a plain question.
    let desc = unsafe { ways.0.GetDesc() };
    let of = ([desc.Width as u32, desc.Height], ways.1);
    if !all.ours.as_ref().is_some_and(|ours| ours.of == of) {
        all.leave();
        let now = Instant::now();
        if !all.texture_due(now) {
            return None;
        }
        match texture(device, of.0, of.1) {
            Ok(texture) => {
                all.texture_made();
                all.ours = Some(Ours { texture, of });
            }
            Err(why) => {
                all.texture_failed(Instant::now(), &why);
                return None;
            }
        }
    }
    let (Program::There(pass), Some(ours)) = (&mut all.program, &all.ours) else { return None };
    let [x, y] = scale.map(|s| if s == 0.0 { 1.0 } else { s }.to_bits());
    turn(list, ways.0, Is::Home, Is::Read);
    turn(list, &ours.texture, Is::Home, Is::Written);
    pass.run(device, list, &[render[0], render[1], of.0[0], of.0[1], x, y], &[Some(ways)], &[(&ours.texture, of.1)], of.0.map(|n| n.div_ceil(8)));
    turn(list, &ours.texture, Is::Written, Is::Home);
    turn(list, ways.0, Is::Read, Is::Home);
    Some(ours.texture.clone())
}

#[cfg(test)]
#[path = "drops_tests.rs"]
mod tests;
