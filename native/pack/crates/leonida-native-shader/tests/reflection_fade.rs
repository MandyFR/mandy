//! Which pixels get a ray of the reflections (`shaders/replace/f0c91b4d2578f5bf.compute.hlsl`): towards rough surfaces the reflections fade out by a noise,
//! which the title takes from the frame's number modulo 8. An upscaler's jitter comes round after 8 frames times the square of the ratio, so each place of
//! it meets few numbers, or one alone: a grain that stands on the floor. With the whole number that one all but goes, and another comes that moves. (The
//! usual engine has the whole number.) What an upscaler really makes of either is not in here: a running mean stands for it.

/// The noise at a pixel, for the number the program hands on (`eval_ign`).
fn noise(x: f32, y: f32, number: u32) -> f32 {
    let shift = 5.588_238 * number as f32;
    (52.982_918 * (0.067_110_56 * (x + shift) + 0.005_837_15 * (y + shift)).fract()).fract()
}

/// The title's number for a frame, and the whole one.
fn title(frame: u32) -> u32 {
    (frame & 7) + 4
}
fn whole(frame: u32) -> u32 {
    (frame + 4) & 255
}

/// What is left of a fade by half where one frame in `stride` is seen and 7/8 of what was is kept each time: how far the pixels of a block are from each
/// other for good (the grain that stands), and how far each of them goes from its own mean over the frames (the one that moves).
fn grain(stride: u32, number: fn(u32) -> u32) -> [f32; 2] {
    const FADE: f32 = 0.5;
    const KEPT: f32 = 7.0 / 8.0;
    let spread = |all: &[f32]| {
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        (mean, (all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt())
    };
    let (mut means, mut moves) = (Vec::new(), Vec::new());
    for (x, y) in (0..32).flat_map(|y| (0..32).map(move |x| (x as f32 + 0.5, y as f32 + 0.5))) {
        let mut shown = FADE;
        let seen: Vec<f32> = (0..260)
            .map(|k| {
                shown = KEPT * shown + (1.0 - KEPT) * f32::from(u8::from(FADE > noise(x, y, number(k * stride))));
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
fn the_titles_number_trades_a_grain_that_moves_for_one_that_stands() {
    // DLSS Quality.
    let ([stands, moves], [whole_stands, whole_moves]) = (grain(18, title), grain(18, whole));
    println!("quality: stands {stands:.3}, moves {moves:.3}; by the whole number {whole_stands:.3} and {whole_moves:.3}");
    assert!(moves < 0.6 * whole_moves, "{moves} and {whole_moves}");
    assert!(stands > 5.0 * whole_stands, "{stands} and {whole_stands}");
    // DLAA, Balanced, Performance, Ultra Performance: one number for each place, so nothing moves and all of it stands.
    for phases in [8, 24, 32, 72] {
        let [stands, moves] = grain(phases, title);
        println!("{phases}: stands {stands:.3}, moves {moves:.3}; by the whole number {:.3?}", grain(phases, whole));
        assert!(stands > 0.4 && moves < 0.001, "{phases}: {stands} {moves}");
    }
}

#[test]
fn the_program_has_the_titles_number() {
    let source = include_str!("../../../shaders/replace/f0c91b4d2578f5bf.compute.hlsl");
    assert_eq!(source.matches("eval_ign(pCenter, (float)((frameIdx5504 & 7u) + 4u))").count(), 1);
    // (The other use takes which way a ray goes from the number modulo 64, as the title does.)
    assert_eq!(source.matches("eval_ign(").count(), 3, "its own lines, this use and the ray's");
}
