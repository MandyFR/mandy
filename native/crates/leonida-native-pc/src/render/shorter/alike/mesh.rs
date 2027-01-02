//! The mesh programs: every form there is of one, drawn with the same made-up inputs. What they hand on is compared word by word ([`told`]), what each costs is
//! timed by turns, with the pixel program of the game behind them and no pixel drawn.
//!
//! ```text
//! LEONIDA_NATIVE_TEST_PACK=<render.pack> cargo test --release -p leonida-native-pc --lib -- --ignored --nocapture the_meshes_hand_on_the_same
//! LEONIDA_NATIVE_ALIKE=<hash>[,...]         only these
//! LEONIDA_NATIVE_ALIKE_CODE=<folder>        <hash>.mesh.dxil and <hash>.packed-mesh.dxil from there in the place of ours
//! LEONIDA_NATIVE_ALIKE_RECIPES=<folder>     the recipes from there
//! LEONIDA_NATIVE_TEST_ROUNDS=<n>            how often each is timed (40)
//! LEONIDA_NATIVE_TEST_WAITS=<file>;...      it stands still while one of these is there: somebody else measures
//! ```
//!
//! The packs with the packed forms and with those of several lanes are looked for beside the pack. Of a packed form the packed one of the pack is what it has to
//! be like. A recipe has `pixel <hash>` for the program behind it, `dispatch n 1 1` for the groups of a draw, and `rounded n...`
//! for the registers of its outputs that may end on other last bits. `lower 6.y...` names words of a packed form whose upper half is a leftover: of three values of
//! 16 bits the third stands alone in a word. `depth <hash> <what>...`: the program that draws the depth of the same things before. Every form is held against
//! that one too, the pack's own as well: a vertex it places a last bit behind takes the triangles round it out of the picture.
use super::super::super::mesh_forms::{middle, pipeline_of, wait_for_others};
use super::super::super::pack::{PACKED, WOVEN};
use super::super::super::{packed, woven};
use super::*;

/// Words of a group in what [`told`] has it write.
const WORDS: usize = told::EACH as usize / 4;
/// What the buffer is full of before.
const BEFORE: u32 = 0xa5a5_a5a5;
const PARTS: [&str; 4] = ["x", "y", "z", "w"];

