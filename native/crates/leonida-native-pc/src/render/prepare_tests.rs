use super::*;
use crate::render::compiled::Compiled;
use crate::render::compiled::tests::folder as test_folder;
use crate::render::bindings::tests::{COMPUTE, Data, PIXEL};
use crate::render::pack::{name, tests::{pack as pack_of, real}};
use crate::render::pipelines::tests::compiled as program;
use crate::render::testgpu::Gpu;

/// (Without a list of what the driver takes too long over: most have nothing to do with it.)
fn by_another(other: Command, look: &mut dyn FnMut(Far) -> bool) -> Result<(bool, Vec<String>, u32), String> {
    super::by_another(other, None, look)
}

/// `1`: the test in which others have every processor is run as well.
const EVERY_PROCESSOR: &str = "LEONIDA_NATIVE_TEST_EVERY_PROCESSOR";
/// The other process of [`another_process_compiles_what_is_missing`]: its folder.
const OTHER: &str = "LEONIDA_NATIVE_TEST_COMPILES";

/// The launcher's "Compile" asks for all of it and for no game.
#[test]
fn only_the_launchers_word_ends_a_start_behind_its_preparation() {
    assert!(nothing_else("only") && nothing_else(" only "));
    assert!(["", "0", "1", "later: it looked", "only this"].iter().all(|asked| !nothing_else(asked)));
    assert_eq!(not_now("only"), None, "it looks for what is missing first");
}

#[test]
fn a_pipeline_has_one_place_in_hand_whatever_form_of_it_is_tried() {
    // SAFETY: noughts are an empty one.
    let hand: Box<InHand> = unsafe { Box::new(std::mem::zeroed()) };
    let said = |alone, name: Name| [(alone, format!("{name:032x} p"))];
    let first = begins_form(&hand, None, None, 1, &"p");
    let next = begins_form(&hand, None, first, 2, &"p");
    assert_eq!(hand.held(), said(false, 2));
    hand.ends(next.unwrap());
    let suspect = hand.begins(3, &"p");
    let first = begins_form(&hand, suspect, None, 3, &"p");
    assert_eq!(hand.held(), said(true, 3));
    begins_form(&hand, suspect, first, 4, &"p");
    assert_eq!(hand.held(), said(true, 4));
}

#[test]
fn a_preparation_goes_by_the_samplers_in_programs() {
    let bias = super::super::list_bias::wanted();
    let [usual, finer] = [false, true].map(|finer| goes_by_with(b"a card", finer, bias, b""));
    assert!(finer.len() > usual.len() && finer.starts_with(&usual), "without them the last version's stays whole");
    assert!(finer.ends_with(&super::super::sampler_places::mark()), "with others, or one program more, it is looked at again");
    assert_eq!(goes_by(b"a card"), if super::super::samplers::programs_finer() { finer } else { usual }, "by the choice of this start");
    assert_ne!(goes_by_with(b"a card", false, true, b""), goes_by_with(b"a card", false, false, b""), "shadows kept without their depth bias have other names");
}

