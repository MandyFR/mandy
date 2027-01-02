//! Leonida (this base): tests of the book's forced adaptations (a quad mask variant written and read as Mandy's
//! masked twin, the tags' settings, the blob names, the hook in `hand_out`) and of the shipped
//! `pipeline-recipes.bin` read with this base's code. Mandy's own tests are in the copied files.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;


use super::super::make::{Pending, key_of, key_of_described, quad_key};
use super::super::{Form, Shader, shader, tags};
use super::*;

/// Runs `body` as the test `test` of this module, in a process of its own (this test binary again, that test alone):
/// what it sets for the whole process (the library's folder, the book, the replacements, the environment) is no
/// other test's, and no other test's is its.
fn alone(test: &str, body: fn()) {
    alone_with(test, &[], body);
}

/// [`alone`] with the variables `vars` in that process: what it said; `None` in that process itself.
fn alone_with(test: &str, vars: &[(&str, &str)], body: fn()) -> Option<String> {
    const CHILD: &str = "BOOK_TEST_ALONE";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        body();
        return None;
    }
    let out = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", &format!("pipeline::known::base_tests::{test}"), "--nocapture", "--include-ignored"])
        .env(CHILD, test)
        .envs(vars.iter().copied())
        .output()
        .expect("the test binary started again");
    let said = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{test} in a process of its own: {said}");
    assert!(said.contains("1 passed"), "{test} ran: {said}");
    // (Shown with --nocapture: the device's name, where a test says it.)
    eprintln!("{said}");
    Some(said)
}

/// A graphics state of one target, as the title's.
fn state() -> GraphicsState {
    let mut g = GraphicsState { sample_mask: 5, ..Default::default() };
    g.targets.NumRenderTargets = 1;
    g.targets.RTFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    g.depth.DepthEnable = true.into();
    g.depth_format = DXGI_FORMAT_D32_FLOAT;
    g
}

/// A container's full hash, as the book files it.
fn full(s: &Shader) -> [u8; 32] {
    *blake3::hash(&s.container).as_bytes()
}

/// The containers of `shaders`, by hash, as `known-shaders.bin` gives them to [`parse`].
fn reader(shaders: &[Arc<Shader>]) -> impl FnMut(&[u8; 32]) -> Option<Vec<u8>> + '_ {
    |hash| shaders.iter().find(|s| full(s) == *hash).map(|s| s.container.clone())
}

/// T1: a quad mask variant is written as Mandy wrote a masked twin whose form has no row
/// (`PixelMask { position_row: None }`): its pixel stage with [`MASKED`] and the row `u32::MAX`, the last stage
/// where it has no pixel stage; it reads back as a quad mask variant of the same shaders and state. A pipeline that
/// is no variant has no mark and reads back as none.
#[test]
fn a_quad_variant_is_written_as_a_masked_twin_without_a_row() {
    let vertex = shader("vertex", b"base test vertex stand-in");
    let pixel = shader("pixel", b"base test pixel stand-in");
    let both = [vertex.clone(), pixel.clone()];
    let g = state();
    let id = [7u8; 16];
    // Mandy's record of a masked twin of `pixel` with no row (her `encode`).
    let mut mandy = id.to_vec();
    mandy.extend([2, 0]);
    mandy.extend(full(&vertex));
    mandy.push(1 | MASKED);
    mandy.extend(full(&pixel));
    mandy.extend(u32::MAX.to_le_bytes());
    mandy.push(1);
    g.put(&mut mandy);
    let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
    encode(id, &both, Some(&g), &mut known, &mut new, true);
    assert_eq!(new[1][..4], (mandy.len() as u32).to_le_bytes());
    assert_eq!(new[1][4..], mandy[..], "Mandy's bytes");
    let (shaders, back, quad) = parse(&new[1][4..], &mut reader(&both)).expect("read back");
    assert!(quad, "a quad mask variant");
    let named = |s: &[Arc<Shader>]| s.iter().map(|s| (s.stage, s.hash.clone())).collect::<Vec<_>>();
    assert_eq!(named(&shaders), named(&both));
    assert_eq!(back.expect("a state").describe(), g.describe());
    // No pixel stage: its last stage carries the mark and the row.
    let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
    encode(id, std::slice::from_ref(&vertex), Some(&g), &mut known, &mut new, true);
    assert_eq!(new[1][4 + 17], MASKED, "the vertex stage (0), marked");
    assert_eq!(new[1][4 + 17 + 33..4 + 17 + 37], u32::MAX.to_le_bytes());
    assert!(parse(&new[1][4..], &mut reader(&both)).expect("read back").2);
    // No variant: no mark, no row.
    let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
    encode(id, &both, Some(&g), &mut known, &mut new, false);
    assert_eq!(new[1].len(), 4 + mandy.len() - 4);
    assert!(new[1][4 + 17..4 + 17 + 2 * 33].iter().step_by(33).all(|stage| stage & MASKED == 0));
    assert!(!parse(&new[1][4..], &mut reader(&both)).expect("read back").2);
}

/// A masked twin of the shipped recipes (Mandy's, with its form's row) is made by the precompile as the quad
/// mask variant of its pipeline, to the very key the game asks for when a draw needs that variant: the title
/// creates the pipeline (`hand_out`, `Pending::new`), a draw asks for its variant (`super::super::quad_pipeline`,
/// `Pending::quad_of`, keyed [`quad_key`] of the pipeline's key).
#[test]
fn a_masked_twin_is_made_to_the_key_the_game_asks_for() {
    let vertex = shader("vertex", b"base test twin vertex stand-in");
    let pixel = shader("pixel", b"base test twin pixel stand-in");
    let both = [vertex.clone(), pixel.clone()];
    let g = state();
    // Mandy's record of a masked twin with a row (3): the key it holds is her own.
    let mut mandy = [9u8; 16].to_vec();
    mandy.extend([2, 0]);
    mandy.extend(full(&vertex));
    mandy.push(1 | MASKED);
    mandy.extend(full(&pixel));
    mandy.extend(3u32.to_le_bytes());
    mandy.push(1);
    g.put(&mut mandy);
    let (shaders, back, quad) = parse(&mandy, &mut reader(&both)).expect("read");
    assert!(quad);
    let made = Pending::new(shaders, back.map(Arc::from));
    let precompiled = quad_key(made.key());
    let title = Arc::new(Pending::new(both.to_vec(), Some(Arc::new(state()))));
    assert_eq!(precompiled, Pending::quad_of(&title).key());
}

