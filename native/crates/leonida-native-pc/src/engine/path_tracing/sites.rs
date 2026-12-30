//! Where the engine has what is traced for, in the program of this build. The variables are known by the instructions that name them, which are looked at
//! before anything is changed. From an earlier port (origin: NOTICE.md).

/// Which buffer of a ring of the engine's is this frame's.
pub(super) const RING_INDEX: usize = 0x4E6_CF90;
/// Which of the scene's structures has what is far away.
pub(super) const SELECTOR_GETTER: usize = 0x515_4180;
/// Whether a structure of the scene is there.
pub(super) const VALID_PARTITION: usize = 0x4FD_8570;
/// The buffer with the exposure of the picture.
pub(super) const EXPOSURE: usize = 0x50C_CAD0;
/// The view of the light that came by way of other surfaces.
pub(super) const INDIRECT_VIEW: usize = 0x55B_EEA0;
/// Gives the next program the sun's shadow, and the function that does it for any texture.
pub(super) const SUN_BIND: usize = 0x1D_9830;
pub(super) const BIND_TEXTURE: usize = 0x4E2_F6F0;
/// The target with the sun's shadow.
pub(super) const SUN_TARGET: usize = 0x329_3020;
/// Describes a target, makes one, and lets one go.
pub(super) const INIT_DESC: usize = 0x501_F4A0;
pub(super) const CREATE_TARGET: usize = 0x164_7940;
pub(super) const RELEASE_TARGET: usize = 0x529_C130;
/// Adds all light up for the picture.
pub(super) const LIGHTING: usize = 0x35D_B660;
/// Makes the targets the surfaces are drawn into, and lets them go.
pub(super) const CREATE_GUIDES: usize = 0x570_6610;
pub(super) const DESTROY_GUIDES: usize = 0x355_CBE0;
/// Says that a texture is used otherwise from here on.
pub(super) const TRANSITION: usize = 0x4DB_CE00;
/// Hands in what is noted for a list, and begins one. (Both are the renderer's by the time they are called.)
pub(super) const FLUSH: usize = 0x4E3_4020;
pub(super) const TAKE_LIST: usize = 0x18_8430;
/// Moves the camera of a view by part of a pixel.
pub(super) const CLIP_JITTER: usize = 0x6E_3250;

/// What each part of a structure is made of, for programs that trace.
pub(super) const HIT_RING: usize = 0x840_6368;
/// What rays go through.
pub(super) const MAIN_SCENE: usize = 0x852_7DC8;
pub(super) const SELECTOR: usize = 0x852_7E02;
/// Where the light of the sky that casts shadows comes from, how strong it is and its colour, and where the sun is.
pub(super) const DIRECTION: usize = 0x861_7F90;
pub(super) const STRENGTH: usize = 0x861_7FA0;
pub(super) const TINT: usize = 0x861_7FB0;
pub(super) const SUN: usize = 0x861_7E50;
/// The light from other surfaces: whether there is any, which of its two targets is this frame's, whether it can be read, the targets and their views.
pub(super) const GI_ENABLED: usize = 0x876_A0D8;
pub(super) const PARITY: usize = 0x876_A128;
pub(super) const GI_VALID: usize = 0x876_A180;
pub(super) const DIFFUSE: usize = 0x876_A1F0;
pub(super) const DIFFUSE_SRV: usize = 0x876_A210;
/// The sun's shadow, and the name programs know it by.
pub(super) const SUN_TEXTURE: usize = 0x84D_CC30;
pub(super) const SUN_KEY: usize = 0x8FC_F874;
/// The way surfaces face, how far away they are, and what kind they are.
pub(super) const NORMAL: usize = 0x918_8B48;
pub(super) const DEPTH: usize = 0x766_5BC0;
pub(super) const FLAGS: usize = 0x8D4_1F58;
/// How many textures have a state of their own.
pub(super) const TRACKED: usize = 0xA94_3AB8;
/// The views of the game, and which of them is recorded and drawn.
pub(super) const VIEWPORTS: usize = 0xA94_BBB0;
pub(super) const RECORDED: usize = 0xA21_0D10;
pub(super) const RENDERED: usize = 0xA21_0D14;