impl Stand<'_> {
    /// The pipeline of a mesh program, and of the pixel program behind it.
    fn meshes(&self, mesh: &[u8], pixel: Option<&[u8]>) -> ID3D12PipelineState {
        pipeline_of(&self.gpu.device, &self.signature, mesh, pixel).unwrap()
    }

    /// Draws `times` times; the time of a draw in microseconds.
    fn draw(&self, pipeline: &ID3D12PipelineState, times: u32) -> f64 {
        let gpu = self.gpu;
        let answers = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: a list that runs to its end before anything goes.
        unsafe {
            let mut asked: Option<ID3D12QueryHeap> = None;
            gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut asked).unwrap();
            let asked = asked.unwrap();
            gpu.run(|l| {
                self.bind(l, pipeline);
                // (The rectangle lies beside the picture: what a pixel would cost is not asked.)
                l.RSSetViewports(&[D3D12_VIEWPORT { Width: 1024.0, Height: 1024.0, MaxDepth: 1.0, ..Default::default() }]);
                l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 4000, top: 4000, right: 4001, bottom: 4001 }]);
                l.EndQuery(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                (0..times).for_each(|_| l.DispatchMesh(self.recipe.dispatch[0], 1, 1));
                l.EndQuery(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                l.ResolveQueryData(&asked, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &answers, 0);
            });
            let read = gpu.read_buffer(&answers, 0, 16);
            let [from, to] = [0, 8].map(|at| u64::from_le_bytes(read[at..at + 8].try_into().unwrap()));
            to.wrapping_sub(from) as f64 * 1e6 / gpu.queue.GetTimestampFrequency().unwrap() as f64 / f64::from(times)
        }
    }

    /// What the told form in `pipeline` hands on: for each group its triangles one after the other, without those that have two corners in one place, and the
    /// vertices these stand on; nought for the others. (The pack's programs say the most a group can have, and fill up with triangles of one corner.)
    fn handed_on(&self, pipeline: &ID3D12PipelineState) -> HandedOn {
        let (gpu, buffer) = (self.gpu, self.told.as_ref().expect("a mesh program"));
        let long = self.recipe.dispatch[0] as usize * told::EACH as usize;
        gpu.write_buffer(buffer, 0, &vec![BEFORE as u8; long]);
        self.draw(pipeline, 1);
        let read = gpu.read_buffer(buffer, 0, long as u64);
        let mut words: Vec<u32> = read.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
        let (mut counts, mut of_one_mind) = (Vec::new(), true);
        for group in words.chunks_exact_mut(WORDS) {
            let (handed, says) = group.split_at_mut(told::COUNTS as usize / 4);
            let says: Vec<[u32; 2]> = says.as_chunks::<2>().0.iter().copied().filter(|s| *s != [BEFORE; 2]).collect();
            // (The card goes by the first.)
            let [vertices, triangles] = says.first().copied().unwrap_or([0; 2]);
            of_one_mind &= says.iter().all(|s| *s == [vertices, triangles]);
            let (of_vertices, of_triangles) = handed.split_at_mut(told::TRIANGLES as usize / 4);
            let (mut kept, mut stood_on) = (0, [false; 128]);
            for at in 0..of_triangles.len() / 4 {
                let [a, b, c] = [0, 1, 2].map(|n| of_triangles[4 * at + n]);
                of_triangles[4 * at..4 * at + 4].fill(0);
                if at < triangles as usize && a != b && b != c && c != a && [a, b, c].iter().all(|&n| n < vertices.min(128)) {
                    of_triangles[4 * kept..4 * kept + 3].copy_from_slice(&[a, b, c]);
                    [a, b, c].iter().for_each(|&n| stood_on[n as usize] = true);
                    kept += 1;
                }
            }
            of_vertices.chunks_exact_mut(told::VERTEX as usize / 4).zip(stood_on).filter(|(_, is)| !is).for_each(|(v, _)| v.fill(0));
            counts.push([stood_on.iter().filter(|&&is| is).count() as u32, kept as u32]);
        }
        HandedOn { counts, of_one_mind, words }
    }
}

/// Whether no pixel can have any of a triangle whose corners stand at these places: all are beyond one side of the picture, before the eye or behind it
/// (a side is a plane in x, y and w, so what lies between them is beyond it as well), or all are one point. Nothing is said of depth: a map of shadows keeps
/// what lies in front of its range.
fn is_beside(corners: [[f32; 4]; 3]) -> bool {
    let beyond = |side: &dyn Fn([f32; 4]) -> bool| corners.iter().all(|&p| side(p));
    beyond(&|p| p[0] < -p[3]) || beyond(&|p| p[0] > p[3]) || beyond(&|p| p[1] < -p[3]) || beyond(&|p| p[1] > p[3]) || (corners[0] == corners[1] && corners[1] == corners[2])
}

#[test]
fn what_lies_beside_the_picture_is_known() {
    let at = |x: f32, y: f32, w: f32| [x, y, 0.5, w];
    assert!(is_beside([at(1.1, 0.0, 1.0), at(2.0, 5.0, 1.0), at(3.0, -5.0, 2.0)]) && is_beside([at(0.0, -2.0, 1.0), at(9.0, -2.0, 1.0), at(0.0, -1.1, 1.0)]));
    assert!(is_beside([at(0.0, 0.0, 1.0); 3]));
    // Across a side, round a corner of the picture, on its very edge, and one that is no number.
    assert!(!is_beside([at(1.1, 0.0, 1.0), at(2.0, 5.0, 1.0), at(0.9, 0.0, 1.0)]) && !is_beside([at(1.1, 0.0, 1.0), at(0.0, 1.1, 1.0), at(1.1, 1.1, 1.0)]));
    assert!(!is_beside([at(1.0, 0.0, 1.0), at(2.0, 0.0, 1.0), at(2.0, 1.0, 1.0)]) && !is_beside([at(f32::NAN, 0.0, 1.0), at(2.0, 0.0, 1.0), at(2.0, 1.0, 1.0)]));
    // In front of the range of depth: to be kept.
    assert!(!is_beside([[0.0, 0.0, 7.0, 1.0], [0.5, 0.0, 7.0, 1.0], [0.0, 0.5, 7.0, 1.0]]));
}

