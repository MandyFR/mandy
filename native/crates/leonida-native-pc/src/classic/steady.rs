// The end of the module that has the usual engine's pacer (`classic/modules.rs`, made by `build.rs`): the pacer as `render/pace.rs` uses it.

use std::time::{Duration, Instant};

use super::pacer;

/// See `control`.
#[derive(Default)]
pub struct Even(control::Pacer);

impl Even {
    /// A frame is ready to be shown at `now`, and one is to come every `title` at the most: how long it is held from then on.
    pub fn arrived(&mut self, now: Instant, title: Duration) -> Duration {
        let hold = self.0.arrived(now, u32::try_from(title.as_micros()).unwrap_or(u32::MAX));
        pacer::steady_status(Some(self.0.interval_us()));
        hold.unwrap_or_default()
    }

    /// It was let go.
    pub fn released(&mut self, now: Instant) {
        self.0.released(now);
    }
}

/// The player wants it on or off.
pub fn ask(on: bool) {
    pacer::ask(on);
}

pub fn on() -> bool {
    pacer::mode() != pacer::Mode::Off
}

/// Somebody else sees to the times of pictures now.
pub fn stands_aside() {
    pacer::steady_status(None);
}

/// What it does, in the words of the usual engine's menu; nothing: it is off.
pub fn status() -> String {
    pacer::status()
}
