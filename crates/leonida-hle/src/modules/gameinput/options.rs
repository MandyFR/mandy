//! The controller's options of F1 (`settings::extra`) that the title's
//! own menus do not have: the PS5 version's own, which the Xbox build's menus
//! leave out, each on until it is turned off, and how the pad is reached.
//! From a GPL-3.0-or-later port, as what they do is (docs/credits.md).

use std::sync::atomic::{AtomicU32, Ordering};

/// An option of the controller that the title's menus do not have: those of
/// the PS5 build's menus that the Xbox build has not, and more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerOption {
    /// The light bar shows the title's colours (police pursuit).
    LightBar,
    /// How the pad is reached: 0 the cable while it is
    /// in, 1 Bluetooth, 2 the cable alone.
    Connection,
    /// How strong a DualSense vibrates (Vibration Strength), the same over USB
    /// and Bluetooth, as a part of a PS5's at its default: the default 10 is
    /// 1, 1 to 9 a tenth each, 0 off.
    VibrationStrength,
    /// Times how much [`Self::VibrationStrength`] goes: 1, as on a PS5, up to 10,
    /// about an Xbox controller's.
    HapticsBoost,
    /// The sounds a PS5 plays on the controller's speaker: 0 off, 2 there and
    /// on the main output (unless chosen), 3 there alone. An earlier version's
    /// menu kept 1 for on, before there was a choice of where: as 2.
    Speaker,
    /// The police radio among them.
    CopScanner,
    /// The phone's sounds, calls and the GPS among them.
    PhoneSpeaker,
    /// The volume of the controller's speaker, as its report carries it: the
    /// PS5's own, the loudest there is, unless chosen.
    SpeakerVolume,
    /// What a press of the mute button mutes: 0 nothing, 1 the controller's
    /// speaker. Nothing unless chosen.
    MuteButton,
    /// What fingers on the touchpad do: 0 nothing, 1 the map, 2 the map and
    /// D-pad swipes (the default), 3 the swipes alone.
    Touchpad,
    /// Whether the map goes along with a finger on the touchpad, rather than
    /// the view: off unless chosen.
    TouchInvert,
    /// How far the touchpad moves the map and how short a swipe may be: 1 unless
    /// chosen.
    TouchSpeed,
    /// How strong the adaptive triggers are: 10 as the title has them, 0 off.
    /// `LEONIDA_DS_TRIGGER_STRENGTH`'s, else 10, unless chosen.
    TriggerStrength,
    /// The light bar's colour while the title does not light it: 1 to 7, in the
    /// menu's order. The controller's own, or `LEONIDA_DS_LIGHTBAR`'s, unless chosen.
    LightBarColor,
    /// What a swipe on the touchpad presses during gameplay: 0 nothing, 1 to 16
    /// in the menu's order. Its D-pad direction unless chosen.
    SwipeUp,
    SwipeDown,
    SwipeLeft,
    SwipeRight,
    /// What is held down while the finger stays after the swipe: nothing more
    /// than the swipe unless chosen.
    SwipeHoldUp,
    SwipeHoldDown,
    SwipeHoldLeft,
    SwipeHoldRight,
    /// The light bar's colour while the player is Jason, or Lucia: as Light Bar
    /// Color's, 1 to 7. That one unless chosen.
    JasonLightBar,
    LuciaLightBar,
    /// The wanted stars on a DualSense's player lights: off unless chosen.
    WantedStars,
    /// Each trigger's own strength (as [`Self::TriggerStrength`], 0 off): L2
    /// and R2 on foot and as a passenger, and in the driver's seat. Trigger
    /// Strength's unless chosen, and wherever the seat is not sure.
    AimTrigger,
    ShootTrigger,
    BrakeTrigger,
    GasTrigger,
    /// A light, steady resistance on both triggers while the title sets none
    /// on them: 1 to 10, off unless chosen.
    AlwaysOnStiffness,
    /// What each button presses instead during gameplay (`super::remap`): 1 to
    /// 16 in the menu's order, itself unless chosen. On foot, then driving, in
    /// a boat and flying, which are the on-foot ones until one is chosen.
    RemapCross,
    RemapCircle,
    RemapSquare,
    RemapTriangle,
    RemapL1,
    RemapR1,
    RemapL2,
    RemapR2,
    RemapL3,
    RemapR3,
    RemapUp,
    RemapDown,
    RemapLeft,
    RemapRight,
    RemapOptions,
    RemapTouchpad,
    RemapDriveCross,
    RemapDriveCircle,
    RemapDriveSquare,
    RemapDriveTriangle,
    RemapDriveL1,
    RemapDriveR1,
    RemapDriveL2,
    RemapDriveR2,
    RemapDriveL3,
    RemapDriveR3,
    RemapDriveUp,
    RemapDriveDown,
    RemapDriveLeft,
    RemapDriveRight,
    RemapDriveOptions,
    RemapDriveTouchpad,
    RemapBoatCross,
    RemapBoatCircle,
    RemapBoatSquare,
    RemapBoatTriangle,
    RemapBoatL1,
    RemapBoatR1,
    RemapBoatL2,
    RemapBoatR2,
    RemapBoatL3,
    RemapBoatR3,
    RemapBoatUp,
    RemapBoatDown,
    RemapBoatLeft,
    RemapBoatRight,
    RemapBoatOptions,
    RemapBoatTouchpad,
    RemapFlyCross,
    RemapFlyCircle,
    RemapFlySquare,
    RemapFlyTriangle,
    RemapFlyL1,
    RemapFlyR1,
    RemapFlyL2,
    RemapFlyR2,
    RemapFlyL3,
    RemapFlyR3,
    RemapFlyUp,
    RemapFlyDown,
    RemapFlyLeft,
    RemapFlyRight,
    RemapFlyOptions,
    RemapFlyTouchpad,
    /// The pad button each back button of a DualSense Edge presses beside its
    /// own (`super::edge`): 1 to 16 in the menu's order, nothing unless chosen.
    LeftPaddle,
    RightPaddle,
    LeftFn,
    RightFn,
}

