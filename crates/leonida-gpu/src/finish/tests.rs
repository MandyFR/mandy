//! The finishing filters' numbers, on the processor ([`reference`]); that the
//! card gives the same is `crate::planes`'s `drawn` tests.

use super::reference::{Around, detail, falloff, finished, no_pink, noise, two_strip, two_tones};
use super::*;
use crate::color::{Grade, LUMA_709, LUMA_2020, pq_to_nits};

const CENTRE: ([f32; 2], [u32; 2]) = ([0.5, 0.5], [1280, 720]);

fn frame(hdr: bool) -> Frame {
    Frame {
        plane: [2560, 1440],
        shown: [2560.0, 1440.0],
        hdr,
        paper_white: 200.0,
        seed: 7,
    }
}

fn with(finish: Finish) -> Grade {
    Grade {
        finish,
        ..Grade::default()
    }
}

fn luma(hdr: bool) -> [f32; 3] {
    if hdr { LUMA_2020 } else { LUMA_709 }
}

/// Each filter alone at full strength, then all of them.
fn each_at_full() -> Vec<(&'static str, Finish)> {
    let off = Finish::default();
    vec![
        (
            "two strips",
            Finish {
                two_strip: 1.0,
                ..off
            },
        ),
        (
            "local contrast",
            Finish {
                clarity: 1.0,
                ..off
            },
        ),
        (
            "sharpening",
            Finish {
                sharpness: 1.0,
                ..off
            },
        ),
        ("two tones", Finish { split: 1.0, ..off }),
        (
            "greys without pink",
            Finish {
                neutral_greys: 1.0,
                ..off
            },
        ),
        ("grain", Finish { grain: 1.0, ..off }),
        (
            "vignette",
            Finish {
                vignette: 1.0,
                ..off
            },
        ),
        (
            "all",
            Finish {
                two_strip: 1.0,
                clarity: 1.0,
                sharpness: 1.0,
                split: 1.0,
                neutral_greys: 1.0,
                grain: 1.0,
                vignette: 1.0,
                ..off
            },
        ),
    ]
}

/// Encoded colours, the corners of the cube among them.
fn colours() -> Vec<[f32; 3]> {
    let mut out: Vec<[f32; 3]> = (0..8)
        .map(|i| [0, 1, 2].map(|b| if i >> b & 1 == 1 { 1.0 } else { 0.0 }))
        .collect();
    out.extend((0..120u32).map(|i| [13, 29, 53].map(|n| ((i * n + 7) % 101) as f32 / 100.0)));
    out
}

fn close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tolerance)
}

#[test]
fn off_changes_nothing_and_asks_for_no_filter() {
    let off = Finish::default();
    assert!(off.is_identity());
    assert!(
        Finish {
            shadow_hue: 300.0,
            light_hue: 12.0,
            ..off
        }
        .is_identity(),
        "the hues alone"
    );
    for hdr in [false, true] {
        assert_eq!(off.effective(&frame(hdr)).parts, 0);
        for c in colours() {
            let grade = Grade {
                saturation: 1.2,
                contrast: 1.1,
                warmth: 0.4,
                ..Grade::default()
            };
            // To the bit what the colour filters alone give.
            let alone = crate::color::reference(c, &grade, hdr, 1.3, 200.0);
            assert_eq!(
                finished(c, &Around::flat(c), CENTRE, &grade, &frame(hdr), 1.3),
                alone,
                "HDR {hdr}, {c:?}"
            );
        }
    }
    for (name, finish) in each_at_full() {
        assert!(!finish.is_identity(), "{name}");
        assert_ne!(finish.effective(&frame(false)).parts, 0, "{name}");
    }
}