#[test]
fn nothing_is_missing_only_for_what_was_looked_at() {
    let folder = test_folder("ready");
    std::fs::create_dir_all(&folder).unwrap();
    let file = |name: &str, bytes: usize| {
        let path = folder.join(name);
        std::fs::write(&path, vec![1; bytes]).unwrap();
        path
    };
    let (pack, list, kept) = (file("render.pack", 100), file("render.pipelines", 50), file(compiled::LIST, 64 + 48));
    let from = |program: &str, head: &[u8]| Ready::new(&folder, Path::new(program), head, &[pack.clone(), list.clone(), folder.join("not there")]);
    let ready = |head: &[u8]| from(r"D:\Games\VI\game.exe", head);
    assert!(!ready(b"a card").is(), "nobody looked yet");
    ready(b"a card").say(None).unwrap();
    assert!(ready(b"a card").is() && !ready(b"another driver").is());
    // Windows keeps its half for one path, however that is written.
    assert!(from(r"d:\games\vi\GAME.exe", b"a card").is() && !from(r"D:\Games\Other\game.exe", b"a card").is());
    // More is kept than then: that is as good. Less: somebody deleted it.
    file(compiled::LIST, 64 + 2 * 48);
    assert!(ready(b"a card").is());
    file(compiled::LIST, 64);
    assert!(!ready(b"a card").is());
    std::fs::remove_file(&kept).unwrap();
    assert!(!ready(b"a card").is());
    file(compiled::LIST, 64 + 48);
    assert!(ready(b"a card").is());
    // Another list, or the same one as another file.
    file("render.pipelines", 51);
    assert!(!ready(b"a card").is());
    ready(b"a card").say(None).unwrap();
    let other = std::time::SystemTime::now() + Duration::from_secs(100);
    std::fs::File::options().write(true).open(&list).unwrap().set_modified(other).unwrap();
    assert!(!ready(b"a card").is());
    ready(b"a card").say(None).unwrap();
    assert!(ready(b"a card").is());
    ready(b"a card").no_longer();
    assert!(!ready(b"a card").is());
    // Version 2.2.4 said it too where the card had been lost on the way.
    ready(b"a card").say(None).unwrap();
    let said = std::fs::read(ready(b"a card").file).unwrap();
    // (And 2.2.5 where a pipeline had been left out for a loss of the card that it had nothing to do with. And 7, which no version had, kept the list of what the
    // driver crashes on in the old file, that nobody but the game believes any more.)
    for before in [b"HPCDONE5", b"HPCDONE6", b"HPCDONE7"] {
        std::fs::write(ready(b"a card").file, [before, &said[8..]].concat()).unwrap();
        assert!(!ready(b"a card").is(), "{before:?}");
    }
    // Where Windows keeps its half there is nothing any more.
    ready(b"a card").say(Some(&Place { name: "0".into(), made: 5, bytes: 7, ..Default::default() })).unwrap();
    assert!(!ready(b"a card").is());
    assert_eq!(ready(b"a card").said().map(|was| (was.name, was.made, was.bytes)), Some(("0".into(), 5, 7)), "what was lost is looked for by that");
    // Cut short, or something else.
    let name = ready(b"a card").file.file_name().unwrap().to_string_lossy().into_owned();
    for bytes in [0, 8, 24, 47, 49] {
        file(&name, bytes);
        assert!(!ready(b"a card").is(), "{bytes} bytes");
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_preparation_goes_by_the_files_beside_the_pack() {
    let folder = test_folder("beside-forms");
    std::fs::create_dir_all(&folder).unwrap();
    let files = [super::super::packed::FILE, super::super::woven::FILE].map(|name| folder.join(name));
    files.iter().for_each(|file| std::fs::write(file, b"1").unwrap());
    let places = Places { programs: folder.join("render.pack"), pipelines: folder.clone() };
    crate::render::beside::TEST_WANTED.set(Some(true));
    let of = depends(&places);
    crate::render::beside::TEST_WANTED.set(None);
    assert!(files.iter().all(|file| of.contains(file)), "one that comes later is looked at");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn both_see_the_same_sheet() {
    let one = Shared::new().unwrap();
    // (The other process has a handle of its own for the same memory.)
    let mut same = HANDLE::default();
    // SAFETY: plain calls about this process.
    unsafe {
        use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
        use windows::Win32::System::Threading::GetCurrentProcess;
        let own = GetCurrentProcess();
        DuplicateHandle(own, one.memory.0, own, &mut same, 0, false, DUPLICATE_SAME_ACCESS).unwrap();
    }
    let other = Shared::of(Owned(same)).unwrap();
    assert_eq!((other.far(), other.names()), (Far::default(), Vec::new()));
    let far = Far { looked: 20, missing: 9, made: 3, work: 700, done: 500 };
    other.is(far);
    let names = [r"NVIDIA\DXCache\0002a91ab3aa6b95.nvph", r"D3DSCache\c20a976f3ebf293a\A.dxcache-shm"].map(str::to_owned);
    other.write(&names);
    assert_eq!((one.far(), one.names()), (far, names.to_vec()));
    // More than there is room for: whole names, as many as fit.
    let many: Vec<String> = (0..1000).map(|i| format!("a file with number {i:04}")).collect();
    other.write(&many);
    let read = one.names();
    assert_eq!(read, many[..read.len()]);
    assert_eq!(read.len(), (16 << 10) / (many[0].len() + 1));
}

/// Each process that ends because the driver waits for good costs five minutes. Three of either kind are followed by another, whatever they find.
#[test]
fn a_driver_that_never_comes_back_does_not_take_all_day() {
    let mut runs = Runs::default();
    // Beside others, and then alone.
    assert_eq!([false, true, false, true, false, true, false].map(|alone| runs.stood(alone)), [true, true, true, true, true, true, false]);
    // Several at once, and then each alone.
    let mut runs = Runs::default();
    assert_eq!([false, true, true, true, true].map(|alone| runs.stood(alone)), [true, true, true, true, false]);
}

/// Where nothing more is made for two minutes, the player is told so, and for how long; not while it is only looked at what is missing, nor behind the last.
#[test]
fn one_that_takes_very_long_is_noticed() {
    let mut stands = Stands::default();
    let mut at = |s: u32, missing, made| stands.at(Far { looked: 9, missing, made, work: 9, done: made }, f64::from(s)).map(|s| s.as_secs());
    assert_eq!([at(0, 0, 0), at(500, 0, 0), at(600, 7, 0), at(719, 7, 0)], [None; 4]);
    assert_eq!([at(720, 7, 0), at(4_000, 7, 0)], [Some(120), Some(3_400)]);
    assert_eq!([at(4_001, 7, 6), at(4_120, 7, 6), at(4_121, 7, 6), at(4_122, 7, 7), at(9_000, 7, 7)], [None, None, Some(120), None, None]);
}

/// A driver that finishes one more every forty minutes is not waited for all day: when it stood still for two hours in all, the step ends as if the player had
/// said so. A slow PC on which one after the other is done never comes to that.
#[test]
fn a_step_that_stands_still_for_two_hours_in_all_is_over() {
    let far = |made| Far { looked: 900, missing: 900, made, work: 900, done: made };
    let ends = |each: u32| {
        let mut stands = Stands::default();
        (0..12 * 3_600).find(|&s| {
            stands.at(far(s / each), f64::from(s));
            stands.is_enough()
        })
    };
    assert_eq!([ends(2_400), ends(7_300)], [Some(7_200); 2]);
    assert_eq!(ends(100), None, "never still for long");
}

/// Nobody knows how fast this PC is: nothing is said in the first half minute ("over an hour" was, of twelve minutes), then the time goes by all of it
/// or by the last half minute, whichever is faster, and moves to another a little at a time.
#[test]
fn how_long_it_takes_is_measured_where_nobody_knows() {
    let far = |done, work| Far { looked: 7, missing: 5, made: 1, work, done };
    let mut speed = Speed::default();
    let mut at = |s: u32, done| speed.left(f64::from(s), far(done, 100_000)).map(|l| l.as_secs());
    // The first ones are long: next to nothing is done for ten seconds.
    assert!((0..30).all(|s| at(s, 100 * s.saturating_sub(10)).is_none()), "too early to say");
    assert_eq!(at(30, 2000), Some(1470));
    let mut before = 1470;
    for s in 31..=200 {
        let now = at(s, 2000 + 200 * (s - 30)).unwrap();
        assert!(now.abs_diff(before) < 80, "{s} s: {before}, then {now}");
        before = now;
    }
    // Twice as fast from there on: 64,000 are left at 200 a second.
    assert!((300..345).contains(&before), "{before}");
    assert_eq!(at(201, 100_000), Some(0));
    // Nothing done for long: nobody knows.
    let mut speed = Speed::default();
    assert!((0..100).all(|s| speed.left(f64::from(s), far(5, 10)).is_none()));
}

/// As it went before on this PC, from the first second, and then as it goes now.
#[test]
fn how_long_it_takes_is_known_from_the_start_before() {
    let far = |done, work| Far { looked: 110_000, missing: 60_000, made: 1, work, done };
    let (mut speed, begun) = (Speed::new(Some(0.07)), 50.0);
    let mut at = |s: u32, done, work| speed.left(begun + f64::from(s), far(done, work)).map(|l| l.as_secs());
    assert_eq!(at(0, 0, 0), None, "what is missing is still looked for");
    assert_eq!(at(3, 0, 10_000), None);
    assert!(at(4, 10, 10_000).is_some_and(|left| (690..715).contains(&left)));
    for s in 2..=300 {
        at(3 + s, 10 * s, 10_000);
    }
    // 7,000 are left at ten a second, where it was fourteen.
    assert!(at(304, 3_010, 10_000).is_some_and(|left| (600..700).contains(&left)));
    assert_eq!(at(320, 10_000, 10_000), Some(0));
    // Whatever the file held, the game starts.
    for known in [1e300, 1e16, f64::INFINITY, f64::NAN, -1.0, 0.0] {
        let mut speed = Speed::new(Some(known));
        assert!((0..100).all(|s| speed.left(f64::from(s), far(s, 10_691_183)).is_none_or(|left| left.as_secs() < 360_000)), "{known}");
    }
}

/// Three small pipelines, 2 s with looking for them, had the next whole list take 49 hours: only most of a list tells its time.
#[test]
fn a_few_pipelines_say_nothing_of_the_list() {
    let whole = Far { looked: 110_153, missing: 110_153, made: 110_153, work: 10_691_183, done: 10_691_183 };
    let few = Far { missing: 3, made: 3, work: 12, done: 12, ..whole };
    assert_eq!(took(few, 2.0), []);
    assert_eq!(took(Far { missing: 50_000, ..whole }, 300.0), []);
    assert_eq!(took(Far { looked: 40, missing: 40, ..whole }, 5.0), [], "nor does a list of a few");
    let told = [(step::NATIVE_PIPELINES, 702.0, 10_691_183.0), (step::NATIVE_LIST, 702.0, step::NATIVE_LIST_PARTS)];
    assert_eq!(took(whole, 702.0), told);
}

/// At a PC's first start the time the programs tell is there at once, and what is said stays right. (An RTX 5070 Ti's 583 s, as its log had them.)
#[test]
fn a_first_list_is_foreseen() {
    use leonida_time_left::Measured;
    const WORK: u32 = 10_914_941;
    const RUN: &[(f64, f64)] = &[(1.0, 0.0), (31.0, 0.04), (60.0, 0.09), (120.0, 0.2), (300.0, 0.49)];
    let times = |slower: f64| {
        let file = test_folder("foreseen").join(Times::FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        Times::put(&file, step::NATIVE_FORESEEN, Measured::of("nvidia-32").unit / 26.0 * slower * 1e6, 1e6).unwrap();
        Times::read(&file)
    };
    // Told right, and told half and twice of what it takes.
    for (told, allowed) in [(1.0, 0.2), (0.5, 0.5), (2.0, 0.5)] {
        let mut speed = Speed::of(&times(told));
        let mut at = RUN[0];
        for &next in RUN {
            for second in at.0 as u32..=next.0 as u32 {
                let part = at.1 + (next.1 - at.1) * (f64::from(second) - at.0) / (next.0 - at.0).max(1.0);
                let left = speed.left(f64::from(second), Far { looked: 110_150, missing: 110_150, made: 1, work: WORK, done: (part * f64::from(WORK)) as u32 });
                let Some(left) = left.filter(|_| [31, 60, 120, 300].contains(&second)) else { continue };
                let off = left.as_secs_f64() / (583.0 - f64::from(second)) - 1.0;
                assert!(off.abs() < allowed, "told {told}, {second} s: {off:+.2}");
            }
            at = next;
        }
    }
}

/// The same of a Mac's: an M4 Max's 330 s on 12 threads with nothing in D3DMetal's store, as its log had them every ten seconds. And its bar goes by the time, not by how
/// many there are, of which most take next to none.
#[test]
fn a_macs_first_list_is_foreseen_and_its_bar_goes_by_the_time() {
    use leonida_time_left::Measured;
    const DONE: [u32; 34] = [
        0, 224_949, 523_348, 860_285, 1_176_821, 1_505_599, 1_854_722, 2_245_947, 2_489_603, 2_801_791, 2_993_853, 3_296_894, 3_627_753, 3_937_263, 4_275_407, 4_577_717, 4_896_282, 5_233_573,
        5_584_409, 5_984_061, 6_448_435, 6_935_015, 7_510_711, 7_833_506, 7_931_075, 8_176_263, 8_631_902, 9_093_222, 9_520_593, 9_997_871, 10_792_820, 11_443_763, 11_452_997, 11_457_980,
    ];
    // That Mac, and one that takes twice as long, and was seen to do so by its programs.
    for slower in [1.0, 2.0] {
        let mut speed = Speed::new(Some(Measured::of("amd-32-later-mac").unit / 12.0 * slower));
        let (whole, mut shares) = (330.0 * slower, vec![0]);
        for second in 0..=whole as u32 {
            let (now, at) = (f64::from(second), f64::from(second) / slower / 10.0);
            let [from, to] = [at as usize, (at as usize + 1).min(DONE.len() - 1)].map(|n| f64::from(DONE[n]));
            let done = (from + (to - from) * at.fract()) as u32;
            let Some(left) = speed.left(now, Far { looked: 116_693, missing: 116_627, made: 1, work: DONE[33], done }) else {
                assert_eq!(second, 0, "known from the first second on");
                continue;
            };
            shares.push(speed.share(now, left));
            let truly = whole - now;
            let off = left.as_secs_f64() - truly;
            // (Behind that most of the small ones go by in one go, 70 in a hundred of the work being done, and for a minute it says too little. The last twenty seconds have no work that counts.)
            assert!(at > 25.0 || off.abs() < 0.3 * truly, "{slower} times as slow, {second} s: {off:+.0} s of {truly:.0}");
            assert!(off < 30.0 * slower, "{slower} times as slow, {second} s: {off:+.0} s of {truly:.0}");
        }
        assert!(shares.windows(2).all(|two| two[0] <= two[1]) && *shares.last().unwrap() == 1000, "{shares:?}");
        let half = shares[(whole / 2.0) as usize + 1];
        assert!((400..600).contains(&half), "{half}");
    }
}

#[test]
fn work_is_shared_and_can_be_broken_off() {
    let done = Mutex::new(Vec::new());
    let mut looked = 0;
    let whole = each(100, 4, &mut |n| {
        looked = n;
        true
    }, &|i| lock(&done).push(i));
    let mut all = lock(&done).clone();
    all.sort_unstable();
    assert_eq!((whole, all, looked), (true, (0..100).collect(), 100));
    // What is begun is brought to its end, and no more is begun.
    let count = AtomicUsize::new(0);
    let whole = each(1_000_000, 4, &mut |_| false, &|_| {
        std::thread::sleep(Duration::from_millis(1));
        count.fetch_add(1, Relaxed);
    });
    assert!(!whole && count.load(Relaxed) < 1000, "{}", count.load(Relaxed));
    assert!(each(0, 4, &mut |_| true, &|_| unreachable!()));
}

#[test]
fn what_is_wanted_most_goes_first_and_the_same_programs_not_at_once() {
    // A pipeline of a mesh and a pixel program, which cost as much as their sum.
    let of = |mesh: u64, pixel: u64| Pipeline { compute: None, mesh: Some(mesh), vertex: None, pixel: Some(pixel), graphics: None };
    let wanted = [
        (0, (of(1, 5), false)),
        (0, (of(1, 5), false)),
        (0, (of(90, 5), false)),
        // (Another form of the pixel program: the driver does not know that one.)
        (0, (of(1, 5), true)),
        (2, (of(1, 5), false)),
        (2, (of(1, 60), false)),
        (2, (of(300, 60), false)),
        (2, (of(1, 60), false)),
    ];
    let work = |p: &Pipeline| (p.mesh.unwrap() + p.pixel.unwrap()) as u32;
    let whole = |all: &[usize]| all.iter().map(|&i| (i, Missing::Whole)).collect::<Vec<_>>();
    let all = whole(&(0..wanted.len()).collect::<Vec<_>>());
    assert_eq!(in_turn(&wanted, &all, &work), [(2, 95), (0, 6), (3, 6), (1, AGAIN), (6, 360), (5, 61), (4, AGAIN), (7, AGAIN)]);
    // What was compiled in an earlier start is nothing the driver still knows.
    assert_eq!(in_turn(&wanted, &whole(&[1, 4, 7]), &work), [(1, 6), (7, 61), (4, AGAIN)]);
    assert!(in_turn(&wanted, &[], &work).is_empty());
    // Where the first half is kept, there is less to do.
    let some = [(5, Missing::Rest), (6, Missing::Rest), (7, Missing::Whole)];
    assert_eq!(in_turn(&wanted, &some, &work), [(6, 60), (5, 11), (7, AGAIN)]);
}

/// A first start: nobody has a list. What a program alone makes is compiled, under the name it has when the engine creates it, and nobody is told that
/// nothing is missing.
#[test]
fn without_a_list_the_compute_programs_are_compiled() {
    let Some(gpu) = Gpu::get() else { return };
    let source = |n: u32| format!("[numthreads({n}, 1, 1)] void main() {{}}");
    let (Some(one), Some(two)) = (program("cs_6_0", &source(1)), program("cs_6_0", &source(2))) else { return };
    let compute = || Data::of(COMPUTE).written();
    let pack = Arc::new(pack_of("alone", &[(7, 3, 0, compute(), one), (8, 3, 0, compute(), two), (7, 2, 0, Data::of(PIXEL).written(), b"draws".to_vec())]));
    let of: Vec<_> = alone(&pack).iter().map(|p| (p.compute, p.mesh, p.vertex, p.pixel, p.graphics.is_none())).collect();
    assert_eq!(of, [7, 8].map(|h| (Some(h), None, None, None, true)));
    let folder = test_folder("alone");
    let kept = Compiled::open(&folder, compiled::card(&gpu.device).unwrap()).unwrap();
    let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(kept)).unwrap();
    let run = |lists: &[PathBuf]| {
        let last = std::cell::Cell::new(Far::default());
        let (_, whole) = all(&pipelines, &pack, lists, Vec::new(), 2, None, (&HashMap::new(), &[]), &|far| (last.set(far), true).1).unwrap();
        (last.get().missing, last.get().made, whole)
    };
    let no_list = [folder.join("not there")];
    assert_eq!(run(&no_list), (2, 2, false));
    assert_eq!(run(&no_list), (0, 0, false), "the next start has nothing left to do and still no list");
    // The engine's own words for one of them: that is the same pipeline, and with a list everything can be there.
    let mut words = vec![1, 5];
    words.extend(7u64.to_le_bytes());
    words.push(0);
    let list = folder.join("some.pipelines");
    std::fs::write(&list, [&created::TAG[..], &(words.len() as u32).to_le_bytes(), &words].concat()).unwrap();
    assert_eq!(run(&[list]), (0, 0, true));
    drop(pipelines);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Some pipelines of the engine's own list, as a list of its own.
fn some_of(list: &Path, every: usize, most: usize, to: &Path) -> usize {
    let have = std::fs::read(list).unwrap();
    let mut rest = &have[8..];
    let (mut out, mut n, mut taken) = (have[..8].to_vec(), 0, 0);
    while let Some((len, _)) = rest.split_first_chunk::<4>() {
        let (record, more) = rest.split_at(4 + u32::from_le_bytes(*len) as usize);
        if n % every == 0 && taken < most {
            out.extend(record);
            taken += 1;
        }
        (rest, n) = (more, n + 1);
    }
    std::fs::write(to, out).unwrap();
    taken
}

#[test]
fn closing_the_compiler_job_ends_its_child() {
    const CHILD: &str = "LEONIDA_TEST_COMPILER_JOB_CHILD";
    if std::env::var_os(CHILD).is_some() {
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    let job = compiler_job().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "render::prepare::tests::closing_the_compiler_job_ends_its_child"])
        .env(CHILD, "1")
        .spawn()
        .unwrap();
    if let Err(why) = assign_compiler(&job, &child) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("could not assign the test process: {why}");
    }
    assert!(child.try_wait().unwrap().is_none());
    drop(job);
    // SAFETY: the child's handle stays live for the wait.
    let ended = unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), 5_000) };
    if ended == WAIT_TIMEOUT {
        let _ = child.kill();
    }
    child.wait().unwrap();
    assert_eq!(ended.0, 0);
}

