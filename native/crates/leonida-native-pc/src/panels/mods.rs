//! What the Lua mods draw over the picture, and what of this engine they may set: the usual engine's drawing (`leonida-menu`, `overlay.rs`), which their own
//! thread has painted already.
use std::path::PathBuf;
use std::sync::Arc;

use leonida_native_menu::trainer::{knobs, overlay};

use super::Pane;
use crate::render::pictures;
use crate::settings;

/// Before the game asks for its first key.
pub(super) fn install() {
    // (Keys a mod holds down for the game.)
    leonida_native_input::beside::also_holds(knobs::injected_keys);
    knobs::FPS_CAP.provide(cap, set_cap);
    // (By themselves they would go beside the game's program, in the cache: to where the key's go instead.)
    const FOLDER: &str = "LEONIDA_SCREENSHOTS";
    if let Some(folder) = crate::screenshot::folder().filter(|_| std::env::var_os(FOLDER).is_none()) {
        // SAFETY: on Windows the environment is the system's, which locks it for every reader and writer.
        unsafe { std::env::set_var(FOLDER, folder) };
    }
    knobs::provide_screenshots();
}

/// They draw something now.
pub(super) fn draw() -> bool {
    knobs::work() & knobs::LUA_DRAW != 0
}

const CAP: &str = "frame_rate";
/// What the settings say for no cap.
const NONE: f64 = 1000.0;

fn cap() -> knobs::Cap {
    match settings::wanted_by_name(CAP) {
        None => knobs::Cap::Title,
        Some(n) if n >= NONE => knobs::Cap::Unlimited,
        Some(n) => knobs::Cap::Fps(n as u32),
    }
}

/// Until the game ends, as with the usual engine. One of the caps there are.
fn set_cap(cap: knobs::Cap) -> Result<(), String> {
    match cap {
        knobs::Cap::Title => settings::try_out(CAP, "default"),
        knobs::Cap::Unlimited => settings::try_out(CAP, "unlimited"),
        knobs::Cap::Fps(n) => settings::try_out(CAP, &n.to_string()),
    }
}

/// Their drawing as the panels' thread has shown it last.
#[derive(Default)]
pub(super) struct Shown {
    last: (u64, [u32; 2]),
    /// Pictures of the window they (or the trainer) asked for, until each is there.
    pictures: Vec<PathBuf>,
}

impl Shown {
    /// Passes on what is asked for, and says how it went.
    pub(super) fn screenshots(&mut self) {
        if knobs::work() & knobs::SHOT != 0
            && let Some(path) = knobs::take_screenshot()
        {
            let _ = path.parent().map(std::fs::create_dir_all);
            pictures::want_next(&path);
            self.pictures.push(path);
        }
        self.pictures.retain(|path| match pictures::there(path) {
            None => true,
            Some(Ok(())) => (tracing::info!("screenshot: {}", path.file_name().unwrap_or_default().display()), false).1,
            Some(Err(why)) => (tracing::warn!("screenshot: {why}"), false).1,
        });
    }

    /// Their drawing for a picture so large, where it is another than before; `Some(None)`: there is none any more.
    pub(super) fn paint(&mut self, picture: [u32; 2]) -> Option<Option<Pane>> {
        let Some((version, painted)) = draw().then(overlay::frame).flatten() else {
            return (std::mem::take(&mut self.last).0 != 0).then_some(None);
        };
        overlay::set_width(picture[0]);
        if std::mem::replace(&mut self.last, (version, picture)) == (version, picture) {
            return None;
        }
        Some(pane(&painted, picture))
    }
}

/// The part of it that is in the picture, as the panels have theirs: the colours multiplied by how much they cover.
fn pane(of: &Arc<overlay::Painted>, picture: [u32; 2]) -> Option<Pane> {
    let part = |at: i32, len: u32, room: u32| {
        let (from, to) = (at.max(0), (i64::from(at) + i64::from(len)).min(room.into()));
        (to > from.into()).then(|| (from as u32, (to - i64::from(from)) as u32, (from - at) as usize))
    };
    let (x, width, left) = part(of.origin.0, of.width, picture[0])?;
    let (y, height, top) = part(of.origin.1, of.height, picture[1])?;
    let rows = of.pixels.chunks_exact(of.width.max(1) as usize).skip(top).take(height as usize);
    let texels = rows.flat_map(|row| &row[left..left + width as usize]).map(|&[r, g, b, a]| {
        let by = |c: u8| (u32::from(c) * u32::from(a) + 127) / 255;
        u32::from(a) << 24 | by(r) << 16 | by(g) << 8 | by(b)
    });
    Some(Pane { at: [x, y], size: [width, height], texels: texels.collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_is_cut_at_the_pictures_edges() {
        let pixels: Arc<Vec<[u8; 4]>> = Arc::new((0..12_u8).map(|n| [n, 0, 255, if n == 6 { 128 } else { 255 }]).collect());
        let drawn = |origin| Arc::new(overlay::Painted { origin, width: 4, height: 3, pixels: pixels.clone(), squeeze: (4096, 4096) });
        let whole = pane(&drawn((2, 1)), [100, 50]).unwrap();
        assert_eq!((whole.at, whole.size, whole.texels[1], whole.texels[6]), ([2, 1], [4, 3], 0xFF01_00FF, 0x8003_0080));
        let corner = pane(&drawn((-2, -1)), [100, 50]).unwrap();
        assert_eq!((corner.at, corner.size, corner.texels.len(), corner.texels[0]), ([0, 0], [2, 2], 4, 0x8003_0080));
        let edge = pane(&drawn((98, 49)), [100, 50]).unwrap();
        assert_eq!((edge.at, edge.size, edge.texels), ([98, 49], [2, 1], vec![0xFF00_00FF, 0xFF01_00FF]));
        assert!(pane(&drawn((100, 0)), [100, 50]).is_none() && pane(&drawn((-4, 0)), [100, 50]).is_none());
    }
}