/// Whatever is around it and wherever it is.
#[test]
fn black_stays_black() {
    let mut around = Around::flat([0.0; 3]);
    around.near[1] = [1.0, 0.6, 0.2];
    around.rings[3] = [0.3, 0.3, 0.3];
    for (name, finish) in each_at_full() {
        for hdr in [false, true] {
            for at in [CENTRE, ([0.0, 1.0], [0, 1439])] {
                let out = finished([0.0; 3], &around, at, &with(finish), &frame(hdr), 1.0);
                assert!(close(out, [0.0; 3], 2e-6), "{name}, HDR {hdr}: {out:?}");
            }
        }
    }
}

#[test]
fn no_channel_leaves_its_range() {
    let all = colours();
    for (name, finish) in each_at_full() {
        for hdr in [false, true] {
            for (i, &c) in all.iter().enumerate() {
                let mut around = Around::flat(c);
                for (k, n) in around
                    .near
                    .iter_mut()
                    .chain(around.rings.iter_mut())
                    .enumerate()
                {
                    *n = all[(i * 7 + k * 31) % all.len()];
                }
                let at = ([i as f32 / 128.0, 0.3], [i as u32 * 20, 432]);
                let out = finished(c, &around, at, &with(finish), &frame(hdr), 1.0);
                assert!(
                    out.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)),
                    "{name}, HDR {hdr}, {c:?}: {out:?}"
                );
            }
        }
    }
}

/// A grey ramp stays in its order through every filter that is one value for
/// one value (the grain draws its own, and is bounded elsewhere).
#[test]
fn a_lighter_grey_stays_lighter() {
    for (name, finish) in each_at_full() {
        let finish = Finish {
            grain: 0.0,
            ..finish
        };
        for hdr in [false, true] {
            let mut last = -1.0;
            for i in 0..=200 {
                let c = [i as f32 / 200.0; 3];
                let at = ([0.1, 0.2], [256, 288]);
                let out = finished(c, &Around::flat(c), at, &with(finish), &frame(hdr), 1.0);
                let light = if hdr {
                    dot(out.map(pq_to_nits), luma(hdr))
                } else {
                    dot(out.map(|v| v.powf(2.2)), luma(hdr))
                };
                assert!(
                    light >= last - 1e-5 * light.abs().max(1.0),
                    "{name}, HDR {hdr}: grey {i} is darker, {light} after {last}"
                );
                last = light;
            }
        }
    }
}

