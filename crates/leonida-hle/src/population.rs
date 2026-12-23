//! How many people and cars the streets have (`leonida_game::hooks::Population`):
//! fewer for the processor and the draws of a dense place, or more.
//!
//! Population density getters in the title return a `f32` multiplier in `xmm0`.
//! Multiplying those return values live scales ambient pedestrian counts,
//! scenario peds, active traffic vehicles, and parked vehicles without waiting
//! for a restart or modifying assets.
//!
//! The scales are this game's own streets'. In an online session a guest whose streets are the host's
//! keeps their setting, and it counts for nothing until their own come back ([`streets_are_anothers`]);
//! the host's counts for everybody, for the streets sent are theirs.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const MAX_DENSITY_SCALE: f32 = 1.5;

struct HookTargets {
    crowd_cap: &'static AtomicU32,
    crowd: &'static AtomicU32,
    traffic: &'static AtomicU32,
}

struct PopulationState {
    crowd_scale_bits: AtomicU32,
    crowd_cap_scale_bits: AtomicU32,
    traffic_scale_bits: AtomicU32,
    crowd_hooked: AtomicBool,
    traffic_hooked: AtomicBool,
    /// The streets here are another player's ([`streets_are_anothers`]).
    anothers: AtomicBool,
    targets: OnceLock<HookTargets>,
}

static STATE: PopulationState = PopulationState::new();

fn clamp_scale(scale: Option<f32>) -> f32 {
    match scale {
        Some(v) if v.is_finite() => v.clamp(0.0, MAX_DENSITY_SCALE),
        _ => 1.0,
    }
}

impl PopulationState {
    const fn new() -> Self {
        Self {
            crowd_scale_bits: AtomicU32::new(1.0_f32.to_bits()),
            crowd_cap_scale_bits: AtomicU32::new(1.0_f32.to_bits()),
            traffic_scale_bits: AtomicU32::new(1.0_f32.to_bits()),
            crowd_hooked: AtomicBool::new(false),
            traffic_hooked: AtomicBool::new(false),
            anothers: AtomicBool::new(false),
            targets: OnceLock::new(),
        }
    }

    fn set_hook_targets(
        &self,
        crowd_cap: &'static AtomicU32,
        crowd: &'static AtomicU32,
        traffic: &'static AtomicU32,
    ) {
        let _ = self.targets.set(HookTargets {
            crowd_cap,
            crowd,
            traffic,
        });
        self.sync_targets();
    }

    fn mark_hooked(&self, crowd: bool, traffic: bool) {
        self.crowd_hooked.store(crowd, Ordering::Release);
        self.traffic_hooked.store(traffic, Ordering::Release);
        self.sync_targets();
    }

    fn sync_targets(&self) {
        if let Some(t) = self.targets.get() {
            t.crowd_cap
                .store(self.effective_crowd_cap().to_bits(), Ordering::Release);
            t.crowd
                .store(self.effective_crowd().to_bits(), Ordering::Release);
            t.traffic
                .store(self.effective_traffic().to_bits(), Ordering::Release);
        }
    }

    fn set_crowd(&self, scale: Option<f32>) {
        let s = clamp_scale(scale);
        let cap = s.min(1.0).to_bits();
        let dens = s.to_bits();
        self.crowd_cap_scale_bits.store(cap, Ordering::Release);
        self.crowd_scale_bits.store(dens, Ordering::Release);
        self.sync_targets();
    }

    fn crowd(&self) -> f32 {
        f32::from_bits(self.crowd_scale_bits.load(Ordering::Acquire))
    }

    fn crowd_cap(&self) -> f32 {
        f32::from_bits(self.crowd_cap_scale_bits.load(Ordering::Acquire))
    }

    fn is_crowd_hooked(&self) -> bool {
        self.crowd_hooked.load(Ordering::Acquire)
    }

