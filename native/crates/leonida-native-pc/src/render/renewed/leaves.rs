//! The test that cuts leaves out of their cards in the sun's shadows (`shaders/replace/sun_uv_alpha.hlsli`), on the card: made-up records, triangles
//! and a leaf whose left half is there.
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::pipelines::tests::compiled;
use super::super::testgpu::{Gpu, committed};
use super::tiles::{launch, texture};
use super::*;

/// Where the views lie in the heap.
const INDICES: u32 = 2;
const FLOATS: u32 = 3;
const PACKED: u32 = 4;
const LEAF: u32 = 5;
/// The leaf's sides.
const SIDE: u32 = 64;
/// What the list of strides says of those places, in their order: nothing of what is no buffer.
const STRIDES: [u32; 8] = [1, 116, 1, 8, 4, 0, 0, 0];

const SHARED: &str = include_str!("../../../../../pack/shaders/replace/view_heap_layout.hlsli");
const THE_PACKS: &str = include_str!("../../../../../pack/shaders/replace/sun_uv_alpha.hlsli");
const OURS: &str = include_str!("../../../shaders/sun_leaves.hlsli");

/// One of the sun's programs as an AMD card's pack has it, compiled as `leonida-native-pack` does. Nothing without the compiler.
pub(super) fn packs_form(hash: &str) -> Option<Vec<u8>> {
    form(hash, SunLeaves::Cut)
}

/// One of the three with a word for its leaves, as `build.rs` makes it.
fn form(hash: &str, leaves: SunLeaves) -> Option<Vec<u8>> {
    const DXC: &str = r"C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\dxc.exe";
    let (folder, packs) = (std::env::temp_dir().join("leonida_native_pc_render_test"), concat!(env!("CARGO_MANIFEST_DIR"), "/../../pack/shaders/replace"));
    if !std::path::Path::new(DXC).exists() {
        eprintln!("skipped: no dxc at {DXC}");
        return None;
    }
    std::fs::create_dir_all(&folder).unwrap();
    let [source, made] = ["hlsl", "dxil"].map(|kind| folder.join(format!("{}-{hash}-{leaves:?}.{kind}", std::process::id())));
    let mut text = std::fs::read_to_string(format!("{packs}/{hash}.compute.hlsl")).unwrap().replace('\r', "");
    if leaves != SunLeaves::Cut {
        const TEST: &str = "#include \"sun_uv_alpha.hlsli\"\n";
        assert_eq!(text.matches(TEST).count(), 1, "{hash}");
        text = text.replace(TEST, &format!("#define {}\n#include \"sun_leaves.hlsli\"\n", leaves.define()));
    }
    std::fs::write(&source, format!("#include \"sound_rays.hlsli\"\n{text}")).unwrap();
    let how = ["-nologo", "-T", "cs_6_6", "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", "-DLEONIDA_NATIVE_VIEW_HEAP_SIZE=1000000u", "-Gis", "-I", packs, "-I", concat!(env!("CARGO_MANIFEST_DIR"), "/shaders")];
    let run = std::process::Command::new(DXC).args(how).arg("-Fo").arg(&made).arg(&source).output().unwrap();
    assert!(run.status.success(), "dxc: {}", String::from_utf8_lossy(&run.stderr));
    let code = std::fs::read(&made).unwrap();
    let _ = (std::fs::remove_file(source), std::fs::remove_file(made));
    Some(code)
}

/// The test as the programs have it with each word of [`SunLeaves`]: the pack's own, or what stands in its place.
fn text(leaves: SunLeaves) -> String {
    let packs = THE_PACKS.replace("#include \"view_heap_layout.hlsli\"", SHARED);
    match leaves {
        SunLeaves::Cut => packs,
        _ => format!("#define {}\n{}", leaves.define(), OURS.replace("#include \"sun_uv_alpha.hlsli\"", &packs).replace("#include \"view_heap_layout.hlsli\"", SHARED)),
    }
}

/// The engine's two forms of each are what these sources give.
#[test]
fn the_engines_forms_are_of_these_sources() {
    std::thread::scope(|all| {
        for (leaves, engines) in [(SunLeaves::Checked, &SUN_CHECKED), (SunLeaves::Solid, &SUN_SOLID)] {
            for (hash, form_of) in engines {
                all.spawn(move || {
                    let Some(made) = form(&format!("{hash:016x}"), leaves) else { return };
                    assert!(form_of.len() == 1 && made == form_of[0], "{hash:016x}, {leaves:?}");
                });
            }
        }
    });
    assert!(SUN_CHECKED.map(|p| p.0) == SUN && SUN_SOLID.map(|p| p.0) == SUN);
}