struct HandedOn {
    /// The vertices triangles stand on, and the triangles.
    counts: Vec<[u32; 2]>,
    /// All threads of each group say the same counts.
    of_one_mind: bool,
    words: Vec<u32>,
}

impl HandedOn {
    /// The same without what no pixel can have ([`is_beside`]), for a program that may keep that back: of each group the triangles that are left, each with the
    /// words of its own three corners (so that it does not count where in the group a vertex has its place).
    fn seen(&self) -> Self {
        let (vertex, triangles) = (told::VERTEX as usize / 4, told::TRIANGLES as usize / 4);
        let (mut counts, mut words) = (Vec::new(), Vec::new());
        for (group, count) in self.words.chunks_exact(WORDS).zip(&self.counts) {
            let corners = (0..count[1] as usize).map(|t| [0, 1, 2].map(|n| group[triangles + 4 * t + n] as usize * vertex));
            let left: Vec<[usize; 3]> = corners.filter(|c| !is_beside(c.map(|at| [0, 1, 2, 3].map(|n| f32::from_bits(group[at + n]))))).collect();
            let mut own: Vec<u32> = left.iter().flatten().flat_map(|&at| group[at..at + vertex].iter().copied()).collect();
            own.resize(128 * 3 * vertex, 0);
            counts.push([left.len() as u32 * 3, left.len() as u32]);
            words.extend(own);
        }
        Self { counts, of_one_mind: self.of_one_mind, words }
    }

    /// The same of the places alone, which stand in the first register ([`place_register`]).
    fn places(&self) -> Self {
        let mut words = self.words.clone();
        for group in words.chunks_exact_mut(WORDS) {
            group[..told::TRIANGLES as usize / 4].chunks_exact_mut(told::VERTEX as usize / 4).for_each(|vertex| vertex[4..].fill(0));
        }
        Self { counts: self.counts.clone(), of_one_mind: self.of_one_mind, words }
    }

    /// (Of what [`Self::seen`] gives.)
    fn look_at_seen(&self, now: &Self, others: &mut Others) {
        let vertex = told::VERTEX as usize / 4;
        let per = 128 * 3 * vertex;
        for ((a, b), (x, y)) in self.words.chunks_exact(per).zip(now.words.chunks_exact(per)).zip(self.counts.iter().zip(&now.counts)) {
            if x != y {
                others.counts += 1;
                continue;
            }
            for i in (0..per).filter(|&i| a[i] != b[i]) {
                let Some((_, steps, _)) = apart(&a[i..=i], &b[i..=i]) else { continue };
                let [p, q] = [a[i], b[i]].map(f32::from_bits);
                let of = others.places.entry((i % vertex / 4, i % 4)).or_default();
                *of = (of.0 + 1, of.1.max(steps), of.2.max((p - q).abs() / p.abs().max(q.abs()).max(1.0)));
            }
        }
    }
}

/// What of the outputs is not the same.
#[derive(Default)]
struct Others {
    counts: usize,
    triangles: usize,
    /// For each register and component of a vertex: how many, how many steps of the last bit apart at most, and how far as numbers.
    places: BTreeMap<(usize, usize), (usize, u64, f32)>,
}