/// Bytes from one view to the next.
pub(super) const VIEWPORT_STRIDE: usize = 0x730;

/// Code that has to stand at a place.
type Guard = (usize, &'static [u8]);

/// An instruction that names `target` by how far that is from its own end, `trailing` bytes behind the number.
const fn reference(at: usize, code: &'static [u8], target: usize, trailing: usize) -> Guard {
    let i = code.len() - trailing - 4;
    let away = i32::from_le_bytes([code[i], code[i + 1], code[i + 2], code[i + 3]]);
    assert!((at + code.len()).wrapping_add_signed(away as isize) == target);
    (at, code)
}

#[rustfmt::skip]
pub(super) const GUARDS: &[Guard] = &[
    // Where the functions begin.
    (RING_INDEX, b"\x56\x57\x48\x83\xec\x28\x8b\x05\x90\xbb\xf9\x01"),
    (VALID_PARTITION, b"\x48\x8b\x41\x08\x89\xd2\x48\x83\x3c\xd0\x00\x0f\x85\x0f\x00\x00\x00"),
    (EXPOSURE, b"\x48\x63\x05\x4d\xac\x69\x03\x48\x8d\x0d\x12\xaa\x69\x03"),
    (BIND_TEXTURE, b"\x41\x57\x41\x56\x56\x57\x53\x48\x83\xec\x20\x48\x89\xd7"),
    (SUN_TARGET, b"\x48\x8b\x05\x09\x9c\x24\x05\xc3"),
    (INIT_DESC, b"\x56\x53\x44\x0f\xb7\x5c\x24\x50\x8a\x44\x24\x40"),
    (CREATE_TARGET, b"\x41\x57\x41\x56\x41\x55\x41\x54\x56\x57\x55\x53"),
    (RELEASE_TARGET, b"\x56\x48\x83\xec\x20\x66\xbe\xff\xff\x66\xf0\x0f\xc1\x71\x10"),
    (LIGHTING, b"\x41\x56\x56\x57\x53\x48\x83\xec\x48\x8b\x05\xbd\xd4\x82\x03"),
    (CREATE_GUIDES, b"\x41\x57\x41\x56\x41\x54\x56\x57\x55\x53\x48\x81\xec\xc0\x00\x00\x00"),
    (DESTROY_GUIDES, b"\x48\x83\xec\x28\x48\x8b\x0d\x75\xd1\x20\x05\xe8\x70\xbc\x61\xfe"),
    (TRANSITION, b"\x41\x57\x41\x56\x41\x55\x41\x54\x56\x57\x55\x53"),
    (FLUSH, b"\x83\xb9\xa0\xb1\x01\x00\x00\x0f\x85\xb3\xe0\x1f\xfb"),
    (TAKE_LIST, b"\x41\x56\x56\x57\x53\x48\x83\xec\x28\x4c\x8b\x71\x08"),
    (CLIP_JITTER, b"\x56\x57\x53\x48\x83\xec\x20\x8b\x05\xcf\x58\x72\x06"),
    // How the ring is read, the way round of the scene's two structures, the views' stride, and where a view keeps which way its depth goes and by how
    // much it is moved.
    (0x16F_0426, b"\x48\x8b\x3d\x3b\x5f\xd1\x06\x48\x89\xf9"),
    (0x16F_0435, b"\x89\xc0\x4c\x8b\x04\xc7"),
    (0x515_4180, b"\x0f\xb6\x05\x7b\x3c\x3d\x03\xc3"),
    (0x533_9370, b"\xc5\xf8\x28\x05\x18\xec\x2d\x03\xc5\xf8\x29\x01\xc3"),
    (0x55B_EEA0, b"\x80\x3d\x31\xb2\x1a\x03\x01\x75\x34\x80\x3d\xd0\xb2\x1a\x03\x01\x75\x2b\x8b\x0d\x70\xb2\x1a\x03\xb8\x01\x00\x00\x00\x48\x8d\x15\x2c\xb3\x1a\x03\x48\x29\xc8\x48\x83\x3c\xc2\x00\x74\x1c\x48\x8d\x0d\x3b\xb3\x1a\x03\x48\x8d\x04\xc1\x48\x8b\x00\xc3"),
    (0x1D_9830, b"\x48\x8b\x05\xf9\x33\x30\x08\x48\x8b\x48\x08\xe9\x00\x00\x00\x00\x48\x89\xca\x0f\xb7\x0d\x2a\x60\xdf\x08\xe9\xa1\x5e\xc5\x04"),
    (0x4F9_04BB, b"\x48\x69\xc0\x30\x07\x00\x00\xc4\xa1\x78\x28\x84\x30\xf0\x00\x00\x00"),
    (0x28E_F268, b"\x0f\xb6\x86\x47\x01\x00\x00"),
    (0x28E_F638, b"\xc5\xfa\x11\x84\x99\x18\x01\x00\x00\xc5\xfa\x11\x8c\x99\x20\x01\x00\x00\xc5\xf2\x59\x0d\xb2\x01\x86\x03\xc5\xfa\x58\xc0\x48\x8d\x54\x24\x30\xc5\xfa\x11\x02\xc5\xfa\x11\x4a\x04"),
    // Who names the variables.
    reference(0x16F_0430, b"\xe8\x5b\xcb\x77\x03", RING_INDEX, 0),
    reference(0x16F_0426, b"\x48\x8b\x3d\x3b\x5f\xd1\x06", HIT_RING, 0),
    reference(0x27_FED6, b"\x48\x8b\x0d\xeb\x7e\x2a\x08", MAIN_SCENE, 0),
    reference(0x515_4180, b"\x0f\xb6\x05\x7b\x3c\x3d\x03", SELECTOR, 0),
    reference(0x533_9370, b"\xc5\xf8\x28\x05\x18\xec\x2d\x03", DIRECTION, 0),
    reference(0x533_9350, b"\xc5\xfa\x10\x05\x48\xec\x2d\x03", STRENGTH, 0),
    reference(0xA9_56E0, b"\xc5\xf8\x28\x05\xc8\x28\xb8\x07", TINT, 0),
    reference(0x66_8BB0, b"\xc5\xf8\x28\x05\x98\xf2\xfa\x07", SUN, 0),
    reference(0x55B_EEA0, b"\x80\x3d\x31\xb2\x1a\x03\x01", GI_ENABLED, 1),
    reference(0x55B_EEB2, b"\x8b\x0d\x70\xb2\x1a\x03", PARITY, 0),
    reference(0x55B_EEA9, b"\x80\x3d\xd0\xb2\x1a\x03\x01", GI_VALID, 1),
    reference(0x55B_EEBD, b"\x48\x8d\x15\x2c\xb3\x1a\x03", DIFFUSE, 0),
    reference(0x55B_EECE, b"\x48\x8d\x0d\x3b\xb3\x1a\x03", DIFFUSE_SRV, 0),
    reference(0x1D_9830, b"\x48\x8b\x05\xf9\x33\x30\x08", SUN_TEXTURE, 0),
    reference(0x1D_9843, b"\x0f\xb7\x0d\x2a\x60\xdf\x08", SUN_KEY, 0),
    reference(0x1D_9925, b"\x48\x8b\x15\x1c\xf2\xfa\x08", NORMAL, 0),
    reference(0x1ED_BB9C, b"\x4c\x8b\x05\x1d\xa0\x78\x05", DEPTH, 0),
    reference(0xCD_1791, b"\x4c\x8b\x05\xc0\x07\x07\x08", FLAGS, 0),
    reference(0x16F_0447, b"\x66\x3b\x05\x6a\x36\x25\x09", TRACKED, 0),
    reference(0x4F9_046C, b"\x4c\x8d\x35\x3d\xb7\x9b\x05", VIEWPORTS, 0),
    reference(0x28E_F56D, b"\x48\x63\x1d\x9c\x17\x92\x07", RECORDED, 0),
    reference(0x3_8430, b"\x48\x63\x05\xdd\x88\x1d\x0a", RENDERED, 0),
];
