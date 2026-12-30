//! The camera as the programs want it, and the words they are given with it. From an earlier port (origin: NOTICE.md).
use super::Lane;
use super::config::Params;
use crate::engine::path_tracing as title;

/// Words of the programs' constants (`shaders/path_tracing/frame.hlsli`).
pub(super) const WORDS: usize = 56;

pub(super) const DEPTH_INVERTED: u32 = 1;
pub(super) const FAR_BOUND: u32 = 2;
pub(super) const STOCK_HITS: u32 = 4;
pub(super) const PROBES_BOUND: u32 = 8;
pub(super) const NEAR_POSITIONS: u32 = 32;
pub(super) const FAR_POSITIONS: u32 = 64;
pub(super) const BOUNCE_SUN: u32 = 128;
pub(super) const SUN_LIGHT_BOUND: u32 = 256;
pub(super) const SUN_SCALE_BOUND: u32 = 512;
pub(super) const SUN_CLOUDS_BOUND: u32 = 1024;
/// The rays of successive frames are of one sequence.
pub(super) const STEADY_SAMPLES: u32 = 1 << 16;

/// Words that [`super::gpu`] fills in, by what the engine has just now.
pub(super) mod word {
    pub(crate) const FLAGS: usize = 23;
    pub(crate) const CACHE_SHIFT: usize = 32;
    pub(crate) const HARMONICS_SHIFT: usize = 33;
    pub(crate) const EXPOSURE_SHIFT: usize = 34;
    pub(crate) const SUN_LIGHT_SHIFT: usize = 40;
    pub(crate) const SUN_SCALE_SHIFT: usize = 41;
    pub(crate) const SUN_CLOUDS_SHIFT: usize = 42;
    pub(crate) const RECORDS: usize = 43;
    pub(crate) const SLOTS: usize = 46;
    /// Which of the sun's own inputs are there ([`super::sun_bound`]).
    pub(crate) const SUN_BOUND: usize = 47;
    /// The flat depth, the height, the kinds of surfaces.
    pub(crate) const SUN_TEXTURES: usize = 48;
    /// The bytes of the instances and of the projections.
    pub(crate) const SUN_BYTES: usize = 51;
    pub(crate) const CLOUD_TEXTURE: usize = 53;
}

pub(super) mod sun_bound {
    /// The bias; the material's constants are bit 1.
    pub(crate) const CONSTANTS: u32 = 1;
    pub(crate) const CLOUDS: u32 = 8;
    pub(crate) const CLOUDS_WANTED: u32 = 16;
}

pub(super) type Matrices = [[[f32; 4]; 4]; 2];

/// How a point of the picture and its depth become a place before the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lens {
    /// The camera's axes, long enough to reach the picture's edges.
    pub(super) rays: [[f32; 3]; 3],
    /// `a / (b * depth + c)` is how far away it is.
    pub(super) depth: [f32; 3],
    pub(super) inv_size: [f32; 2],
    pub(super) jitter: [f32; 2],
    pub(super) depth_inverted: bool,
}

impl Lens {
    /// From the world to the camera, which looks along z, and from there to the picture.
    pub(super) fn of_matrices([to_view, to_clip]: &Matrices, render: [u32; 2], jitter: [f32; 2], depth_inverted: bool) -> Option<Self> {
        let axis = |c: usize, scale: f32| [to_view[0][c] * scale, to_view[1][c] * scale, to_view[2][c] * scale];
        let lens = Self {
            rays: [axis(0, to_clip[0][0].recip()), axis(1, to_clip[1][1].recip()), axis(2, 1.0)],
            depth: [to_clip[3][2], 1.0, -to_clip[2][2]],
            inv_size: render.map(|n| (n as f32).recip()),
            jitter,
            depth_inverted,
        };
        lens.sane().then_some(lens)
    }

