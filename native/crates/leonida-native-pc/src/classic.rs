//! What of the usual engine (`crates/leonida-gpu`) this one has as it stands there: `build.rs` takes the files, which are the one place to change it.
//!
//! * `color`, `finish`: the player's filters of the finished picture, their settings and what their program is given ([`crate::render::screen`] draws
//!   with it).
//! * `frame`: what shows frames at even intervals that come slower than the limit ([`crate::render::pace`] waits by it).
#![allow(clippy::all, dead_code, unused_imports, reason = "another crate's source")]

include!(concat!(env!("OUT_DIR"), "/classic/modules.rs"));

/// What they ask of the rest of that engine. (Whether pictures are generated; none are by a present of Intel's.)
pub mod dlssfg {
    pub fn armed() -> bool {
        crate::render::generate::makes()
    }

    pub fn streamline_count() -> u32 {
        0
    }
}

pub mod xefg {
    pub fn presents() -> bool {
        false
    }
}

pub mod hdr {
    /// The window's colours are those of a screen in HDR.
    pub fn hdr_active() -> bool {
        crate::render::hdr::on()
    }
}