/// Mandy's record of a masked twin of `vertex` and `pixel` with the state [`state`], with a row (3), under her own
/// key (`[9; 16]`), as the shipped file holds them.
fn mandy_twin(vertex: &Shader, pixel: &Shader) -> Vec<u8> {
    let mut mandy = [9u8; 16].to_vec();
    mandy.extend([2, 0]);
    mandy.extend(full(vertex));
    mandy.push(1 | MASKED);
    mandy.extend(full(pixel));
    mandy.extend(3u32.to_le_bytes());
    mandy.push(1);
    state().put(&mut mandy);
    mandy
}

/// Leonida (this base, review A m1): a shipped masked twin (Mandy's record of a pipeline's masked variant, under her
/// own key) is read, and put into a new player's learned list, under the key the game gives that quad mask variant
/// (`make::quad_key` of its pipeline's key, `Pending::quad_of`): the game finds it there and does not learn it again,
/// and the precompile's mark is under the key the game asks for.
#[test]
fn a_shipped_twin_is_seeded_under_the_key_the_game_learns() {
    let vertex = shader("vertex", b"base test seeded twin vertex stand-in");
    let pixel = shader("pixel", b"base test seeded twin pixel stand-in");
    let both = [vertex.clone(), pixel.clone()];
    let entry = [vec![1u8], 0u16.to_le_bytes().to_vec(), mandy_twin(&vertex, &pixel)].concat();
    let mut file = recipes::MAGIC.to_vec();
    file.extend((entry.len() as u32).to_le_bytes());
    file.extend(&entry);
    let title = Arc::new(Pending::new(both.to_vec(), Some(Arc::new(state()))));
    let learned = id_of(Pending::quad_of(&title).key());
    let read = recipes::read(&file).expect("it reads");
    assert_eq!(read[0].key, learned, "keyed as the game keys the variant");
    let player = tempfile::tempdir().unwrap();
    let plan = recipes::plan(player.path(), read, tags::current(), true);
    let mut seeder = recipes::Seeder::new(player.path(), plan).unwrap();
    assert!(seeder.offer(&vertex.container).unwrap());
    assert!(seeder.offer(&pixel.container).unwrap());
    seeder.finish().unwrap();
    let mut entries = Vec::new();
    walk_entries_read(&player.path().join(LEARNED), |_, e| entries.push(e.to_vec()));
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0][..16], learned, "in the learned list under the game's key");
    let (shaders, g, quad) = parse(&entries[0], &mut reader(&both)).expect("read back");
    assert!(quad);
    assert_eq!(quad_key(Pending::new(shaders, g.map(Arc::from)).key()), Pending::quad_of(&title).key());
}

/// Leonida (this base, review A M1): the lists beside the blobs (Mandy's `library::save(false)`) are written by a
/// pipeline worker after it made one ([`save_after_making`](super::super::make::save_after_making)), as Mandy's
/// workers did, never by the host's sweep, which runs on the thread that submits the title's work; and the run's end
/// (`save_pipeline_cache`, Mandy's `save(true)`) writes at once what changed since, where a worker's save waits its
/// 20 s (review B F2). In a process of its own: the library's folder and its lists are set once a run.
#[test]
fn the_lists_are_saved_after_a_making_and_not_by_the_sweep() {
    const CHILD: &str = "BOOK_TEST_SAVE_DIR";
    if let Some(dir) = std::env::var_os(CHILD) {
        let dir = std::path::PathBuf::from(dir);
        super::super::library::use_pipeline_cache(dir.clone());
        assert!(super::super::library::note_used("0123456789abcdef0123456789abcdef"));
        let early = dir.join("early-pipelines.txt");
        // The sweep runs once a second at most, counted from its first look at the clock.
        let _ = crate::host::now_ms();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        crate::host::sweep_now();
        println!("sweep wrote {}", early.exists());
        super::super::make::save_after_making();
        println!("making wrote {}", early.exists());
        let later = "0123456789abcdef0123456789abcd00";
        assert!(super::super::library::note_used(later));
        let has_later = || std::fs::read_to_string(&early).unwrap_or_default().contains(later);
        super::super::make::save_after_making();
        println!("a second making wrote it {}", has_later());
        crate::pipeline::save_pipeline_cache();
        println!("the end wrote it {}", has_later());
        return;
    }
    let dir = std::env::temp_dir().join(format!("leonida-book-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", "pipeline::known::base_tests::the_lists_are_saved_after_a_making_and_not_by_the_sweep", "--nocapture"])
        .env(CHILD, &dir)
        .env_remove("LEONIDA_PIPELINE_SAVE_EVERY")
        .output()
        .expect("the test binary started again");
    let _ = std::fs::remove_dir_all(&dir);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(said.contains("sweep wrote false"), "the sweep wrote the lists: {said}");
    assert!(said.contains("making wrote true"), "{said}");
    assert!(said.contains("a second making wrote it false"), "a worker's save waits its time: {said}");
    assert!(said.contains("the end wrote it true"), "the run's end saves at once: {said}");
}

/// T4: no setting is known on this base ([`tags::current`] is 0), so every tag matches: none of the shipped file's
/// tagged recipes is left out of a new player's book (all 4,304 lack `HDR_OFF`, this base's default).
#[test]
fn with_no_setting_known_every_tag_matches() {
    assert_eq!(tags::current(), 0);
    assert!((0..=u16::MAX).all(|t| tags::matches(t, tags::current())));
}

/// T5: Mandy's blob names are this base's: the same hash of the kind, the root signature, each stage's code and
/// the state (beta's `blobs::name`, copied here as it was), so a pipeline keeps its name.
#[test]
fn the_blob_names_are_this_bases() {
    fn beta(kind: &str, root: &[u8], code: &[&[u8]], state: &str) -> String {
        let mut h = blake3::Hasher::new();
        for part in [kind.as_bytes(), root].into_iter().chain(code.iter().copied()).chain([state.as_bytes()]) {
            h.update(&(part.len() as u64).to_le_bytes());
            h.update(part);
        }
        h.finalize().to_hex()[..32].to_owned()
    }
    let gs = [5u8; 33];
    for (kind, code, state) in [
        ("compute", vec![&b"cs"[..]], ""),
        ("graphics", vec![&b"vs"[..], &b"ps"[..]], "state"),
        ("graphics rectangles", vec![&b"vs"[..], &b"ps"[..], &gs[..]], "state quad mask"),
        ("mesh triangles", vec![&b"ms"[..], &[][..]], "mesh state"),
    ] {
        assert_eq!(super::super::library::name(kind, b"root", &code, state), beta(kind, b"root", &code, state), "{kind}");
    }
}

