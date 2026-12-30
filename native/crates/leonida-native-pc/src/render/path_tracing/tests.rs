use super::*;
use camera::{BOUNCE_SUN, DEPTH_INVERTED, FAR_BOUND, Matrices, PROBES_BOUND, STOCK_HITS, WORDS, cone_height};

const RENDER: [u32; 2] = [1536, 1024];

/// It looks over the world with z up.
#[derive(Clone, Copy)]
struct Camera {
    /// Right, up, ahead.
    axes: [[f64; 3]; 3],
    eye: [f64; 3],
    planes: [f64; 2],
    fov_degrees: f64,
    aspect: f64,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

impl Camera {
    fn turned(yaw: f64, pitch: f64, eye: [f64; 3]) -> Self {
        let ((sy, cy), (sp, cp)) = (yaw.sin_cos(), pitch.sin_cos());
        Self { axes: [[cy, sy, 0.0], [sy * sp, -cy * sp, cp], [-sy * cp, cy * cp, sp]], eye, planes: [0.1, 8000.0], fov_degrees: 55.0, aspect: 1.5 }
    }

    fn scales(&self) -> [f64; 2] {
        let up = (self.fov_degrees.to_radians() * 0.5).tan();
        [up * self.aspect, up]
    }

    fn matrices(&self) -> Matrices {
        let mut to_view = [[0.0; 4]; 4];
        for (c, axis) in self.axes.iter().enumerate() {
            (0..3).for_each(|r| to_view[r][c] = axis[r]);
            to_view[3][c] = -dot(self.eye, *axis);
        }
        to_view[3][3] = 1.0;
        let ([near, far], [across, up]) = (self.planes, self.scales());
        let to_clip = [[across.recip(), 0.0, 0.0, 0.0], [0.0, up.recip(), 0.0, 0.0], [0.0, 0.0, -near / (far - near), 1.0], [0.0, 0.0, near * far / (far - near), 0.0]];
        [to_view, to_clip].map(|m| m.map(|row| row.map(|v| v as f32)))
    }

    /// The same as the engine keeps it: its third axis goes back.
    fn title(&self) -> title::Camera {
        let [right, up, ahead] = self.axes;
        let row = |v: [f64; 3], w: f32| [v[0] as f32, v[1] as f32, v[2] as f32, w];
        title::Camera {
            matrix: [row(right, 0.0), row(up, 0.0), row(ahead.map(|v| -v), 0.0), row(self.eye, 1.0)],
            near: self.planes[0] as f32,
            far: self.planes[1] as f32,
            fov_degrees: self.fov_degrees as f32,
            aspect: self.aspect as f32,
        }
    }

    fn project(&self, world: [f64; 3]) -> ([f64; 2], f64) {
        let from_eye = [0, 1, 2].map(|i| world[i] - self.eye[i]);
        let [x, y, z] = self.axes.map(|axis| dot(from_eye, axis));
        let ([across, up], [near, far]) = (self.scales(), self.planes);
        ([(x / (z * across) + 1.0) * 0.5, (1.0 - y / (z * up)) * 0.5], near * (far / z - 1.0) / (far - near))
    }
}

fn frame<'a>(lane: Lane, lens: Lens, params: &'a Params) -> Frame<'a> {
    Frame { lane, lens, size: RENDER, to_sun: [0.0, -1.0, 0.0], sun_color: [0.0; 3], bound: 0, index: 77, params, near_radius: 150.0, traced: true }
}

/// As `frame.hlsli` finds the place of a point.
fn position(words: &[u32; WORDS], pixel: [f64; 2], depth: f64) -> [f64; 3] {
    let f = |at: usize| f64::from(f32::from_bits(words[at]));
    let uv = [0, 1].map(|i| (pixel[i] - f(14 + i)) * f(12 + i));
    let z = f(3) / (f(7) * depth + f(11));
    [0, 1, 2].map(|i| z * (f(i) * (2.0 * uv[0] - 1.0) + f(4 + i) * (1.0 - 2.0 * uv[1]) + f(8 + i)))
}

