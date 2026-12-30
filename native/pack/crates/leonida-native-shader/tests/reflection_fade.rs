//! Which pixels get a ray of the reflections (`shaders/replace/f0c91b4d2578f5bf.compute.hlsl`): towards rough surfaces the reflections fade out by a noise,
//! which the title takes from the frame's number modulo 8. The upscalers' jitter comes round after 8 frames times the square of the ratio, a multiple of 8
//! at every ratio but Quality's: each place of it then meets one noise for good, and the fade stands on the floor as grain. Ours takes the whole number.

/// The noise at a pixel, for the number the program hands on (`eval_ign`).
fn noise(x: f32, y: f32, number: u32) -> f32 {
    let shift = 5.588_238 * number as f32;
    (52.982_918 * (0.067_110_56 * (x + shift) + 0.005_837_15 * (y + shift)).fract()).fract()
}

/// The title's number for a frame, and ours.
fn was(frame: u32) -> u32 {
    (frame & 7) + 4
}
fn is(frame: u32) -> u32 {
    (frame + 4) & 255
}

/// How far, on average over a block of pixels and three fades, the share of frames that pass a fade is from the fade, where one frame in `stride` is
/// seen: as each place of an upscaler's jitter that long sees them.
fn off_by(stride: u32, number: fn(u32) -> u32) -> f32 {
    const FRAMES: u32 = 16;
    let (mut sum, mut n) = (0.0, 0.0);
    for (x, y) in (0..48).flat_map(|y| (0..48).map(move |x| (x as f32 + 0.5, y as f32 + 0.5))) {
        for fade in [0.25, 0.5, 0.75] {
            let passes = (0..FRAMES).filter(|k| fade > noise(x, y, number(k * stride))).count();
            sum += (passes as f32 / FRAMES as f32 - fade).abs();
            n += 1.0;
        }
    }
    sum / n
}

#[test]
fn a_fade_averages_out_at_every_place_of_the_jitter() {
    // DLAA, Balanced, Performance, Ultra Performance.
    for phases in [8, 24, 32, 72] {
        let (was, is) = (off_by(phases, was), off_by(phases, is));
        assert!(was > 0.4 && is < 0.05, "{phases}: {was} before, {is} now");
    }
    // Quality: as good as before.
    let (was, is) = (off_by(18, was), off_by(18, is));
    assert!(is < was + 0.01, "{was} before, {is} now");
}

#[test]
fn the_program_reads_the_whole_frame_number() {
    let source = include_str!("../../../shaders/replace/f0c91b4d2578f5bf.compute.hlsl");
    assert_eq!(source.matches("eval_ign(pCenter, (float)((frameIdx5504 + 4u) & 255u))").count(), 1);
    // (The other use takes which way a ray goes from the number modulo 64, as the title does.)
    assert_eq!(source.matches("eval_ign(").count(), 3, "its own lines, this use and the ray's");
    assert!(!source.contains("frameIdx5504 & 7u"));
}