/// The shipped file at the repository's root.
fn shipped() -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pipeline-recipes.bin")).expect("the shipped file")
}

/// Each recipe of a file [`recipes::read`] takes: whether it was learned, its key and its record.
fn records(bytes: &[u8]) -> Vec<(bool, [u8; 16], &[u8])> {
    let mut rest = &bytes[recipes::MAGIC.len()..];
    let mut all = Vec::new();
    while let Some((len, after)) = rest.split_first_chunk::<4>() {
        let (entry, after) = after.split_at(u32::from_le_bytes(*len) as usize);
        rest = after;
        all.push((entry[0] == 1, *entry[3..].first_chunk::<16>().expect("a key"), &entry[3..]));
    }
    all
}

/// A recipe's shaders (stage name, short hash as the game names a container), whether it is a masked twin, and its
/// graphics state, read without its containers.
fn described(record: &[u8]) -> (Vec<(&'static str, String)>, bool, Option<GraphicsState>) {
    let mut at = 17;
    let mut shaders = Vec::new();
    let mut masked = false;
    for _ in 0..record[16] {
        let stage = record[at];
        let hash = blake3::Hash::from_bytes(record[at + 1..at + 33].try_into().expect("32 bytes"));
        shaders.push((STAGES[usize::from(stage & !MASKED)], hash.to_hex()[..16].to_owned()));
        at += 33;
        if stage & MASKED != 0 {
            masked = true;
            at += 4;
        }
    }
    let g = (record[at] == 1).then(|| GraphicsState::get(&record[at + 1..]).expect("a state"));
    (shaders, masked, g)
}

/// The key this base gives a pipeline of `shaders` and `g` (`Pending::new`), with `describe` the state's text.
fn key_with(shaders: &[(&'static str, String)], described: &str) -> String {
    key_of_described(shaders.iter().map(|(stage, hash)| (*stage, hash.as_str())), described)
}

/// T2: the shipped file reads whole: 94,156 recipes, 433 learned (Mandy's masked twins); with no setting known a
/// new player's book plans every one with the learning on, and the 93,723 others with it off.
#[test]
#[ignore = "reads the shipped pipeline-recipes.bin (56 MB)"]
fn the_shipped_file_reads_and_plans_whole() {
    let all = recipes::read(&shipped()).expect("it reads");
    assert_eq!(all.len(), 94_156);
    assert_eq!(all.iter().filter(|r| r.learned).count(), 433);
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(recipes::plan(empty.path(), all.clone(), tags::current(), true).recipes.len(), 94_156);
    assert_eq!(recipes::plan(empty.path(), all, tags::current(), false).recipes.len(), 93_723);
}

/// T3, and the masked twins: of the shipped recipes, every one that is no masked twin has the key this base gives
/// its shaders and state, but exactly 109, whose state has depth bounds without a depth test and a depth format
/// (Mandy's `describe` wrote ` depth-bounds-always` there, this base ` depth-bounds`): with Mandy's word their key
/// comes back. Each of the 109 is the second record of a pair: the file holds the same pipeline under this base's
/// key too (218 records with that state, #3678's count, the port map's). The 433 masked twins are all learned; each
/// is the quad mask variant of a pipeline the file holds (by this base's key), and is read under the key the game
/// gives that variant (review A m1).
#[test]
#[ignore = "reads the shipped pipeline-recipes.bin (56 MB)"]
fn the_shipped_keys_are_this_bases_but_109() {
    let bytes = shipped();
    assert_eq!(recipes::read(&bytes).expect("it reads").len(), 94_156);
    let hex = |key: &[u8; 16]| key.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let (mut same, mut bounds, mut twins) = (0, 0, Vec::new());
    let (mut ours, mut paired) = (HashSet::new(), Vec::new());
    for (learned, stored, record) in records(&bytes) {
        let (shaders, masked, g) = described(record);
        let text = g.as_ref().map(GraphicsState::describe).unwrap_or_default();
        if masked {
            assert!(learned, "a masked twin of the book's own");
            twins.push(key_with(&shaders, &text));
            continue;
        }
        let key = key_of(shaders.iter().map(|(stage, hash)| (*stage, hash.as_str())), g.as_ref());
        ours.insert(key.clone());
        if key == hex(&stored) {
            same += 1;
            continue;
        }
        let g = g.expect("only a state differs");
        assert!(g.depth_bounds && !g.depth.DepthEnable.as_bool() && g.depth_format != DXGI_FORMAT_UNKNOWN);
        assert_eq!(key_with(&shaders, &text.replacen(" depth-bounds", " depth-bounds-always", 1)), hex(&stored));
        paired.push(key);
        bounds += 1;
    }
    assert_eq!((same, bounds, twins.len()), (93_614, 109, 433));
    assert!(paired.iter().all(|key| ours.contains(key)), "each of the 109 is also in the file under this base's key");
    let read: HashSet<[u8; 16]> = recipes::read(&bytes).expect("it reads").iter().map(|r| r.key).collect();
    assert!(twins.iter().all(|base| read.contains(&id_of(&quad_key(base)))), "the twins read under the game's keys");
    // Each masked twin is the variant of a pipeline the file holds: the title creates it, and a draw asks for its
    // variant as `make::quad_key` of its key, the key the precompile makes it to.
    let based = twins.iter().filter(|base| ours.contains(*base)).count();
    eprintln!("masked twins: {based} of 433 are variants of a pipeline the file holds (by this base's key)");
    assert_eq!(based, 433);
}

/// T8: the title's creation goes into the book (`hand_out`, Mandy's `known::note`): a compute creation and a
/// stream's graphics creation are written to `known-shaders.bin` and `known-pipelines.bin`, once each however
/// often the title creates them, and read back to the key the game gave them.
#[test]
fn a_creation_goes_into_the_book() {
    alone("a_creation_goes_into_the_book", creation_into_book);
}

/// [`a_creation_goes_into_the_book`], in a process of its own ([`alone`]): it sets the library's folder and is the
/// first to open the book (review B F5).
fn creation_into_book() {
    use super::super::{Bytecode, ComputeHead, PIPELINE_IIDS, StreamDesc, create_compute, create_stream, release};
    let dir = std::env::temp_dir().join(format!("leonida-book-creations-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    super::super::library::use_pipeline_cache(dir.clone());
    assert_eq!(super::super::library::folder().as_deref(), Some(dir.as_path()), "the pipelines' folder is this test's");
    const COMPUTE: &[u8] = b"base test creation compute stand-in";
    const VERTEX: &[u8] = b"base test creation vertex stand-in";
    const PIXEL: &[u8] = b"base test creation pixel stand-in";
    let bytecode = |code: &[u8]| Bytecode { code: code.as_ptr(), size: code.len() };
    let mut made = Vec::new();
    for _ in 0..2 {
        let head = ComputeHead { root: std::ptr::null(), stage: bytecode(COMPUTE) };
        let mut out = std::ptr::null();
        assert_eq!(create_compute(std::ptr::null(), &head, &PIPELINE_IIDS[0], &mut out), 0);
        made.push(out);
    }
    // A stream of a vertex and a pixel subobject (type, then its bytecode at +8), nothing else: the default state.
    let mut stream = [0u64; 6];
    for (at, (kind, code)) in [(1u64, VERTEX), (2, PIXEL)].into_iter().enumerate() {
        stream[3 * at] = kind;
        stream[3 * at + 1] = code.as_ptr() as u64;
        stream[3 * at + 2] = code.len() as u64;
    }
    let desc = StreamDesc { size: size_of_val(&stream), stream: stream.as_ptr().cast() };
    let mut out = std::ptr::null();
    assert_eq!(create_stream(std::ptr::null(), &desc, &PIPELINE_IIDS[0], &mut out), 0);
    made.push(out);
    flush_on_exit();
    for p in made {
        release(p);
    }
    let compute = vec![shader("compute", COMPUTE)];
    let graphics = vec![shader("vertex", VERTEX), shader("pixel", PIXEL)];
    let mut places = std::collections::HashMap::new();
    walk_shaders(&dir, |_, hash, at, len| {
        places.insert(hash, (at, len));
    });
    let mut file = std::fs::File::open(dir.join(SHADERS)).expect("known-shaders.bin");
    let mut read = |hash: &[u8; 32]| {
        let &(at, len) = places.get(hash)?;
        let mut bytes = vec![0; len as usize];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    let mut entries = Vec::new();
    walk_pipelines(&dir, |_, e| entries.push(e.to_vec()));
    for (shaders, g) in [(compute, None), (graphics, Some(Arc::new(GraphicsState::default())))] {
        let key = Pending::new(shaders.clone(), g.clone()).key().to_owned();
        let noted: Vec<_> = entries.iter().filter(|e| e[..16] == id_of(&key)).collect();
        assert_eq!(noted.len(), 1, "{key} once in the book");
        let (back, state, quad) = parse(noted[0], &mut read).expect("read back");
        assert!(!quad);
        assert_eq!(Pending::new(back, state.map(Arc::from)).key(), key);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A console compute container of `code` with one root-constants parameter (s[0:3]): Leonida's synthetic container
/// of the page-boundary tests (`crates/leonida-shader/tests/page_boundaries/page_boundary_input.rs`), as it is.
pub(in crate::pipeline) fn compute_container(code: &[u32], vgprs: u16, rsrc2: u32, threads: [u32; 3]) -> Vec<u8> {
    fn write_word(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn write_qword(bytes: &mut [u8], at: usize, value: u64) {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    const COMPUTE_RECORD: usize = 0x68;
    const STAGE_DATA: usize = COMPUTE_RECORD + 0x54;
    const ROOT_LAYOUT: usize = STAGE_DATA + 0x34;
    const CODE: usize = ROOT_LAYOUT + 20;
    let mut payload = vec![0; CODE];
    write_qword(&mut payload, 0, 6);
    for slot in [0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x48] {
        write_qword(&mut payload, slot, 0xDEAD_BEEF_DEAD_BEEF);
    }
    write_qword(&mut payload, 0x60, COMPUTE_RECORD as u64);
    write_qword(&mut payload, COMPUTE_RECORD, CODE as u64);
    write_qword(&mut payload, COMPUTE_RECORD + 8, (code.len() * 4) as u64);
    write_word(&mut payload, COMPUTE_RECORD + 0x14, 1 << 5); // Wave32.
    write_qword(&mut payload, COMPUTE_RECORD + 0x28, ROOT_LAYOUT as u64);
    write_word(&mut payload, COMPUTE_RECORD + 0x38, 1);
    write_word(&mut payload, COMPUTE_RECORD + 0x50, u32::from(vgprs));
    write_word(&mut payload, STAGE_DATA + 0x24, rsrc2);
    for (axis, size) in threads.into_iter().enumerate() {
        write_word(&mut payload, STAGE_DATA + 0x28 + 4 * axis, size);
    }
    write_word(&mut payload, ROOT_LAYOUT + 8, 4); // s[0:3].
    payload.extend(code.iter().flat_map(|word| word.to_le_bytes()));
    let mut fssm = b"FSSM".to_vec();
    fssm.extend(0x101_u32.to_le_bytes());
    fssm.extend((payload.len() as u64).to_le_bytes());
    fssm.extend(payload);
    let mut compressed = vec![0; zlib_rs::compress_bound(fssm.len())];
    let (packed, status) = zlib_rs::compress_slice(&mut compressed, &fssm, Default::default());
    assert_eq!(status, zlib_rs::ReturnCode::Ok);
    const DXIL_PART: usize = 36;
    const PART_DATA: usize = DXIL_PART + 8;
    const XDAT: usize = PART_DATA + 24;
    const NATIVE_BLOB: usize = XDAT + 24;
    let mut container = vec![0; NATIVE_BLOB];
    container[..4].copy_from_slice(b"DXBC");
    write_word(&mut container, 20, 1); // Container version.
    write_word(&mut container, 28, 1);
    write_word(&mut container, 32, DXIL_PART as u32);
    container[DXIL_PART..DXIL_PART + 4].copy_from_slice(b"DXIL");
    write_word(&mut container, PART_DATA, 0x50066); // Compute SM 6.6.
    container[PART_DATA + 8..PART_DATA + 12].copy_from_slice(b"DXIL");
    write_word(&mut container, PART_DATA + 12, 0x106);
    container[XDAT..XDAT + 4].copy_from_slice(b"XDAT");
    write_word(&mut container, XDAT + 4, 1);
    write_word(&mut container, XDAT + 8, 0x24);
    write_word(&mut container, XDAT + 12, 0x0d); // Native code.
    write_word(&mut container, XDAT + 16, (NATIVE_BLOB - PART_DATA) as u32);
    write_word(&mut container, XDAT + 20, (24 + packed.len()) as u32);
    container.extend(b"XBCH");
    container.extend(3_u32.to_le_bytes());
    container.extend((packed.len() as u64).to_le_bytes());
    container.extend((fssm.len() as u64).to_le_bytes());
    container.extend_from_slice(packed);
    let size = container.len().next_multiple_of(4);
    container.resize(size, 0);
    write_word(&mut container, 24, size as u32);
    write_word(&mut container, DXIL_PART + 4, (size - PART_DATA) as u32);
    write_word(&mut container, PART_DATA + 4, ((size - PART_DATA) / 4) as u32);
    container
}

/// T6 and T9 (one test: the replacements are opened once per process). T6: the precompile's translations are the
/// game's: [`use_translations`] opens the replacement shaders (`crate::shader_replace::open`), as the game's start
/// does, before any program is translated; else a replaced program had another translation, and its pipeline
/// another blob name, in the precompile than in the game. T9, on the card: the precompile hands each record's quad
/// mask flag ([`parse`]) to the host pipeline it makes and names ([`make`], [`names`], [`store`] share the call): a
/// plain compute record is made and named, the same record marked as a quad mask variant is refused (no variant of
/// a compute pipeline, `HostPipeline::new`).
#[test]
fn the_precompile_translates_as_the_game_and_makes_each_record_with_its_variant_flag() {
    alone("the_precompile_translates_as_the_game_and_makes_each_record_with_its_variant_flag", precompile_translates);
}

/// [`the_precompile_translates_as_the_game_and_makes_each_record_with_its_variant_flag`], in a process of its own
/// ([`alone`]): it sets `LEONIDA_SHADER_REPLACE` and is the first to open the replacements (review B F5).
fn precompile_translates() {
    // No replacement folder beside a test: switched off, they open as none (a player's folder in the game).
    // SAFETY: on Windows the standard library sets the variable under its own lock.
    unsafe { std::env::set_var("LEONIDA_SHADER_REPLACE", "0") };
    // (Switched off and not opened: what `shader_replace::identity` says before `open`.)
    let unopened = *blake3::hash(&[&[1u8][..], b"unopened"].concat()).as_bytes();
    assert_eq!(crate::shader_replace::identity(), unopened, "nothing else in this process opens the replacements");
    use_translations(std::env::temp_dir().join(format!("leonida-book-translations-{}", std::process::id())));
    assert_ne!(crate::shader_replace::identity(), unopened, "the replacements are opened");
    if crate::host::host().is_none() {
        eprintln!("no host GPU here; the variant flag's part skipped");
        return;
    }
    let container = compute_container(&[0xBF81_0000], 4, 4 << 1, [1, 1, 1]); // s_endpgm
    let dir = tempfile::tempdir().unwrap();
    let compute = shader("compute", &container);
    let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
    encode([1; 16], std::slice::from_ref(&compute), None, &mut known, &mut new, false);
    encode([2; 16], std::slice::from_ref(&compute), None, &mut known, &mut new, true);
    std::fs::write(dir.path().join(SHADERS), &new[0]).unwrap();
    std::fs::write(dir.path().join(PIPELINES), &new[1]).unwrap();
    let mut came = Vec::new();
    make(dir.path(), &[0, 1], |n, c| came.extend(c.map(|(_, made)| (n, made))), no_answer);
    assert_eq!(came, [(0, 1), (1, 0)], "the plain record made, its variant refused");
    let named = names(dir.path(), &[0, 1], 1);
    assert!(named[0].is_some() && named[1].is_none(), "{named:?}");
}

/// A switch of what we add to a title's program (`title_forms.rs`), off: the program is the build without it, and the
/// first start's note is another, which follows that build's bytes and, with the switch on, does not. Each start is a
/// process of its own.
#[test]
fn a_program_without_what_we_add_is_taken_and_told_where_it_is_asked_for() {
    const TEST: &str = "a_program_without_what_we_add_is_taken_and_told_where_it_is_asked_for";
    let start = |value: &str, changed: &str| -> Option<Vec<String>> {
        let said = alone_with(TEST, &[("LEONIDA_STEADY_AMBIENT", value), (TITLE_FORM, changed)], title_form)?;
        let line = said.lines().find_map(|l| l.split_once("title form: ")).expect("it says what it found").1;
        Some(line.split_whitespace().map(str::to_owned).collect())
    };
    // (`None`: this is that process.)
    let Some(on) = start("1", "no") else { return };
    let start = |value, changed| start(value, changed).expect("a process of its own");
    let off = start("0", "no");
    assert_ne!(on[0], off[0], "the note's id");
    assert_eq!(start("1", "yes")[0], on[0], "the other build changed, and not taken");
    assert_ne!(start("0", "yes")[0], off[0], "the build taken changed");
    if on[1] == "unseen" {
        eprintln!("no host GPU here; the programs are left out");
    } else {
        assert_eq!((&on[1][..], &off[1][..]), ("ours", "title"));
    }
}

/// The builds without the `fast` flag (`title_forms.rs`, `EXACT`) name a Radeon's first start, once, and nobody else's:
/// with them or without, any other card's is the same, and so is a Radeon's that leaves them out. Each start is a process
/// of its own, and none makes a device.
#[test]
fn the_exact_builds_are_in_a_radeons_list_alone() {
    const TEST: &str = "the_exact_builds_are_in_a_radeons_list_alone";
    let start = |card: &str, exact: &str, switch: &str| -> Option<String> {
        let set = [(EXACT_CARD, card), (EXACT_BUILDS, exact), ("LEONIDA_EXACT_REPLACEMENTS", switch)];
        let said = alone_with(TEST, &set, exact_start)?;
        Some(said.lines().find_map(|l| l.split_once("exact start: ")).expect("it says its id").1.trim().to_owned())
    };
    // (`None`: this is that process.)
    let Some(other) = start("other", "none", "1") else { return };
    let start = |card, exact, switch| start(card, exact, switch).expect("a process of its own");
    assert_eq!(start("other", "some", "1"), other);
    let without = start("radeon", "some", "0");
    assert_eq!(start("radeon", "none", "0"), without);
    let with = start("radeon", "some", "1");
    if crate::host::on_wine() {
        assert_eq!(with, without);
        return;
    }
    assert_ne!(with, without, "a Radeon's pipelines are others");
    assert_ne!(start("radeon", "more", "1"), with, "and follow the bytes it takes");
    assert_eq!(start("radeon", "some", ""), with, "on unless it is turned off");
}

/// The builds that give the card sound rays alone (`title_forms.rs`, `SOUND`) name an Intel card's first start and nobody else's: on
/// NVIDIA's cards and on a Radeon under Windows the start is the same with them, without, and when they change. An Intel card that
/// leaves them out has the start it had. (Under Wine a Radeon takes them.)
#[test]
fn the_builds_with_sound_rays_are_in_an_intel_cards_list_alone() {
    const TEST: &str = "the_builds_with_sound_rays_are_in_an_intel_cards_list_alone";
    let start = |card: &str, sound: &str, switch: &str| -> Option<String> {
        let said = alone_with(TEST, &[(EXACT_CARD, card), (SOUND_BUILDS, sound), ("LEONIDA_RAY_SOUND", switch)], exact_start)?;
        Some(said.lines().find_map(|l| l.split_once("exact start: ")).expect("it says its id").1.trim().to_owned())
    };
    // (`None`: this is that process.)
    let Some(other) = start("other", "none", "") else { return };
    let start = |card, sound, switch| start(card, sound, switch).expect("a process of its own");
    assert_eq!([start("other", "some", ""), start("other", "more", "")], [other.clone(), other], "NVIDIA's");
    if !crate::host::on_wine() {
        let radeon = start("radeon", "none", "");
        assert_eq!([start("radeon", "some", ""), start("radeon", "more", "")], [radeon.clone(), radeon], "a Radeon's");
    }
    let with = start("intel", "some", "");
    assert_ne!(with, start("intel", "none", ""), "an Intel card's pipelines are others");
    assert_ne!(with, start("intel", "more", ""), "and follow the bytes it takes");
    assert_eq!(start("intel", "some", "0"), start("intel", "none", "0"), "but with the switch off");
}

/// The first of them, with another word (`more`) in what the card gets.
const SOUND_BUILDS: &str = "BOOK_TEST_SOUND_BUILDS";

const EXACT_CARD: &str = "BOOK_TEST_EXACT_CARD";
const EXACT_BUILDS: &str = "BOOK_TEST_EXACT_BUILDS";

fn exact_start() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("replace");
    std::fs::create_dir_all(folder.join("exact")).unwrap();
    let file = "0000000000000001.compute.dxil";
    std::fs::write(folder.join(file), no_bitcode(0)).unwrap();
    let mut made = format!("{file}\n");
    for (within, builds) in [("exact", EXACT_BUILDS), ("sound-rays", SOUND_BUILDS)] {
        let builds = std::env::var(builds).unwrap_or_else(|_| "none".to_owned());
        if builds != "none" {
            std::fs::create_dir_all(folder.join(within)).unwrap();
            std::fs::write(folder.join(within).join(file), no_bitcode(if builds == "more" { 2 } else { 1 })).unwrap();
            made += &format!("{within}/{file}\n");
        }
    }
    std::fs::write(folder.join("made-files"), made).unwrap();
    // SAFETY: on Windows the standard library sets the variable under its own lock.
    unsafe { std::env::set_var("LEONIDA_SHADER_REPLACE", &folder) };
    leonida_shader::emit::set_host_amd(std::env::var(EXACT_CARD).as_deref() == Ok("radeon"));
    leonida_shader::emit::set_host_intel(std::env::var(EXACT_CARD).as_deref() == Ok("intel"));
    crate::shader_replace::open().expect("the folder reads");
    println!("exact start: {}", blake3::Hash::from(crate::shader_replace::identity()));
}

const TITLE_FORM: &str = "BOOK_TEST_TITLE_FORM";

fn title_form() {
    let compute = shader("compute", &compute_container(&[0xBF81_0000], 4, 4 << 1, [1, 1, 1])); // s_endpgm
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("replace");
    let (ours, title) = (no_bitcode(0), no_bitcode(1));
    std::fs::create_dir_all(folder.join("title-ambient")).unwrap();
    let file = format!("{}.compute.dxil", compute.hash);
    std::fs::write(folder.join(&file), &ours).unwrap();
    std::fs::write(folder.join("title-ambient").join(&file), &title).unwrap();
    if std::env::var(TITLE_FORM).as_deref() == Ok("yes") {
        std::fs::write(folder.join("title-ambient").join("0000000000000001.compute.dxil"), &title).unwrap();
    }
    // SAFETY: on Windows the standard library sets the variable under its own lock.
    unsafe { std::env::set_var("LEONIDA_SHADER_REPLACE", &folder) };
    use_translations(temp.path().join("shaders"));
    crate::shader_replace::open().expect("the folder reads");
    let taken = crate::host::host().map(|_| {
        let translated = compute.translated().expect("translates");
        assert!(translated.replaced, "the replacement is in use");
        let code = compute.code(Form::Plain).expect("its code");
        [("ours", &ours), ("title", &title)].iter().find(|(_, b)| b.len() == code.len()).expect("one of the two").0
    });
    println!("title form: {} {}", blake3::Hash::from(crate::shader_replace::identity()), taken.unwrap_or("unseen"));
}

/// A replacement whose container reads, and whose program the driver cannot take (a DXIL part with no bitcode): the
/// pipeline is made as translated, its root signature without the constant view only the replacement declares, and its
/// blob kept under the translation's name. The precompile tells it apart, and finds the blob the next time.
#[test]
#[ignore = "needs a D3D12 device"]
fn a_replacement_the_driver_refuses_gives_the_pipeline_its_translation() {
    alone("a_replacement_the_driver_refuses_gives_the_pipeline_its_translation", refused_replacement);
}

/// The device taken away, by Direct3D's own call for it: a pipeline that is not made then is not told as one this PC has
/// none of.
#[test]
#[ignore = "GPU: needs a D3D12 device, and removes its own; run only when no game is running"]
fn what_a_lost_device_did_not_make_is_not_answered_for() {
    alone("what_a_lost_device_did_not_make_is_not_answered_for", lost_device);
}

fn lost_device() {
    use windows::Win32::Graphics::Direct3D12::ID3D12Device5;
    use windows::core::Interface;
    let temp = tempfile::tempdir().unwrap();
    let book = temp.path().join("pipelines");
    std::fs::create_dir_all(&book).unwrap();
    // SAFETY: on Windows the standard library sets the variable under its own lock.
    unsafe { std::env::set_var("LEONIDA_SHADER_REPLACE", "0") };
    use_library(book.clone());
    use_translations(temp.path().join("shaders"));
    let host = crate::host::host().expect("a D3D12 device");
    eprintln!("GPU: {:?}", host.adapter_name().map(|(name, _)| name));
    let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
    for n in 1..=3 {
        // (Three programs, by their thread groups' sizes.)
        let program = shader("compute", &compute_container(&[0xBF81_0000], 4, 4 << 1, [n, 1, 1])); // s_endpgm
        encode([n as u8; 16], std::slice::from_ref(&program), None, &mut known, &mut new, false);
    }
    std::fs::write(book.join(SHADERS), &new[0]).unwrap();
    std::fs::write(book.join(PIPELINES), &new[1]).unwrap();
    let mut told = Vec::new();
    let none = make(&book, &[0], |n, c| told.push((n, c.map(|(_, made)| made))), no_answer);
    assert_eq!((none, &*told), (None, &[(0, None), (0, Some(1))][..]), "made while the device is there");
    // SAFETY: this process's own device, which nothing else uses.
    unsafe { host.device.cast::<ID3D12Device5>().expect("a device that can be removed").RemoveDevice() };
    told.clear();
    let none = make(&book, &[1, 2], |n, c| told.push((n, c.map(|(_, made)| made))), no_answer);
    assert_eq!(told, [(1, None)], "begun, and nothing said of it nor of the one behind it");
    assert_eq!(none, Some(NoAnswer::CardLost));
    told.clear();
    let none = store(&book, &[1, 2], 1, |n, c| told.push((n, c.map(|(_, there)| there))));
    assert_eq!((none, &*told), (Some(NoAnswer::CardLost), &[(1, None)][..]));
}

/// A program's translations, let go and read back through the shader cache of a folder in each form; and what stays: a
/// replacement's code, and that of a stage we made, which the cache does not have.
#[test]
#[ignore = "needs a D3D12 device"]
fn a_program_s_code_comes_back_from_the_cache_in_each_form() {
    alone("a_program_s_code_comes_back_from_the_cache_in_each_form", code_let_go);
}

fn code_let_go() {
    let bad = no_bitcode(0);
    let compute = shader("compute", &compute_container(&[0xBF81_0000], 4, 4 << 1, [1, 1, 1])); // s_endpgm
    let pixel = shader("pixel", &super::super::half_pairs_containers::packing_pixel_container());
    let temp = tempfile::tempdir().unwrap();
    let (folder, cache) = (temp.path().join("replace"), temp.path().join("shaders"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{}.compute.dxil", compute.hash)), &bad).unwrap();
    // SAFETY: on Windows the standard library sets the variable under its own lock.
    unsafe { std::env::set_var("LEONIDA_SHADER_REPLACE", &folder) };
    use_translations(cache.clone());
    crate::shader_replace::open().expect("the folder reads");
    let host = crate::host::host().expect("a D3D12 device");
    eprintln!("GPU: {:?}", host.adapter_name().map(|(name, _)| name));

    let forms = [Form::Plain, Form::QuadMasked, Form::Unpacked, Form::QuadMaskedUnpacked];
    let before = forms.map(|form| pixel.code(form).expect("translates"));
    assert!(before[0] != before[1] && before.iter().all(|code| code.len() > 100));
    assert_eq!(pixel.let_code_go(), (4, before.iter().map(|code| code.len() as u64).sum()));
    assert_eq!(pixel.let_code_go(), (0, 0));
    for (form, before) in forms.into_iter().zip(&before) {
        assert_eq!(pixel.code(form).as_ref(), Some(before), "{form:?}");
    }
    // The cache's files gone behind our back: translated again, to the same.
    for dir in std::fs::read_dir(&cache).unwrap().map(|e| e.unwrap().path()).filter(|d| d.is_dir()) {
        for file in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|d| d.is_dir()) {
            std::fs::remove_dir_all(file).unwrap();
        }
    }
    assert_eq!(pixel.code(Form::Plain).as_ref(), Some(&before[0]));

    assert!(compute.translated().expect("translates").replaced, "the replacement is in use");
    // (As long as the file, which was signed as it was read.)
    assert_eq!((compute.let_code_go(), compute.code(Form::Plain).map(|code| code.len())), ((0, 0), Some(bad.len())));
    let made = super::super::quad_mask_stage(&pixel).map(|stage| stage.let_code_go());
    assert!(made.is_none_or(|gone| gone == (0, 0)));
}

/// A compute container that reads, with a DXIL part that has no bitcode but its first word and `more` of zeros.
fn no_bitcode(more: u32) -> Vec<u8> {
    let words = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    let head = [0x5_0066, 7 + more, u32::from_le_bytes(*b"DXIL"), 0x106, 16, 4 + 4 * more, u32::from_le_bytes(*b"BC\xC0\xDE")];
    let mut dxil = words(&head);
    dxil.resize(dxil.len() + 4 * more as usize, 0);
    let psv = words(&[0, 0]);
    let (first, second) = (40, 40 + 8 + dxil.len() as u32);
    let mut bad = b"DXBC".to_vec();
    bad.extend([0; 16]);
    bad.extend(words(&[1, second + 8 + psv.len() as u32, 2, first, second]));
    for (name, part) in [(b"DXIL", &dxil), (b"PSV0", &psv)] {
        bad.extend(name);
        bad.extend((part.len() as u32).to_le_bytes());
        bad.extend(part);
    }
    bad
}

/// A pipeline `warm-bad.txt` lists for its replacement (`super::super::fallback`) is named, made and kept as
/// translated here, and made so by the game once the precompile made it; another pipeline of the same program, not
/// listed, keeps its replacement, and nothing of it enters the first start's id. Switched off, or before that, the game
/// leaves it out.
#[test]
#[ignore = "needs a D3D12 device"]
fn a_replacement_given_up_is_left_for_its_pipeline_alone() {
    const TEST: &str = "a_replacement_given_up_is_left_for_its_pipeline_alone";
    let start = |lines: &str, on: &str| -> Option<Vec<String>> {
        let set = [(GIVEN_UP, lines), ("LEONIDA_SHADER_REPLACE_FALLBACK", on)];
        let said = alone_with(TEST, &set, given_up_replacement)?;
        let line = said.lines().find_map(|l| l.split_once("given up: ")).expect("it says what it found").1;
        Some(line.split_whitespace().map(str::to_owned).collect())
    };
    // (`None`: this is that process.) The first start's id, the names of the two, and the listed one in the game.
    let Some(none) = start("", "1") else { return };
    let start = |lines, on| start(lines, on).expect("a process of its own");
    let [id, replacement, other, game] = &none[..] else { panic!("{none:?}") };
    assert_eq!((replacement, &game[..]), (other, "refused"), "nothing listed: the replacement, which this driver refuses");
    let tried = start("hung for 180 s", "1");
    assert_ne!(tried[1], *replacement, "its translation's name");
    assert_eq!(tried, [id.clone(), tried[1].clone(), other.clone(), "out".to_owned()], "not in the game yet");
    let made = start("hung for 180 s (made as translated)", "1");
    assert_eq!(made, [id.clone(), tried[1].clone(), other.clone(), "translated".to_owned()]);
    let off = start("hung for 180 s (twice)", "0");
    assert_eq!(off, [id.clone(), replacement.clone(), other.clone(), "out".to_owned()], "as before the switch");
}

const GIVEN_UP: &str = "BOOK_TEST_GIVEN_UP";

fn given_up_replacement() {
    let compute = shader("compute", &compute_container(&[0xBF81_0000], 4, 4 << 1, [1, 1, 1])); // s_endpgm
    let temp = tempfile::tempdir().unwrap();
    let (folder, book) = (temp.path().join("replace"), temp.path().join("pipelines"));
    std::fs::create_dir_all(folder.join("heap-2097152")).unwrap();
    std::fs::create_dir_all(&book).unwrap();
    for at in [folder.clone(), folder.join("heap-2097152")] {
        std::fs::write(at.join(format!("{}.compute.dxil", compute.hash)), no_bitcode(0)).unwrap();
    }
    // SAFETY: on Windows the standard library sets the variable under its own lock.
    unsafe { std::env::set_var("LEONIDA_SHADER_REPLACE", &folder) };
    use_library(book.clone());
    use_translations(temp.path().join("shaders"));
    let host = crate::host::host().expect("a D3D12 device");
    eprintln!("GPU: {:?}", host.adapter_name().map(|(name, _)| name));

    // The title's own pipeline of the program, listed, and another record of it.
    let pending = Pending::new(vec![compute.clone()], None);
    let key: Vec<u8> = (0..16).map(|i| u8::from_str_radix(&pending.key()[2 * i..2 * i + 2], 16).unwrap()).collect();
    let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
    encode(key.try_into().unwrap(), std::slice::from_ref(&compute), None, &mut known, &mut new, false);
    encode([2; 16], std::slice::from_ref(&compute), None, &mut known, &mut new, false);
    std::fs::write(book.join(SHADERS), &new[0]).unwrap();
    std::fs::write(book.join(PIPELINES), &new[1]).unwrap();
    let why = std::env::var(GIVEN_UP).unwrap();
    if !why.is_empty() {
        std::fs::write(book.join(BAD_FILE), format!("{} fp={} {why}\n", pending.key(), fingerprint())).unwrap();
    }
    let listed = replaced_of(&book, &HashSet::from([pending.key()]));
    assert_eq!(listed[pending.key()], format!("compute {}", compute.hash), "the precompile knows it is replaced");

    let named = names(&book, &[0, 1], 1);
    let [Some(first), Some(other)] = &named[..] else { panic!("{named:?}") };
    pending.make();
    let game = match pending.made_now() {
        _ if super::super::make::listed_out(&pending) => "out",
        Some(made) if made.stages[0].translated().replaced => "replaced",
        // (Refused by the driver in this run, and made again as translated.)
        Some(_) if super::super::refused::take_own() => "refused",
        Some(_) => "translated",
        None => "none",
    };
    let id = blake3::Hash::from(crate::shader_replace::identity()).to_hex();
    println!("given up: {} {} {} {game}", &id[..16], first.replace(' ', "_"), other.replace(' ', "_"));
}

fn refused_replacement() {
    let bad = no_bitcode(0);
    let compute = shader("compute", &compute_container(&[0xBF81_0000], 4, 4 << 1, [1, 1, 1])); // s_endpgm
    let temp = tempfile::tempdir().unwrap();
    let (folder, book) = (temp.path().join("replace"), temp.path().join("pipelines"));
    std::fs::create_dir_all(folder.join("heap-2097152")).unwrap();
    std::fs::create_dir_all(&book).unwrap();
    let file = format!("{}.compute", compute.hash);
    for at in [folder.clone(), folder.join("heap-2097152")] {
        std::fs::write(at.join(format!("{file}.dxil")), &bad).unwrap();
    }
    std::fs::write(folder.join(format!("{file}.cbvs")), "128 0 3\n").unwrap();
    // SAFETY: on Windows the standard library sets the variable under its own lock.
    unsafe { std::env::set_var("LEONIDA_SHADER_REPLACE", &folder) };
    use_library(book.clone());
    use_translations(temp.path().join("shaders"));
    let host = crate::host::host().expect("a D3D12 device");
    eprintln!("GPU: {:?}", host.adapter_name().map(|(name, _)| name));

    let translated = compute.translated().expect("translates");
    assert!(translated.replaced && compute.code(Form::Plain).expect("its code").len() == bad.len(), "the replacement is in use");
    let programs = [compute.clone()];
    let replacements = HostPipeline::name_of(&programs, None, false).expect("named");
    let translations = HostPipeline::name_of(&[compute.own().expect("translates")], None, false).expect("named");
    assert_ne!(replacements, translations);

    let (mut known, mut new) = (HashSet::new(), [Vec::new(), Vec::new()]);
    encode([1; 16], std::slice::from_ref(&compute), None, &mut known, &mut new, false);
    std::fs::write(book.join(SHADERS), &new[0]).unwrap();
    std::fs::write(book.join(PIPELINES), &new[1]).unwrap();
    let mut came = Vec::new();
    make(&book, &[0], |n, c| came.extend(c.map(|(_, made)| (n, made))), no_answer);
    assert_eq!(came, [(0, 2)], "made as translated, and told so");
    flush_blobs();
    let mut kept = Vec::new();
    store(&book, &[0], 1, |n, c| kept.extend(c.map(|(_, there)| (n, there))));
    assert_eq!(kept, [(0, 1)], "the translation's blob is there: passed over");

    let made = HostPipeline::new(&programs, None, false).expect("made as translated");
    let stage = &made.stages[0];
    assert!(!stage.translated().replaced && stage.promoted.is_none(), "nothing of the replacement's is bound");
    assert_eq!(stage.shader.hash, compute.hash, "still known by the title's program");
    assert_eq!(HostPipeline::name_of(&programs, None, false), Some(translations), "not asked for again");
}