    /// Whether the streets here are another player's: both scales at 1 meanwhile.
    fn set_anothers(&self, anothers: bool) {
        if self.anothers.swap(anothers, Ordering::AcqRel) != anothers {
            self.sync_targets();
        }
    }

    fn is_anothers(&self) -> bool {
        self.anothers.load(Ordering::Acquire)
    }

    fn effective_crowd(&self) -> f32 {
        if self.is_crowd_hooked() && !self.is_anothers() {
            self.crowd()
        } else {
            1.0
        }
    }

    fn effective_crowd_cap(&self) -> f32 {
        if self.is_crowd_hooked() && !self.is_anothers() {
            self.crowd_cap()
        } else {
            1.0
        }
    }

    fn set_traffic(&self, scale: Option<f32>) {
        let dens = clamp_scale(scale).to_bits();
        self.traffic_scale_bits.store(dens, Ordering::Release);
        self.sync_targets();
    }

    fn traffic(&self) -> f32 {
        f32::from_bits(self.traffic_scale_bits.load(Ordering::Acquire))
    }

    fn is_traffic_hooked(&self) -> bool {
        self.traffic_hooked.load(Ordering::Acquire)
    }

    fn effective_traffic(&self) -> f32 {
        if self.is_traffic_hooked() && !self.is_anothers() {
            self.traffic()
        } else {
            1.0
        }
    }

    /// A line for the menu's row, empty with nothing to say.
    fn status(&self, hooked: bool, scale: f32) -> String {
        let key = if !hooked {
            "status.streets_no_hook"
        } else if scale != 1.0 && self.is_anothers() {
            "status.streets_the_hosts"
        } else {
            return String::new();
        };
        leonida_core::i18n::text(key).to_owned()
    }

    fn crowd_status(&self) -> String {
        self.status(self.is_crowd_hooked(), self.crowd())
    }

    fn traffic_status(&self) -> String {
        self.status(self.is_traffic_hooked(), self.traffic())
    }
}

/// Registers local hook atomics in the binary crate so naked detours can
/// load scale factors with a single local RIP-relative `vmulss`.
pub fn set_hook_targets(
    crowd_cap: &'static AtomicU32,
    crowd: &'static AtomicU32,
    traffic: &'static AtomicU32,
) {
    STATE.set_hook_targets(crowd_cap, crowd, traffic);
}

/// Marks whether crowd (`ped_desired_scale`, `ped_density`, `ped_scenario_density`)
/// and traffic (`vehicle_density`, `vehicle_parked_density`) hook groups were all
/// placed cleanly for this executable build. Incomplete groups stay locked at `1.0`.
pub fn mark_hooked(crowd: bool, traffic: bool) {
    STATE.mark_hooked(crowd, traffic);
}

/// Sets the live ambient pedestrian & scenario crowd density multiplier (`0.0..=1.5`, `None` -> `1.0`).
/// Desired active-pool cap scale is clamped to `<= 1.0` so pool capacity is never exceeded.
pub fn set_crowd(scale: Option<f32>) {
    STATE.set_crowd(scale);
}

/// Current requested pedestrian crowd density multiplier.
pub fn crowd() -> f32 {
    STATE.crowd()
}

/// Current requested pedestrian desired-cap multiplier (clamped to `<= 1.0`).
pub fn crowd_cap() -> f32 {
    STATE.crowd_cap()
}

/// Sets the live road & parked traffic density multiplier (`0.0..=1.5`, `None` -> `1.0`).
pub fn set_traffic(scale: Option<f32>) {
    STATE.set_traffic(scale);
}

/// Current requested vehicle traffic density multiplier.
pub fn traffic() -> f32 {
    STATE.traffic()
}

/// Told at each of the title's updates (`crate::online::each_update`): whether the streets here are
/// another player's, as a guest's of an online session are while the host's come. This player's scales count for
/// nothing then: what stands in those streets is the host's.
pub fn streets_are_anothers(anothers: bool) {
    STATE.set_anothers(anothers);
}