/// Both sides, with the game's own programs and the card: the other process compiles what is missing, says how far it is, ends when nobody wants to wait
/// any more, and the next one goes on there. What Windows has of it is known for as long as it is there.
#[test]
fn another_process_compiles_what_is_missing() {
    let Some(gpu) = Gpu::get() else { return };
    let pack = real();
    let engine = pack.with_extension("pipelines");
    let work_in = |folder: &Path| (folder.join("kept"), folder.join("some.pipelines"));
    let open = |folder: &Path| Compiled::open(folder, compiled::card(&gpu.device).unwrap());
    if let Some(folder) = std::env::var_os(OTHER).map(PathBuf::from) {
        let (kept, list) = work_in(&folder);
        let pack = Arc::new(Pack::open(&pack).unwrap());
        let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(open(&kept).unwrap())).unwrap();
        let pipelines = pipelines.finishing(finished(&gpu.device, Some(&kept)));
        let ended = work(pipelines, &pack, &[list], Vec::new(), 4, ByGame::handed(), true);
        gone(if ended.is_ok() { 0 } else { 5 });
    }
    if !pack.is_file() || !engine.is_file() {
        eprintln!("the game's programs are not here: {}", pack.display());
        return;
    }
    let folder = test_folder("another");
    let (kept, list) = work_in(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let half = some_of(&engine, 1500, 24, &list) as u32;
    let other = || {
        let mut other = Command::new(std::env::current_exe().unwrap());
        other.args(["--exact", "render::prepare::tests::another_process_compiles_what_is_missing", "--test-threads=1"]).env(OTHER, &folder);
        other.stdout(std::process::Stdio::null());
        other
    };
    // Nobody wants to wait at all.
    assert_eq!(by_another(other(), &mut |_| false).unwrap().0, false);
    let first = open(&kept).unwrap().len() as u32;
    assert!(first <= half);
    // The next one has the rest to do, one with a longer list what is new in it; and then there is nothing left.
    let mut last = Far::default();
    let mut whole = || {
        let look = &mut |far| {
            last = far;
            true
        };
        let (came, names, _) = by_another(other(), look).unwrap();
        assert!(came);
        assert_eq!(last.done, last.work);
        assert!(last.work >= last.missing * AGAIN.div_ceil(REST));
        (last, names)
    };
    let made = |far: Far| (far.made, far.missing);
    assert_eq!(made(whole().0), (half - first, half - first));
    assert_eq!(open(&kept).unwrap().len() as u32, half);
    let n = some_of(&engine, 1500, 48, &list) as u32;
    assert_eq!(made(whole().0), (n - half, n - half));
    assert_eq!(open(&kept).unwrap().len() as u32, n);
    let (far, names) = whole();
    // (Also then it says that it is at work.)
    assert_eq!((made(far), far.looked), ((0, 0), n));
    // Somebody emptied Windows' folder, as far as this knows: the other half is made of all of them, and no first one.
    if let Some(place) = Place::among(&names, false) {
        assert!(place.is_there() && place.bytes > 0);
        let list = || std::fs::read_dir(&kept).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|f| f.starts_with("finished-"));
        assert_eq!(list().collect::<Vec<_>>(), [format!("finished-{}.bin", place.name)]);
        std::fs::remove_file(kept.join(list().next().unwrap())).unwrap();
        assert_eq!(made(whole().0), (n, n));
        assert_eq!(open(&kept).unwrap().len() as u32, n);
        assert_eq!(made(whole().0), (0, 0));
    }
    // One that cannot do it says so: here somebody else writes the files.
    let held = open(&kept).unwrap();
    let why = by_another(other(), &mut |_| true).unwrap_err();
    assert!(why.contains("ended with"), "{why}");
    drop(held);
    // And one that is not there.
    assert!(by_another(Command::new(folder.join("nobody.exe")), &mut |_| true).is_err());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn whoever_ran_out_of_memory_goes_on_with_half_of_the_threads() {
    assert_eq!(["one", "0", " 1 ", "14", "x"].map(|asked| threads_of(asked, 22)), [Some(1), None, Some(20), Some(14), None]);
    assert_eq!([threads_of("1", 2), threads_of("1", 1)], [Some(1); 2]);
    assert_eq!([0, 1, 2, 5, 80].map(|times| halved(20, times)), [20, 10, 5, 1, 1]);
    // Twice too many at once; then one that takes it all by itself, among others and alone.
    let mut runs = Runs::default();
    let fewer = [false, false, false, true, true, true, true].map(|alone| {
        runs.ran_out(alone);
        runs.fewer
    });
    assert_eq!(fewer, [1, 2, 3, 2, 1, 0, 0]);
}