    /// The engine's own camera.
    pub(super) fn of_title(c: &title::Camera, size: [u32; 2], jitter: [f32; 2]) -> Option<Self> {
        // (The two may have changed places, for depths that go the other way.)
        let (near, far) = (c.near.min(c.far), c.near.max(c.far));
        if c.near.is_nan()
            || c.far.is_nan()
            || !c.matrix.iter().flatten().all(|v| v.is_finite())
            || !(far.min(1e30) > near && near > 0.0 && (0.01..3.1).contains(&c.fov_degrees.to_radians()) && (0.1..10.0).contains(&c.aspect))
        {
            return None;
        }
        let mut view = [[0.0; 4]; 4];
        for (i, axis) in c.matrix[..3].iter().enumerate() {
            for (j, other) in c.matrix[..=i].iter().enumerate() {
                let dot: f32 = (0..3).map(|k| axis[k] * other[k]).sum();
                if (dot - f32::from(u8::from(i == j))).abs() > 0.02 {
                    return None;
                }
            }
            for j in 0..3 {
                view[j][i] = if i == 2 { -axis[j] } else { axis[j] };
            }
        }
        let mut clip = [[0.0; 4]; 4];
        clip[1][1] = (c.fov_degrees.to_radians() * 0.5).tan().recip();
        clip[0][0] = clip[1][1] / c.aspect;
        if far >= 1e30 {
            clip[3][2] = near;
        } else {
            clip[2][2] = -near / (far - near);
            clip[3][2] = -far * clip[2][2];
        }
        Self::of_matrices(&[view, clip], size, jitter, true)
    }

    fn sane(&self) -> bool {
        let length = |v: &[f32; 3]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let [num, mul, add] = self.depth;
        self.rays.iter().all(|ray| (1e-3..=1e3).contains(&length(ray)))
            && self.jitter.iter().all(|v| v.is_finite())
            && num != 0.0
            && mul != 0.0
            && [num, mul, add].iter().all(|v| v.is_finite())
            && self.inv_size.iter().all(|v| (1.0 / 16384.0..0.1).contains(v))
    }
}

/// All the programs are told of a picture beside textures and buffers.
pub(super) struct Frame<'a> {
    pub(super) lane: Lane,
    pub(super) lens: Lens,
    pub(super) size: [u32; 2],
    pub(super) to_sun: [f32; 3],
    pub(super) sun_color: [f32; 3],
    /// The flags above that hold in any case.
    pub(super) bound: u32,
    pub(super) index: u32,
    pub(super) params: &'a Params,
    /// How far the near structure goes.
    pub(super) near_radius: f32,
    /// Traced with what is known of a picture, and not only for the engine's light to be in our target.
    pub(super) traced: bool,
}

/// Where the near structure's rays begin to count for less, and where they end.
pub(super) fn near_edge(radius: f32) -> [f32; 2] {
    [radius * (1.0 - 2.0 / 15.0), radius]
}

/// How high the cap of the sky is that the sun fills.
pub(super) fn cone_height(radius_deg: f32) -> f32 {
    let half = (f64::from(radius_deg).to_radians() * 0.5).sin();
    (2.0 * half * half) as f32
}

impl Frame<'_> {
    pub(super) fn words(&self) -> [u32; WORDS] {
        let mut words = [0u32; WORDS];
        let mut put = |at: usize, values: &[f32]| {
            for (word, value) in words[at..].iter_mut().zip(values) {
                *word = value.to_bits();
            }
        };
        let (lens, params) = (&self.lens, self.params);
        for (i, ray) in lens.rays.iter().enumerate() {
            put(i * 4, ray);
            put(i * 4 + 3, &[lens.depth[i]]);
        }
        put(12, &lens.inv_size);
        put(14, &lens.jitter);
        put(16, &self.to_sun);
        put(19, &[cone_height(params.sun_radius_deg)]);
        put(25, &[params.split * self.size[0] as f32, params.contact_radius, params.contact_strength]);
        put(30, &[params.guide_roughness, params.bounce_strength]);
        put(35, &[params.bounce_albedo]);
        put(36, &self.sun_color);
        put(39, &[params.bounce_radius]);
        put(44, &near_edge(self.near_radius));
        let rays = match self.lane {
            Lane::Sun => params.sun_rays,
            Lane::Indirect => params.indirect_rays,
            Lane::Guide => 1,
        };
        let flags = self.bound | if lens.depth_inverted { DEPTH_INVERTED } else { 0 };
        words[20..25].copy_from_slice(&[self.size[0], self.size[1], self.index, flags, rays]);
        words[29] = params.indirect_plain as u32;
        words
    }
}