#[test]
fn the_two_strips_keep_greys_and_the_light() {
    for hdr in [false, true] {
        for strength in [0.3, 1.0] {
            let m = strips(strength, hdr);
            for row in m {
                assert!(
                    (row.iter().sum::<f32>() - 1.0).abs() < 1e-5,
                    "{row:?}: white is not white"
                );
            }
            assert!(close(two_strip([0.4; 3], &m, luma(hdr)), [0.4; 3], 1e-5));
            for c in colours() {
                let out = two_strip(c, &m, luma(hdr));
                assert!(
                    (dot(out, luma(hdr)) - dot(c, luma(hdr))).abs() < 1e-5,
                    "{c:?} {out:?}"
                );
            }
        }
        let off = strips(0.0, hdr);
        assert_eq!(off, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    }
}

/// At full strength every colour is a mix of the two inks: red, green and
/// blue lie in the plane the inks make with black. A blue sky and a green
/// tree both turn to the blue-green, a skin to the vermilion.
#[test]
fn the_two_strips_print_in_two_inks() {
    let m = strips(1.0, false);
    let a = INK.map(|v| v as f32);
    let b = a.map(|v| 1.0 - v);
    // The normal of the plane of the two inks.
    let n = [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ];
    for c in [
        [0.55, 0.35, 0.25],
        [0.3, 0.5, 0.9],
        [0.1, 0.3, 0.05],
        [0.7, 0.7, 0.2],
    ] {
        let out = two_strip(c, &m, LUMA_709);
        assert!(dot(out, n).abs() < 1e-4, "{c:?} is printed {out:?}");
    }
    for (what, c) in [("sky", [0.3, 0.5, 0.9]), ("tree", [0.1, 0.3, 0.05])] {
        let out = two_strip(c, &m, LUMA_709);
        assert!(
            out[1] > 1.5 * out[0] && out[2] > 1.5 * out[0],
            "{what}: {out:?}"
        );
        assert!((out[1] - out[2]).abs() < 0.2 * out[2], "{what}: {out:?}");
    }
    let skin = two_strip([0.55, 0.35, 0.25], &m, LUMA_709);
    assert!(
        skin[0] > 1.5 * skin[1] && skin[0] > 1.5 * skin[2],
        "{skin:?}"
    );
}

/// The same inks under HDR10, whose primaries are others.
#[test]
fn the_inks_are_the_same_colours_under_hdr() {
    let wide = |c: [f32; 3]| BT709_TO_2020.map(|row| dot(row, c));
    for c in [[0.55, 0.35, 0.25], [0.1, 0.3, 0.12]] {
        let sdr = strips(1.0, false).map(|row| dot(row, c));
        let hdr = strips(1.0, true).map(|row| dot(row, wide(c)));
        assert!(close(wide(sdr), hdr, 1e-4), "{c:?}: {sdr:?} {hdr:?}");
    }
}

#[test]
fn the_two_tones_keep_the_light_and_colour_each_end() {
    for hdr in [false, true] {
        let e = Finish {
            split: 1.0,
            ..Finish::default()
        }
        .effective(&frame(hdr));
        for c in colours() {
            let out = two_tones(c, &e, luma(hdr));
            assert!(
                (dot(out, luma(hdr)) - dot(c, luma(hdr))).abs() < 1e-5,
                "{c:?}"
            );
        }
        // A dark grey goes to the shadows' teal, a light one to the lights' orange.
        let dark = two_tones([0.01; 3], &e, luma(hdr));
        let light = two_tones([0.9; 3], &e, luma(hdr));
        assert!(
            dark[2] > dark[0] && light[0] > light[2],
            "{dark:?} {light:?}"
        );
    }
}

#[test]
fn the_greys_lose_their_pink_and_the_light_stays() {
    for hdr in [false, true] {
        let e = Finish {
            neutral_greys: 1.0,
            ..Finish::default()
        }
        .effective(&frame(hdr));
        let clean = |c: [f32; 3]| no_pink(c, c, &e, luma(hdr));
        // A pink grey: none of it left at full strength, at the same light.
        let road = [0.36, 0.30, 0.37];
        let out = clean(road);
        assert!(out[0].min(out[2]) - out[1] < 1e-6, "{out:?}");
        assert!((dot(out, luma(hdr)) - dot(road, luma(hdr))).abs() < 1e-6);
        // No pink in it: to the bit what it was.
        for c in [
            [0.4; 3],
            [0.23, 0.22, 0.33],
            [0.3, 0.32, 0.3],
            [0.4, 0.38, 0.3],
        ] {
            assert!(close(clean(c), c, 0.011), "{c:?} {:?}", clean(c));
        }
        // A colour, and the dark, are left alone.
        for c in [[0.9, 0.2, 0.7], [0.5, 0.05, 0.1], [0.005, 0.004, 0.005]] {
            assert!(close(clean(c), c, 1e-6), "{c:?} {:?}", clean(c));
        }
    }
}

/// Neon by day, on colours of a sunlit street: the road is about half as much
/// pinker than green as without that filter, and still no greyer than the
/// title made it; the sky, a cloud, a red car, a lawn and a blue shadow are
/// what they were.
#[test]
fn neon_by_day_keeps_its_roads_from_turning_pink() {
    let (_, neon) = looks()
        .into_iter()
        .find(|(name, _)| *name == "neon")
        .expect("the look");
    let without = Grade {
        finish: Finish {
            neutral_greys: 0.0,
            ..neon.finish
        },
        ..neon
    };
    let shot = |c: [u8; 3], look: &Grade| {
        let c = c.map(|v| f32::from(v) / 255.0);
        finished(c, &Around::flat(c), CENTRE, look, &frame(false), 1.0).map(|v| v * 255.0)
    };
    let pink = |c: [f32; 3]| 0.5 * (c[0] + c[2]) - c[1];
    let road = [160, 148, 163];
    let (was, is) = (pink(shot(road, &without)), pink(shot(road, &neon)));
    assert!(was > 25.0 && is < 0.7 * was, "{was} then {is}");
    assert!(
        is >= pink(road.map(f32::from)),
        "{is}: greyer than the title's own"
    );
    for c in [
        [130, 128, 155],
        [135, 137, 165],
        [48, 16, 18],
        [92, 118, 48],
        [49, 49, 64],
    ] {
        assert!(close(shot(c, &neon), shot(c, &without), 3.0), "{c:?}");
    }
}

#[test]
fn the_vignette_leaves_the_middle_and_darkens_outwards() {
    let full = Finish {
        vignette: 1.0,
        ..Finish::default()
    };
    let e = full.effective(&frame(false));
    assert_eq!(falloff([0.5, 0.5], &e), 1.0);
    let mut last = 1.0;
    for i in 0..=20 {
        let at = 0.5 + i as f32 / 40.0;
        let fall = falloff([at, at], &e);
        assert!(fall >= last, "{at}");
        last = fall;
    }
    // A quarter of the light in the corners at full strength, all four alike,
    // on a wide screen as on another.
    for shown in [[2560.0, 1440.0], [5120.0, 1440.0], [1440.0, 1440.0]] {
        let e = full.effective(&Frame {
            shown,
            ..frame(false)
        });
        for corner in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
            assert!(
                (falloff(corner, &e) - 4.0).abs() < 1e-4,
                "{shown:?} {corner:?}"
            );
        }
    }
}

