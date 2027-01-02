//! One word a triangle beside a structure for rays (`shaders/replace/kept_normal.hlsli`): the title's question answered from it and from the three corners, by the
//! renderer's own programs on the card; which form of the six programs runs for which card; and with which packs a word is kept at all.
use windows::Win32::Graphics::Direct3D12::*;

use super::super::pipelines::tests::compiled;
use super::super::rays::{self, Program as Step};
use super::super::testgpu::Gpu;
use super::*;

/// Both sides of the word, and the question ([`super::super`]'s `faces_tests.hlsl`).
const SHARED: &str = include_str!("../../../../../pack/shaders/replace/kept_normal.hlsli");
const ASKS: &str = include_str!("../faces_tests.hlsl");

/// What a pack may have of the six, as far as anybody here looks at it: code that binds and traces as ours do, and is not ours. (A container's sum is not looked at.)
pub(in crate::render) fn as_a_pack_has_them() -> Vec<(u64, Vec<u8>)> {
    FACES.iter().map(|&(hash, forms)| (hash, other_code(forms[0]))).collect()
}

/// Code that traces and binds otherwise than any of the six.
pub(in crate::render) fn that_binds_otherwise() -> Vec<u8> {
    LAMPS[0].1[0].to_vec()
}

fn other_code(of: &[u8]) -> Vec<u8> {
    let mut code = of.to_vec();
    code[4..20].fill(0x5a);
    code
}

const TABLES: [&[Program]; 3] = [&FACES, &SOUND_FACES, &EXACT_FACES];

/// Each form is whole, traces, and binds what the pack's own of that form does. (That it is so for the packs of every kind of card was seen with such packs; here it
/// is held that the forms bind alike, and not the place of a log that this port does not have.)
#[test]
fn the_six_are_there_in_every_form_a_pack_may_have() {
    // (Of the kinds [`declared`] says: what is read raw, and what is written raw.)
    const READ: u32 = 4;
    const WRITTEN: u32 = 7;
    for (n, table) in TABLES.iter().enumerate() {
        for (&(hash, forms), &(same, plain)) in table.iter().zip(&FACES) {
            assert_eq!(hash, same);
            let usual = declared(plain[0]).unwrap();
            assert!(usual.contains(&[WRITTEN, 1, 254, 254]) && !usual.iter().any(|d| d[1..] == [1, 252, 252] && d[0] == WRITTEN), "{hash:016x}: {usual:?}");
            for (i, form) in forms.iter().enumerate() {
                assert!(form.starts_with(b"DXBC") && traces(form), "{hash:016x}, {n}.{i}");
                let mut wants = usual.clone();
                if i == 1 {
                    // (A typed count asks what kind of view it goes through.)
                    wants.push([READ, 1, 255, 255]);
                    wants.sort_unstable();
                }
                assert_eq!(declared(form).unwrap(), wants, "{hash:016x}, {n}.{i}");
            }
        }
    }
    assert_eq!([FACES[0].1.len(), SOUND_FACES[0].1.len(), EXACT_FACES[0].1.len()], [2, 2, 1]);
    assert!(FACES.iter().all(|of| looks_up_triangles(of.0)) && !looks_up_triangles(LAMPS[0].0));
}

#[test]
fn each_card_has_the_six_as_its_pack_has_them() {
    let same = |a: &'static [Program], b: &'static [Program]| std::ptr::eq(a, b);
    assert!(same(faces_for(None, false), &FACES) && same(faces_for(None, true), &SOUND_FACES));
    assert!(same(faces_for(Some(true), false), &EXACT_FACES) && same(faces_for(Some(false), false), &SOUND_FACES));
    // (What the compiler was told of them nothing in their code says.)
    let build = include_str!("../../../build.rs");
    for form in [r##"("-sound", "#include \"sound_rays.hlsli\"\n", &["-DSOUND_ENDS"])"##, r##"("-sound-typed", "#include \"sound_rays.hlsli\"\n", &["-DSOUND_ENDS", "-DTYPED_COUNTS"])"##, r##"("-sound-exact", "#include \"sound_rays.hlsli\"\n", &["-Gis"])"##, r##"("-typed", "", &["-DTYPED_COUNTS"])"##] {
        assert!(build.contains(form), "{form}");
    }
}

