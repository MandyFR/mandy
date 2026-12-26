//! Lists written by hand, in the one form and read in the other; and the one that is shipped.
#![cfg(windows)]
mod render;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use leonida_native_recipes::{Lacking, Turned, lacking, make, turn};
use render::ahead::name_of;
use render::compiled::tests::folder;
use render::desc::Pipeline;

const VERTEX: u8 = 0;
const PIXEL: u8 = 1;
const HULL: u8 = 3;
const COMPUTE: u8 = 5;
const MESH: u8 = 7;
const MASKED: u8 = 0x80;

/// A state in the words of Mandy's list, of what the tests look at; no number of a place that is told apart is another's.
#[derive(Clone)]
struct State {
    targets: Vec<u32>,
    depth_format: u32,
    depth_bias: i32,
    write_mask: u32,
    inputs: Vec<(&'static str, [u32; 6])>,
}

fn state(targets: &[u32], depth_format: u32) -> State {
    State { targets: targets.to_vec(), depth_format, depth_bias: 0, write_mask: 15, inputs: Vec::new() }
}

fn words(of: &[u32]) -> Vec<u8> {
    of.iter().flat_map(|w| w.to_le_bytes()).collect()
}

impl State {
    fn bytes(&self) -> Vec<u8> {
        let mut out = vec![1];
        out.extend(words(&[0.25f32.to_bits(), (-1.5f32).to_bits()]));
        // Blending: the first target's, then the seven others'.
        out.extend(words(&[0, 1, 1, 0, 5, 6, 2, 3, 4, 1, 4, self.write_mask]));
        (0..7).for_each(|_| out.extend(words(&[0, 0, 2, 1, 1, 2, 1, 1, 4, 15])));
        out.extend(words(&[0xffff]));
        // The rasterizer, without clamp and slope.
        out.extend(words(&[2, 1, 1, self.depth_bias as u32, 0, 1, 0, 4, 1]));
        // Depth and stencil: the switches and masks, the front, the back.
        out.extend(words(&[1, 0, 7, 1, 0x12, 0x34]));
        out.extend(words(&[2, 3, 4, 5]));
        out.extend(words(&[6, 7, 8, 1]));
        out.extend(words(&[2, 19, self.targets.len() as u32]));
        out.extend(words(&std::array::from_fn::<u32, 8, _>(|i| self.targets.get(i).copied().unwrap_or(0))));
        out.extend(words(&[self.depth_format, 4, 3]));
        out.push(self.inputs.len() as u8);
        for (name, of) in &self.inputs {
            out.push(name.len() as u8);
            out.extend(name.as_bytes());
            out.extend(words(of));
        }
        out
    }
}

/// The digest of a program whose name is `n`.
fn digest(n: u64) -> [u8; 32] {
    std::array::from_fn(|i| if i < 8 { n.to_be_bytes()[i] } else { 0xee })
}

fn recipe(learned: bool, programs: &[(u8, u64)], state: Option<&State>) -> Vec<u8> {
    let mut entry = vec![u8::from(learned), 3, 0];
    entry.extend([0xaa; 16]);
    entry.push(programs.len() as u8);
    for &(stage, n) in programs {
        entry.push(stage);
        entry.extend(digest(n));
        if stage & MASKED != 0 {
            entry.extend(u32::MAX.to_le_bytes());
        }
    }
    entry.push(u8::from(state.is_some()));
    entry.extend(state.map_or(Vec::new(), State::bytes));
    [(entry.len() as u32).to_le_bytes().to_vec(), entry].concat()
}

fn file(recipes: &[Vec<u8>]) -> Vec<u8> {
    [b"LNPRCP01".to_vec(), recipes.concat()].concat()
}

/// What the engine reads of these.
fn read(recipes: &[Vec<u8>]) -> (Vec<Pipeline>, Turned) {
    let (list, turned) = turn(&file(recipes)).unwrap();
    let all = render::read(&list).unwrap();
    assert_eq!(all.len(), turned.written);
    (all, turned)
}

fn targets(of: &Pipeline) -> Vec<i32> {
    let t = &of.graphics.as_ref().unwrap().targets;
    t.RTFormats[..t.NumRenderTargets as usize].iter().map(|f| f.0).collect()
}

#[test]
fn the_engine_reads_what_mandy_wrote_down() {
    let mut drawing = state(&[24, 87], 40);
    drawing.depth_bias = -3;
    drawing.inputs = vec![("POSITION", [0, 6, 0, 0, 0, 0]), ("TEXCOORD", [3, 16, 2, 12, 1, 5])];
    let (all, turned) = read(&[
        recipe(false, &[(COMPUTE, 0x0123_4567_89ab_cdef)], None),
        recipe(false, &[(PIXEL, 2), (VERTEX, 1)], Some(&drawing)),
        recipe(false, &[(MESH, 3)], Some(&state(&[], 55))),
    ]);
    assert_eq!((turned.read, turned.written, turned.programs, turned.left_out.len()), (3, 3, 4, 0));
    let programs: Vec<_> = all.iter().map(|p| (p.compute, p.vertex, p.pixel, p.mesh)).collect();
    assert_eq!(programs, [(Some(0x0123_4567_89ab_cdef), None, None, None), (None, Some(1), Some(2), None), (None, None, None, Some(3))]);
    assert!(all[0].graphics.is_none());

    let g = all[1].graphics.as_ref().unwrap();
    assert_eq!((g.blend.AlphaToCoverageEnable.0, g.blend.IndependentBlendEnable.0, g.sample_mask), (0, 1, 0xffff));
    let blend = |t: usize| {
        let t = &g.blend.RenderTarget[t];
        ([t.BlendEnable.0, t.LogicOpEnable.0, t.SrcBlend.0, t.DestBlend.0, t.BlendOp.0, t.SrcBlendAlpha.0, t.DestBlendAlpha.0, t.BlendOpAlpha.0, t.LogicOp.0], t.RenderTargetWriteMask)
    };
    assert_eq!(blend(0), ([1, 0, 5, 6, 2, 3, 4, 1, 4], 15));
    assert!((1..8).all(|t| blend(t) == ([0, 0, 2, 1, 1, 2, 1, 1, 4], 15)));
    let r = &g.rasterizer;
    assert_eq!((r.FillMode.0, r.CullMode.0, r.FrontCounterClockwise.0, r.DepthBias, r.DepthBiasClamp, r.SlopeScaledDepthBias), (2, 1, 1, -3, 0.25, -1.5));
    assert_eq!((r.DepthClipEnable.0, r.MultisampleEnable.0, r.AntialiasedLineEnable.0, r.ForcedSampleCount, r.ConservativeRaster.0), (0, 1, 0, 4, 1));
    let d = &g.depth;
    assert_eq!((d.DepthEnable.0, d.DepthWriteMask.0, d.DepthFunc.0, d.StencilEnable.0, d.StencilReadMask, d.StencilWriteMask, d.DepthBoundsTestEnable.0), (1, 0, 7, 1, 0x12, 0x34, 1));
    let face = |f: &windows::Win32::Graphics::Direct3D12::D3D12_DEPTH_STENCILOP_DESC| [f.StencilFailOp.0, f.StencilDepthFailOp.0, f.StencilPassOp.0, f.StencilFunc.0];
    assert_eq!((face(&d.FrontFace), face(&d.BackFace)), ([2, 3, 4, 5], [6, 7, 8, 1]));
    assert_eq!((g.strip_cut.0, g.topology, targets(&all[1]), g.depth_format.0, g.samples.Count, g.samples.Quality), (2, 19, vec![24, 87], 40, 4, 3));
    let inputs: Vec<_> = g.inputs.iter().map(|i| (&*i.name, i.index, i.format.0, i.slot, i.offset, i.per_instance, i.step)).collect();
    assert_eq!(inputs, [(&b"POSITION\0"[..], 0, 6, 0, 0, false, 0), (&b"TEXCOORD\0"[..], 3, 16, 2, 12, true, 5)]);
}

#[test]
fn a_list_cut_short_is_refused_whole() {
    let recipes = [recipe(false, &[(COMPUTE, 1)], None), recipe(false, &[(VERTEX, 1), (PIXEL, 2)], Some(&state(&[28], 20)))];
    let (whole, ends) = (file(&recipes), [8, 8 + recipes[0].len()]);
    assert!(turn(&whole).is_ok());
    for n in 0..whole.len() {
        // (Cut between two recipes it is a shorter list, and nobody can tell.)
        assert_eq!(turn(&whole[..n]).is_ok(), ends.contains(&n), "cut at {n}");
    }
    // A recipe with something behind it, which its length includes.
    let mut long = recipes[0].clone();
    long.push(0);
    long[0] += 1;
    assert!(turn(&file(&[long])).unwrap_err().contains("recipe 0: more behind it"));
}

#[test]
fn another_version_and_another_file_are_told_apart() {
    let mut of = file(&[recipe(false, &[(COMPUTE, 1)], None)]);
    of[7] = b'2';
    assert!(turn(&of).unwrap_err().contains("version"));
    of[0] = b'X';
    assert!(turn(&of).unwrap_err().contains("not a list"));
    assert!(turn(b"").is_err());
}

#[test]
fn what_does_not_belong_in_a_recipe_is_refused() {
    let with = |change: &dyn Fn(&mut State)| {
        let mut s = state(&[28], 20);
        s.inputs = vec![("POSITION", [0; 6])];
        change(&mut s);
        turn(&file(&[recipe(false, &[(VERTEX, 1)], Some(&s))]))
    };
    assert!(with(&|_| ()).is_ok());
    assert!(with(&|s| s.write_mask = 0x100).unwrap_err().contains("too large"));
    assert!(with(&|s| s.targets = vec![28; 9]).unwrap_err().contains("too large"));
    assert!(with(&|s| s.inputs[0].0 = "").is_err());
    assert!(with(&|s| s.inputs[0].0 = "not a name").is_err());
}

#[test]
fn the_games_own_formats_are_put_back() {
    let of = |s: &State| {
        let (all, turned) = read(&[recipe(false, &[(VERTEX, 1), (PIXEL, 2)], Some(s))]);
        let g = all[0].graphics.as_ref().unwrap();
        (targets(&all[0]), g.depth_format.0, g.rasterizer.DepthBias, (turned.depths, turned.targets))
    };
    assert_eq!(of(&state(&[28, 56], 55)), (vec![86, 56], 55, 0, (0, 1)));
    assert_eq!(of(&state(&[61, 28], 20)), (vec![61, 86], 20, 0, (0, 1)));
    assert_eq!(of(&state(&[41, 28, 62], 0)), (vec![41, 115, 62], 0, 0, (0, 1)));
    // The same targets with another depth, and others with the same, are what they say.
    assert_eq!(of(&state(&[28, 56], 20)), (vec![28, 56], 20, 0, (0, 0)));
    assert_eq!(of(&state(&[28], 55)), (vec![28], 55, 0, (0, 0)));
    // Depth with stencil: its format, and its bias in its own steps.
    let mut s = state(&[], 45);
    s.depth_bias = -512;
    assert_eq!(of(&s), (vec![], 118, -2, (1, 0)));
    s.depth_bias = 100;
    assert_eq!(of(&s), (vec![], 45, 100, (0, 0)), "no whole step of the game's");
}

#[test]
fn a_pass_over_the_screen_is_listed_with_either_format() {
    let four = state(&[10], 0);
    let three = State { write_mask: 7, ..four.clone() };
    let on = |programs: &[(u8, u64)], s: &State| recipe(false, programs, Some(s));
    let (a, b) = ([(VERTEX, 1), (PIXEL, 2)], [(VERTEX, 1), (PIXEL, 3)]);
    let (all, turned) = read(&[on(&a, &four), on(&a, &three), on(&b, &four)]);
    let said: Vec<_> = all.iter().map(|p| (p.pixel.unwrap(), targets(p)[0], p.graphics.as_ref().unwrap().blend.RenderTarget[0].RenderTargetWriteMask)).collect();
    assert_eq!(said, [(2, 10, 15), (2, 10, 7), (3, 10, 15), (2, 67, 15)]);
    assert_eq!(turned.either, 1);
    // A card that draws to the other format wrote it down as it is: then it is not listed twice.
    let (all, turned) = read(&[on(&a, &four), on(&a, &three), on(&a, &state(&[67], 0))]);
    assert_eq!((all.len(), turned.either), (3, 0));
}

#[test]
fn a_form_with_the_quad_mask_is_listed_once_and_plain() {
    let s = state(&[28], 20);
    let plain = recipe(false, &[(VERTEX, 1), (PIXEL, 2)], Some(&s));
    let masked = |pixel| recipe(true, &[(VERTEX, 1), (PIXEL | MASKED, pixel)], Some(&s));
    let (all, turned) = read(&[masked(2), plain.clone(), masked(3), plain]);
    assert_eq!(all.iter().map(|p| p.pixel).collect::<Vec<_>>(), [Some(2), Some(3)]);
    assert_eq!((turned.masked, turned.again), (2, 1));
}

/// The engine's reader gives a whole list up for one pipeline it does not know, so none of those may get into it.
#[test]
fn what_the_engine_has_no_place_for_is_left_out_and_counted() {
    let s = state(&[28], 20);
    let (all, turned) = read(&[
        recipe(false, &[(VERTEX, 1), (HULL, 2), (PIXEL, 3)], Some(&s)),
        recipe(false, &[(VERTEX, 1), (MESH, 2)], Some(&s)),
        recipe(false, &[(PIXEL, 1), (PIXEL, 2)], Some(&s)),
        recipe(false, &[(COMPUTE, 1)], Some(&s)),
        recipe(false, &[(VERTEX, 1)], None),
        recipe(false, &[], None),
        recipe(true, &[(VERTEX, 1), (PIXEL, 3)], Some(&s)),
        recipe(false, &[(COMPUTE, 4)], None),
    ]);
    assert_eq!(all.iter().map(|p| p.compute).collect::<Vec<_>>(), [Some(4)]);
    assert_eq!((turned.left_out.values().sum::<usize>(), turned.left_out.len()), (7, 3), "{turned}");
}

#[test]
fn a_list_takes_the_place_of_the_old_one_whole_or_not_at_all() {
    let at = folder("make");
    std::fs::create_dir_all(&at).unwrap();
    let (recipes, list) = (at.join("pipeline-recipes.bin"), at.join("render.pipelines"));
    let first = file(&[recipe(false, &[(COMPUTE, 1)], None)]);
    std::fs::write(&recipes, &first).unwrap();
    assert!(make(&recipes, &list).unwrap().1);
    let made = std::fs::read(&list).unwrap();
    assert_eq!(render::created::pipelines(&list).unwrap().len(), 1);

    let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let date = || std::fs::metadata(&list).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(&list).unwrap().set_modified(long_ago).unwrap();
    assert!(!make(&recipes, &list).unwrap().1);
    assert_eq!(date(), long_ago, "one that is right is not touched");

    for wrong in [&first[..first.len() - 1], b"LNPRCP01", b"LNPRCP02", b""] {
        std::fs::write(&recipes, wrong).unwrap();
        assert!(make(&recipes, &list).is_err());
        assert_eq!(std::fs::read(&list).unwrap(), made);
    }
    std::fs::write(&recipes, file(&[recipe(false, &[(COMPUTE, 2)], None)])).unwrap();
    assert!(make(&recipes, &list).unwrap().1);
    assert_eq!(render::created::pipelines(&list).unwrap()[0].compute, Some(2));
    assert_eq!(std::fs::read_dir(&at).unwrap().count(), 2, "nothing is left beside it");
    std::fs::remove_dir_all(&at).unwrap();
}

#[test]
fn what_a_pack_lacks_is_counted() {
    let at = folder("pack");
    std::fs::create_dir_all(&at).unwrap();
    let path = at.join("render.pack");
    let entry = |hash: u64, stage: u8, form: u8| {
        let mut e = [0; 56];
        e[..8].copy_from_slice(&hash.to_le_bytes());
        (e[8], e[9]) = (stage, form);
        e
    };
    // Programs 1 and 2 as they are, 3 only with the quad mask, 4 only as half of a pair.
    let entries = [entry(1, 1, 0), entry(2, 2, 0), entry(3, 0, 0), entry(4, 4, 2)];
    let pack = [b"LNPACK02".to_vec(), words(&[4, 0]), entries.concat(), b"behind the table".to_vec()].concat();
    std::fs::write(&path, &pack).unwrap();
    let s = state(&[28], 20);
    let on = |programs: &[(u8, u64)]| recipe(false, programs, Some(&s));
    let (list, _) = turn(&file(&[on(&[(VERTEX, 1), (PIXEL, 2)]), on(&[(VERTEX, 1), (PIXEL, 3)]), on(&[(MESH, 4)]), on(&[(PIXEL, 3), (MESH, 4)])])).unwrap();
    assert_eq!(lacking(&list, &path).unwrap(), Lacking { programs: 4, without: 2, pipelines: 3 });
    assert!(lacking(b"something else", &path).is_err());
    std::fs::write(&path, &pack[..100]).unwrap();
    assert!(lacking(&list, &path).is_err(), "a table cut short");
    std::fs::remove_dir_all(&at).unwrap();
}

/// The shipped list (another one: `LEONIDA_NATIVE_TEST_RECIPES=<file>`). `LEONIDA_NATIVE_TEST_LIST=<file>`: a list of what the engine created in a run,
/// to say how much of that is in it; `LEONIDA_NATIVE_TEST_PACK=<file>`: a pack, to say what that lacks.
#[test]
#[ignore = "reads the whole list that is shipped"]
fn the_shipped_list() {
    let file = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let shipped = file("LEONIDA_NATIVE_TEST_RECIPES").unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../pipeline-recipes.bin"));
    let at = folder("shipped");
    std::fs::create_dir_all(&at).unwrap();
    let list = at.join("render.pipelines");
    let began = std::time::Instant::now();
    let (turned, _) = make(&shipped, &list).unwrap();
    let took = began.elapsed();
    let bytes = std::fs::read(&list).unwrap();
    println!("{turned}; {} KB in {} ms", bytes.len() >> 10, took.as_millis());
    let all = render::read(&bytes).unwrap();
    let names: HashSet<_> = all.iter().map(|p| name_of(p, false)).collect();
    assert_eq!((all.len(), names.len()), (turned.written, turned.written), "each pipeline once");
    for code in [&b"DXBC"[..], b"DXIL", b"XBCH", b"FSSM", b"\x03\x02\x23\x07"] {
        assert!(!bytes.windows(code.len()).any(|w| w == code), "the beginning of a program");
    }
    if let Some(run) = file("LEONIDA_NATIVE_TEST_LIST") {
        let run: HashSet<_> = render::created::pipelines(&run).unwrap().iter().map(|p| name_of(p, false)).collect();
        println!("of the {} pipelines the engine created in a run, {} are not in it", run.len(), run.difference(&names).count());
    }
    if let Some(pack) = file("LEONIDA_NATIVE_TEST_PACK") {
        println!("{:?}", lacking(&bytes, &pack).unwrap());
    }
    std::fs::remove_dir_all(&at).unwrap();
}