impl Others {
    /// (`lower`: words of which the upper half is a leftover.)
    fn look(&mut self, was: &HandedOn, now: &HandedOn, lower: &[String]) {
        self.counts += was.counts.iter().zip(&now.counts).filter(|(a, b)| a != b).count();
        for (a, b) in was.words.chunks_exact(WORDS).zip(now.words.chunks_exact(WORDS)) {
            let (counts, triangles) = (told::COUNTS as usize / 4, told::TRIANGLES as usize / 4);
            self.triangles += (triangles..counts).filter(|&i| a[i] != b[i]).count();
            for i in (0..triangles).filter(|&i| a[i] != b[i]) {
                let (register, part) = (i % (told::VERTEX as usize / 4) / 4, i % 4);
                if a[i] as u16 == b[i] as u16 && lower.iter().any(|l| *l == format!("{register}.{}", PARTS[part])) {
                    continue;
                }
                let Some((_, steps, _)) = apart(&a[i..=i], &b[i..=i]) else { continue };
                let [x, y] = [a[i], b[i]].map(f32::from_bits);
                let of = self.places.entry((register, part)).or_default();
                *of = (of.0 + 1, of.1.max(steps), of.2.max((x - y).abs() / x.abs().max(y.abs()).max(1.0)));
            }
        }
    }

    /// (`rounded`: registers that may end on other last bits, by less than 2^-16 of what is in them, or of one.)
    fn none(&self, rounded: &[String]) -> bool {
        let may = |register: usize, far: f32| far < 1.0 / 65536.0 && rounded.iter().any(|r| *r == format!("target {register}"));
        self.counts == 0 && self.triangles == 0 && self.places.iter().all(|((register, _), (_, _, far))| may(*register, *far))
    }
}

/// The register a mesh program hands its places on in.
fn place_register(code: &[u8]) -> u32 {
    signature(code, b"OSG1").unwrap().iter().find(|o| o.1 == b"SV_POSITION").expect("a program that places points").2[3]
}

/// Forms of ours that no recipe holds against the pack's own, all of them from before there were recipes for mesh programs. One that is new has a recipe.
const WITHOUT_A_RECIPE: [u64; 6] = [0x0d9d_1c59_733d_6340, 0x5cde_73a5_84c9_955a, 0xadb3_ace5_98f9_5ee2, 0xb7a8_1f5b_96f4_ca93, 0xc962_201c_ddbd_d7dd, 0xea2e_adde_5509_0b27];

/// Whoever adds a form holds it against the pack's own, and a place may not be off by a bit: two with weighted bones had no recipe, and were.
#[test]
fn each_form_has_a_recipe_that_wants_its_places_to_the_bit() {
    let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/render/shorter/alike")).unwrap();
    let mut held = std::collections::BTreeSet::new();
    for file in files.map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "txt")) {
        let named = file.file_stem().unwrap().to_str().unwrap();
        let hash = u64::from_str_radix(named.split('-').next().unwrap(), 16).unwrap();
        let recipe = Recipe::read(&std::fs::read_to_string(&file).unwrap());
        for s in ALL.iter().chain(ALL_PACKED).filter(|s| s.hash == hash && s.stage == Stage::Mesh) {
            let place = place_register(s.code);
            assert!(place == 0 && !recipe.rounded.contains(&format!("target {place}")), "{named} lets a place end on other last bits");
            held.insert(hash);
        }
    }
    // (What the game has under several numbers is one form: it is held under one of them.)
    let is_held = |s: &&Shorter| ALL.iter().any(|o| o.code == s.code && held.contains(&o.hash));
    let without: Vec<&Shorter> = on_a_card(true, ALL).filter(|s| s.stage == Stage::Mesh && !is_held(s)).collect();
    let new: Vec<String> = without.iter().filter(|s| !WITHOUT_A_RECIPE.iter().any(|h| ALL.iter().any(|o| o.hash == *h && o.code == s.code))).map(|s| format!("{:016x}", s.hash)).collect();
    assert!(new.is_empty(), "no recipe holds these against the pack's own (`shorter/alike/`): {new:?}");
    let done: Vec<String> = WITHOUT_A_RECIPE.iter().filter(|h| !without.iter().any(|s| s.hash == **h)).map(|h| format!("{h:016x}")).collect();
    assert!(done.is_empty(), "these have one now, or are gone: {done:?}");
}