/// How long the next process waits, by how the last one ended: for a driver that is started again, and longer each time; for memory, as long as the PC has
/// little and never for good; not at all behind a crash, which was over a pipeline. And not for memory where nothing was made at this start: a PC that never has
/// it would wait at every start, for nothing.
#[test]
fn the_next_process_waits_for_the_card_or_the_memory_to_be_back() {
    let waits = |code: u32, idle: u32, made: u32, short: bool| (0..1_000).find(|&s| !rests(code, idle, made, Duration::from_secs(s), &|| short)).expect("it ends");
    let waited = |code: u32, idle: u32, short: bool| waits(code, idle, 1, short);
    // (In the tests' processes an eighth of it.)
    let lost = [0, 1, 2, 3, 4].map(|idle| (AFTER_A_LOSS * 8 * 2u32.pow(idle)).as_secs().min(30));
    assert_eq!(lost, [4, 8, 16, 30, 30], "as in the other renderer");
    assert_eq!([0, 1, 2, 3, 4].map(|idle| waited(CARD_LOST, idle, false)), lost.map(|s| s.div_ceil(8)));
    for code in [filling::NO_MEMORY, filling::NONE_LEFT] {
        assert_eq!((waited(code, 0, false), waited(code, 0, true)), (0, FOR_MEMORY.as_secs()));
        assert_eq!(waits(code, 0, 0, true), 0, "nothing was made yet");
    }
    assert_eq!(waits(CARD_LOST, 0, 0, false), lost[0].div_ceil(8), "for the card it waits all the same");
    assert_eq!(waited(0xc000_0005, 2, true), 0);
}

/// A process that lost its card, or found no memory, is followed by another; but what it leaves out by that is no way forward.
#[test]
fn a_card_that_stays_lost_has_an_end() {
    use std::os::windows::process::ExitStatusExt as _;
    let ended = |code: u32| ExitStatus::from_raw(code);
    assert!([CARD_LOST, filling::NO_MEMORY, filling::NONE_LEFT, 0xc000_0005].into_iter().all(|code| crashed(ended(code))));
    assert!([3, 0x8000_0003].into_iter().all(|code| crashed(ended(code))), "a compiler that gave up");
    assert!(![0, 1, 2, 4, 101, 0x8000_0004, 0xc000_013a].into_iter().any(|code| crashed(ended(code))));
    let far = |made| Far { looked: 100, missing: 100, made, ..Far::default() };
    // None made, and nothing found out; or one more on the list each time. (For a lost card one goes there only when the card is well behind it.)
    let goes_on = |code: u32, finds: bool| {
        let mut runs = Runs::default();
        (1..100).find(|&n| !runs.again(far(0), if finds { n } else { 0 }, !says_nothing(ended(code)))).unwrap()
    };
    assert_eq!(([CARD_LOST, filling::NONE_LEFT].map(|code| goes_on(code, false)), Runs::LOST), ([5; 2], 5), "as many as in the other renderer");
    assert_eq!([0xc000_0005, filling::NO_MEMORY].map(|code| goes_on(code, false)), [Runs::IDLE; 2]);
    assert_eq!([0xc000_0005, filling::NO_MEMORY, CARD_LOST].map(|code| goes_on(code, true)), [Runs::MOST; 3], "a pipeline each");
    // What the card was lost over does not count against one the driver crashes on, nor the other way round.
    let mut runs = Runs::default();
    let mixed = [CARD_LOST, CARD_LOST, 0xc000_0005, CARD_LOST, CARD_LOST, 0xc000_0005, CARD_LOST];
    assert_eq!(mixed.map(|code| runs.again(far(0), 0, !says_nothing(ended(code)))), [true, true, true, true, true, true, false]);
    // As long as it makes some, it goes on.
    let mut runs = Runs::default();
    assert!((1..Runs::MOST).all(|_| runs.again(far(5), 0, false)));
}

/// For memory a start waits a minute in all, and only once something was made. Those there was no memory for were gone through, and that is not it.
#[test]
fn a_start_waits_for_memory_once_and_not_for_nothing() {
    let mut runs = Runs::default();
    let waits = |runs: &Runs, s: u64| runs.rests(filling::NONE_LEFT, Duration::from_secs(s), &|| true);
    assert!(!waits(&runs, 0), "nothing was made");
    runs.again(Far { made: 4, ..Far::default() }, 0, false);
    runs.none_for(4);
    assert!(!waits(&runs, 0), "there was no memory for the four");
    runs.again(Far { made: 3, ..Far::default() }, 0, false);
    assert!(waits(&runs, 59) && !waits(&runs, 60));
    runs.rested(filling::NONE_LEFT, Duration::from_secs(45));
    assert!(waits(&runs, 14) && !waits(&runs, 15), "a minute in all");
    // (What it waited for the card is another thing.)
    runs.rested(CARD_LOST, Duration::from_secs(45));
    assert!(waits(&runs, 14) && runs.rests(CARD_LOST, Duration::ZERO, &|| false));
}

/// The driver's word for no memory, as a pipeline's reason has it.
#[test]
fn a_driver_without_memory_is_known_by_its_words() {
    use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};
    let why = |code: windows::core::HRESULT| format!("compute 0000000000000003: the card refuses it: {}", windows::core::Error::from(code));
    assert!(filling::says_none_left(&why(E_OUTOFMEMORY)) && !filling::says_none_left(&why(E_INVALIDARG)));
}

/// The driver's word for no memory is believed where the PC had little at some time since the pipeline was begun: what failed for want of it has given its
/// own back by the time it says so.
#[test]
fn a_driver_without_memory_is_believed_where_the_pc_had_little() {
    const GB: u64 = 1 << 30;
    let has = |free, promise| Some(Memory { own: GB, all: 32 * GB, free: free * GB, promise: promise * GB });
    let (before, began) = (Instant::now() - Duration::from_secs(2), Instant::now() - Duration::from_secs(1));
    let after = Instant::now();
    assert!(!filling::was_short_by(began, None, has(20, 20)), "it had plenty all the time");
    assert!(!filling::was_short_by(began, Some(before), has(20, 20)), "that was another one's doing");
    assert!(filling::was_short_by(began, Some(after), has(20, 20)), "it was short meanwhile");
    assert!(filling::was_short_by(began, None, has(1, 20)) && filling::was_short_by(began, None, has(20, 1)), "it is now");
    // As in the other renderer: under 2 GiB, however much the PC has. (3 GB of 32 are little for a process that takes on and on, and enough for one pipeline.)
    assert!(!filling::was_short_by(began, None, has(3, 20)) && has(3, 20).unwrap().is_short(), "3 GB");
    let just = |bytes: u64| [(bytes, 20 * GB), (20 * GB, bytes)].map(|(free, promise)| filling::was_short_by(began, None, Some(Memory { free, promise, ..has(0, 0).unwrap() })));
    assert_eq!((just(2 * GB - 1), just(2 * GB)), ([true; 2], [false; 2]));
    assert!(filling::was_short_by(began, None, None), "nobody knows");
}

/// Held by one process at a time, however it ends: Windows closes it. Whoever comes later waits.
fn held_alone(lock: &Path, longest: Duration) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let since = std::time::Instant::now();
    loop {
        match std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(lock) {
            Ok(held) => return held,
            Err(why) if since.elapsed() < longest && why.raw_os_error() == Some(32) => std::thread::sleep(Duration::from_millis(50)),
            Err(why) => panic!("{}: {why}", lock.display()),
        }
    }
}

/// What a test made on the drive goes when this does, also where the test fails.
struct Swept(PathBuf);

impl Drop for Swept {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() { std::fs::remove_dir_all(&self.0) } else { std::fs::remove_file(&self.0) };
    }
}

#[test]
fn whoever_comes_later_waits_for_the_lock() {
    let lock = test_folder("held-alone").with_extension("lock");
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = held_alone(&lock, Duration::ZERO);
    let free = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let later = scope.spawn(|| {
            let _held = held_alone(&lock, Duration::from_secs(20));
            free.load(std::sync::atomic::Ordering::SeqCst)
        });
        std::thread::sleep(Duration::from_millis(200));
        free.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(held);
        assert!(later.join().unwrap(), "it did not wait");
    });
    let _ = std::fs::remove_file(&lock);
}

/// Where the PC had no memory for the usual form of a program in this step, its other form is made, nothing is listed, and it is no whole start. So the next one
/// looks again, and makes the usual one before play.
#[test]
fn what_stood_back_for_want_of_memory_is_made_at_the_next_start() {
    use crate::render::pipelines::tests::REFUSED_FOR;
    use windows::Win32::Foundation::E_OUTOFMEMORY;
    const HASH: u64 = 0x51;
    let Some(gpu) = Gpu::get() else { return };
    let form = |size: u32| program("cs_6_0", &format!("[numthreads({size}, 1, 1)] void main() {{}}"));
    let (Some(usual), Some(plain)) = (form(3), form(5)) else { return };
    let _alone = filling::tests::ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    filling::tests::never_short();
    if filling::was_short(Instant::now()) {
        return println!("this PC is short of memory itself: not looked at");
    }
    let folder = test_folder("stood-back");
    let _folder = Swept(folder.clone());
    let (kept, pack, list) = (folder.join("kept"), folder.join("some.pack"), folder.join("some.pipelines"));
    std::fs::create_dir_all(&kept).unwrap();
    let bindings = Data::of(COMPUTE).written();
    std::fs::write(&pack, crate::render::pack::tests::written(&[(HASH, 3, 0, bindings.clone(), usual), (HASH, 3, 3, bindings, plain)])).unwrap();
    let words = [&[1, 5][..], &HASH.to_le_bytes(), &[0]].concat();
    std::fs::write(&list, [&created::TAG[..], &(words.len() as u32).to_le_bytes(), &words].concat()).unwrap();
    let pack = Arc::new(Pack::open(&pack).unwrap());
    let open = || {
        let kept_there = Compiled::open(&kept, compiled::card(&gpu.device).unwrap()).unwrap();
        let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(kept_there)).unwrap();
        pipelines.finishing(finished(&gpu.device, Some(&kept))).without(known_broken(&gpu.device, Some(&kept), false))
    };
    let of = Pipeline { compute: Some(HASH), mesh: None, vertex: None, pixel: None, graphics: None };
    let usual_is_missing = || open().missing(&of, false).unwrap().0 != crate::render::pipelines::Missing::Nothing;
    let step = || work(open(), &pack, &[list.clone()], Vec::new(), 2, None, true);
    let name = open().missing(&of, false).unwrap().1;
    *REFUSED_FOR.lock().unwrap() = Some((name, E_OUTOFMEMORY));
    filling::tests::has_nothing_now();
    let came = step();
    *REFUSED_FOR.lock().unwrap() = None;
    assert_eq!(came, Ok(false), "no whole start");
    assert!(open().broken().unwrap().names().is_empty() && usual_is_missing(), "nothing is listed, and the usual form is missing");
    assert_eq!((step(), usual_is_missing()), (Ok(true), false), "the next start makes it");
}