#[test]
fn both_cameras_find_the_places_that_were_drawn() {
    let camera = Camera::turned(0.6, -0.2, [1500.25, -820.5, 31.75]);
    let jitter = [0.375, -0.25];
    let params = Params::default();
    let lenses = [Lens::of_matrices(&camera.matrices(), RENDER, jitter, true), Lens::of_title(&camera.title(), RENDER, jitter)];
    for lens in lenses {
        let words = frame(Lane::Sun, lens.expect("a camera"), &params).words();
        for distance in [2.0, 25.0, 400.0] {
            for (x, y) in [(0.0, 0.0), (-0.3, 0.2), (0.35, -0.25)] {
                let [right, up, ahead] = camera.axes;
                let from_eye = [0, 1, 2].map(|i| distance * (ahead[i] + x * right[i] + y * up[i]));
                let (uv, depth) = camera.project([0, 1, 2].map(|i| camera.eye[i] + from_eye[i]));
                let pixel = [0, 1].map(|i| uv[i] * f64::from(RENDER[i]) + f64::from(jitter[i]));
                let found = position(&words, pixel, depth);
                assert!((0..3).all(|i| (found[i] - from_eye[i]).abs() < 2e-4 * distance), "{found:?}, not {from_eye:?}");
            }
        }
    }
}

#[test]
fn the_engines_camera_may_have_its_planes_either_way_and_must_be_one() {
    let mut camera = Camera::turned(0.6, -0.2, [0.0; 3]).title();
    let of = |c: &title::Camera| Lens::of_title(c, RENDER, [0.5, -0.25]);
    let lens = of(&camera).unwrap();
    std::mem::swap(&mut camera.near, &mut camera.far);
    assert_eq!(of(&camera), Some(lens));
    assert!(Lens::of_title(&camera, RENDER, [f32::NAN, 0.0]).is_none());
    assert!(of(&title::Camera { near: 0.0, ..camera }).is_none() && of(&title::Camera { aspect: f32::NAN, ..camera }).is_none());
    camera.matrix[1] = camera.matrix[0];
    assert!(of(&camera).is_none());
}

#[test]
fn every_word_is_where_the_programs_look() {
    let lens = Lens::of_matrices(&Camera::turned(0.0, 0.0, [0.0; 3]).matrices(), RENDER, [0.25, 0.5], true).expect("a camera");
    let params = Params { split: 0.5, indirect_plain: Plain::One, bounce_strength: 1.5, ..Params::default() };
    for (lane, rays) in [(Lane::Sun, 2), (Lane::Indirect, 2), (Lane::Guide, 1)] {
        for bound in [0, FAR_BOUND, STOCK_HITS | PROBES_BOUND | BOUNCE_SUN] {
            let words = Frame { bound, sun_color: [1.5, 2.5, 3.5], ..frame(lane, lens, &params) }.words();
            let floats = |at: std::ops::Range<usize>| words[at].iter().map(|&w| f32::from_bits(w)).collect::<Vec<_>>();
            assert_eq!(floats(12..20), [1.0 / 1536.0, 1.0 / 1024.0, 0.25, 0.5, 0.0, -1.0, 0.0, cone_height(0.27)]);
            assert_eq!(words[20..25], [1536, 1024, 77, DEPTH_INVERTED | bound, rays]);
            assert_eq!(floats(25..28), [768.0, 1.75, 0.42]);
            assert_eq!(words[28..30], [0, 2]);
            assert_eq!(floats(30..32), [0.25, 1.5]);
            assert_eq!(floats(35..40), [0.3, 1.5, 2.5, 3.5, 8.0]);
            assert_eq!(floats(44..46), [130.0, 150.0]);
            assert!([32..35, 40..44, 46..WORDS].into_iter().flatten().all(|i| words[i] == 0));
        }
    }
}