/// A form of a program.
struct Form {
    what: &'static str,
    mesh: Vec<u8>,
    pixel: Option<Vec<u8>>,
    /// The one it has to be like.
    like: usize,
}

#[test]
#[ignore = "wants a pack of the game's programs"]
fn the_meshes_hand_on_the_same() {
    let Some(gpu) = Gpu::alone() else { return };
    let from = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let recipes = from("LEONIDA_NATIVE_ALIKE_RECIPES").unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src/render/shorter/alike")));
    let folder = from("LEONIDA_NATIVE_ALIKE_CODE");
    let only: Option<Vec<u64>> = std::env::var("LEONIDA_NATIVE_ALIKE").ok().map(|v| v.split(',').map(|h| u64::from_str_radix(h.trim(), 16).unwrap()).collect());
    let turns: usize = std::env::var("LEONIDA_NATIVE_TEST_ROUNDS").map_or(40, |n| n.parse().unwrap());
    wait_for_others();
    let pack = Pack::open(&real()).unwrap();
    let [of_packed, of_woven] = [packed::FILE, woven::FILE].map(|name| Pack::open(&real().with_file_name(name)).ok());
    let mut files: Vec<PathBuf> = std::fs::read_dir(&recipes).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "txt")).collect();
    files.sort();
    let mut wrong = Vec::new();
    for file in files {
        let named = file.file_stem().unwrap().to_str().unwrap();
        let hash = u64::from_str_radix(named.split('-').next().unwrap(), 16).unwrap();
        if only.as_ref().is_some_and(|only| !only.contains(&hash)) {
            continue;
        }
        let Ok(program) = pack.program(hash, Stage::Mesh) else { continue };
        let recipe = Recipe::read(&std::fs::read_to_string(&file).unwrap());
        let behind = recipe.pixel.map(|hash| pack.program(hash, Stage::Pixel).unwrap());
        let usual = |hash, stage| pack.form(hash, stage, 0).map(|code| code.to_vec());
        let ours = |list: &[Shorter], end: &str| {
            let there = folder.as_ref().and_then(|f| std::fs::read(f.join(format!("{hash:016x}.{end}.dxil"))).ok());
            there.or_else(|| list.iter().find(|s| s.hash == hash && s.stage == Stage::Mesh).map(|s| s.code.to_vec()))
        };
        let pixel = recipe.pixel.and_then(|hash| usual(hash, Stage::Pixel));
        let mut forms = vec![Form { what: "the pack's", mesh: usual(hash, Stage::Mesh).unwrap(), pixel: pixel.clone(), like: 0 }];
        let mut add = |what, mesh: Option<Vec<u8>>, pixel: &Option<Vec<u8>>, like: Option<usize>| {
            let like = like.unwrap_or(forms.len());
            mesh.map(|mesh| { forms.push(Form { what, mesh, pixel: pixel.clone(), like }); forms.len() - 1 })
        };
        add("its woven one", of_woven.as_ref().and_then(|p| p.form(hash, Stage::Mesh, WOVEN)).map(|c| c.to_vec()), &pixel, Some(0));
        add("ours", ours(ALL, "mesh"), &pixel, Some(0));
        if let Some(theirs) = of_packed.as_ref().and_then(|p| p.form(hash, Stage::Mesh, PACKED)) {
            let pixel = recipe.pixel.and_then(|hash| of_packed.as_ref()?.form(hash, Stage::Pixel, PACKED).map(|c| c.to_vec()));
            let like = add("its packed one", Some(theirs.to_vec()), &pixel, None);
            add("ours, packed", ours(ALL_PACKED, "packed-mesh"), &pixel, like);
        }
        let alone = Stand::new(&gpu, &recipe, Stage::Mesh, &program.bindings, None, &program.code);
        let tell: Vec<_> = forms.iter().map(|f| alone.meshes(&told::told(&f.mesh), None)).collect();
        println!("{named}: {}", forms.iter().map(|f| format!("{} {} bytes", f.what, f.mesh.len())).collect::<Vec<_>>().join(", "));
        let before = recipe.of_the_depth();
        let before = before.as_ref().map(|(hash, recipe)| {
            let program = pack.program(*hash, Stage::Mesh).unwrap();
            let stand = Stand::new(&gpu, recipe, Stage::Mesh, &program.bindings, None, &program.code);
            let tell = stand.meshes(&told::told(&usual(*hash, Stage::Mesh).unwrap()), None);
            (stand, tell)
        });
        let mut moved: Vec<Others> = forms.iter().map(|_| Others::default()).collect();
        let mut left = vec![[0u64; 2]; forms.len()];
        let (mut others, mut of_one_mind, mut kinds, mut many) = (forms.iter().map(|_| Others::default()).collect::<Vec<_>>(), vec![true; forms.len()], std::collections::HashSet::new(), [0; 2]);
        for round in 0..recipe.rounds {
            wait_for_others();
            alone.fill(round, false);
            let all: Vec<HandedOn> = tell.iter().map(|p| alone.handed_on(p)).collect();
            for (n, form) in forms.iter().enumerate() {
                if recipe.beside {
                    all[form.like].seen().look_at_seen(&all[n].seen(), &mut others[n]);
                    let handed: u64 = all[n].counts.iter().map(|c| u64::from(c[1])).sum();
                    left[n] = [left[n][0] + handed, left[n][1] + all[n].seen().counts.iter().map(|c| u64::from(c[1])).sum::<u64>()];
                } else {
                    others[n].look(&all[form.like], &all[n], if form.like == 0 { &[] } else { &recipe.lower });
                }
                of_one_mind[n] &= all[n].of_one_mind;
            }
            if let Some((stand, tell)) = &before {
                stand.fill(round, false);
                let first = stand.handed_on(tell).places();
                moved.iter_mut().zip(&all).for_each(|(others, now)| others.look(&first, &now.places(), &[]));
            }
            kinds.extend(all[0].words.iter().step_by(7).copied());
            all[0].counts.iter().for_each(|c| many = [many[0] + c[0], many[1] + c[1]]);
        }
        println!("  {} rounds, {} vertices, {} triangles, {} kinds of words", recipe.rounds, many[0], many[1], kinds.len());
        for (n, form) in forms.iter().enumerate() {
            let other = &others[n];
            let places: Vec<String> = other.places.iter().map(|((register, part), (count, steps, far))| format!("{register}.{}: {count} ({steps} steps, {far:.1e})", PARTS[*part])).collect();
            println!("  {} beside {}: {} counts, {} corners, [{}]{}", form.what, forms[form.like].what, other.counts, other.triangles, places.join(", "), if of_one_mind[n] { "" } else { "; its threads do not agree on the counts" });
            if recipe.beside {
                println!("    hands on {} triangles, of which {} can be seen", left[n][0], left[n][1]);
            }
            if form.what.starts_with("ours") && !(other.none(&recipe.rounded) && of_one_mind[n]) {
                wrong.push(format!("{named}: {}", form.what));
            }
        }
        for (form, other) in forms.iter().zip(&moved).filter(|_| before.is_some()) {
            let places: Vec<String> = other.places.iter().map(|((_, part), (count, steps, far))| format!("{}: {count} ({steps} steps, {far:.1e})", PARTS[*part])).collect();
            println!("  {} over the depth drawn before: {} counts, {} corners, places [{}]", form.what, other.counts, other.triangles, places.join(", "));
            if !other.none(&[]) {
                wrong.push(format!("{named}: {} places vertices elsewhere than the draw of the depth does", form.what));
            }
        }
        if kinds.len() < 64 {
            wrong.push(format!("{named}: nothing to look at"));
        }
        // What is shown wrong has to be seen, in any round.
        if let Some(n) = forms.iter().position(|f| f.what == "ours").filter(|_| recipe.each.is_some()) {
            let mut left: Vec<&Made> = alone.made.iter().filter(|m| !m.what.starts_with("system")).collect();
            for round in 0..recipe.rounds {
                wait_for_others();
                alone.fill(round, false);
                let right = alone.handed_on(&tell[n]);
                left.retain(|m| {
                    alone.show_wrong(m, round);
                    let now = alone.handed_on(&tell[n]);
                    put(&gpu, m, &recipe.fill(&m.what, &m.thing, round));
                    now.words == right.words && now.counts == right.counts
                });
            }
            let unseen: Vec<&str> = left.iter().map(|m| m.what.as_str()).filter(|w| !recipe.idle.iter().any(|i| i == w)).collect();
            println!("  of what it reads, shown wrong and not seen: {unseen:?}");
            if !unseen.is_empty() {
                wrong.push(format!("{named}: {unseen:?} not seen"));
            }
        }
        // What each costs, by turns, the first one twice, for what chance makes of it.
        let pair = Stand::new(&gpu, &recipe, Stage::Mesh, &program.bindings, behind.as_ref().map(|p| &*p.bindings), &program.code);
        let states: Vec<_> = forms.iter().chain(&forms[..1]).map(|f| pair.meshes(&f.mesh, f.pixel.as_deref())).collect();
        pair.fill(0, false);
        let began = std::time::Instant::now();
        while began.elapsed() < WARM {
            pair.draw(&states[0], recipe.again);
        }
        let mut times = vec![Vec::new(); states.len()];
        for turn in 0..turns {
            wait_for_others();
            for n in 0..states.len() {
                let n = (n + turn) % states.len();
                times[n].push(pair.draw(&states[n], recipe.again));
            }
        }
        let times: Vec<[f64; 3]> = times.into_iter().map(middle).collect();
        let first = times[0][1];
        for (form, [low, mid, high]) in forms.iter().map(|f| f.what).chain(["the pack's again"]).zip(&times) {
            println!("  {form}: {mid:.2} microseconds a draw [{low:.2} {high:.2}], {:+.1} %", (mid / first - 1.0) * 100.0);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Words of packed forms that have the third of three values of 16 bits in the lower half, and nothing in the upper one: by the name of what is handed on, and
/// its components. The pack's programs leave there what the register had before, ours (`shaders/shorter/boned.hlsli`) a nought.
const ABOVE_IS_NOTHING: [(&str, &[&str]); 7] = [
    ("HALVES_BAILKMKNBEFNCMNN", &["1", "3"]), ("HALVES_HELDKEIHDCEPKAKE", &["1"]), ("HALVES_LMFIPNIDAJEDBELL", &["1"]), ("HALVES_ILLDKKMCHNCIOGDL", &["1"]),
    ("HALVES_MIIJKEJOHGBONGGP", &["1", "3"]), ("HALVES_OAPPMCJPABPCBHOF", &["3"]), ("HALVES_ACFIFEHCMEHEKOMJ", &["1"]),
];

/// No pixel program may look at that upper half, or ours would not draw the same. (Of the pack of 1 January 2027: 1102 programs take such a word.)
#[test]
#[ignore = "wants a pack of the game's programs"]
fn no_pixel_program_looks_above_a_third_half() {
    let pack = Pack::open(&real().with_file_name(packed::FILE)).unwrap();
    let all: Vec<(u64, Stage)> = [Stage::Pixel, Stage::Quad].iter().flat_map(|&stage| pack.all(stage, PACKED).into_iter().map(move |hash| (hash, stage))).collect();
    let (next, found) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new((0, 0, Vec::new())));
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(&(hash, stage)) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let code = pack.form(hash, stage, PACKED).unwrap();
                    let takes = signature(&code, b"ISG1").unwrap();
                    if !takes.iter().any(|i| ABOVE_IS_NOTHING.iter().any(|(name, _)| i.1 == name.as_bytes())) {
                        continue;
                    }
                    let (reads, looks) = looks_above(&super::super::listing::dumped(&code));
                    let mut found = found.lock().unwrap();
                    (found.0, found.1) = (found.0 + 1, found.1 + reads);
                    found.2.extend(looks.into_iter().map(|l| format!("{hash:016x} {stage:?}: {l}")));
                }
            });
        }
    });
    let (programs, reads, looks) = found.into_inner().unwrap();
    println!("{programs} of {} pixel programs take such a word, {reads} reads", all.len());
    assert!(programs > 0 && reads > 0 && looks.is_empty(), "{looks:#?}");
}

