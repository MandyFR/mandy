//! Which pixels get a ray of the reflections (`shaders/replace/f0c91b4d2578f5bf.compute.hlsl`): towards rough surfaces the reflections fade out by a noise,
//! which the title takes from the frame's number modulo 8. An upscaler's jitter comes round after 8 frames times the square of the ratio, so each place of
//! it meets few numbers, or one alone: a grain that stands on the floor. With the whole number that one all but goes, and another comes that moves. (The
//! usual engine has the whole number.) So here one noise goes round by a fixed step each frame, chosen by a search over 40,000 of them: whoever sees every
//! frame, or one in 8, 18, 24, 32 or 72, meets high and low by turns, and neither grain is left. What an upscaler really makes of it is not in here: a
//! running mean stands for it.

/// The noise at a pixel, for the number the program hands on (`eval_ign`).
fn noise(x: f32, y: f32, number: u32) -> f32 {
    let shift = 5.588_238 * number as f32;
    (52.982_918 * (0.067_110_56 * (x + shift) + 0.005_837_15 * (y + shift)).fract()).fract()
}

/// The noise of a frame: the title's, by the whole number, and ours.
fn title(x: f32, y: f32, frame: u32) -> f32 {
    noise(x, y, (frame & 7) + 4)
}
fn whole(x: f32, y: f32, frame: u32) -> f32 {
    noise(x, y, (frame + 4) & 255)
}
const STEP: u32 = 0x9A61_8125;
fn ours(x: f32, y: f32, frame: u32) -> f32 {
    (noise(x, y, 4) + frame.wrapping_mul(STEP) as f32 * 2.0f32.powi(-32)).fract()
}

/// What is left of a fade where one frame in `stride` is seen and 7/8 of what was is kept each time: how far the pixels of a block are from each
/// other for good (the grain that stands), and how far each of them goes from its own mean over the frames (the one that moves).
fn grain(stride: u32, fade: f32, noise: fn(f32, f32, u32) -> f32) -> [f32; 2] {
    const KEPT: f32 = 7.0 / 8.0;
    let spread = |all: &[f32]| {
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        (mean, (all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt())
    };
    let (mut means, mut moves) = (Vec::new(), Vec::new());
    for (x, y) in (0..32).flat_map(|y| (0..32).map(move |x| (x as f32 + 0.5, y as f32 + 0.5))) {
        let mut shown = fade;
        let seen: Vec<f32> = (0..260)
            .map(|k| {
                shown = KEPT * shown + (1.0 - KEPT) * f32::from(u8::from(fade > noise(x, y, k * stride)));
                shown
            })
            .collect();
        let (mean, moved) = spread(&seen[100..]);
        means.push(mean);
        moves.push(moved);
    }
    [spread(&means).1, moves.iter().sum::<f32>() / moves.len() as f32]
}

#[test]
fn neither_a_grain_that_stands_nor_one_that_moves_is_left() {
    // Whoever sees every frame; DLAA, Quality, Balanced, Performance and Ultra Performance at one place of their jitter.
    for stride in [1, 8, 18, 24, 32, 72] {
        for fade in [0.25, 0.5, 0.75] {
            let [stands, moves] = grain(stride, fade, ours);
            println!("{stride}, {fade}: stands {stands:.3}, moves {moves:.3}; the title's {:.3?}, by the whole number {:.3?}", grain(stride, fade, title), grain(stride, fade, whole));
            assert!(stands < 0.03 && moves < 0.1, "{stride}, {fade}: {stands} {moves}");
        }
    }
}

/// Why it is not the title's, nor the whole number.
#[test]
fn the_titles_number_stands_and_the_whole_one_moves() {
    for phases in [8, 24, 32, 72] {
        let [stands, moves] = grain(phases, 0.5, title);
        assert!(stands > 0.4 && moves < 0.001, "{phases}: {stands} {moves}");
    }
    // (At Quality ours moves less than the whole number, but more than the title's, which stands instead.)
    let ([stands, _], [_, moves], [_, own]) = (grain(18, 0.5, title), grain(18, 0.5, whole), grain(18, 0.5, ours));
    assert!(stands > 0.1 && moves > own, "Quality: {stands}, {moves} against {own}");
}

/// The noise of a pixel is that of the one beside it and a fixed part of its range more. By a step of that size the whole noise moves on by a pixel a frame,
/// which the eye sees as a floor that flows.
#[test]
fn the_noise_does_not_flow() {
    let step = STEP as f32 / 2.0f32.powi(32);
    let apart = |a: f32| (a - a.round()).abs();
    let (across, down) = ((52.982_918f32 * 0.067_110_56).fract(), (52.982_918f32 * 0.005_837_15).fract());
    for (x, y) in (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x as f32, y as f32))) {
        let off = apart(step - x * across - y * down);
        assert!(off > 0.04, "{x}, {y}: {off}");
    }
}

#[test]
fn the_program_has_that_step() {
    let source = include_str!("../../../shaders/replace/f0c91b4d2578f5bf.compute.hlsl");
    let line = format!("frac(eval_ign(pCenter, 4.0f) + (float)(frameIdx5504 * 0x{STEP:X}u) * 2.3283064365386963e-10f)");
    assert_eq!(source.matches(&line).count(), 1);
    assert_eq!(2.328_306_4e-10_f32, 2.0f32.powi(-32));
    // (The other use takes which way a ray goes from the number modulo 64, as the title does.)
    assert_eq!(source.matches("eval_ign(").count(), 3, "its own lines, this use and the ray's");
}