struct Record {
    flags: u32,
    turned: bool,
    vertices: u32,
    /// What the third and fourth word behind +12 say: not nothing where a view is of another kind.
    other: u32,
    moved: f32,
    cutoff: f32,
}

const CARD: Record = Record { flags: 3, turned: false, vertices: FLOATS, other: 0, moved: 0.0, cutoff: 0.5 };

impl Record {
    fn words(&self) -> [u32; 29] {
        let mut w = [0; 29];
        (w[0], w[1]) = (self.flags, u32::from(self.turned) << 6);
        (w[3], w[4], w[5]) = (INDICES, self.vertices, self.other);
        w[13] = LEAF;
        (w[17], w[18], w[19]) = (1f32.to_bits(), 1f32.to_bits(), self.moved.to_bits());
        w[21] = self.cutoff.to_bits();
        w
    }
}

#[test]
fn leaves_are_cut_out_of_their_cards() {
    // What is hit: a record, a triangle of its two, and how far towards its second and third corner. Whether the sun is held back there.
    let (there, gap) = (true, false);
    let cases: [(Record, u32, [f32; 2], bool, &str); 17] = [
        (CARD, 1, [0.0, 0.0], there, "the first corner"),
        (CARD, 1, [1.0, 0.0], gap, "the second"),
        (CARD, 1, [0.0, 1.0], gap, "the third"),
        (CARD, 1, [0.25, 0.0], there, "between the first and the second"),
        (CARD, 0, [0.0, 0.0], there, "beyond the texture's end it begins again"),
        (CARD, 0, [1.0, 0.0], gap, "and before its beginning"),
        (Record { turned: true, ..CARD }, 1, [0.0, 0.0], gap, "turned, the third corner is the first"),
        (Record { turned: true, ..CARD }, 1, [0.0, 1.0], there, "and the first the third"),
        (Record { moved: 0.5, ..CARD }, 1, [0.0, 0.0], gap, "moved by half a leaf"),
        (Record { moved: 0.5, ..CARD }, 1, [1.0, 0.0], there, "and past the end"),
        (Record { vertices: PACKED, ..CARD }, 1, [0.0, 0.0], there, "packed corners"),
        (Record { vertices: PACKED, ..CARD }, 1, [1.0, 0.0], gap, "the second of them"),
        // What stays solid: all of these are at a gap.
        (Record { cutoff: 0.0, ..CARD }, 1, [1.0, 0.0], there, "no cutout at all"),
        (Record { flags: 3 | 1 << 14, ..CARD }, 1, [1.0, 0.0], there, "a kind the local lights leave out"),
        (Record { other: 1, ..CARD }, 1, [1.0, 0.0], there, "corners in a view of another kind"),
        (Record { moved: f32::NAN, ..CARD }, 1, [1.0, 0.0], there, "no number"),
        (CARD, 2, [1.0, 0.0], there, "a triangle there is none of"),
    ];
    for leaves in [SunLeaves::Cut, SunLeaves::Checked, SunLeaves::Solid] {
        let Some(said) = answers(leaves, STRIDES, cases.iter().map(|c| (&c.0, c.1, c.2))) else { return };
        for ((.., want, what), said) in cases.iter().zip(said) {
            assert_eq!(said, *want || leaves == SunLeaves::Solid, "{what}, {leaves:?}");
        }
    }
}

/// The numbers in a record are the title's, and nothing says that a place shows the kind of view it is read as. Here every place has what the record means, and
/// the list of strides says otherwise: so what each form reads can be told, and no view is opened as another kind. At a gap: who reads finds it.
/// (Not shown to happen in play.)
#[test]
fn a_place_that_shows_another_kind_is_read_as_it_is_and_not_where_it_is_asked_first() {
    let at = |place: u32, says: u32| {
        let mut strides = STRIDES;
        strides[place as usize] = says;
        strides
    };
    let packed = Record { vertices: PACKED, ..CARD };
    let cases: [(&Record, [u32; 8], &str); 5] = [
        (&CARD, at(INDICES, 0), "a picture, or nothing, where the numbers of the corners are"),
        (&CARD, at(FLOATS, 0), "where the corners are"),
        (&packed, at(PACKED, 0), "where packed corners are"),
        (&CARD, at(LEAF, 4), "a buffer where the leaf is"),
        (&CARD, at(LEAF, 1), "a buffer without records where the leaf is"),
    ];
    for (record, strides, what) in cases {
        let solid = |leaves| answers(leaves, strides, [(record, 1, [1.0, 0.0])].into_iter()).map(|said| said[0]);
        let Some(cut) = solid(SunLeaves::Cut) else { return };
        assert_eq!([Some(cut), solid(SunLeaves::Checked), solid(SunLeaves::Solid)], [Some(false), Some(true), Some(true)], "{what}");
    }
}

