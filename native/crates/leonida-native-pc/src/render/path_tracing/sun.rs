//! What the engine's own programs for the sun's shadow and for its probes were given: ours read the same. Looked at right after the engine's dispatch,
//! which goes on as it was. From an earlier port (origin: NOTICE.md).
use crate::render::{
    engine::Pipe,
    frames, hooks,
    recorder::{Recorder, Renderer},
    records::Says,
    textures::Tex,
};
use std::sync::{Arc, Mutex};

/// The sun's shadow by rays: the entry of its first table with the picture's depth.
const DEPTH: u32 = 37;
/// And with the bytes of its constants, the materials', the instances of flat things and how a picture lies on them.
const BUFFERS: [u32; 4] = [70, 10, 1, 21];
/// And with the flat depth, the ground's height, and the kinds of surfaces.
const TEXTURES: [u32; 3] = [45, 43, 25];
/// The clouds: their numbers and their picture, for all programs of the sun's shadow.
const CLOUD_NUMBERS: u32 = 9;
const CLOUD_PICTURE: u32 = 39;
/// So many bytes of the clouds' numbers and of how they lie over the world are read.
pub(super) const CLOUD_BYTES: [u64; 2] = [588, 576];

/// What reads the engine's probes of the light around.
const PROBES: u64 = 0xb957_ea3d_2463_8c72;
/// Its entries: the grid's numbers, which probe is where, their light, how far they see.
const PROBE_TABLE: [u32; 4] = [20, 22, 8, 65];

/// The sun's shadow by rays. The number: the entry of the second table with how the clouds lie over the world (0: it has none).
#[rustfmt::skip]
const SHADOWS: [(u64, u8); 28] = [
    (0x1250_dc06_56b3_c091, 15), (0x1782_9ac7_1aab_4e8d,  0), (0x2219_25bf_9ed4_e06e, 15), (0x22f3_f0f7_4693_bff9, 15),
    (0x43ce_3255_529b_200a, 13), (0x534b_3645_dd34_4ab2, 15), (0x693d_1d78_7d4a_22eb, 15), (0x7ec1_22fc_9eed_f367, 15),
    (0x8137_8347_8ebb_80e6, 15), (0x8816_46f6_29ed_5b13, 13), (0x9701_445d_b7a7_e2f9, 13), (0x9ad3_5778_22ed_8af2, 13),
    (0xa054_4eac_81df_1fc8,  0), (0xa1b2_0bc4_7e3c_9597,  0), (0xa41f_0b55_3a07_e79d, 15), (0xa96b_b7e1_9625_fc8d, 13),
    (0xafee_a48b_bb99_13ad,  0), (0xb1e1_f8b5_8b12_a8bb, 13), (0xba26_3b6a_b4b6_d619,  0), (0xc2d3_fdef_fa83_9418, 13),
    (0xd4c3_2d1e_a3b6_76be,  0), (0xd50c_03da_6d93_5d87, 13), (0xe8c9_6235_8d86_2e3f,  0), (0xe9c3_9e7e_fe3c_508d, 13),
    (0xf656_e96a_62bb_116b, 13), (0xfb51_5ca9_5d69_4c18, 15), (0xff6a_0985_6687_7642,  0), (0xffd9_788b_a9fe_c033, 15),
];
/// The sun's shadow by maps, a tile at a time: these run with every quality, and have the clouds with the camera in the middle.
const TILED: [u64; 6] = [0x191e_caed_66ee_a3b1, 0x65de_113e_23fa_4fdd, 0x804b_342c_b4b9_d1e9, 0x922e_1d0e_e1e1_9a85, 0xab54_55fc_6abb_804f, 0xbe6c_e5d8_49d5_1127];
const TILED_CLOUDS: u32 = 7;

/// The clouds' shadow.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(super) struct Clouds {
    /// Their numbers, and how they lie over the world: the title's address and the bytes.
    pub(super) buffers: [(u64, u64); 2],
    pub(super) picture: u32,
    /// The slot with their numbers.
    pub(super) numbers: u32,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Inputs {
    pub(super) buffers: [(u64, u64); 4],
    pub(super) textures: [u32; 3],
    pub(super) clouds: Option<Clouds>,
    /// The slots with the probes ([`PROBE_TABLE`]).
    pub(super) probes: [u32; 4],
}

/// For the depths of two pictures: since which frame.
static INPUTS: Mutex<[Option<(u32, u64, Inputs)>; 2]> = Mutex::new([None; 2]);
static CLOUDS: Mutex<Option<(u64, Clouds)>> = Mutex::new(None);
static PROBED: Mutex<Option<(u64, [u32; 4])>> = Mutex::new(None);

use super::held;

fn shadow(program: u64) -> Option<u8> {
    SHADOWS.binary_search_by_key(&program, |s| s.0).ok().map(|i| SHADOWS[i].1)
}