#[test]
fn the_grain_is_one_pattern_for_a_twenty_fourth_of_a_second() {
    let at = |ms: u64| seed_at(std::time::Duration::from_millis(ms));
    assert_eq!(at(0), at(41));
    assert_eq!(at(42), at(83));
    assert_ne!(at(41), at(42));
    assert_eq!(at(1000), 24);
    assert_eq!(noise([12, 34], 5), noise([12, 34], 5));
    let differ = (0..1000)
        .filter(|&x| noise([x, 9], 5) != noise([x, 9], 6))
        .count();
    assert!(differ > 990, "{differ}");
}

#[test]
fn the_grain_neither_lightens_nor_marks_black_and_white() {
    // As many grains lighter as darker, within the draw's own spread.
    let n = 200 * 200;
    let count = f64::from(n);
    let draw = |i: u32, dx: u32, dy: u32| f64::from(noise([i % 200 + dx, i / 200 + dy], 3));
    assert!((0..n).all(|i| (-1.0..=1.0).contains(&draw(i, 0, 0))));
    let mean = (0..n).map(|i| draw(i, 0, 0)).sum::<f64>() / count;
    let square = (0..n).map(|i| draw(i, 0, 0).powi(2)).sum::<f64>() / count;
    assert!(mean.abs() < 0.01, "{mean}");
    assert!((square - 1.0 / 6.0).abs() < 0.01, "{square}");
    // Neighbours are drawn apart: no lines, no blocks.
    for (dx, dy) in [(1, 0), (0, 1), (1, 1)] {
        let alike = (0..n).map(|i| draw(i, 0, 0) * draw(i, dx, dy)).sum::<f64>() / count * 6.0;
        assert!(alike.abs() < 0.03, "{dx} {dy}: {alike}");
    }
    let grain = with(Finish {
        grain: 1.0,
        ..Finish::default()
    });
    for x in 0..64 {
        for hdr in [false, true] {
            let white = if hdr {
                crate::color::nits_to_pq(200.0)
            } else {
                1.0
            };
            // A highlight above paper white is left as it is too.
            let high = if hdr {
                crate::color::nits_to_pq(900.0)
            } else {
                1.0
            };
            for v in [white, high] {
                let at = ([0.5, 0.5], [x, 11]);
                let out = finished([v; 3], &Around::flat([v; 3]), at, &grain, &frame(hdr), 1.0);
                assert!(close(out, [v; 3], 1e-3), "{out:?}");
            }
        }
    }
}

