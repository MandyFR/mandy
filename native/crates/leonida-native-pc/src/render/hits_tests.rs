use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};

use super::super::rays::own_buffer;
use super::super::testgpu::Gpu;
use super::*;

/// Where the engine would have them.
const AT: u64 = 0x1_74fd_7520;

/// Calls on Windows' software card, always.
struct Bench {
    gpu: Gpu,
    works: Works,
    calls: ID3D12Resource,
    /// A count of rays for each material, as many as the engine has.
    rays: ID3D12Resource,
}

/// The materials the engine counts rays of.
const MATERIALS: usize = 16_385;

type Call = [u32; 8];

/// A call as the engine's has it: what is behind its groups is not ours.
fn call([x, y, z]: [u32; 3]) -> Call {
    [x, y, z, 0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444, 0xffff_ffff]
}

impl Bench {
    fn new() -> Bench {
        let gpu = Gpu::software();
        let works = Works::new(&gpu.device).expect("the program");
        let calls = own_buffer(&gpu.device, CALL * (CALLS + 1)).expect("a table");
        let rays = own_buffer(&gpu.device, 4 * MATERIALS as u64).expect("counts");
        Bench { gpu, works, calls, rays }
    }

    /// What becomes of these, where nobody knows what was hit.
    fn cut(&self, asked: &[[u32; 3]]) -> Vec<[u32; 3]> {
        self.held(asked, Hit::default())
    }

    /// What becomes of these where `rays` were counted, `group` of them for a group.
    fn cut_of(&self, asked: &[[u32; 3]], rays: &[u32], group: u32) -> Vec<[u32; 3]> {
        assert_eq!(rays.len(), MATERIALS);
        self.gpu.write_buffer(&self.rays, 0, &rays.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>());
        // SAFETY: a plain question.
        self.held(asked, Hit { va: unsafe { self.rays.GetGPUVirtualAddress() }, materials: MATERIALS as u32, group })
    }