/// A word is kept where ours can stand in for every one of the six that the pack has and that traces. One that they cannot would find no triangle.
#[test]
fn a_word_is_kept_only_where_ours_run_for_all_six() {
    let theirs = as_a_pack_has_them();
    let of = |hash: u64| theirs.iter().find(|t| t.0 == hash).map(|t| Some(t.1.clone()));
    assert!(keeps(&FACES, of));
    // Typed counts are another form of the same.
    assert!(keeps(&SOUND_FACES, |hash| SOUND_FACES.iter().find(|t| t.0 == hash).map(|t| Some(other_code(t.1[1])))));
    for (odd, _) in &theirs {
        // One that binds something else; one in whose place another's runs.
        assert!(!keeps(&FACES, |hash| if hash == *odd { Some(Some(that_binds_otherwise())) } else { of(hash) }), "{odd:016x}");
        assert!(!keeps(&FACES, |hash| if hash == *odd { Some(None) } else { of(hash) }), "{odd:016x}");
        // One that is not there looks nothing up, and neither does one that traces nothing.
        assert!(keeps(&FACES, |hash| if hash == *odd { None } else { of(hash) }), "{odd:016x}");
        assert!(keeps(&FACES, |hash| if hash == *odd { Some(Some(LAMPS[0].1[1].to_vec())) } else { of(hash) }), "{odd:016x}");
    }
    // A form this card's pack would not have: typed counts on an AMD card.
    assert!(!keeps(&EXACT_FACES, |hash| FACES.iter().find(|t| t.0 == hash).map(|t| Some(other_code(t.1[1])))));
    // A pack for a card without rays, and one with none of them: nobody asks for words.
    assert!(!keeps(&FACES, |_| Some(Some(LAMPS[0].1[1].to_vec()))));
    assert!(!keeps(&FACES, |_| None::<Option<Vec<u8>>>));
}

/// A player's pack: a word is kept with it, each of the six is ours, and has the pack's own to go back to.
#[test]
#[ignore = "needs a pack for a card with rays that is not AMD's or Intel's (`LEONIDA_NATIVE_TEST_PACK=<file>`)"]
fn a_players_pack_gets_all_six() {
    let pack = super::super::pack::Pack::open(&super::super::pack::tests::real()).unwrap();
    assert!(pack.keeps_faces());
    for (hash, forms) in FACES {
        let code = pack.program(hash, Stage::Compute).unwrap().code;
        assert!(forms.iter().any(|form| *form == &code[..]), "{hash:016x} is the pack's own");
        assert!(pack.own(hash, Stage::Compute, &code).is_some(), "{hash:016x} has nothing to go back to");
    }
}

/// A geometry of the test's: its corners, their numbers (of so many bytes each, 0: they count themselves), its rows.
struct Geometry {
    corners: Vec<[f32; 3]>,
    number_bytes: u32,
    numbers: Vec<u32>,
    rows: [f32; 12],
}