/// A driver whose compiler crashes on one pipeline, takes memory without end over another, and crashes once on a third: all others are made, the two are
/// on the list, and the next start does not come near them. (Programs of our own: the game's are not needed.)
#[test]
fn a_pipeline_the_driver_crashes_on_does_not_stop_the_others() {
    use crate::render::broken::tests::{CRASHES, LOSES, LOST, ONCE, LAST, REFUSES, SPINS, STAYS, TAKEN, crash_on_purpose, lose_the_card_on_purpose};
    use crate::render::filling::tests::FULL;
    use crate::render::stuck::tests::LIMITS;
    const OF: &str = "LEONIDA_NATIVE_TEST_CRASHING";
    // A file for the process that is to be the game, and one that each process that compiles has open for as long as it is there.
    const PLAYS: &str = "LEONIDA_NATIVE_TEST_PLAYS";
    const COMPILES_NOW: &str = "compiles.lock";
    const ALL: u64 = 12;
    // (It loses its card some times.)
    let Some(gpu) = Gpu::to_lose() else {
        // (Or it would be green, and have looked at nothing.)
        assert_ne!(std::env::var("LEONIDA_NATIVE_TEST_CARD").as_deref(), Ok("software"), "there is no device of the processor's");
        return;
    };
    let open = |folder: &Path| Compiled::open(folder, compiled::card(&gpu.device).unwrap()).unwrap();
    let files = |folder: &Path| (folder.join("kept"), folder.join("some.pack"), folder.join("some.pipelines"), folder.join("starts"));
    let of = std::env::var_os(OF).map(PathBuf::from);
    // The game of the start that is ended from outside: it says when its compiler is at the last one, and looks no more.
    if let (Some(at), Some(folder)) = (std::env::var_os(PLAYS), &of) {
        let mut other = Command::new(std::env::current_exe().unwrap());
        other.args(std::env::args_os().skip(1)).env_remove(PLAYS).stdout(std::process::Stdio::null());
        let came = super::by_another(other, Some(&Broken::slow(&files(folder).0, b"a card")), &mut |far| {
            if far.missing > 0 && far.made + 1 == far.missing {
                std::fs::write(&at, "").unwrap();
                std::thread::sleep(Duration::from_secs(60));
            }
            true
        });
        panic!("nobody ended it: {came:?}");
    }
    if let Some(folder) = of {
        let _compiles = held_alone(&folder.join(COMPILES_NOW), Duration::from_secs(20));
        let (kept, pack, list, starts) = files(&folder);
        let before = std::fs::read(&starts).unwrap_or_default();
        std::fs::write(&starts, [&before[..], std::env::var(FEWER).unwrap().as_bytes()].concat()).unwrap();
        leonida_native_core::logging::init();
        crash_on_purpose(&"the start");
        let before = Memory::now().unwrap().own;
        filling::watch(move |now| now.own > before + 6 * TAKEN as u64);
        let pack = Arc::new(Pack::open(&pack).unwrap());
        let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(open(&kept))).unwrap();
        let pipelines = pipelines.finishing(finished(&gpu.device, Some(&kept))).without(known_broken(&gpu.device, Some(&kept), false));
        lose_the_card_on_purpose(&windows::core::Interface::cast(&gpu.device).unwrap(), &"the look");
        let ended = work(pipelines, &pack, &[list], Vec::new(), 4, ByGame::handed(), true);
        gone(if ended.is_ok() { 0 } else { 5 });
    }
    let folder = test_folder("crashing");
    let _folder = Swept(folder.clone());
    std::fs::create_dir_all(folder.join("kept")).unwrap();
    let (kept, pack, list, starts) = files(&folder);
    let mut programs = Vec::new();
    for hash in 1..=ALL {
        let Some(code) = program("cs_6_0", &format!("[numthreads({hash}, 1, 1)] void main() {{}}")) else { return };
        programs.push((hash, 3, 0, Data::of(COMPUTE).written(), code));
    }
    std::fs::write(&pack, crate::render::pack::tests::written(&programs)).unwrap();
    let words = |hash: u64| [&[1, 5][..], &hash.to_le_bytes(), &[0]].concat();
    let write_list = |hashes: &[u64]| {
        let records = hashes.iter().flat_map(|&hash| [&(words(hash).len() as u32).to_le_bytes()[..], &words(hash)].concat());
        std::fs::write(&list, created::TAG.iter().copied().chain(records).collect::<Vec<u8>>()).unwrap();
    };
    write_list(&(1..=ALL).collect::<Vec<_>>());
    // (From a place of its own: Windows' file of finished code belongs to the path, and the tests beside this one use it, too. One place for each build, and not for
    // each run: Windows would keep a folder for every one. Another build's program is never run in place of this one.)
    // One suite of a build at a time: another one would find it running. (Half an hour at most: this test takes a minute, and took six on a full PC with more of
    // it, and several suites may wait.)
    let build = {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut of = DefaultHasher::new();
        std::env::current_exe().unwrap().hash(&mut of);
        of.finish()
    };
    let program = folder.with_file_name(format!("crashing-{build:016x}.exe"));
    let _alone = held_alone(&program.with_extension("lock"), Duration::from_secs(1800));
    let _program = Swept(program.clone());
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    // A process that compiles, with what goes wrong in it.
    let other = |set: &[(&str, &str)]| {
        let mut other = Command::new(&program);
        other.args(["--exact", "render::prepare::tests::a_pipeline_the_driver_crashes_on_does_not_stop_the_others", "--test-threads=1"]);
        other.env(OF, &folder).env(CRASHES, "-").env(ONCE, folder.join("crashed")).env(LOST, folder.join("lost")).stdout(std::process::Stdio::null());
        other.envs(set.iter().copied());
        let _ = std::fs::remove_file(&starts);
        other
    };
    // (With the list of what it takes too long over, as the program has it: that is written after two seconds here, and read at the next start.)
    let slow = || Broken::slow(&kept, b"a card");
    let written = || std::fs::read_to_string(kept.join(broken::SLOW)).unwrap_or_default().lines().skip(1).map(|line| line.split_once(' ').unwrap().1.to_owned()).collect::<Vec<_>>();
    let begin = |set: &[(&str, &str)]| {
        let mut all = Vec::new();
        let came = super::by_another(other(set), Some(&slow()), &mut |far| (all.push(far), true).1).map(|(whole, ..)| whole);
        let fewer = std::fs::read(&starts).unwrap();
        // (Only behind one that ran out of memory over several has the next half of the threads, and none is left with fewer over one pipeline.)
        let halves = set.iter().any(|(name, _)| *name == FULL);
        assert!(if halves { &*fewer == b"01" } else { fewer.first() == Some(&b'0') && fewer.last() == Some(&b'0') }, "{fewer:?}");
        (came, *all.last().unwrap(), fewer.len(), all.is_sorted_by_key(|far| far.done))
    };
    let start = |crashes: &str| begin(&[(CRASHES, crashes)]);
    let named = || {
        let text = std::fs::read_to_string(kept.join(broken::FILE)).unwrap_or_default();
        let mut all: Vec<String> = text.lines().skip(1).map(|line| line.split_once(' ').unwrap().1.to_owned()).collect();
        all.sort();
        all
    };
    const CRASHING: &str = "0000000000000003,0000000000000008!,0000000000000005?";
    let (came, far, count, forward) = start(CRASHING);
    println!("{came:?}, {far:?}, {count} starts");
    assert_eq!(came, Ok(true));
    assert!(forward && far.made == far.missing && far.done == far.work, "{far:?}");
    assert_eq!(named(), ["compute 0000000000000003", "compute 0000000000000008"]);
    assert_eq!(open(&kept).len() as u64, ALL - 2);
    // Each of the two crashed twice, among others or alone; the third once at the most by itself.
    assert!((4..=6).contains(&count), "{count} starts");
    // The next start leaves them alone and has nothing left to do.
    let (came, far, count, _) = start(CRASHING);
    assert_eq!((came, far.looked as u64, far.missing, count), (Ok(true), ALL, 0, 1));
    // In play their draws have nothing to wait for, and the reason has the name; the others come from disk.
    {
        let pack = Arc::new(Pack::open(&pack).unwrap());
        let pipelines = Pipelines::with(&gpu.device, pack, 2, Some(open(&kept))).unwrap().without(known_broken(&gpu.device, Some(&kept), true));
        let of = |hash| Pipeline { compute: Some(hash), mesh: None, vertex: None, pixel: None, graphics: None };
        let made = [3, 4, 5].map(|hash| pipelines.get(&of(hash), false));
        let there = made.each_ref().map(|made| made.wait(Duration::from_secs(20)).is_some());
        assert_eq!((there, pipelines.stats().from_disk), ([false, true, true], 2));
        let why = made[0].failed().unwrap();
        println!("{why}");
        assert!(why.starts_with("compute 0000000000000003: this driver's compiler crashes on it"), "{why}");
        assert_eq!(pipelines.keep(&of(3), false), Ok(false));
    }
    // Where it crashes whatever it does, it ends after a few tries, and no pipeline is blamed.
    let (came, _, count, _) = start("the start");
    assert!(came.is_err_and(|why| why.contains("ended with")) && count == Runs::IDLE as usize, "{count} starts");
    assert_eq!(named().len(), 2);
    // From here on nothing is there. The card is lost over one pipeline whenever that is made, and once over another: only the first is left out.
    std::fs::remove_dir_all(&kept).unwrap();
    std::fs::create_dir_all(&kept).unwrap();
    let (came, far, count, _) = begin(&[(LOSES, "0000000000000004,0000000000000009?")]);
    println!("lost: {came:?}, {far:?}, {count} starts");
    assert_eq!((came, far.made, named()), (Ok(true), far.missing, vec!["compute 0000000000000004".to_owned()]));
    assert_eq!(open(&kept).len() as u64, ALL - 1);
    let of_one = count;
    // It is lost whatever is made: that ends, and nobody says that all is there.
    std::fs::remove_dir_all(&kept).unwrap();
    std::fs::create_dir_all(&kept).unwrap();
    let (came, _, count, _) = begin(&[(LOSES, "compute")]);
    println!("always lost: {came:?}, {count} starts");
    assert!(came.is_err_and(|why| why.contains("ended with")) && count == Runs::LOST as usize, "{count} starts");
    assert!(named().is_empty() && open(&kept).len() == 0, "{:?}", named());
    let anew = || {
        std::fs::remove_dir_all(&kept).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
    };
    // Another program brings the card down twice, the second time while one is made alone: it was not that pipeline, and it is made.
    anew();
    let (came, far, count, _) = begin(&[(LOSES, "0000000000000006=2")]);
    println!("lost twice from outside: {came:?}, {far:?}, {count} starts, {:?}", named());
    assert_eq!((came, named().len(), count, open(&kept).len() as u64), (Ok(true), 0, 3, ALL));
    // (The one above: beside others, and then twice alone.)
    assert!((4..=6).contains(&of_one), "{of_one} starts");
    // It is lost while the step still looks at what is missing: no root signature is made then, and nothing would be missing.
    anew();
    let _ = std::fs::remove_file(folder.join("lost"));
    let (came, far, count, _) = begin(&[(LOSES, "the look?")]);
    println!("lost while it looks: {came:?}, {far:?}, {count} starts");
    let looked = (came, far.made as u64, count, open(&kept).len() as u64);
    // The driver says that it has no memory for one, and the PC has plenty: that one cannot be made, and there is nothing to wait for.
    anew();
    let short = Memory::now().is_none_or(|now| now.is_short());
    let (came, far, count, _) = begin(&[(REFUSES, "000000000000000a")]);
    println!("no memory, with plenty: {came:?}, {far:?}, {count} starts, {:?}", named());
    let refused = (came, count, named().len(), open(&kept).len() as u64);
    // Two lose it, each by itself, and all others are there: one of those is made once more, and tells that the card is well. Both are found in one start.
    anew();
    write_list(&[1, 2, 3, 5, 6, 7, 8, 10, 11, 12]);
    assert_eq!(begin(&[]).0, Ok(true));
    write_list(&(1..=ALL).collect::<Vec<_>>());
    let (came, _, count, _) = begin(&[(LOSES, "0000000000000004,0000000000000009")]);
    println!("two that lose it, and nothing else: {came:?}, {count} starts, {:?}", named());
    assert_eq!((looked, came, named().len()), ((Ok(true), ALL, 2, ALL), Ok(true), 2));
    // Ten do, more than are in hand at once: whichever of them is made first to show that the card is well loses it as well. So that has to be one that is there.
    anew();
    write_list(&[2, 7]);
    assert_eq!(begin(&[]).0, Ok(true));
    write_list(&(1..=ALL).collect::<Vec<_>>());
    let ten = [1, 3, 4, 5, 6, 8, 9, 10, 11, 12].map(|n| format!("{n:016x}")).join(",");
    let (came, _, count, _) = begin(&[(LOSES, &ten)]);
    println!("ten that lose it, and nothing else: {came:?}, {count} starts, {:?}", named());
    assert_eq!((came, named().len(), open(&kept).len()), (Ok(true), 10, 2));
    // One loses it, and the driver crashes on another: both are found in one start.
    anew();
    write_list(&[1, 2, 3, 5, 6, 7, 8, 10, 11, 12]);
    assert_eq!(begin(&[]).0, Ok(true));
    write_list(&(1..=ALL).collect::<Vec<_>>());
    let (came, _, count, _) = begin(&[(LOSES, "0000000000000004"), (CRASHES, "0000000000000009")]);
    println!("one that loses it, and one it crashes on: {came:?}, {count} starts, {:?}", named());
    assert_eq!((came, named().len()), (Ok(true), 2));
    assert!(short || refused == (Ok(true), 1, 0, ALL - 1), "{refused:?}");
    // The same, and the PC had nothing left by then: another process has half of the threads and makes it alone. If there is no memory for it then either, it
    // is not listed, and the game makes it in play. But the start is not a whole one, and the next one looks again: with memory it makes it.
    anew();
    let (came, far, count, _) = begin(&[(REFUSES, "000000000000000a"), (FULL, "1")]);
    println!("no memory, and none there: {came:?}, {far:?}, {count} starts, {:?}", named());
    let none_there = (came, count, named().len(), open(&kept).len() as u64);
    assert_eq!(none_there, (Ok(false), 2, 0, ALL - 1));
    let (came, far, count, _) = begin(&[]);
    assert_eq!((came, far.missing, count, open(&kept).len() as u64), (Ok(true), 1, 1, ALL), "the next start");
    // And there is none for six, more than there are threads, the first in the row: each is tried alone once at this start, and all others are made. (The next
    // process did not know of those the last one had tried, and began with them again: thirty processes, at every start.)
    anew();
    // (Without the list of what takes long: here that is two seconds, and one made alone has three with the rest behind it.)
    let six = (1..=6).map(|n| format!("{n:016x}")).collect::<Vec<_>>().join(",");
    for time in ["at first", "and at the next start"] {
        let mut last = Far::default();
        let came = super::by_another(other(&[(REFUSES, &six), (FULL, "1")]), None, &mut |far| (last = far, true).1).map(|(whole, _, without)| (whole, without));
        let count = std::fs::read(&starts).unwrap().len();
        println!("no memory for six, and none there, {time}: {came:?}, {last:?}, {count} starts, {:?}", named());
        assert_eq!((came, named().len(), open(&kept).len() as u64), (Ok((false, 6)), 0, ALL - 6), "{time}: {count} starts");
        assert!((2..=5).contains(&count), "{time}: {count} starts");
    }
    let (came, far, count, _) = begin(&[]);
    assert_eq!((came, far.missing, count, open(&kept).len() as u64), (Ok(true), 6, 1, ALL), "with memory");
    // Four lose it, the first there are to make: one that is none of them tells each time that the card is well.
    anew();
    let four = "0000000000000001,0000000000000002,0000000000000003,0000000000000004";
    let (came, far, count, _) = begin(&[(LOSES, four)]);
    println!("four that lose it, before all others: {came:?}, {far:?}, {count} starts, {:?}", named());
    assert_eq!((none_there, came, named().len(), open(&kept).len() as u64), ((Ok(false), 2, 0, ALL - 1), Ok(true), 4, ALL - 4), "{far:?}, {count} starts");
    // The driver waits for good over one: all others are made meanwhile, that one alone behind them, and then it is left out.
    anew();
    let (came, far, count, _) = begin(&[(STAYS, "0000000000000006"), (LIMITS, "3000,600000")]);
    println!("waits for good: {came:?}, {far:?}, {count} starts");
    assert_eq!((came, far.made, named(), count), (Ok(true), far.missing, vec!["compute 0000000000000006".to_owned()], 3));
    assert_eq!(open(&kept).len() as u64, ALL - 1);
    // It waits for good over four: that goes on for the first three, and then it is enough for this start. Another one goes on from there.
    anew();
    let four = "0000000000000001,0000000000000002,0000000000000003,0000000000000004";
    let (came, far, count, _) = begin(&[(STAYS, four), (LIMITS, "3000,600000")]);
    println!("waits for good over four: {came:?}, {far:?}, {count} starts, {:?}", named());
    assert!(came.is_err_and(|why| why.contains("ended with")) && named().len() == 3 && (5..=7).contains(&count), "{count} starts, {:?}", named());
    // (The fourth had been noted for taking long. That is not the last word: it is made once more, and found to be one the driver waits for good over.)
    let (came, _, count, _) = begin(&[(STAYS, four), (LIMITS, "3000,600000")]);
    assert_eq!((came, named().len(), count, open(&kept).len() as u64, written().len()), (Ok(true), 4, 3, ALL - 4, 0), "the next start");
    // It works at one for ever: nobody knows whether it is only slow. So nothing is on the list, and the game may make it.
    anew();
    let (came, _, count, _) = begin(&[(SPINS, "0000000000000007:0"), (LIMITS, "600000,3000")]);
    println!("works for ever: {came:?}, {count} starts, {:?}", named());
    let for_ever = (came, named().len(), count, open(&kept).len() as u64);
    // It was given all the time there is: the next start does not begin with it again.
    assert_eq!(written(), ["compute 0000000000000007 (twice)"]);
    let (came, far, count, _) = begin(&[(SPINS, "0000000000000007:0"), (LIMITS, "600000,3000")]);
    assert_eq!((came, far.missing, count), (Ok(true), 0, 1), "{far:?}");
    // And one that is only slow is made.
    anew();
    let (came, _, count, _) = begin(&[(SPINS, "0000000000000007:5000"), (LIMITS, "600000,60000")]);
    println!("only slow: {came:?}, {count} starts, {:?}", named());
    assert_eq!((for_ever, (came, named().len(), count, open(&kept).len() as u64)), ((Ok(true), 0, 2, ALL - 1), (Ok(true), 0, 1, ALL)));
    assert!(written().is_empty(), "it was done after all: {:?}", written());
    // The player does not wait for it: the step is over in a moment, and all that was done is kept.
    anew();
    let (began, set) = (Instant::now(), [(SPINS, "0000000000000007:0"), (LIMITS, "600000,600000")]);
    let came = by_another(other(&set), &mut |far| far.missing == 0 || far.made + 1 < far.missing).map(|(whole, ..)| whole);
    println!("nobody waits: {came:?}, {:.1} s", began.elapsed().as_secs_f64());
    assert_eq!((came, named().len(), open(&kept).len() as u64), (Ok(false), 0, ALL - 1));
    // The game is ended in the middle, as one is whose launcher is closed. Its compiler goes with it, though it is at one for good. That was no crash, and nobody
    // waited too long: nothing is written down, and the next start makes what is left.
    anew();
    let (at, compiles) = (folder.join("at-the-last"), folder.join(COMPILES_NOW));
    let _ = std::fs::remove_file(&at);
    let set = [(SPINS, "0000000000000007:0"), (LIMITS, "600000,600000"), (PLAYS, at.to_str().unwrap())];
    let (mut game, began) = (other(&set).spawn().unwrap(), Instant::now());
    while !at.exists() && began.elapsed() < Duration::from_secs(60) && game.try_wait().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let works = std::fs::File::options().write(true).open(&compiles).is_err();
    game.kill().unwrap();
    game.wait().unwrap();
    assert!(at.exists() && works, "its compiler was at the last one");
    drop(held_alone(&compiles, Duration::from_secs(20)));
    assert_eq!((named().len(), written().len(), open(&kept).len() as u64), (0, 0, ALL - 1), "{:?}, {:?}", named(), written());
    let (came, far, count, _) = begin(&[]);
    println!("behind a game that was ended: {came:?}, {far:?}, {count} starts");
    assert_eq!((came, far.missing, count, open(&kept).len() as u64), (Ok(true), 1, 1, ALL));
    // The player waits a while and then no more, or the launcher ends it all: what it stood at is written down by then. The next start makes it once more, behind
    // all others. If it stands there again it is the game's, and the start after that has nothing left to do.
    let waits = |set: &[(&str, &str)], most: u64| {
        let (mut since, mut last, began) = (None, Far::default(), Instant::now());
        let at_once = set.iter().find(|(name, _)| *name == SPINS).map_or(1, |(_, of)| of.split(',').count()) as u32;
        let came = super::by_another(other(set), Some(&slow()), &mut |far| {
            last = far;
            since = since.filter(|_| far.missing > 0 && far.made + at_once == far.missing).or_else(|| Some(Instant::now()));
            since.is_none_or(|since: Instant| since.elapsed() < Duration::from_secs(most)) && began.elapsed() < Duration::from_secs(most + 60)
        });
        (came.map(|(whole, ..)| whole), last.missing as u64, written())
    };
    anew();
    let set = [(SPINS, "0000000000000007:0"), (LIMITS, "600000,600000")];
    let one = |behind: &str| vec![format!("compute 0000000000000007{behind}")];
    let three = [waits(&set, 6), waits(&set, 6), waits(&set, 20)];
    println!("it stood at one, start after start: {three:?}");
    assert_eq!(three, [(Ok(false), ALL, one("")), (Ok(false), 1, one(" (twice)")), (Ok(true), 0, one(" (twice)"))]);
    assert_eq!((named().len(), open(&kept).len() as u64), (0, ALL - 1));
    // A PC that is only slow, and a player who does not wait for it (nor does the step for longer than its twelve seconds): at the next start it is made, and nothing is left of the note.
    anew();
    let slow_one = [(SPINS, "0000000000000007:25000"), (LIMITS, "600000,600000")];
    let two = [waits(&slow_one, 3), waits(&slow_one, 60)];
    println!("a slow PC: {two:?}");
    assert_eq!((two, open(&kept).len() as u64), ([(Ok(false), ALL, one("")), (Ok(true), 1, vec![])], ALL));
    // And it is made last. As many as there are threads were noted, the first in the row, and none of them comes to an end: all others are there by then. (With one
    // of them the other threads would make the rest, wherever it stood.)
    anew();
    let noted = slow();
    assert!((1..=4).all(|n| noted.add(noted_name(&gpu, &pack, n), &format!("compute {n:016x}"))));
    let four = (1..=4).map(|n| format!("{n:016x}:0")).collect::<Vec<_>>().join(",");
    let (came, ..) = waits(&[(SPINS, &four), (LIMITS, "600000,600000")], 4);
    assert_eq!((came, open(&kept).len() as u64), (Ok(false), ALL - 4), "those that were noted come behind all others");
    // Where one after the other is done nothing is written down, also when all of them together take longer than that. (Four at a time, for a second each.)
    anew();
    let each = (1..=ALL).map(|n| format!("{n:016x}:1000")).collect::<Vec<_>>().join(",");
    // (Looked at all the while: at the end nothing is left of any note. And a PC that is full may have stood still for so long after all.)
    let (began, mut made, mut since, mut longest, mut most) = (Instant::now(), 0, Instant::now(), Duration::ZERO, 0);
    let came = super::by_another(other(&[(SPINS, &each), (LIMITS, "600000,600000")]), Some(&slow()), &mut |far| {
        // (Before it is known what is missing, and behind the last one, there is nothing to wait for.)
        if far.made != made || far.made == far.missing {
            (made, since) = (far.made, Instant::now());
        }
        (longest, most) = (longest.max(since.elapsed()), most.max(written().len()));
        true
    });
    println!("one after the other: {came:?}, {:?} in all, {longest:?} without one, {most} noted", began.elapsed());
    assert_eq!(came.map(|(whole, ..)| whole), Ok(true));
    assert!(began.elapsed() > 2 * NOTED - Duration::from_secs(1), "{:?}", began.elapsed());
    assert!(most == 0 || longest + Duration::from_millis(200) >= NOTED, "{most} were noted, and it never stood still for longer than {longest:?}");
    assert!(written().is_empty(), "{:?}", written());
    // Others have every processor while it works at one: it gets a turn now and then, and that is not taken for a driver that waits. (Only when asked for: it
    // takes the whole PC for ten seconds.)
    if std::env::var(EVERY_PROCESSOR).is_ok_and(|v| v.trim() == "1") {
        anew();
        let (busy, over, had) = (AtomicBool::new(false), AtomicBool::new(false), folder.join("had"));
        let came = std::thread::scope(|s| {
            use windows::Win32::System::Threading::THREAD_PRIORITY_ABOVE_NORMAL;
            for _ in 0..std::thread::available_parallelism().map_or(8, |n| n.get()) {
                s.spawn(|| {
                    // SAFETY: this thread's own rank. (Above that of the process that compiles also where these tests run with the lowest themselves.)
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) }.unwrap();
                    while !over.load(Relaxed) {
                        if busy.load(Relaxed) { std::hint::spin_loop() } else { std::thread::sleep(Duration::from_millis(5)) }
                    }
                });
            }
            let set = [(SPINS, "0000000000000007:9000"), (LAST, had.to_str().unwrap()), (LIMITS, "3000,600000")];
            let mut since = None;
            let came = by_another(other(&set), &mut |far| {
                if far.missing > 0 && far.made + 1 == far.missing {
                    since = since.or_else(|| Some(Instant::now()));
                }
                busy.store(since.is_some_and(|since| since.elapsed() < Duration::from_secs(10)), Relaxed);
                true
            });
            over.store(true, Relaxed);
            came.map(|(whole, ..)| whole)
        });
        let (count, had) = (std::fs::read(&starts).unwrap().len(), std::fs::read_to_string(&had).unwrap().parse::<u32>().unwrap());
        println!("without a turn: {came:?}, {count} starts, {:?}; of 9 s it had {had} ms", named());
        assert!(had < 4_500, "it had its turns: {had} ms");
        assert_eq!((came, named().len(), count, open(&kept).len() as u64), (Ok(true), 0, 1, ALL));
    } else {
        println!("without a turn: not run, for {EVERY_PROCESSOR}=1 was not asked for");
    }
    // One loses it, and the only other that is missing the driver refuses: with the card there, which tells as much of the card as one that is made. So it does not
    // happen that all is called compiled and that one is on no list, for the game to lose the card over it.
    anew();
    write_list(&[1, 2, 3, 5, 6, 7, 8, 9, 11, 12]);
    assert_eq!(begin(&[]).0, Ok(true));
    write_list(&(1..=ALL).collect::<Vec<_>>());
    let short = Memory::now().is_none_or(|now| now.free < 3 << 30);
    let (came, far, count, _) = begin(&[(LOSES, "0000000000000004"), (REFUSES, "000000000000000a")]);
    println!("one that loses it, and one that is refused: {came:?}, {far:?}, {count} starts, {:?}", named());
    assert!(short || (came == Ok(true) && named() == ["compute 0000000000000004"]), "{:?}", named());
    // Whoever wants to begin while the next process waits for the card does not wait for it. (A little behind the loss that process is gone, and the next one
    // begins half a second behind its end.)
    anew();
    let lost = folder.join("lost");
    let _ = std::fs::remove_file(&lost);
    let mut since = None;
    let came = by_another(other(&[(LOSES, "compute?")]), &mut |_| {
        since = since.or_else(|| lost.exists().then(Instant::now));
        since.is_none_or(|at: Instant| at.elapsed() < Duration::from_millis(250))
    });
    assert_eq!((came.map(|(whole, ..)| whole), std::fs::read(&starts).unwrap().len()), (Ok(false), 1));
}

