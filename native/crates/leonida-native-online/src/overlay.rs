//! What a session shows, as the usual engine's source hands it to that engine's overlay: it goes to the engine around ([`crate::sprites::Sprites`]).
pub mod sprites {
    pub use crate::sprites::{Picture, Placed, Source};

    pub fn show(source: Source) {
        if let Some(host) = crate::host() {
            host.sprites.show(source);
        }
    }

    pub fn hide() {
        if let Some(host) = crate::host() {
            host.sprites.hide();
        }
    }
}