/// The engine has just dispatched something.
///
/// # Safety
/// As [`Recorder::says`].
pub(in crate::render) unsafe fn capture(rec: &mut Recorder, pipe: Pipe) {
    let Some(program) = rec.hashes()[0] else { return };
    let (shadow, tiled) = (shadow(program), TILED.binary_search(&program).is_ok());
    if program != PROBES && !tiled && shadow.is_none() || !super::sun_wanted() {
        return;
    }
    let r = rec.renderer();
    let slot = |rec: &mut Recorder, entry| {
        // SAFETY: the caller's.
        unsafe { rec.record_of(pipe, 0, entry) }.and_then(hooks::view_place).map(|place| r.views.of(place)).unwrap_or_default()
    };
    let now = frames::now();
    if program == PROBES {
        *held(&PROBED) = Some((now, PROBE_TABLE.map(|entry| slot(rec, entry))));
        return;
    }
    let mut clouds = |entry| {
        // SAFETY: the caller's.
        let (numbers, over) = unsafe { (rec.bytes_said(pipe, 0, CLOUD_NUMBERS)?, rec.bytes_said(pipe, 1, entry)?) };
        let c = Clouds { buffers: [numbers, over], picture: slot(rec, CLOUD_PICTURE), numbers: slot(rec, CLOUD_NUMBERS) };
        (numbers.1 >= CLOUD_BYTES[0] && over.1 >= CLOUD_BYTES[1] && c.picture != 0).then_some(c)
    };
    let Some(entry) = shadow else {
        if let Some(clouds) = clouds(TILED_CLOUDS) {
            *held(&CLOUDS) = Some((now, clouds));
        }
        return;
    };
    let clouds = if entry == 0 { None } else { clouds(entry.into()) };
    // SAFETY: the caller's.
    let Some(Says::Shader { resource, .. }) = (unsafe { rec.says(pipe, 0, DEPTH) }) else { return };
    let Some(depth) = r.textures.get(resource.object) else { return };
    // SAFETY: the caller's.
    let buffers = BUFFERS.map(|entry| unsafe { rec.bytes_said(pipe, 0, entry) }.unwrap_or_default());
    let textures = TEXTURES.map(|entry| slot(rec, entry));
    let mut all = held(&INPUTS);
    let at = all.iter().position(|x| x.is_some_and(|(id, ..)| id == depth.id)).unwrap_or_else(|| usize::from(all[1].map(|s| s.1) < all[0].map(|s| s.1)));
    // (Of the several for a picture not each has the clouds.)
    let before = all[at].filter(|&(id, frame, _)| id == depth.id && now.abs_diff(frame) <= 1).and_then(|(.., i)| i.clouds);
    all[at] = Some((depth.id, now, Inputs { buffers, textures, clouds: clouds.or(before), probes: [0; 4] }));
}

/// What there is for the picture with this depth. The textures go to `used`, for they are read; none that is there already is given.
pub(super) fn for_depth(r: &Renderer, depth: u32, used: &mut Vec<Arc<Tex>>) -> Inputs {
    let now = frames::now();
    let mut live = held(&INPUTS).iter().flatten().find(|(id, frame, _)| *id == depth && now.abs_diff(*frame) <= 1).map(|v| v.2).unwrap_or_default();
    if live.clouds.is_none() {
        live.clouds = held(&CLOUDS).filter(|(frame, _)| now.abs_diff(*frame) <= 2).map(|c| c.1);
    }
    if let Some((_, probes)) = held(&PROBED).filter(|(frame, _)| now.abs_diff(*frame) <= 4) {
        live.probes = probes;
    }
    let surfaces = used.len();
    let picture = live.clouds.as_mut().map(|c| &mut c.picture);
    for slot in live.textures.iter_mut().chain(picture).chain([&mut live.probes[3]]).filter(|s| **s != 0) {
        match r.views.texture_shown(*slot) {
            Some((_, Some(tex))) if used[..surfaces].iter().any(|t| t.id == tex.id) => *slot = 0,
            Some((_, Some(tex))) => {
                if !used.iter().any(|t| t.id == tex.id) {
                    used.push(tex);
                }
            }
            Some((_, None)) => {}
            None => *slot = 0,
        }
    }
    live
}

pub(super) fn forget() {
    *held(&INPUTS) = [None; 2];
    *held(&CLOUDS) = None;
    *held(&PROBED) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_program_of_the_suns_shadow_is_found_with_its_clouds() {
        assert!(SHADOWS.windows(2).all(|w| w[0].0 < w[1].0) && TILED.windows(2).all(|w| w[0] < w[1]));
        assert!(TILED.iter().all(|&p| shadow(p).is_none()) && shadow(PROBES).is_none());
        assert_eq!([13, 15, 0].map(|entry| SHADOWS.iter().filter(|s| s.1 == entry).count()), [10, 10, 8]);
        assert_eq!([0x43ce_3255_529b_200a, 0x1250_dc06_56b3_c091, 0x1782_9ac7_1aab_4e8d, 1].map(shadow), [Some(13), Some(15), Some(0), None]);
    }
}
