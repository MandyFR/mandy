//! Small pictures over the game's, at places that change with every one of its pictures: what a session shows is handed over so, and the engine around
//! draws them its own way ([`Sprites`], [`crate::Host::sprites`]). The types are those of the module of this name in `leonida-menu`, which both engines
//! are to have: they stand here only until it is there.
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// `width` x `height` pixels of straight RGBA in display values, rows top to bottom.
pub struct Picture {
    /// One of its own for each picture made in this run: who has sent it to the card knows it by this.
    pub number: u64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Picture {
    /// None unless it has as many pixels as its size says, and at least one.
    pub fn new(width: u32, height: u32, pixels: Vec<[u8; 4]>) -> Option<Picture> {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let whole = width.checked_mul(height).is_some_and(|n| n > 0 && n as usize == pixels.len());
        whole.then(|| Picture { number: NUMBER.fetch_add(1, Ordering::Relaxed) + 1, width, height, pixels })
    }

    /// From RGBA bytes whose colours are multiplied by how much they cover (`leonida_menu::style::Canvas`).
    pub fn premultiplied(width: u32, height: u32, bytes: &[u8]) -> Option<Picture> {
        let straight = |p: &[u8]| {
            let a = u32::from(p[3]);
            let c = |c: u8| if a == 0 { 0 } else { ((u32::from(c) * 255 + a / 2) / a).min(255) as u8 };
            [c(p[0]), c(p[1]), c(p[2]), p[3]]
        };
        Picture::new(width, height, bytes.chunks_exact(4).map(straight).collect())
    }
}

/// A picture, where its upper left corner goes on the output and how solid it is, 0 to 1.
#[derive(Clone)]
pub struct Placed {
    pub picture: Arc<Picture>,
    pub at: (i32, i32),
    pub opacity: f32,
}

/// Says what to show on an output so wide and so high, for each picture that is shown; the later ones lie over the earlier.
pub type Source = Arc<dyn Fn(u32, u32) -> Vec<Placed> + Send + Sync>;

/// Who draws them.
pub trait Sprites: Send + Sync {
    /// Asks `source` with each picture from the next on.
    fn show(&self, source: Source);
    /// Shows none from the next picture on.
    fn hide(&self);
}
