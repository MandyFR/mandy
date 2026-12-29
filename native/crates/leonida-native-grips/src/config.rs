//! What the grips play, and how the stream is kept.

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Config {
    /// The stream's samples in a second ([`crate::protocol::mulaw_mode`]).
    pub rate: u32,
    /// Times the engine's haptics.
    pub gain: f32,
    /// Above this an actuator only hums.
    pub lowpass_hz: f32,
    /// A motor at full speed, of all an actuator can do.
    pub rumble: f32,
    /// The tones of the large motor (left grip) and the small one (right grip).
    pub rumble_hz: [f32; 2],
    /// What is kept in hand of the engine's sound where the least of it is left, just behind a packet. The delay is this and 10 to 15 ms.
    pub margin_ms: f64,
    /// The stream ends after so long without haptics: the pad's battery, and SDL's rumble works again.
    pub hangover_ms: f64,
    /// The least that counts as haptics.
    pub least: f32,
}

/// As it was set by the feel of a DualSense beside it. The gain is 8 dB.
pub(crate) const USUAL: Config = Config {
    rate: 4000,
    gain: 2.511_886_4,
    lowpass_hz: 1300.0,
    rumble: 0.5,
    rumble_hz: [60.0, 160.0],
    margin_ms: 4.0,
    hangover_ms: 250.0,
    least: 1.0 / 32767.0,
};
