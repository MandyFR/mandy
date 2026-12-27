//! `LEONIDA_DRIVER_WORK`: the driver is told that it has measured enough of the shaders.
//!
//! After pipelines are made the driver measures how they are used and compiles them again beside the game
//! ([`crate::driverthreads`]). On NVIDIA cards that compiler can fail (inside `nvwgf2umx.dll`) while DLSS frame
//! generation presents, and the game ends with it. `commit`, the default there, says every [`EVERY`] that what was
//! measured is enough: the driver ends its work with it, and may measure again in between. A player elsewhere whose
//! games had ended within minutes went on for 46 with it. `discard` says that what was measured counts no more; `0` says
//! nothing, as on other cards. Neither needs Windows' Developer Mode, which switching the work off does (`crate::arc`).
//!
//! Adapted from a GPL-3.0-or-later port (README); that it is said by the thread that watches the driver's own is ours.
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Between two times.
pub(crate) const EVERY: Duration = Duration::from_secs(10);

/// What is said to the driver, for the variable's value; `None`: nothing.
fn action(asked: Option<&str>, nvidia: bool) -> Option<D3D12_MEASUREMENTS_ACTION> {
    let commit = Some(D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS);
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("commit") => commit,
        Some("discard") => Some(D3D12_MEASUREMENTS_ACTION_DISCARD_PREVIOUS),
        other => if leonida_shader::emit::amd::switch_word(other).unwrap_or(nvidia) { commit } else { None },
    }
}

/// Says it when it is time, on the thread that watches the driver's.
pub(crate) struct Work {
    action: Option<D3D12_MEASUREMENTS_ACTION>,
    next: Instant,
    said: bool,
}

impl Work {
    pub(crate) fn begun() -> Work {
        let asked = std::env::var("LEONIDA_DRIVER_WORK").ok();
        Work { action: action(asked.as_deref(), leonida_shader::emit::host_nvidia()), next: Instant::now() + EVERY, said: false }
    }

    /// Whether it is time at `now`; the next one is [`EVERY`] later.
    fn due(&mut self, now: Instant) -> Option<D3D12_MEASUREMENTS_ACTION> {
        let action = self.action.filter(|_| now >= self.next)?;
        self.next = now + EVERY;
        Some(action)
    }

    pub(crate) fn look(&mut self, now: Instant) {
        let Some(action) = self.due(now) else { return };
        let Some(host) = crate::host::host() else { return };
        let told = host.device.cast::<ID3D12Device6>().and_then(|device| {
            // SAFETY: a live device; no event and no answer asked for.
            unsafe { device.SetBackgroundProcessingMode(D3D12_BACKGROUND_PROCESSING_MODE_ALLOWED, action, None, None) }
        });
        if !std::mem::replace(&mut self.said, true) {
            let what = if action == D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS { "it has measured enough" } else { "what it measured counts no more" };
            match &told {
                Ok(()) => tracing::info!("driver's background compiles: told every {} s that {what} (LEONIDA_DRIVER_WORK)", EVERY.as_secs()),
                Err(e) => tracing::info!("driver's background compiles: they go on as they are, the driver could not be told that {what}: {e}"),
            }
        }
        if told.is_err() {
            self.action = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidias_driver_is_told_unless_the_player_says_otherwise() {
        let (commit, discard) = (Some(D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS), Some(D3D12_MEASUREMENTS_ACTION_DISCARD_PREVIOUS));
        assert_eq!([None, Some(""), Some("what")].map(|v| (action(v, true), action(v, false))), [(commit, None); 3]);
        for nvidia in [false, true] {
            assert_eq!([Some("commit"), Some(" 1 "), Some("Discard"), Some("0"), Some("off")].map(|v| action(v, nvidia)), [commit, commit, discard, None, None]);
        }
    }

    #[test]
    fn it_is_said_every_ten_seconds_and_not_at_once() {
        let begun = Instant::now();
        let mut work = Work { action: action(None, true), next: begun + EVERY, said: false };
        let at = |s: u64| begun + Duration::from_secs(s);
        assert_eq!([0, 9, 10, 11, 19, 20, 45, 46].map(|s| work.due(at(s)).is_some()), [false, false, true, false, false, true, true, false]);
        work.action = None;
        assert_eq!(work.due(at(90)), None);
    }
}