/// The name a pipeline of one compute program of this pack is kept under.
fn noted_name(gpu: &Gpu, pack: &Path, hash: u64) -> Name {
    let pack = Arc::new(Pack::open(pack).unwrap());
    let folder = test_folder("a-name");
    let kept = Compiled::open(&folder, compiled::card(&gpu.device).unwrap()).unwrap();
    let pipelines = Pipelines::with(&gpu.device, pack, 0, Some(kept)).unwrap();
    let name = pipelines.missing(&Pipeline { compute: Some(hash), mesh: None, vertex: None, pixel: None, graphics: None }, false).unwrap().1;
    drop(pipelines);
    let _ = std::fs::remove_dir_all(&folder);
    name
}

/// The player reads that not everything could be prepared, and what helps: with memory that is not the driver. The texts are both engines', in every language.
#[test]
fn the_player_reads_why_not_everything_is_prepared() {
    let ended = |code: u32| told_behind(&format!("the process that compiles ended with exit code: {code:#x}"));
    for code in [filling::NO_MEMORY, filling::NONE_LEFT] {
        assert_eq!(ended(code), ["f3.ram", "alert.close_programs"], "{code:#x}");
    }
    for code in [CARD_LOST, 0xc000_0005, stuck::WAITS] {
        assert_eq!(ended(code), ["notice.driver.title", "notice.prepare.goes_on"], "{code:#x}");
    }
    // A start that was no whole one, for there was no memory for some: the same words. Where the player did not wait for the rest nothing is said.
    let came = |whole: bool, without: u32| told_after(&Ok((whole, Vec::new(), without)));
    assert_eq!([came(true, 0), came(false, 0), came(false, 3)], [None, None, Some(ended(filling::NONE_LEFT))]);
    assert_eq!(told_after(&Err("the process that compiles ended with exit code: 0x887a0005".into())), Some(ended(CARD_LOST)));
    let texts = [ended(CARD_LOST), ended(filling::NONE_LEFT)].concat();
    for key in texts {
        let text = leonida_native_usual::words(key);
        assert!(!text.is_empty() && text != key, "{key}: {text}");
    }
}