/// What the test with the word `leaves` says of these hits, each a record, a triangle and how far towards its second and third corner: whether the sun is
/// held back there. `strides`: what the list says of each place. Nothing without a card or a compiler.
fn answers<'a>(leaves: SunLeaves, strides: [u32; 8], cases: impl Iterator<Item = (&'a Record, u32, [f32; 2])>) -> Option<Vec<bool>> {
    let cases: Vec<_> = cases.collect();
    let test = text(leaves);
    let hits: String = cases.iter().map(|(_, triangle, [i, j])| format!("float3({triangle}, {i:?}, {j:?}), ")).collect();
    let source = format!(
        "ByteAddressBuffer view_shifts : register(t0, space2); ByteAddressBuffer records : register(t1, space2);
        ByteAddressBuffer view_strides : register(t6, space2);
        RWByteAddressBuffer said : register(u0, space2); SamplerState clamps : register(s0, space2);
        {test}
        static const float3 HITS[] = {{ {hits} }};
        [numthreads(1, 1, 1)] void main(uint3 at : SV_DispatchThreadID) {{
            float3 hit = HITS[at.x];
            said.Store(at.x * 4u, sun_uv_alpha_passes(records, 0u, at.x * 116u, uint(hit.x), hit.yz, 0.0f, clamps) ? 1u : 2u);
        }}"
    );
    let (gpu, code) = (Gpu::get()?, compiled("cs_6_6", &source)?);
    let buffer = |words: &[u32]| {
        let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, words.len() as u64 * 4, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        gpu.write_buffer(&b, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        b
    };
    let records: Vec<u32> = cases.iter().flat_map(|c| c.0.words()).collect();
    // Two blocks: triangle 0 is of corners 3, 4 and 5 out of the second, triangle 1 of 0, 1 and 2 out of the first.
    let indices = [2, 2, 0, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14, 7, 1 | 2 << 16, 3 | 4 << 16, 5];
    let corners = [0.25f32, 0.75, 0.75, 1.25, -0.25, 1.25];
    let mut floats = vec![0, 0, 0, 2 | 8 << 3 | 16 << 7];
    floats.extend(corners.iter().flat_map(|u| [u.to_bits(), 0.5f32.to_bits()]));
    // (Half as large, times two.)
    let mut packed = vec![0; 32];
    (packed[3], packed[31]) = (1 | 4 << 3 | 128 << 7, 2f32.to_bits());
    packed.extend(corners.iter().map(|u| u32::from((u / 2.0 * 32767.0) as i16 as u16) | 8192 << 16));
    let leaf = texture(&gpu.device, DXGI_FORMAT_R8G8B8A8_UNORM, [SIDE; 2], D3D12_RESOURCE_FLAG_NONE);
    let texels: Vec<u32> = (0..SIDE * SIDE).map(|n| if n % SIDE < SIDE / 2 { 0xff00_0000 } else { 0 }).collect();
    gpu.copy_rows(&leaf, &buffer(&texels), DXGI_FORMAT_R8G8B8A8_UNORM, [SIDE; 2], SIDE * 4, true);
    let [root, shifts, records, indices, floats, packed, strides, said] =
        [vec![0; 16384], vec![0; 8], records, indices.to_vec(), floats, packed, strides.to_vec(), vec![0; cases.len()]].map(|w| buffer(&w));
    launch(&gpu, &code, [0; 8], &root, [&[&shifts, &records, &indices, &floats, &packed, &leaf, &strides], &[&said]], |l| {
        // SAFETY: a list that is being recorded.
        unsafe { l.Dispatch(cases.len() as u32, 1, 1) };
    });
    let said = gpu.read_buffer(&said, 0, cases.len() as u64 * 4);
    Some(said.as_chunks::<4>().0.iter().map(|said| match u32::from_le_bytes(*said) {
        1 => true,
        2 => false,
        other => panic!("{other}"),
    }).collect())
}