/// How often a program reads one of those words, and every line that makes something of one without leaving its upper half aside.
fn looks_above(text: &str) -> (usize, Vec<String>) {
    let lines: Vec<&str> = text.lines().map(|l| l.split("  ;").next().unwrap().trim()).collect();
    // (`!7 = !{i32 <number>, !"<name>", ...}`)
    let named = |l: &&str| {
        let (number, name) = l.split_once(" = !{i32 ")?.1.split_once(", !\"")?;
        Some((number.to_owned(), ABOVE_IS_NOTHING.iter().find(|(n, _)| name.split('"').next().unwrap().eq_ignore_ascii_case(n))?.1))
    };
    let numbers: Vec<(String, &[&str])> = lines.iter().filter_map(named).collect();
    let (mut reads, mut looks) = (0, Vec::new());
    for line in &lines {
        // (`%9 = call i32 @dx.op.loadInput.i32(i32 4, i32 <number>, i32 <row>, i8 <component>, ...)`, and `attributeAtVertex` alike)
        let Some((value, call)) = line.split_once(" = call i32 @dx.op.").filter(|(_, c)| c.starts_with("loadInput.i32(") || c.starts_with("attributeAtVertex.i32(")) else { continue };
        let asked: Vec<&str> = call.split([',', '(', ')']).map(|a| a.trim().rsplit(' ').next().unwrap()).collect();
        if !numbers.iter().any(|(number, parts)| asked[2] == number && parts.contains(&asked[4])) {
            continue;
        }
        reads += 1;
        let uses = lines.iter().filter(|l| *l != line && l.split(|c: char| !(c.is_ascii_alphanumeric() || c == '%')).any(|word| word == value));
        looks.extend(uses.filter(|l| !l.contains("@dx.op.legacyF16ToF32(") && !l.contains(&format!(" = and i32 {value}, 65535"))).map(|l| (*l).to_owned()));
    }
    (reads, looks)
}

#[test]
fn a_look_above_a_third_half_is_seen() {
    let program = |uses: &str| format!("  %1 = call i32 @dx.op.loadInput.i32(i32 4, i32 5, i32 0, i8 1, i32 undef)  ; LoadInput(...)\n  %2 = call i32 @dx.op.loadInput.i32(i32 4, i32 5, i32 0, i8 0, i32 undef)\n  %3 = lshr i32 %2, 16\n  {uses}\n!7 = !{{i32 5, !\"HALVES_HELDKEIHDCEPKAKE\", i8 5}}\n");
    assert_eq!(looks_above(&program("%4 = call float @dx.op.legacyF16ToF32(i32 131, i32 %1)")), (1, Vec::new()));
    assert_eq!(looks_above(&program("%4 = and i32 %1, 65535")), (1, Vec::new()));
    assert_eq!(looks_above(&program("%4 = lshr i32 %1, 16")), (1, vec!["%4 = lshr i32 %1, 16".to_owned()]));
}