/// What the menu says under `crowd_density`: no hooks in this build, or another player's streets.
pub fn crowd_status() -> String {
    STATE.crowd_status()
}

/// The same under `traffic_density`.
pub fn traffic_status() -> String {
    STATE.traffic_status()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crowd_and_traffic_scales_clamp_safely() {
        set_crowd(None);
        assert_eq!(crowd(), 1.0);
        assert_eq!(crowd_cap(), 1.0);
        set_crowd(Some(-0.5));
        assert_eq!(crowd(), 0.0);
        assert_eq!(crowd_cap(), 0.0);
        set_crowd(Some(2.5));
        assert_eq!(crowd(), 1.5);
        assert_eq!(crowd_cap(), 1.0);
        set_crowd(Some(f32::NAN));
        assert_eq!(crowd(), 1.0);

        set_traffic(None);
        assert_eq!(traffic(), 1.0);
        set_traffic(Some(-1.0));
        assert_eq!(traffic(), 0.0);
        set_traffic(Some(3.0));
        assert_eq!(traffic(), 1.5);
        set_traffic(Some(f32::INFINITY));
        assert_eq!(traffic(), 1.0);

        set_crowd(None);
        set_traffic(None);
    }

    #[test]
    fn partial_hook_readiness_locks_failed_group_scales() {
        static TEST_CROWD_CAP: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
        static TEST_CROWD: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
        static TEST_TRAFFIC: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

        let state = PopulationState::new();
        let bits = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Acquire));

        state.set_crowd(Some(0.4));
        state.set_traffic(Some(0.6));
        state.set_hook_targets(&TEST_CROWD_CAP, &TEST_CROWD, &TEST_TRAFFIC);
        assert_eq!(bits(&TEST_CROWD_CAP), 1.0);
        assert_eq!(bits(&TEST_CROWD), 1.0);
        assert_eq!(bits(&TEST_TRAFFIC), 1.0);

        state.mark_hooked(false, true);
        assert_eq!(bits(&TEST_CROWD_CAP), 1.0);
        assert_eq!(bits(&TEST_CROWD), 1.0);
        assert!((bits(&TEST_TRAFFIC) - 0.6).abs() < 1e-6);

        state.mark_hooked(true, true);
        assert!((bits(&TEST_CROWD_CAP) - 0.4).abs() < 1e-6);
        assert!((bits(&TEST_CROWD) - 0.4).abs() < 1e-6);
        assert!((bits(&TEST_TRAFFIC) - 0.6).abs() < 1e-6);
    }

    /// A guest of an online session with the host's streets: as without the setting, which is there again after.
    #[test]
    fn a_guests_own_scales_do_not_touch_the_hosts_streets() {
        static TEST_CROWD_CAP: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
        static TEST_CROWD: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
        static TEST_TRAFFIC: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

        let state = PopulationState::new();
        let all = || {
            [&TEST_CROWD_CAP, &TEST_CROWD, &TEST_TRAFFIC]
                .map(|a| f32::from_bits(a.load(Ordering::Acquire)))
        };
        state.set_hook_targets(&TEST_CROWD_CAP, &TEST_CROWD, &TEST_TRAFFIC);
        state.mark_hooked(true, true);
        assert_eq!(all(), [1.0; 3], "the title's own by itself");
        state.set_crowd(Some(1.5));
        state.set_traffic(Some(0.25));
        assert_eq!(all(), [1.0, 1.5, 0.25]);
        assert!(state.crowd_status().is_empty() && state.traffic_status().is_empty());
        state.set_anothers(true);
        assert_eq!(all(), [1.0; 3]);
        state.set_crowd(Some(0.0));
        assert_eq!(
            (all(), state.crowd()),
            ([1.0; 3], 0.0),
            "changed there: kept, not used"
        );
        assert!(!state.crowd_status().is_empty() && !state.traffic_status().is_empty());
        state.set_anothers(false);
        assert_eq!(all(), [0.0, 0.0, 0.25]);
    }
}