#[test]
fn a_grain_is_one_pixel_and_two_in_4k() {
    let cell = |h: f32| {
        Finish::default()
            .effective(&Frame {
                shown: [h * 16.0 / 9.0, h],
                ..frame(false)
            })
            .cell
    };
    assert_eq!(
        [720.0, 1080.0, 1440.0, 1600.0, 2160.0].map(cell),
        [1, 1, 1, 1, 2]
    );
}

/// A flat area is left to the bit, and the step is bounded, so black, white
/// and the order of the lights hold whatever is around.
#[test]
fn the_local_filters_leave_a_flat_area_and_are_bounded() {
    let e = Finish {
        clarity: 1.0,
        sharpness: 1.0,
        ..Finish::default()
    }
    .effective(&frame(false));
    for i in 0..=100 {
        let x = i as f32 / 100.0;
        assert_eq!(detail(x, x, [x; 8], &e), 1.0);
        for near in [0.0, 0.3, 1.0] {
            for ring in [0.0, 0.12, x - 0.125, x + 0.125, 0.9, 1.0] {
                let ratio = detail(x, near, [ring; 8], &e);
                assert!(
                    ratio > 0.2 && x * ratio <= 1.0 + 1e-6,
                    "{x} {near} {ring}: {ratio}"
                );
            }
        }
    }
    assert_eq!(
        detail(1.4, 0.2, [0.3; 8], &e),
        1.0,
        "a highlight above white"
    );
}

/// White letters on a dark ground: the ground beside them does not darken
/// and the letters do not glow, more than an eye can see.
#[test]
fn a_letter_gets_no_halo() {
    let e = Finish {
        clarity: 1.0,
        sharpness: 1.0,
        ..Finish::default()
    }
    .effective(&frame(false));
    for ground in [0.05f32, 0.15, 0.3] {
        // On the ground, one neighbour and four taps on the letter.
        let mut rings = [ground; 8];
        rings[..4].fill(1.0);
        let near = (3.0 * ground + 1.0) / 4.0;
        let change = ground * detail(ground, near, rings, &e) - ground;
        assert!(change.abs() < 0.055, "{ground}: {change}");
        // With the local contrast alone: nothing, the letter is out of reach.
        let clarity = Effective {
            sharpness: 0.0,
            ..e
        };
        assert_eq!(detail(ground, near, rings, &clarity), 1.0, "{ground}");
        assert_eq!(
            detail(1.0, (3.0 + ground) / 4.0, [ground; 8], &e),
            1.0,
            "the letter"
        );
    }
}

#[test]
fn a_texture_stands_out_more() {
    let off = Finish::default();
    let e = |finish: Finish| finish.effective(&frame(false));
    // A pixel lighter than what is around it is lightened, a darker one darkened.
    for (what, finish) in [
        (
            "local contrast",
            Finish {
                clarity: 0.5,
                ..off
            },
        ),
        (
            "sharpening",
            Finish {
                sharpness: 0.5,
                ..off
            },
        ),
    ] {
        assert!(detail(0.5, 0.46, [0.46; 8], &e(finish)) > 1.01, "{what}");
        assert!(detail(0.5, 0.54, [0.54; 8], &e(finish)) < 0.99, "{what}");
    }
}