#[test]
fn a_small_sun_keeps_its_size() {
    for degrees in [0.05f32, 0.27, 3.0] {
        let exact = 1.0 - f64::from(degrees).to_radians().cos();
        assert!((f64::from(cone_height(degrees)) / exact - 1.0).abs() < 1e-6, "{degrees}");
    }
}

#[test]
fn lite_has_neither_the_sun_nor_light_that_bounces() {
    let [off, lite, full] = [Mode::Off, Mode::Lite, Mode::Full].map(Params::of);
    assert!(!off.indirect && !off.sun && !off.guide && !off.bounces());
    assert!(lite.indirect && !lite.sun && lite.guide && !lite.bounces());
    assert!(full.indirect && full.sun && full.guide && full.bounces() && full.clouds && full.plants);
    assert_eq!([None, Some("0.5"), Some(" 3 "), Some("half"), Some("nan")].map(config::split), [0.0, 0.5, 1.0, 0.0, 0.0]);
    assert_eq!([0, 1, 2, 3].map(Mode::of), [Mode::Off, Mode::Lite, Mode::Full, Mode::Off]);
}

#[test]
fn it_runs_with_rays_in_a_changed_program_and_with_ray_reconstruction_alone() {
    let restart = Err(Held::Restart);
    assert_eq!(chosen(Mode::Off, false, restart, false), Ok(Mode::Off));
    for mode in [Mode::Lite, Mode::Full] {
        assert_eq!(chosen(mode, false, Ok(()), true), Err(Held::Rays));
        assert_eq!(chosen(mode, true, restart, true), Err(Held::Restart));
        assert_eq!(chosen(mode, true, Ok(()), false), Err(Held::RayReconstruction));
        assert_eq!(chosen(mode, true, Ok(()), true), Ok(mode));
    }
    assert_eq!([false, true].map(not_in_place), [Held::Restart, Held::Program]);
}

#[test]
fn nothing_of_it_runs_when_nobody_asks() {
    assert!(!on() && !waits() && asked() == Mode::Off && why_not().is_none());
    assert_eq!((wants(), lighting(None), wants_plants()), (title::Wants::default(), [false; 2], false));
    let before = epoch();
    on_reset(true);
    assert!(epoch() == before && !on() && lit_now(0).is_none());
}

#[test]
fn at_night_the_shadow_stays_the_engines() {
    let day = title::KeyLight { direction: [0.0, 0.6, 0.8], radiance: [1.0; 3], is_sun: true };
    assert!(!is_dark(&day));
    let dark = [title::KeyLight { is_sun: false, ..day }, title::KeyLight { direction: [0.0, 0.8, -0.6], ..day }, title::KeyLight { radiance: [0.0; 3], ..day }];
    assert!(dark.iter().all(is_dark));
}

#[test]
fn a_place_says_what_it_shows_and_where_that_begins() {
    use slots::{RAW_BUFFER, Slot, TEXTURE, TYPED_WORDS, shows};
    let all = [Slot::default(), Slot::new(RAW_BUFFER, 5, 8, 120), Slot::new(TYPED_WORDS, 9, 0, 128), Slot::new(TEXTURE, 3, 0, 0), Slot::default()];
    assert_eq!(size_of::<Slot>(), 12);
    assert_eq!((all[1].bias, all[1].bytes, all[2].bias, all[2].bytes), (8, 120, 4, 128));
    assert!(shows(&all, 1, RAW_BUFFER, 120) && !shows(&all, 1, RAW_BUFFER, 121) && !shows(&all, 1, TEXTURE, 0));
    assert!(shows(&all, 2, TYPED_WORDS, 4) && shows(&all, 3, TEXTURE, 0));
    assert!([0, 4, 5].iter().all(|&slot| !shows(&all, slot, 0, 0)));
}