impl ControllerOption {
    /// How many there are: each has its number, from 0.
    pub const COUNT: usize = ControllerOption::RightFn as usize + 1;
}

/// No choice made: the default.
const NONE: u32 = u32::MAX;
/// The choices, as `f32` bits (none of which is [`NONE`]).
const COUNT: usize = ControllerOption::COUNT;
static CHOSEN: [AtomicU32; COUNT] = [const { AtomicU32::new(NONE) }; COUNT];

/// What was chosen; `None` leaves the default.
pub(crate) fn chosen(option: ControllerOption) -> Option<f32> {
    let bits = CHOSEN[option as usize].load(Ordering::Relaxed);
    (bits != NONE).then(|| f32::from_bits(bits))
}

/// Whether one of the switches is on.
pub(super) fn on(option: ControllerOption) -> bool {
    chosen(option) != Some(0.0)
}

/// Sets `option`, at once.
pub fn set(option: ControllerOption, value: Option<f32>) {
    if option == ControllerOption::MuteButton && value != Some(1.0) {
        super::speaker::unmute();
    }
    CHOSEN[option as usize].store(value.filter(|v| v.is_finite()).map_or(NONE, f32::to_bits), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_on_until_turned_off_and_apart() {
        assert!(on(ControllerOption::LightBar));
        set(ControllerOption::LightBar, Some(0.0));
        assert!(!on(ControllerOption::LightBar) && on(ControllerOption::Touchpad));
        set(ControllerOption::LightBar, Some(1.0));
        assert!(on(ControllerOption::LightBar));
        set(ControllerOption::LightBar, None);
        assert_eq!(chosen(ControllerOption::LightBar), None);
    }

    #[test]
    fn each_option_is_kept_apart_until_cleared() {
        // One the other tests leave alone.
        let option = ControllerOption::WantedStars;
        set(option, Some(3.0));
        assert_eq!(chosen(option), Some(3.0));
        assert_eq!(chosen(ControllerOption::TouchSpeed), None);
        set(option, Some(f32::NAN));
        assert_eq!(chosen(option), None);
    }
}