    /// (The one behind them is nobody's, and stays.)
    fn held(&self, asked: &[[u32; 3]], hit: Hit) -> Vec<[u32; 3]> {
        let mut all: Vec<Call> = asked.iter().map(|&g| call(g)).collect();
        all.push([u32::MAX; 8]);
        self.gpu.write_buffer(&self.calls, 0, &all.iter().flatten().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        // SAFETY: a plain question.
        let va = unsafe { self.calls.GetGPUVirtualAddress() };
        self.gpu.run(|list| both_parts(&self.works, list, &[((va, AT, asked.len() as u32), hit)]));
        let bytes = self.gpu.read_buffer(&self.calls, 0, CALL * all.len() as u64);
        let words: Vec<u32> = bytes.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        let mut got: Vec<Call> = words.chunks(8).map(|c| c.try_into().unwrap()).collect();
        assert_eq!(got.pop(), Some([u32::MAX; 8]), "the one behind them");
        got.into_iter()
            .map(|c| {
                assert_eq!(c[3..], call([0; 3])[3..], "what is behind the groups");
                [c[0], c[1], c[2]]
            })
            .collect()
    }

    fn told(&self) -> [u32; SAID] {
        std::array::from_fn(|n| self.works.word(n))
    }
}

/// Both parts for these tables, with the wait between them that the recorder sees to.
fn both_parts(works: &Works, list: &ID3D12GraphicsCommandList7, tables: &[(Calls, Hit)]) {
    let due = due(works, tables);
    works.counts(list, &due);
    super::super::rays::barrier(list);
    works.records(list, &due);
}

fn due(works: &Works, tables: &[(Calls, Hit)]) -> Vec<Due> {
    tables.iter().map(|&(calls, hit)| Due { calls, hit, note: works.place() }).collect()
}

/// What an honest frame asks for stays, up to the limits themselves, and nothing is said of it.
#[test]
fn honest_calls_stay_as_they_are() {
    let b = Bench::new();
    // (The largest that were seen; the most rays of a large picture; the limits; and those that ask for nothing, whatever else stands there.)
    let honest = [
        [5, 2, 1],
        [4803, 1, 1],
        [177, 31, 1],
        [10, 180, 1],
        [112_224, 1, 1],
        [259_200, 3, 1],
        [1, ALONG_Y, 1],
        [0, 0, 1],
        [u32::MAX, 0, 1],
        [0, u32::MAX, u32::MAX],
        [7, 7, 0],
    ];
    assert_eq!(b.cut(&honest), honest);
    for most in [[1 << 16, EACH >> 16, 1], [EACH / ALONG_Y, ALONG_Y, 1]] {
        let all = [most, [1 << 8, 1 << 8, 1]];
        assert_eq!((b.cut(&all), most[0] * most[1], EACH + (1 << 16)), (all.to_vec(), EACH, ALL));
    }
    for one in [[57_600, 17, 1], [ALONG_X, 1, 1]] {
        assert_eq!(b.cut(&[one]), [one]);
    }
    // As many as there can be, of which each thread of the program has some.
    for count in [1, 63, 64, 65, 362, CALLS as usize] {
        let all: Vec<[u32; 3]> = (0..count as u32).map(|n| [n % 90, n % 7, 1]).collect();
        assert_eq!(b.cut(&all), all, "{count}");
    }
    assert_eq!(b.told(), [0; SAID]);
}

/// A call that could be honest is cut where a wrong one of its size would take too long. At 2560x1440 all rays of the probes on one material make 57,600 groups
/// along x, and 140 materials in that call are possible: 8 million groups. If they are honest nearly all of them look and stop, some 40 ms on an RTX 3090. If y
/// is wrong each may do a material's work again, and that is over a second. Nobody can tell the two apart here, so the card goes before the light of that call's
/// last materials. The same at 3840x2160 with a ray for each point, 40 % of them on one material and ten materials.
#[test]
fn a_call_that_could_be_honest_is_cut_where_a_wrong_one_would_take_too_long() {
    for (asked, got) in [([57_600, 140, 1], [57_600, 17, 1]), ([103_680, 10, 1], [103_680, 9, 1])] {
        let b = Bench::new();
        assert_eq!(b.cut(&[[177, 31, 1], asked]), [[177, 31, 1], got]);
        let said = b.works.cut().in_words();
        let groups = |g: [u32; 3]| format!("{} x {} x 1 = {}", g[0], g[1], g[0] * g[1]);
        assert!(said.contains(&format!("call 1 of 2 asked for {} groups and gets {}.", groups(asked), groups(got))), "{said}");
    }
}

/// A call of 134 million groups, and others that cannot be, get what there can be at the most, and those beside them stay: the largest table that was seen
/// has room beside one.
#[test]
fn a_call_that_cannot_be_is_cut_and_told_of() {
    for (asked, got) in [
        ([57_600, 2330, 1], [57_600, 17, 1]),
        ([1, 16_385, 1], [1, ALONG_Y, 1]),
        ([u32::MAX, 1, 1], [ALONG_X, 1, 1]),
        ([u32::MAX; 3], [ALONG_X, 1, 1]),
        ([1000, 4096, 1], [1000, 983, 1]),
        // (Its product would be nought in 32 bits.)
        ([1 << 16, 1 << 16, 1], [1 << 16, 15, 1]),
        ([2, 2, 7], [2, 2, 1]),
    ] {
        let b = Bench::new();
        assert_eq!(b.cut(&[[5, 2, 1], asked, [4803, 1, 1]]), [[5, 2, 1], got, [4803, 1, 1]], "{asked:?}");
        let cut = Cut { call: 1, asked, got, calls: 3, all: 10 + got[0] * got[1] + 4803, at: AT, hit: None };
        assert_eq!((b.works.word(0), b.works.cut()), (1, cut), "{asked:?}");
        // Another one is counted, and the first is what is told.
        assert_eq!(b.cut(&[[9, 9, 9]]), [[9, 9, 1]]);
        assert_eq!((b.works.word(0), b.works.cut()), (2, cut));
    }
}

/// None is too large by itself, and all together are: each keeps its share, the small ones all they have.
#[test]
fn calls_that_are_too_many_together_share_what_there_can_be() {
    let b = Bench::new();
    let share = ALL / 362;
    let mut asked = vec![[900, 1000, 1]; 362];
    (asked[3], asked[7], asked[300]) = ([3, 5, 1], [950, 1000, 1], [950, 1000, 1]);
    let mut want = vec![[900, share / 900, 1]; 362];
    (want[3], want[7], want[300]) = ([3, 5, 1], [950, share / 950, 1], [950, share / 950, 1]);
    assert_eq!(b.cut(&asked), want);
    assert!(want.iter().map(|g| g[0] * g[1]).sum::<u32>() <= ALL);
    // (The largest stands for them, the first of those that are as large.)
    assert_eq!(b.works.cut(), Cut { call: 7, asked: asked[7], got: want[7], calls: 362, all: 325_000_015, at: AT, hit: None });
    // As many as there can be, each as large as there can be: that is still a sum 32 bits hold.
    let b = Bench::new();
    let got = b.cut(&vec![[u32::MAX, u32::MAX, 1]; CALLS as usize]);
    assert!(got.iter().all(|g| *g == [ALL / CALLS as u32, 1, 1]), "{:?}", got[0]);
    assert_eq!(u64::from(b.works.cut().all), u64::from(ALONG_X) * CALLS);
    assert!(u64::from(EACH) * CALLS < u64::from(u32::MAX));
}

/// The calls the engine's program makes, as its text says: a material with rays has its call ask for the groups they fill, along x, if no other of that call fills
/// more, and for one more along y.
fn made_of(rays: &[u32], group: u32, calls: usize, of: impl Fn(usize) -> usize) -> Vec<[u32; 3]> {
    let mut made = vec![[0, 0, 1]; calls];
    for (material, &rays) in rays.iter().enumerate().filter(|(_, rays)| **rays != 0) {
        let [x, y, _] = &mut made[of(material)];
        (*x, *y) = ((*x).max(rays.div_ceil(group)), *y + 1);
    }
    made
}

/// Whether calls are within the limits that go by time.
fn in_time(calls: &[[u32; 3]]) -> bool {
    let groups = |g: &[u32; 3]| u64::from(g[0]) * u64::from(g[1]);
    calls.iter().all(|g| g[0] <= ALONG_X && g[1] <= ALONG_Y && groups(g) <= EACH.into()) && calls.iter().map(groups).sum::<u64>() <= ALL.into()
}

/// The first rule of these limits: a call the engine's program made of what was hit is never cut by them, whatever was hit, however many rays fill a group and
/// to whichever call a material belongs. It stays to the bit, and nothing is said.
#[test]
fn what_was_hit_cuts_no_call_that_was_made_of_it() {
    let b = Bench::new();
    let mut last = 1u32;
    let mut any = |below: u32| {
        last = last.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((u64::from(last) * u64::from(below)) >> 32) as u32
    };
    let mut tried = 0;
    for round in 0..90 {
        let (group, calls) = ([1, 7, 32, 64, 33][round % 5], [1, 2, 63, 64, 65, 362, CALLS as usize][round % 7]);
        let (one_in, most) = ([2, 90, 4000][round % 3], [1, group, 300, 5000][round % 4]);
        let rays: Vec<u32> = (0..MATERIALS).map(|_| if any(one_in) == 0 { 1 + any(most) } else { 0 }).collect();
        let salt = any(1 << 16) as usize;
        let made = made_of(&rays, group, calls, |material| (material * 31 + salt) % calls);
        if in_time(&made) {
            assert_eq!(b.cut_of(&made, &rays, group), made, "round {round}");
            tried += 1;
        }
    }
    assert!(tried > 60, "{tried} of these were within the limits by time");
    // All rays of the largest picture on one material, the first or the last; one ray on each of as many as a call can have; nothing hit at all.
    let one = |material: usize, rays: u32| (0..MATERIALS).map(|n| if n == material { rays } else { 0 }).collect::<Vec<_>>();
    let each: Vec<u32> = (0..MATERIALS as u32).map(|n| u32::from(n % 4 == 0 && n < 4 * ALONG_Y)).collect();
    for (rays, group) in [(one(0, 3840 * 2160), 32), (one(MATERIALS - 1, 3840 * 2160), 32), (one(64, 1), 32), (one(63, 33), 32), (each, 32), (vec![0; MATERIALS], 32)] {
        let made = made_of(&rays, group, 3, |_| 1);
        assert!(in_time(&made), "{:?}", made[1]);
        assert_eq!(b.cut_of(&made, &rays, group), made);
    }
    assert_eq!(b.told(), [0; SAID]);
}

/// The counts are read four at a time by many threads: each of them once, however many there are, and none of what lies behind the last one, which is another's.
/// (The most rays are of one material in the first place, in the middle, and in the last.)
#[test]
fn every_count_is_read_and_nothing_behind_them() {
    let b = Bench::new();
    let last = MATERIALS - 1;
    for materials in [1, 2, 3, 4, 5, 127, 4095, 4096, 4097, 4098, 4099, last - 1, last, MATERIALS] {
        for longest in [0, materials / 2, materials - 1] {
            let mut rays = vec![0xffff_fff0; MATERIALS];
            rays[..materials].fill(0);
            // (Every fifth material has a ray, fewer than the limit by time lets a call have, and one has as many as 100 groups take.)
            rays[..materials].iter_mut().step_by(5).for_each(|n| *n = 1);
            rays[longest] = 3200;
            let hit = rays[..materials].iter().filter(|&&n| n != 0).count() as u32;
            b.gpu.write_buffer(&b.rays, 0, &rays.iter().flat_map(|n: &u32| n.to_le_bytes()).collect::<Vec<_>>());
            // SAFETY: a plain question.
            let of = Hit { va: unsafe { b.rays.GetGPUVirtualAddress() }, materials: materials as u32, group: 32 };
            let got = b.held(&[[101, 1, 1], [1, hit + 1, 1]], of);
            assert_eq!(got, [[100, 1, 1], [1, hit, 1]], "{materials} materials, the most rays of number {longest}");
        }
    }
}

/// A call asks for no more materials than were hit, and for no more groups than the most rays of one fill: what is over is wrong, and is cut though it would be
/// within the limits by time. A y left from another frame is such a call.
#[test]
fn a_call_for_more_than_was_hit_is_held_to_it() {
    let mut rays = vec![0; MATERIALS];
    (0..180).for_each(|n| rays[7 + 90 * n] = 40 * (n as u32 + 1));
    let (hit, most) = (180, 7200u32.div_ceil(32));
    for (asked, got) in [
        ([31, 2000, 1], [31, hit, 1]),
        ([31, hit + 1, 1], [31, hit, 1]),
        ([most + 1, 3, 1], [most, 3, 1]),
        ([5487, 1, 1], [most, 1, 1]),
        ([u32::MAX; 3], [most, hit, 1]),
    ] {
        let b = Bench::new();
        assert_eq!(b.cut_of(&[[5, 2, 1], asked, [3, 1, 1]], &rays, 32), [[5, 2, 1], got, [3, 1, 1]], "{asked:?}");
        let cut = Cut { call: 1, asked, got, calls: 3, all: 10 + got[0] * got[1] + 3, at: AT, hit: Some([hit, 7200]) };
        assert_eq!((b.works.word(0), b.works.cut()), (1, cut), "{asked:?}");
        let said = cut.in_words();
        assert!(said.contains("180 materials were hit, the most rays of one 7200"), "{said}");
    }
    // What it could be stays, whether it is or not.
    let b = Bench::new();
    assert_eq!(b.cut_of(&[[most, hit, 1]], &rays, 32), [[most, hit, 1]]);
    assert_eq!(b.works.word(0), 0);
}

/// Where nothing was hit nothing is done, and a call that asks for nothing is left as it is.
#[test]
fn where_nothing_was_hit_nothing_is_done() {
    let b = Bench::new();
    assert_eq!(b.cut_of(&[[5, 2, 1], [0, 9, 1], [7, 0, 1]], &vec![0; MATERIALS], 32), [[0, 0, 1], [0, 9, 1], [7, 0, 1]]);
    assert_eq!((b.works.word(0), b.works.cut().got, b.works.cut().hit), (1, [0, 0, 1], Some([0, 0])));
}

/// How many rays fill a group is the engine's to say. Where it says nothing that can be, one ray is as much as a group: a limit that is too large, never too small.
#[test]
fn rays_of_a_group_that_nobody_says_make_the_limit_larger() {
    let b = Bench::new();
    let mut rays = vec![0; MATERIALS];
    rays[5] = 100;
    assert_eq!(b.cut_of(&[[100, 1, 1]], &rays, 0), [[100, 1, 1]]);
    assert_eq!(b.works.word(0), 0);
    assert_eq!(b.cut_of(&[[101, 1, 1]], &rays, 0), [[100, 1, 1]]);
    assert_eq!(b.cut_of(&[[100, 1, 1]], &rays, 64), [[2, 1, 1]]);
}

/// All calls of a table together are for as many materials as were hit: a table where that is not so is counted, though each of its calls could be and none is
/// cut. It is the first sign of a table that was not made of these counts.
#[test]
fn a_table_of_other_materials_than_were_hit_is_counted() {
    let b = Bench::new();
    let mut rays = vec![0; MATERIALS];
    (0..9).for_each(|n| rays[n] = 32);
    let other = |b: &Bench| (b.works.word(0), b.works.word(OTHERS));
    assert_eq!((b.cut_of(&[[1, 4, 1], [1, 5, 1]], &rays, 32), other(&b)), (vec![[1, 4, 1], [1, 5, 1]], (0, 0)));
    assert_eq!((b.cut_of(&[[1, 4, 1], [1, 6, 1]], &rays, 32), other(&b)), (vec![[1, 4, 1], [1, 6, 1]], (0, 1)));
    assert_eq!((b.cut_of(&[[1, 4, 1], [1, 4, 1]], &rays, 32), other(&b)), (vec![[1, 4, 1], [1, 4, 1]], (0, 2)));
    // (Where nobody knows what was hit there is nothing to hold it against.)
    assert_eq!((b.cut(&[[1, 4, 1], [1, 4, 1]]), other(&b)), (vec![[1, 4, 1], [1, 4, 1]], (0, 2)));
    // (Numbers that are far too large do not add up to the right one by beginning anew.)
    let far = Bench::new();
    assert_eq!((far.cut_of(&[[1, 1 << 31, 1], [1, 1 << 31, 1], [1, 9, 1]], &rays, 32), other(&far)), (vec![[1, 9, 1]; 3], (1, 1)));
    let hits = Hits { works: Some(Arc::new(b.works)), ..Default::default() };
    assert!(hits.line().contains("0 of them cut, 2 of them of other materials than were hit,"), "{}", hits.line());
}

/// What was hit for a table stands in a place of its own, for more tables than there are in the frames that are under way; then the places come round.
#[test]
fn each_table_has_a_note_of_its_own() {
    let b = Bench::new();
    let first = b.works.place();
    let places: std::collections::HashSet<u32> = (1..NOTES).map(|_| b.works.place()).collect();
    assert!(places.len() == NOTES as usize - 1 && !places.contains(&first) && places.iter().all(|n| *n < NOTES));
    assert_eq!(b.works.place(), first);
    // Two tables of one list, each by its own counts: the second's do not count for the first.
    let other = own_buffer(&b.gpu.device, 4 * MATERIALS as u64).expect("counts of a second kind");
    let more = own_buffer(&b.gpu.device, CALL).expect("a second table");
    let bytes = |n: usize, of: u32| (0..MATERIALS).flat_map(|m| (if m < n { of } else { 0 }).to_le_bytes()).collect::<Vec<_>>();
    b.gpu.write_buffer(&b.rays, 0, &bytes(3, 64));
    b.gpu.write_buffer(&other, 0, &bytes(5, 320));
    for table in [&b.calls, &more] {
        b.gpu.write_buffer(table, 0, &call([9, 9, 1]).iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    }
    // SAFETY: plain questions.
    let [calls, second, rays, others] = unsafe { [&b.calls, &more, &b.rays, &other].map(|buffer| buffer.GetGPUVirtualAddress()) };
    let hit = |va| Hit { va, materials: MATERIALS as u32, group: 32 };
    b.gpu.run(|list| both_parts(&b.works, list, &[((calls, AT, 1), hit(rays)), ((second, 2 * AT, 1), hit(others))]));
    let got = [&b.calls, &more].map(|table| {
        let bytes = b.gpu.read_buffer(table, 0, 12);
        [0, 4, 8].map(|at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()))
    });
    assert_eq!(got, [[2, 3, 1], [9, 5, 1]]);
}

/// The log has it once: what was asked for and what it got as soon as the card has said so, and the program as soon as that call is made again.
#[test]
fn a_cut_is_told_once_with_the_program_it_was_for() {
    let b = Bench::new();
    b.cut(&[[5, 2, 1], [57_600, 2330, 1]]);
    let hits = Hits { works: Some(Arc::new(b.works)), ..Default::default() };
    let far = || (hits.how_far.load(Relaxed), hits.asks());
    assert_eq!(far(), (NOTHING, false));
    hits.frame();
    assert_eq!(far(), (SEEN, false), "what it was may still be on its way");
    hits.called(AT + 32, || unreachable!("nobody asks yet"));
    hits.frame();
    assert_eq!(far(), (TOLD, true));
    hits.called(AT, || unreachable!("another call"));
    hits.called(AT + 32, || "cs=000000000000c0de".into());
    assert_eq!(far(), (NAMED, false));
    hits.frame();
    assert_eq!((far(), hits.line().as_str()), ((NAMED, false), "; 0 tables of calls made of what rays hit looked at, 1 of them cut, 0 of them of other materials than were hit, with 0 waits the engine did not ask for"));
    let words = Cut { call: 1, asked: [57_600, 2330, 1], got: [57_600, 17, 1], calls: 362, all: 979_210, at: AT, hit: None }.in_words();
    let said = "a call the card makes of what rays hit was held: call 1 of 362 asked for 57600 x 2330 x 1 = 134208000 groups and gets 57600 x 17 x 1 = 979200. (All calls of its table, each held by itself: 979210.)";
    assert!(words.starts_with(said) && words.contains("might have been lost"), "{words}");
    // (Its product is more than 64 bits hold.)
    let words = Cut { call: 0, asked: [u32::MAX; 3], got: [ALONG_X, 1, 1], calls: 1, all: u32::MAX, at: AT, hit: None }.in_words();
    assert!(words.contains("= 79228162458924105385300197375 groups") && words.contains("more than 4294967295"), "{words}");
    // Where there is no program of ours nothing is said, and nothing is asked.
    let none = Hits::default();
    none.frame();
    assert_eq!((none.asks(), none.line().as_str()), (false, ""));
}

/// A card that is lost in the frame of the first cut has no frame more in which the log could be told: the report on its loss has it, and says that the count
/// may be gone.
#[test]
fn the_report_on_a_lost_card_has_the_first_cut() {
    const GONE: &str = ", 0 of other materials than were hit (as far as the card's count can still be read: it may be lost with the card)";
    let b = Bench::new();
    assert_eq!(b.works.told(), "");
    b.cut(&[[5, 2, 1]]);
    b.works.looked_at.store(1, Relaxed);
    assert_eq!(b.works.told(), format!("; tables of calls made of what rays hit: 1 recorded, 0 cut{GONE}"));
    b.cut(&[[5, 2, 1], [3, 7, 7]]);
    b.cut(&[[9, 9, 9]]);
    b.works.looked_at.store(3, Relaxed);
    let first = "first call 1 of 2 asked for 3 x 7 x 7 = 147 groups and gets 3 x 7 x 1 = 21";
    assert_eq!(b.works.told(), format!("; tables of calls made of what rays hit: 3 recorded, 2 cut, {first}{GONE}"));
    // The card fell behind the count and before the words.
    // SAFETY: the words are ours, and the card is through.
    unsafe { ((b.works.words + 4) as *mut u8).write_bytes(0, 4 * (SAID - 1)) };
    assert_eq!(b.works.told(), format!("; tables of calls made of what rays hit: 3 recorded, 2 cut{GONE}"));
    // What the report asks is what the renderer made last has.
    let hits = Hits::new(&b.gpu.device);
    assert_eq!(told(), "");
    hits.works.as_ref().unwrap().looked_at.store(4, Relaxed);
    assert_eq!(told(), format!("; tables of calls made of what rays hit: 4 recorded, 0 cut{GONE}"));
    assert!(crate::render::how_far().ends_with(&told()), "{}", crate::render::how_far());
}

/// Two tables of one dispatch: each has its own number of calls and is held by itself, and the one that was cut is told.
#[test]
fn a_second_table_is_held_by_itself() {
    let b = Bench::new();
    let other = own_buffer(&b.gpu.device, CALL * 3).expect("a second table");
    let write = |buffer: &ID3D12Resource, calls: &[[u32; 3]]| {
        b.gpu.write_buffer(buffer, 0, &calls.iter().flat_map(|&g| call(g)).flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    };
    let read = |buffer: &ID3D12Resource, calls: u64| -> Vec<[u32; 3]> {
        let bytes = b.gpu.read_buffer(buffer, 0, CALL * calls);
        bytes.chunks(CALL as usize).map(|c| [0, 4, 8].map(|at| u32::from_le_bytes(c[at..at + 4].try_into().unwrap()))).collect()
    };
    let (honest, wrong) = ([[5487, 1, 1], [90, 180, 1]], [[7, 2, 1], [3, ALONG_Y + 1, 1], [1, 1, 1]]);
    write(&b.calls, &honest);
    write(&other, &wrong);
    // SAFETY: plain questions.
    let [first, second] = unsafe { [b.calls.GetGPUVirtualAddress(), other.GetGPUVirtualAddress()] };
    b.gpu.run(|list| both_parts(&b.works, list, &[((first, AT, 2), Hit::default()), ((second, 2 * AT, 3), Hit::default())]));
    assert_eq!(read(&b.calls, 2), honest);
    assert_eq!(read(&other, 3), [[7, 2, 1], [3, ALONG_Y, 1], [1, 1, 1]]);
    assert_eq!((b.works.word(0), b.works.cut().call, b.works.cut().calls, b.works.cut().at), (1, 1, 3, 2 * AT));
}

/// Both tables of one dispatch wrong: each is held, both are counted, and what is told is wholly of one of them.
#[test]
fn two_wrong_tables_are_counted_and_one_is_told() {
    both_wrong(&Gpu::software(), 20);
}

/// The same on this PC's card, where the two may run at once. Small numbers: none of the calls is made. (`LEONIDA_NATIVE_TEST_CARD=1`, `--ignored`,
/// `LEONIDA_NATIVE_TEST_ROUNDS=<n>`: other than 2,000. Without a card it passes too: what it says at its end is the proof that it ran, and on which.)
#[test]
#[ignore = "for a card"]
fn two_wrong_tables_are_counted_and_one_is_told_on_a_card() {
    let times = std::env::var("LEONIDA_NATIVE_TEST_ROUNDS").map_or(2000, |n| n.parse().unwrap());
    let Some(gpu) = Gpu::alone() else { return println!("no card: nothing ran") };
    both_wrong(&gpu, times);
    // SAFETY: plain questions.
    let card = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().unwrap();
        factory.EnumAdapterByLuid::<IDXGIAdapter1>(gpu.device.GetAdapterLuid()).and_then(|card| card.GetDesc1()).unwrap()
    };
    println!("{times} rounds on {}: both tables held, both counted, one told each time", String::from_utf16_lossy(&card.Description).trim_end_matches('\0'));
}

fn both_wrong(gpu: &Gpu, times: u32) {
    let works = Works::new(&gpu.device).expect("the program");
    let tables = [3u32, 2].map(|calls| (own_buffer(&gpu.device, CALL * u64::from(calls)).expect("a table"), calls));
    let asked = [[[7u32, 2, 1], [3, 5, 7], [1, 1, 1]].to_vec(), [[2, 2, 9], [1, 1, 1]].to_vec()];
    for (n, (buffer, _)) in tables.iter().enumerate() {
        gpu.write_buffer(buffer, 0, &asked[n].iter().flat_map(|&g| call(g)).flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    }
    let whole = [Cut { call: 1, asked: [3, 5, 7], got: [3, 5, 1], calls: 3, all: 14 + 15 + 1, at: AT, hit: None }, Cut { call: 0, asked: [2, 2, 9], got: [2, 2, 1], calls: 2, all: 4 + 1, at: 2 * AT, hit: None }];
    // (Copies, for a table that is held once is right from then on.)
    let kept = own_buffer(&gpu.device, CALL * 8).expect("copies");
    gpu.run(|list| {
        // SAFETY: an open list and live buffers.
        unsafe {
            list.CopyBufferRegion(&kept, 0, &tables[0].0, 0, CALL * 3);
            list.CopyBufferRegion(&kept, CALL * 4, &tables[1].0, 0, CALL * 2);
        }
    });
    for n in 0..times {
        // SAFETY: the words are ours, and the card is through with what was run before.
        unsafe { (works.words as *mut u8).write_bytes(0, 4 * SAID) };
        gpu.run(|list| {
            // SAFETY: an open list and live buffers; plain questions.
            unsafe {
                list.CopyBufferRegion(&tables[0].0, 0, &kept, 0, CALL * 3);
                list.CopyBufferRegion(&tables[1].0, 0, &kept, CALL * 4, CALL * 2);
                super::super::rays::barrier(list);
                let [first, second] = [0, 1].map(|n| tables[n].0.GetGPUVirtualAddress());
                both_parts(&works, list, &[((first, AT, 3), Hit::default()), ((second, 2 * AT, 2), Hit::default())]);
            }
        });
        assert_eq!(works.word(0), 2, "round {n}");
        assert!(whole.contains(&works.cut()), "round {n}: {:?}", works.cut());
    }
}

/// `LEONIDA_NATIVE_HITS_CUT=0` leaves the calls alone. (It is read once in a process: so in one of its own.)
#[test]
fn the_switch_leaves_the_calls_alone() {
    const NAME: &str = "LEONIDA_NATIVE_HITS_CUT";
    if std::env::var(NAME).is_ok() {
        println!("held: {}", makes_calls(Some(WRITES)));
        return;
    }
    for (value, held) in [("0", false), ("1", true)] {
        let mut program = std::process::Command::new(std::env::current_exe().unwrap());
        let out = program.args(["--exact", "render::hits::tests::the_switch_leaves_the_calls_alone", "--nocapture"]).env(NAME, value).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains(&format!("held: {held}")), "{value}: {said}");
    }
}

#[test]
fn the_limits_have_room_above_what_can_be() {
    // A ray for each point of the largest picture, all of them on one material.
    let most = 3840 * 2160 / A_GROUP;
    assert_eq!((most, ALONG_X / most), (259_200, 2));
    // Those of the largest table that was seen, three times over, beside a call at its limit.
    const { assert!(ALL - EACH > 3 * 19_441 && ALL / 363 < 5487) };
    // The module's table: materials beside all rays on one, of the probes (four groups for each 16 x 16 points) and with one for each point; and with 40 %.
    let room = |w: u32, h: u32| [EACH / (w / 16 * (h / 16) * 4), EACH / (w * h / A_GROUP)];
    assert_eq!([room(1920, 1080), room(2560, 1440), room(3840, 2160)], [[30, 15], [17, 8], [7, 3]]);
    assert_eq!((EACH / (most * 2 / 5), EACH / (1920 * 1080 / A_GROUP / 5)), (9, 75));
    // Two seconds on a card 3.5 times slower, up to 545 ns a group.
    assert_eq!(2_000_000_000 * 2 / 7 / u64::from(ALL), 544);
    assert!(makes_calls(Some(WRITES)) && !makes_calls(Some(WRITES + 1)) && !makes_calls(None));
}

/// Times for people: what it costs behind a table of 363 calls, on this PC's card: the whole, its parts, and with two tables. (`LEONIDA_NATIVE_TEST_CARD=1`,
/// `--ignored --nocapture`, nothing beside it.)
#[test]
#[ignore = "a measurement"]
fn what_cutting_costs() {
    const TIMES: u64 = 700;
    let Some(gpu) = Gpu::alone() else { return };
    let works = Works::new(&gpu.device).expect("the program");
    let all: Vec<u8> = (0..363u32).flat_map(|n| call([n % 90, n % 7, 1])).flat_map(|w| w.to_le_bytes()).collect();
    let tables = [0, 1].map(|_| {
        let table = own_buffer(&gpu.device, CALL * 363).expect("a table");
        gpu.write_buffer(&table, 0, &all);
        table
    });
    let times = own_buffer(&gpu.device, 16).expect("room for two times");
    // SAFETY: plain creations and questions; lists of our own, run to their end.
    unsafe {
        let mut queries: Option<ID3D12QueryHeap> = None;
        gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut queries).unwrap();
        let (queries, rate) = (queries.unwrap(), gpu.queue.GetTimestampFrequency().unwrap() as f64);
        // (As many materials with rays as the calls of this table are for together: none is cut, and nothing is said.)
        let rays = own_buffer(&gpu.device, 4 * MATERIALS as u64).expect("counts");
        gpu.write_buffer(&rays, 0, &(0..MATERIALS).flat_map(|n| (if n % 15 == 0 && n / 15 < 1086 { 2880u32 } else { 0 }).to_le_bytes()).collect::<Vec<_>>());
        let hit = Hit { va: rays.GetGPUVirtualAddress(), materials: MATERIALS as u32, group: 32 };
        let of = [Hit::default(), hit].map(|hit| tables.iter().map(|table| ((table.GetGPUVirtualAddress(), AT, 363), hit)).collect::<Vec<(Calls, Hit)>>()).map(|tables| due(&works, &tables));
        // What it is, the wait before it, how many tables, the wait behind, whether what was hit is known.
        let ways = [
            ("two waits and nothing between", true, 0, true, 0),
            ("one table, both waits", true, 1, true, 0),
            ("one table and what was hit, both waits", true, 1, true, 1),
            ("one table, the wait before it", true, 1, false, 0),
            ("one table and what was hit, the wait before it", true, 1, false, 1),
            ("one table, no wait", false, 1, false, 0),
            ("two tables, both waits", true, 2, true, 0),
            ("two tables and what was hit, both waits", true, 2, true, 1),
        ];
        for (what, before, tables, behind, known) in ways.into_iter().cycle().take(4 * ways.len()) {
            gpu.run(|list| {
                list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                for _ in 0..TIMES {
                    if known != 0 && tables != 0 {
                        works.counts(list, &of[1][..tables]);
                    }
                    if before {
                        super::super::rays::barrier(list);
                    }
                    if tables != 0 {
                        works.records(list, &of[known][..tables]);
                    }
                    if behind {
                        super::super::rays::barrier(list);
                    }
                }
                list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                list.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
            });
            let both = gpu.read_buffer(&times, 0, 16);
            let [from, to] = [0, 8].map(|at| u64::from_le_bytes(both[at..at + 8].try_into().unwrap()));
            println!("{what}: {:.2} us each", (to - from) as f64 / rate * 1e6 / TIMES as f64);
        }
    }
    assert_eq!([works.word(0), works.word(OTHERS)], [0; 2]);
}