/// A preparation that was asked for alone, and whose window is closed before all is done, is not told as done.
#[test]
fn a_window_closed_while_only_preparing_says_that_not_all_is_done() {
    let codes = [(true, false), (true, true), (false, false), (false, true)].map(|(only, whole)| closed_with(only, whole));
    assert_eq!(codes, [NOT_WHOLE, 0, 0, 0]);
}

/// With too little room for the pipelines the player reads how much to free, and on which drive.
#[test]
fn the_player_reads_how_much_room_is_lacking_and_where() {
    let folder = Path::new(r"D:\game\pipelines\pc");
    assert_eq!([told_of_room(folder, 4 << 30), told_of_room(folder, u64::MAX)], [None, None]);
    for (free, lacks) in [(1 << 30, "3.0"), ((4 << 30) - 1, "0.1")] {
        let [about, text] = told_of_room(folder, free).unwrap();
        assert!(about.contains("D:") && about.contains(&leonida_core::i18n::decimal(lacks)) && text.contains("D:"), "{about} / {text}");
        assert!(!about.contains('{') && !text.contains('{') && !about.starts_with("notice.") && !text.starts_with("notice."));
    }
}

/// What it costs to have the engine's pipelines compiled: one line for each of some of them, in the file `LEONIDA_NATIVE_TEST_COSTS`. For the order they are
/// compiled in, and for saying how long it takes. It tells nothing in a program the driver already keeps something for: start it under a new name.
/// `LEONIDA_NATIVE_TEST_HOW`: `random` (so many as `LEONIDA_NATIVE_TEST_COUNT`), or `same` (some of each pixel program's, one after another).
#[test]
#[ignore = "a measurement"]
fn what_a_pipeline_costs() {
    let Some(gpu) = Gpu::get() else { return };
    let variable = |name: &str| std::env::var(name).ok();
    let pack = Arc::new(Pack::open(&real()).unwrap());
    let all = created::pipelines(&real().with_extension("pipelines")).unwrap();
    let count = |of: &dyn Fn(&Pipeline) -> Option<(u64, u64)>| all.iter().filter_map(of).collect::<std::collections::HashSet<_>>().len();
    println!(
        "{} pipelines: {} of compute ({} programs), {} without a pixel program ({} programs before it), {} pixel programs, {} pairs with one",
        all.len(),
        all.iter().filter(|p| p.compute.is_some()).count(),
        count(&|p| p.compute.map(|c| (c, 0))),
        all.iter().filter(|p| p.compute.is_none() && p.pixel.is_none()).count(),
        count(&|p| if p.compute.is_none() && p.pixel.is_none() { p.mesh.or(p.vertex).map(|v| (v, 0)) } else { None }),
        count(&|p| p.pixel.map(|p| (p, 0))),
        count(&|p| p.pixel.map(|x| (x, p.mesh.or(p.vertex).unwrap_or(0)))),
    );
    // (A plain row of numbers that looks like chance, the same every time.)
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut chance = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let most: usize = variable("LEONIDA_NATIVE_TEST_COUNT").and_then(|n| n.parse().ok()).unwrap_or(1500);
    // Groups: the pipelines of one are compiled one after another.
    let groups: Vec<Vec<usize>> = if variable("LEONIDA_NATIVE_TEST_HOW").as_deref() == Some("same") {
        let mut of = std::collections::BTreeMap::<u64, Vec<usize>>::new();
        all.iter().enumerate().filter_map(|(i, p)| Some((p.pixel?, i))).for_each(|(p, i)| of.entry(p).or_default().push(i));
        let mut many: Vec<_> = of.into_values().filter(|g| g.len() >= 6).collect();
        (0..most.min(many.len())).map(|_| many.swap_remove(chance(many.len()))).map(|g| g.into_iter().take(6).collect()).collect()
    } else {
        (0..most).map(|_| vec![chance(all.len())]).collect()
    };
    let folder = test_folder("costs");
    let kept = Compiled::open(&folder, compiled::card(&gpu.device).unwrap()).unwrap();
    let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(kept)).unwrap();
    let lines = Mutex::new(vec!["group,place,index,kind,first,pixel,first_bytes,pixel_bytes,ms".to_owned()]);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() - 2);
    let began = Instant::now();
    each(groups.len(), threads, &mut |_| true, &|g| {
        for (place, &i) in groups[g].iter().enumerate() {
            let p = &all[i];
            let (first, stage) = if let Some(c) = p.compute { (c, Stage::Compute) } else if let Some(m) = p.mesh { (m, Stage::Mesh) } else { (p.vertex.unwrap_or(0), Stage::Vertex) };
            let bytes = |hash: u64, stage| pack.find(hash, stage).map_or(0, |f| f.code.len());
            let pixel = p.pixel.map_or(0, |h| bytes(h, Stage::Pixel));
            let began = Instant::now();
            let made = pipelines.keep(p, false);
            let ms = began.elapsed().as_secs_f64() * 1000.0;
            if made == Ok(true) {
                let line = format!("{g},{place},{i},{},{first:x},{:x},{},{pixel},{ms:.2}", name(stage), p.pixel.unwrap_or(0), bytes(first, stage));
                lock(&lines).push(line);
            }
        }
    });
    let lines = lock(&lines).join("\n");
    println!("{} compiled in {:.1} s with {threads} threads", lines.lines().count() - 1, began.elapsed().as_secs_f64());
    if let Some(file) = variable("LEONIDA_NATIVE_TEST_COSTS") {
        std::fs::write(file, lines).unwrap();
    }
    println!("kept beside it: {:?}", driver::files());
    drop(pipelines);
    let _ = std::fs::remove_dir_all(&folder);
}

