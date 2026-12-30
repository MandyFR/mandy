//! What each choice of the player's does, in numbers. From an earlier port (origin: NOTICE.md).
use std::sync::OnceLock;

/// The player's choice (`path_tracing`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Mode {
    #[default]
    Off = 0,
    /// Shade where things meet, and how far away mirrored things are.
    Lite = 1,
    /// The sun's shadows and one bounce of light too.
    Full = 2,
}

impl Mode {
    pub(crate) fn of(number: u8) -> Mode {
        match number {
            1 => Mode::Lite,
            2 => Mode::Full,
            _ => Mode::Off,
        }
    }
}

/// What a program leaves out in favour of one plain value (for tests, and to bring the engine's light into our target).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Plain {
    No = 0,
    One = 2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Params {
    pub(super) sun: bool,
    /// The clouds' shadow is in the sun's: where it cannot be read, the engine's own shadow stays.
    pub(super) clouds: bool,
    /// All plants cast shadows, and those nearby move with the wind.
    pub(super) plants: bool,
    /// Rays for a point of the picture.
    pub(super) sun_rays: u32,
    pub(super) sun_radius_deg: f32,
    pub(super) indirect: bool,
    pub(super) indirect_plain: Plain,
    pub(super) indirect_rays: u32,
    /// Metres.
    pub(super) contact_radius: f32,
    pub(super) contact_strength: f32,
    pub(super) bounce_strength: f32,
    /// What a surface that is not in the picture sends back.
    pub(super) bounce_albedo: f32,
    pub(super) bounce_radius: f32,
    pub(super) guide: bool,
    /// Surfaces duller than that have no distance to look for.
    pub(super) guide_roughness: f32,
    /// So much of the picture's width, from the left, stays as the engine has it.
    pub(super) split: f32,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            sun: false,
            clouds: true,
            plants: true,
            sun_rays: 2,
            sun_radius_deg: 0.27,
            indirect: true,
            indirect_plain: Plain::No,
            indirect_rays: 2,
            contact_radius: 1.75,
            contact_strength: 0.42,
            bounce_strength: 0.0,
            bounce_albedo: 0.3,
            bounce_radius: 8.0,
            guide: true,
            guide_roughness: 0.25,
            split: 0.0,
        }
    }
}

impl Params {
    pub(super) fn of(mode: Mode) -> Self {
        let (on, full) = (mode != Mode::Off, mode == Mode::Full);
        Self { indirect: on, guide: on, sun: full, bounce_strength: if full { 0.75 } else { 0.0 }, ..Self::default() }
    }

    /// The same with what this run was started with: `LEONIDA_NATIVE_PATH_TRACING_SPLIT=0.5` leaves the left half as it is, to compare;
    /// `LEONIDA_NATIVE_PATH_TRACING_CLOUDS=0` and `LEONIDA_NATIVE_PATH_TRACING_PLANTS=0` leave out the clouds' shadow and what is done for plants.
    pub(super) fn now(mode: Mode) -> Self {
        static SAID: OnceLock<(f32, bool, bool)> = OnceLock::new();
        let (split, clouds, plants) = *SAID.get_or_init(|| {
            let said = |name: &str| std::env::var(name).ok();
            let on = |name: &str| said(name).is_none_or(|v| v.trim() != "0");
            (split(said("LEONIDA_NATIVE_PATH_TRACING_SPLIT").as_deref()), on("LEONIDA_NATIVE_PATH_TRACING_CLOUDS"), on("LEONIDA_NATIVE_PATH_TRACING_PLANTS"))
        });
        Self { split, clouds, plants, ..Self::of(mode) }
    }

    pub(super) fn bounces(&self) -> bool {
        self.indirect && self.bounce_strength > 0.0
    }
}

pub(super) fn split(said: Option<&str>) -> f32 {
    said.and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).map_or(0.0, |v| v.clamp(0.0, 1.0))
}