/// The title's question of many triangles, from their corners and from the word, written by the two programs the renderer has for it. Triangles of every size and
/// shape, in geometries with every kind of numbers, with and without rows of their own, one of those mirrored; instances turned, of other sizes, one in four mirrored;
/// half of the rays so that the answer lies right at the limit.
#[test]
fn a_word_answers_as_the_three_corners_do() {
    const EACH: usize = 6000;
    let Some(code) = compiled("cs_6_6", &[SHARED, ASKS].concat()) else { return };
    let Some(gpu) = Gpu::get() else { return };
    // (Without the structures' own memory: Windows' software card makes no pool of 4 GiB.)
    let (signature, programs) = rays::programs(&gpu.device, false).expect("the builds' programs");
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f64 / f64::from(1u32 << 24)
    };
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |a: [f64; 3]| a.map(|v| v / dot(a, a).sqrt());
    let mut way = || loop {
        let v = [random(), random(), random()].map(|v| 2.0 * v - 1.0);
        if (0.01..1.0).contains(&dot(v, v)) {
            return unit(v);
        }
    };

    let mut all = Vec::new();
    for g in 0..4u32 {
        let mut corners = Vec::new();
        for t in 0..EACH {
            let (place, e, mut f) = (way().map(|v| 50.0 * v), way(), way());
            if t % 3 == 0 {
                f = unit([0, 1, 2].map(|i| e[i] + 0.01 * f[i]));
            }
            let size = 10f64.powf(-3.0 + 4.0 * (t % 97) as f64 / 97.0);
            let corner = |by: Option<[f64; 3]>| [0, 1, 2].map(|i| (place[i] + by.map_or(0.0, |by| size * by[i])) as f32);
            let mut c = [corner(None), corner(Some(e)), corner(Some(f))];
            // Some without an area, or without a place.
            match t % 50 {
                7 => c[1] = c[2],
                8 => c = [[1.0; 3], [2.0; 3], [3.0; 3]],
                9 => c[t / 50 % 3][t / 150 % 3] = f32::NAN,
                _ => {}
            }
            corners.extend(c);
        }
        let number_bytes = [0, 2, 4, 2][g as usize];
        // (The last triangle comes first.)
        let numbers = (0..EACH as u32).rev().flat_map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect();
        let (a, b) = (way(), way());
        let (x, y) = (a, unit(cross(a, b)));
        let z = cross(x, y);
        let turn = if g == 3 { -1.5 } else { 0.75 };
        let rows = if g < 2 { [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0] } else { [x[0] * turn, y[0], z[0], 3.0, x[1] * turn, y[1], z[1], -4.0, x[2] * turn, y[2], z[2], 5.0].map(|v| v as f32) };
        all.push(Geometry { corners, number_bytes, numbers, rows });
    }

    let total = all.len() * EACH;
    let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
    let filled = |data: &[u8]| {
        let buffer = rays::own_buffer(&gpu.device, data.len() as u64).unwrap();
        gpu.write_buffer(&buffer, 0, data);
        buffer
    };
    let mut asked = Vec::with_capacity(16 * total);
    for (g, of) in all.iter().enumerate() {
        for t in 0..EACH {
            let (x, b) = (way(), way());
            let y = unit(cross(x, b));
            let z = cross(x, y);
            let sizes = [if t % 4 == 0 { -1.25 } else { 0.5 }, 1.0, 2.0];
            let m: [f64; 9] = std::array::from_fn(|i| [x, y, z][i % 3][i / 3] * sizes[i % 3]);
            let side = if t % 2 == 0 { 1.0 } else { -1.0 };
            let mut ray = way();
            if t % 2 == 1 {
                // So that the triangle's own direction, turned, points along it by a tenth and a hair.
                let number = |c: usize| if of.number_bytes == 0 { 3 * t + c } else { of.numbers[3 * t + c] as usize };
                let corner = |c: usize| {
                    let p = of.corners[number(c)].map(f64::from);
                    [0, 4, 8].map(|r| dot([0, 1, 2].map(|i| f64::from(of.rows[r + i])), p))
                };
                let [a, b, c] = [0, 1, 2].map(corner);
                let n = unit(cross([0, 1, 2].map(|i| b[i] - a[i]), [0, 1, 2].map(|i| c[i] - a[i])));
                let turned: [f64; 3] = std::array::from_fn(|r| side * dot([m[3 * r], m[3 * r + 1], m[3 * r + 2]], n));
                let (long, aim) = (dot(turned, turned), 0.1 + 0.0005 * ((t % 200) as f64 / 100.0 - 1.0));
                let off = [0, 1, 2].map(|i| ray[i] - dot(ray, turned) / long * turned[i]);
                let rest = ((1.0 - aim * aim / long) / dot(off, off)).sqrt();
                let near = [0, 1, 2].map(|i| aim / long * turned[i] + rest * off[i]);
                if near.iter().all(|v| v.is_finite()) {
                    ray = near;
                }
            }
            asked.extend(m.iter().chain(&ray).chain(&[side]).map(|v| (*v as f32).to_bits()));
            asked.extend([g as u32, t as u32, 0]);
        }
    }
    let asked = filled(&bytes(&asked));
    let sources: Vec<_> = all
        .iter()
        .map(|g| {
            let numbers: Vec<u8> = match g.number_bytes {
                2 => g.numbers.iter().flat_map(|n| (*n as u16).to_le_bytes()).collect(),
                _ => bytes(&g.numbers),
            };
            (filled(&bytes(&g.corners.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>())), filled(&numbers))
        })
        .collect();

    // (Somewhere in the buffers, as in the pool.)
    const PLACE: u32 = 512;
    let n = all.len() as u64;
    let [corners_kept, words_kept] = [false, true].map(|faces| rays::bytes_beside(faces, n, total as u64));
    assert_eq!([corners_kept, words_kept], [4 * (n + 2) + 36 * total as u64, 4 * (n + 3) + 4 * total as u64]);
    assert_eq!([false, true].map(rays::keeps), [Step::Positions, Step::Faces]);
    let [corners, words, answers] = [corners_kept, words_kept, 16 * total as u64].map(|bytes| rays::own_buffer(&gpu.device, u64::from(PLACE) + bytes).unwrap());
    // SAFETY: plain questions and creations; programs of ours and of the test's; buffers that live until the lists have run.
    unsafe {
        let va = |b: &ID3D12Resource| b.GetGPUVirtualAddress();
        gpu.run(|l| {
            l.SetComputeRootSignature(&signature);
            for (step, to) in [(Step::Positions, va(&corners)), (Step::Faces, va(&words))] {
                l.SetPipelineState(&programs[step as usize]);
                for (i, (g, (at, numbers))) in all.iter().zip(&sources).enumerate() {
                    let mut said: Vec<u32> = g.rows.iter().map(|f| f.to_bits()).collect();
                    said.extend([EACH as u32, (i * EACH) as u32, i as u32, all.len() as u32, 6, 12, 0, g.corners.len() as u32, g.number_bytes, 0, PLACE, total as u32]);
                    rays::starts(l, &said, [va(at), va(numbers)], [to; 3], (EACH as u32).div_ceil(64)).unwrap();
                }
            }
            rays::barrier(l);
        });
        let root: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &code).expect("the question's root signature");
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())), CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() }, ..Default::default() };
        let question: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).expect("the question");
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        gpu.run(|l| {
            l.SetComputeRootSignature(&root);
            l.SetPipelineState(&question);
            let said = [total as u32, PLACE, PLACE, 0];
            l.SetComputeRoot32BitConstants(0, 4, said.as_ptr().cast(), 0);
            l.SetComputeRootUnorderedAccessView(1, va(&corners));
            l.SetComputeRootUnorderedAccessView(2, va(&words));
            l.SetComputeRootShaderResourceView(3, va(&asked));
            l.SetComputeRootUnorderedAccessView(4, va(&answers));
            l.Dispatch((total as u32).div_ceil(64), 1, 1);
        });
    }
    let got: Vec<u32> = gpu.read_buffer(&answers, 0, 16 * total as u64).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
    let (mut yes, mut other, mut none, mut farthest, mut let_go) = (0, 0, 0, 0f64, 0);
    for (i, a) in got.chunks(4).enumerate() {
        let (found, [by_corners, by_word, apart]) = (a[0], [a[1], a[2], a[3]].map(f32::from_bits));
        let what = || format!("triangle {} of geometry {}: {found:#x}, {by_corners} and {by_word}, apart {apart}", i % EACH, i / EACH);
        assert_eq!(found & 0b1_0011, 0b11, "found either way, and by no old reader: {}", what());
        assert!(apart < 1e-4, "the same way, or both none: {}", what());
        // Path tracing takes the cross of the two edges as they are. Of a triangle without an area, by the sum here, which nothing rounds twice, that is nought or
        // what the last bits leave: of two edges in a line as they fall, of two that are the same where a card rounds a product and the difference behind it at once
        // (a Mac's does), so that `x * y - y * x` is not nought. It has a direction then, and the word, which is made step by step, has none. No ray meets such a
        // triangle. All others are asked as ever, and two corners in one place have to face nowhere by the word.
        let source = if all[i / EACH].number_bytes == 0 { i % EACH } else { EACH - 1 - i % EACH };
        let [a, b, c] = [0, 1, 2].map(|n| all[i / EACH].corners[3 * source + n].map(f64::from));
        let edge = |to: [f64; 3]| [0, 1, 2].map(|n| to[n] - a[n]);
        let flat = cross(edge(b), edge(c)) == [0.0; 3];
        let_go += usize::from(flat);
        assert!(flat || found & 128 == 0 && (found >> 5 & 1) == (found >> 6 & 1), "path tracing: {}", what());
        assert!(!(a == b || b == c || c == a) || found >> 6 & 1 == 0, "two corners in one place, and the word has a direction: {}", what());
        yes += found >> 2 & 1;
        none += u32::from(apart == 0.0 && found >> 5 & 3 == 0);
        if (found >> 2 & 1) != (found >> 3 & 1) {
            other += 1;
            farthest = farthest.max((f64::from(by_corners) - 0.1).abs());
        }
    }
    println!("{total} triangles: {yes} say yes, {none} have no direction; {other} say something else by the word, the farthest {farthest:.6} from the limit");
    assert!(farthest < 2e-4, "only what lies within the word's own step of the limit: {farthest}");
    assert!(yes as usize > total / 3 && none as usize > total / 50 && other > 0, "every kind is there");
    // (The two kinds in fifty that are made so, and no other.)
    assert_eq!(let_go, total / 25, "without an area");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}