/// What is to be compiled anew goes, and what says what there is to compile stays.
#[test]
fn a_new_beginning_takes_away_only_what_can_be_compiled_again() {
    let at = std::env::temp_dir().join(format!("mandy-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    let there = || {
        let mut all: Vec<_> = std::fs::read_dir(&at).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).collect();
        all.sort();
        all
    };
    for name in ["pipelines.bin", "pipelines.list", "broken-2.txt", "broken.txt", "slow.txt", "ready-1.bin", "repaired-2.bin", "finished-2.bin", "stale-2.bin", "created.bin", "drawn.bin", "places.bin", "ready-notes.txt"] {
        std::fs::write(at.join(name), "x").unwrap();
    }
    assert_eq!(gone_from(&at, false).unwrap(), 2);
    assert_eq!(there().len(), 11);
    assert_eq!(gone_from(&at, true).unwrap(), 7);
    assert_eq!(there(), ["created.bin", "drawn.bin", "places.bin", "ready-notes.txt"]);
    std::fs::remove_dir_all(&at).unwrap();
}

/// A start the menu asks for to have pipelines made does so, though leonida.exe wanted no look in the start before; any other start heeds that, and
/// what the player says themself always counts.
#[test]
fn a_new_beginning_is_not_kept_from_looking() {
    const AT: &str = "LEONIDA_NATIVE_TEST_AGAIN";
    let Some(at) = std::env::var_os(AT).map(PathBuf::from) else {
        for (anew, asked, stays) in [("clear", "later: no room", false), ("look", "later: ", false), ("", "later: no room", true), ("clear", "0", true)] {
            let at = std::env::temp_dir().join(format!("mandy-look-{}", std::process::id()));
            std::fs::create_dir_all(at.join("pc")).unwrap();
            let mut other = Command::new(std::env::current_exe().unwrap());
            other.args(["--exact", "render::prepare::tests::a_new_beginning_is_not_kept_from_looking"]).env(AT, &at).env(LOOKS, asked).env("STAYS", if stays { asked } else { "" });
            if anew.is_empty() { other.env_remove(ANEW) } else { other.env(ANEW, anew) };
            let said = other.output().unwrap();
            assert!(said.status.success(), "{anew} {asked}: {}", String::from_utf8_lossy(&said.stdout));
            std::fs::remove_dir_all(&at).unwrap();
        }
        return;
    };
    begins_again(&Places { programs: at.join("render.pack"), pipelines: at });
    assert_eq!(std::env::var(LOOKS).unwrap_or_default(), std::env::var("STAYS").unwrap());
    assert!(std::env::var(ANEW).is_err());
    assert_eq!((not_now("later: 5 GB are free"), not_now("0"), not_now("")), (Some("5 GB are free"), None, None));
}

/// Those that prepare ask the driver on a large stack, too ([`super::super::driver::thread`]).
#[test]
fn the_threads_that_prepare_have_a_large_stack() {
    let stacks = Mutex::new(Vec::new());
    assert!(each(6, 2, &mut |_| true, &|_| lock(&stacks).push(crate::render::driver::tests::stack_here())));
    let stacks = lock(&stacks);
    assert!(stacks.len() == 6 && stacks.iter().all(|&has| has >= 64 << 20), "{stacks:x?}");
}
