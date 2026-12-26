//! The player's filters of the finished picture: colours, contrast, clarity, grain and the like, which are the usual engine's ([`crate::classic`]: their
//! settings, their program and what that is given). A part of [`super`]: its draw is the place for them, over the picture and under the interface, for
//! every picture the window shows, generated ones as well. While none is on there is nothing of them: the picture is drawn by the program it always was.
use leonida_native_game::settings::Color;

use super::Pass;
use super::*;
use crate::classic::color::{self, Grade, Part};
use crate::classic::finish;

/// So many words the filters' program is given.
pub(super) const FINISH: usize = finish::CONSTANTS;
/// Those of `Grade` in `shaders/finished.hlsl`, the first of what the usual engine's program has there.
pub(super) const GRADE: usize = 13;

/// How the filters are set, for one present: one of them is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) struct Filters {
    pub(super) grade: Grade,
    /// The grain's pattern.
    pub(super) seed: u32,
}

/// What their program is given.
pub(super) struct Given {
    pub(super) finish: [u32; FINISH],
    pub(super) grade: [u32; GRADE],
}

impl Filters {
    /// None: none is on, or the player looks at the picture before them.
    pub(in super::super) fn now() -> Option<Filters> {
        let grade = Grade::current();
        (!grade.is_identity()).then(|| Filters { grade, seed: finish::seed_now() })
    }

    /// For a picture of `texels`, `shown` so large, `white` as [`Laid::white`]. `warm`: what this engine's own setting multiplies red, green and blue by.
    pub(super) fn of(&self, texels: [u32; 2], shown: [u32; 2], white: f32, warm: [f32; 3]) -> Given {
        let hdr = white > 0.0;
        let frame = finish::Frame { plane: texels, shown: shown.map(|n| n as f32), hdr, paper_white: white, seed: self.seed };
        let mut colours = self.grade.effective(hdr);
        colours.gains.iter_mut().zip(warm).for_each(|(gain, warm)| *gain *= warm);
        let mut grade = [0; GRADE];
        grade.copy_from_slice(&colours.constants()[..GRADE]);
        Given { finish: self.grade.finish.effective(&frame).constants(), grade }
    }
}

impl Pass {
    /// Whether there is what draws them into a window of `format`.
    pub(super) fn has_filters(&mut self, device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
        if self.no_filters == Some(format) {
            return false;
        }
        let made = self.pipeline(device, format, Draws::Filtered);
        if let Err(why) = &made {
            tracing::warn!("PC renderer: the picture is shown without its filters: {why}");
            self.no_filters = Some(format);
        }
        made.is_ok()
    }
}

/// A filter by the name its option has.
fn part(of: Color) -> Part {
    match of {
        Color::Saturation => Part::Saturation,
        Color::Contrast => Part::Contrast,
        Color::Warmth => Part::Warmth,
        Color::TintHue => Part::TintHue,
        Color::TintStrength => Part::TintStrength,
        Color::Cine => Part::Cine,
        Color::TwoStrip => Part::TwoStrip,
        Color::Clarity => Part::Clarity,
        Color::Sharpness => Part::Sharpness,
        Color::ShadowHue => Part::ShadowHue,
        Color::LightHue => Part::LightHue,
        Color::Split => Part::Split,
        Color::NeutralGreys => Part::NeutralGreys,
        Color::Grain => Part::Grain,
        Color::Vignette => Part::Vignette,
    }
}

/// The player sets a filter (none: it does nothing). From the next picture on.
pub(crate) fn set_filter(of: Color, value: Option<f64>) {
    color::ask(part(of), value);
}

/// A number a filter takes; none: it is not one of its own.
pub(crate) fn filter_value(of: Color, text: &str) -> Option<f64> {
    let (least, most) = part(of).range();
    text.trim().trim_start_matches('+').parse::<f64>().ok().filter(|v| (f64::from(least)..=f64::from(most)).contains(v))
}

/// While `on` the window shows the picture without the filters, to compare; they stay as they are set.
pub(crate) fn show_before_filters(on: bool) {
    color::show_before(on);
}

/// Where the filters are at work, in the words of the usual engine's menu; nothing: none is on.
pub(crate) fn filters_line() -> String {
    color::status()
}
