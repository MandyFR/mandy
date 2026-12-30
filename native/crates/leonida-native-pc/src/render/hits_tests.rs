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
}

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
        Bench { gpu, works, calls }
    }

    /// What becomes of these. (The one behind them is nobody's, and stays.)
    fn cut(&self, asked: &[[u32; 3]]) -> Vec<[u32; 3]> {
        let mut all: Vec<Call> = asked.iter().map(|&g| call(g)).collect();
        all.push([u32::MAX; 8]);
        self.gpu.write_buffer(&self.calls, 0, &all.iter().flatten().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        // SAFETY: a plain question.
        let va = unsafe { self.calls.GetGPUVirtualAddress() };
        self.gpu.run(|list| self.works.records(list, &[(va, AT, asked.len() as u32)]));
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
        [57_600, 140, 1],
        [112_224, 1, 1],
        [259_200, 3, 1],
        [1, ALONG_Y, 1],
        [0, 0, 1],
        [u32::MAX, 0, 1],
        [0, u32::MAX, u32::MAX],
        [7, 7, 0],
    ];
    assert_eq!(b.cut(&honest), honest);
    for most in [[ALONG_X, EACH / ALONG_X, 1], [EACH / ALONG_Y, ALONG_Y, 1]] {
        let all = [most, [1 << 10, 1 << 10, 1]];
        assert_eq!((b.cut(&all), most[0] * most[1], EACH + (1 << 20)), (all.to_vec(), EACH, ALL));
    }
    // As many as there can be, of which each thread of the program has some.
    for count in [1, 63, 64, 65, 362, CALLS as usize] {
        let all: Vec<[u32; 3]> = (0..count as u32).map(|n| [n % 90, n % 7, 1]).collect();
        assert_eq!(b.cut(&all), all, "{count}");
    }
    assert_eq!(b.told(), [0; SAID]);
}

/// A call of 134 million groups, and others that cannot be, get what there can be at the most, and those beside them stay.
#[test]
fn a_call_that_cannot_be_is_cut_and_told_of() {
    for (asked, got) in [
        ([57_600, 2330, 1], [57_600, 145, 1]),
        ([1, 16_385, 1], [1, ALONG_Y, 1]),
        ([u32::MAX, 1, 1], [ALONG_X, 1, 1]),
        ([u32::MAX; 3], [ALONG_X, 16, 1]),
        // (Its product would be nought in 32 bits.)
        ([1 << 16, 1 << 16, 1], [1 << 16, 128, 1]),
        ([2, 2, 7], [2, 2, 1]),
    ] {
        let b = Bench::new();
        assert_eq!(b.cut(&[[5, 2, 1], asked, [4803, 1, 1]]), [[5, 2, 1], got, [4803, 1, 1]], "{asked:?}");
        let cut = Cut { call: 1, asked, got, calls: 3, all: 10 + got[0] * got[1] + 4803, at: AT };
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
    let mut asked = vec![[1000, 1000, 1]; 362];
    (asked[3], asked[7]) = ([3, 5, 1], [2000, 1000, 1]);
    let mut want = vec![[1000, share / 1000, 1]; 362];
    (want[3], want[7]) = ([3, 5, 1], [2000, share / 2000, 1]);
    assert_eq!(b.cut(&asked), want);
    assert!(want.iter().map(|g| g[0] * g[1]).sum::<u32>() <= ALL);
    // (The largest stands for them.)
    assert_eq!(b.works.cut(), Cut { call: 7, asked: asked[7], got: want[7], calls: 362, all: 362_000_015, at: AT });
    // More than 32 bits hold.
    let b = Bench::new();
    let got = b.cut(&vec![[u32::MAX, u32::MAX, 1]; CALLS as usize]);
    assert!(got.iter().all(|g| *g == [ALL / CALLS as u32, 1, 1]), "{:?}", got[0]);
    assert_eq!(b.works.cut().all, u32::MAX);
}

/// The log has it once: what was asked for and what it got as soon as the card has said so, and the program as soon as that call is made again.
#[test]
fn a_cut_is_told_once_with_the_program_it_was_for() {
    let b = Bench::new();
    b.cut(&[[5, 2, 1], [57_600, 2330, 1]]);
    let hits = Hits { works: Some(b.works), ..Default::default() };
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
    assert_eq!((far(), hits.line().as_str()), ((NAMED, false), "; 1 tables of calls made of what rays hit were cut"));
    let words = Cut { call: 1, asked: [57_600, 2330, 1], got: [57_600, 145, 1], calls: 362, all: 8_352_010, at: AT }.in_words();
    assert!(words.starts_with("what rays hit asked the card for more work than there can be: call 1 of 362 for 57600 x 2330 x 1 groups, 8352010 for all of them; it gets 57600 x 145 x 1."), "{words}");
    // Where there is no program of ours nothing is said, and nothing is asked.
    let none = Hits::default();
    none.frame();
    assert_eq!((none.asks(), none.line().as_str()), (false, ""));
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
    b.gpu.run(|list| b.works.records(list, &[(first, AT, 2), (second, 2 * AT, 3)]));
    assert_eq!(read(&b.calls, 2), honest);
    assert_eq!(read(&other, 3), [[7, 2, 1], [3, ALONG_Y, 1], [1, 1, 1]]);
    assert_eq!((b.works.word(0), b.works.cut().call, b.works.cut().calls, b.works.cut().at), (1, 1, 3, 2 * AT));
}

#[test]
fn the_limits_have_room_above_what_can_be() {
    // A ray for each point of the largest picture, all of them on one material.
    let most = 3840 * 2160 / A_GROUP;
    assert_eq!((most, ALONG_X / most), (259_200, 2));
    assert!(makes_calls(Some(WRITES)) && !makes_calls(Some(WRITES + 1)) && !makes_calls(None));
}

/// Times for people: what it costs behind a table of 363 calls, on this PC's card. (`LEONIDA_NATIVE_TEST_CARD=1`, `--ignored --nocapture`, nothing beside it.)
#[test]
#[ignore = "a measurement"]
fn what_cutting_costs() {
    const TIMES: u64 = 700;
    let Some(gpu) = Gpu::alone() else { return };
    let works = Works::new(&gpu.device).expect("the program");
    let table = own_buffer(&gpu.device, CALL * 363).expect("a table");
    let all: Vec<u8> = (0..363u32).flat_map(|n| call([n % 90, n % 7, 1])).flat_map(|w| w.to_le_bytes()).collect();
    gpu.write_buffer(&table, 0, &all);
    let times = own_buffer(&gpu.device, 16).expect("room for two times");
    // SAFETY: plain creations and questions; lists of our own, run to their end.
    unsafe {
        let mut queries: Option<ID3D12QueryHeap> = None;
        gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut queries).unwrap();
        let (queries, rate, va) = (queries.unwrap(), gpu.queue.GetTimestampFrequency().unwrap() as f64, table.GetGPUVirtualAddress());
        for (what, ours) in [("two waits", false), ("the cut, with its two waits", true)].into_iter().cycle().take(8) {
            gpu.run(|list| {
                list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                for _ in 0..TIMES {
                    if ours {
                        works.records(list, &[(va, AT, 363)]);
                    } else {
                        super::super::rays::barrier(list);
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
    assert_eq!(works.word(0), 0);
}