#[test]
fn the_constants_are_in_the_shader_s_order() {
    let finish = Finish {
        two_strip: 0.5,
        clarity: 0.4,
        sharpness: 0.3,
        shadow_hue: 215.0,
        light_hue: 50.0,
        split: 0.6,
        neutral_greys: 0.35,
        grain: 0.2,
        vignette: 0.7,
    };
    let e = finish.effective(&frame(true));
    let k = e.constants();
    let f = |i: usize| f32::from_bits(k[i]);
    for i in 0..3 {
        assert_eq!([f(4 * i), f(4 * i + 1), f(4 * i + 2)], e.strips[i]);
    }
    assert_eq!([f(3), f(7), f(11)], [e.clarity, e.sharpness, e.split]);
    assert_eq!([f(12), f(13), f(14)], e.shadow);
    assert_eq!([f(16), f(17), f(18)], e.light);
    assert_eq!([f(15), f(19)], [e.grain, e.vignette]);
    assert_eq!([f(20), f(21), f(22)], [1.0 / 2560.0, 1.0 / 1440.0, 1.0]);
    assert_eq!(f(23), crate::color::nits_to_pq(200.0));
    assert_eq!([f(24), f(25)], e.across);
    let all = LOCAL | STRIPS | TWO_TONES | VIGNETTE | GRAIN | GREYS;
    assert_eq!(&k[26..29], &[7, 1, all]);
    assert_eq!(f(29), e.greys);
}

/// The ready-made looks as the settings menu gives them.
fn looks() -> Vec<(&'static str, Grade)> {
    use leonida_game::settings::{Color, LOOKS, SETTINGS, Target};
    let of = |look: &'static leonida_game::settings::Look| {
        let mut g = Grade::default();
        for (key, text) in look.values {
            let def = SETTINGS.iter().find(|s| s.key == *key).expect(key);
            let value = def.choices.iter().find(|c| c.text == *text).expect(text);
            let Target::Color(part) = def.target else {
                panic!("{key} is no colour option")
            };
            let part = match part {
                Color::Saturation => &mut g.saturation,
                Color::Contrast => &mut g.contrast,
                Color::Warmth => &mut g.warmth,
                Color::TintHue => &mut g.tint_hue,
                Color::TintStrength => &mut g.tint_strength,
                Color::Cine => &mut g.cine,
                Color::TwoStrip => &mut g.finish.two_strip,
                Color::Clarity => &mut g.finish.clarity,
                Color::Sharpness => &mut g.finish.sharpness,
                Color::ShadowHue => &mut g.finish.shadow_hue,
                Color::LightHue => &mut g.finish.light_hue,
                Color::Split => &mut g.finish.split,
                Color::NeutralGreys => &mut g.finish.neutral_greys,
                Color::Grain => &mut g.finish.grain,
                Color::Vignette => &mut g.finish.vignette,
            };
            *part = value.value as f32;
        }
        (look.key, g)
    };
    LOOKS.iter().map(of).collect()
}

/// Each look on a picture: black kept, no channel out of range, a lighter
/// grey never darker, and the middle grey still one: no look hides the night.
#[test]
fn every_ready_made_look_keeps_black_and_the_order_of_the_greys() {
    for (name, look) in looks() {
        for hdr in [false, true] {
            let white = look.finish.effective(&frame(hdr)).white;
            let shot = |c: [f32; 3], look: &Grade| {
                finished(c, &Around::flat(c), CENTRE, look, &frame(hdr), 1.0)
            };
            assert!(
                close(shot([0.0; 3], &look), [0.0; 3], 2e-6),
                "{name}, HDR {hdr}"
            );
            for c in colours() {
                let out = shot(c, &look);
                assert!(
                    out.iter().all(|v| (0.0..=1.0).contains(v)),
                    "{name}, HDR {hdr}, {c:?}: {out:?}"
                );
            }
            let still = Grade {
                finish: Finish {
                    grain: 0.0,
                    ..look.finish
                },
                ..look
            };
            let light = |v: f32| dot(shot([v * white; 3], &still), luma(hdr)) / white;
            let greys: Vec<f32> = (0..=100).map(|i| light(i as f32 / 100.0)).collect();
            assert!(
                greys.windows(2).all(|w| w[1] >= w[0] - 1e-5),
                "{name}, HDR {hdr}: {greys:?}"
            );
            assert!(
                (0.35..0.65).contains(&greys[50]),
                "{name}, HDR {hdr}: {}",
                greys[50]
            );
            assert!(
                greys[20] > 0.1,
                "{name}, HDR {hdr}: a dark grey is lost, {}",
                greys[20]
            );
        }
    }
}
