//! The first draw with a program alone in its host list (`crate::firstalone`), through the title's calls and down to the
//! card. Each in a process of its own, whose host is on the software device.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering::Relaxed;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;

use super::pix_table_tests::test_list;
use super::*;
use crate::barriers::MockList;
use crate::draw::tests::made_up;
use crate::firstalone::{AT_MOST, Kind};
use crate::host::pix_test_support::host_list_of;

const OURS: [&str; 2] = ["6ce785f9a3e65af2", "a5650efaef2741c6"];
/// Of the same models, without holes: the second of the two programs.
const TWIN: [&str; 2] = ["6004555f2283c316", "8f127118e842fa35"];
const ANOTHER: [&str; 2] = ["7affbd5bbaa830f3", "7c649c422f6208e4"];

/// Runs the test `name` in a process of its own: true there.
fn in_its_own_process(name: &str) -> bool {
    const CHILD: &str = "LEONIDA_TEST_ALONE_CHILD";
    if crate::cardwrite::tests::software_adapter().is_none() {
        eprintln!("no software device: not tried");
        return false;
    }
    if std::env::var_os(CHILD).is_some() {
        crate::host::ON_SOFTWARE.store(true, Relaxed);
        // (As the game's start does; there is no folder of them beside a test.)
        crate::shader_replace::open().expect("the replacements");
        return true;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("list::alone_tests::{name}"), "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].map(|text| String::from_utf8_lossy(&text).into_owned()).concat();
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
    false
}

/// What a host list was given.
struct Given {
    alone: bool,
    calls: Vec<Vec<u8>>,
}

fn name(call: &[u8]) -> &str {
    std::str::from_utf8(call.split(|&b| b == 0).next().unwrap()).unwrap()
}

impl Given {
    fn groups(&self) -> Vec<u64> {
        let first = |call: &Vec<u8>| u64::from_le_bytes(call["DispatchMesh".len() + 1..][..8].try_into().unwrap());
        self.calls.iter().filter(|call| name(call) == "DispatchMesh").map(first).collect()
    }

    fn count(&self, what: &str) -> usize {
        self.calls.iter().filter(|call| name(call) == what).count()
    }

    /// What each draw finds set: the last call of each kind before it, in this list.
    fn found(&self) -> Vec<BTreeMap<String, Vec<u8>>> {
        let (mut set, mut found) = (BTreeMap::new(), Vec::new());
        for call in &self.calls {
            match name(call) {
                "DispatchMesh" => found.push(set.clone()),
                state if ["RSSet", "OMSet", "IASet", "SetPipelineState", "SetGraphics", "SetDescriptor"].iter().any(|s| state.starts_with(s)) => {
                    set.insert(state.to_owned(), call.clone());
                }
                _ => {}
            }
        }
        found
    }
}

/// How the draws are recorded.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// By the title's call, on an RTX 50 (with host lists of the test's) or on another card.
    Call { rtx_50: bool },
    /// Straight into the host list, as with no such thing.
    Straight,
}

/// A recording: some state, then `draws` (the pipeline among `titles`, and the groups), with state set between them and a
/// query of the title's open all along. The host lists it came to, and what the query was told.
fn recorded(how: How, titles: &[This], draws: &[(usize, u32)], ran: bool) -> (Vec<Given>, (u64, u64)) {
    crate::firstalone::TEST_ON.set(Some(how == How::Call { rtx_50: true }));
    let mocks = RefCell::new(Vec::new());
    let fresh = || {
        let mock = MockList::new();
        let (list, list7) = mock.lists();
        mocks.borrow_mut().push(mock);
        Some(host_list_of(list, list7))
    };
    let mut list = test_list(fresh().unwrap());
    let this: This = std::ptr::from_mut::<List>(&mut *list).cast();
    let view = |x: f32| D3D12_VIEWPORT { TopLeftX: x, Width: 640.0, Height: 360.0, MaxDepth: 1.0, ..Default::default() };
    state::viewports(this, 2, [view(1.0), view(2.0)].as_ptr());
    state::scissors(this, 1, &RECT { left: 3, top: 4, right: 500, bottom: 300 });
    state::blend_factor(this, &[0.25, 0.5, 0.75, 1.0]);
    state::depth_bounds(this, 0.125, 0.875);
    crate::query::open_for_a_test(list.host.as_ref().unwrap());
    for (n, &(title, groups)) in draws.iter().enumerate() {
        set_pipeline(this, titles[title]);
        state::stencil_ref(this, 0x40 + n as u32);
        match how {
            How::Call { rtx_50: true } => mesh_draw_with(this, Kind::Direct(groups), |list, s| s.dispatch_mesh(list, groups), fresh),
            How::Call { rtx_50: false } => state::dispatch_mesh(this, groups, 1, 1),
            How::Straight => with_state(this, |list, s| s.dispatch_mesh(list, groups)),
        }
    }
    let told = crate::query::told_for_a_test(list.host.as_ref().unwrap());
    let hosts: Vec<_> = list.earlier.drain(..).map(|part| part.host).chain(list.host.take()).collect();
    let alone: Vec<bool> = hosts.iter().map(|host| host.is_alone()).collect();
    for alone in hosts.iter().filter_map(|host| host.takes_alone()) {
        if ran {
            alone.ran(Default::default());
        }
    }
    drop(hosts);
    drop(list);
    let given = mocks.into_inner().iter().zip(alone).map(|(mock, alone)| Given { alone, calls: mock.taken() }).collect();
    (given, told)
}

/// A title pipeline of `programs`, which read nothing.
fn title(key: &str, programs: [&str; 2]) -> This {
    let mut made = made_up(&programs).expect("the software device");
    for (stage, (kind, hash)) in made.stages.iter_mut().zip([("mesh", programs[0]), ("pixel", programs[1])]) {
        stage.shader = crate::pipeline::translated_shader_for_test(kind, hash);
    }
    crate::pipeline::made_title_pipeline_for_test(key, None, made)
}

/// Two of them, made of `OURS` and of `ANOTHER`.
fn titles(keys: [&str; 2]) -> [This; 2] {
    [title(keys[0], OURS), title(keys[1], ANOTHER)]
}

fn groups(given: &[Given]) -> Vec<(bool, Vec<u64>)> {
    given.iter().map(|given| (given.alone, given.groups())).collect()
}

#[test]
fn the_first_draw_has_a_host_list_of_its_own_and_every_draw_finds_what_it_did() {
    if !in_its_own_process("the_first_draw_has_a_host_list_of_its_own_and_every_draw_finds_what_it_did") {
        return;
    }
    let made = titles(["0123456789abcdef0123456789abc101", "0123456789abcdef0123456789abc102"]);
    let draws = [(1, 5), (0, 7), (0, 3), (1, 2)];
    let (as_ever, told) = recorded(How::Straight, &made, &draws, false);
    assert_eq!(groups(&as_ever), [(false, vec![5, 7, 3, 2])]);
    assert_eq!(told, (4, 4));

    // On another card: the same calls, to the byte.
    let (elsewhere, _) = recorded(How::Call { rtx_50: false }, &made, &draws, false);
    assert_eq!(elsewhere.len(), 1);
    assert!(elsewhere[0].calls == as_ever[0].calls);

    let (here, told_here) = recorded(How::Call { rtx_50: true }, &made, &draws, false);
    assert_eq!(groups(&here), [(false, vec![5]), (true, vec![7]), (false, vec![3, 2])]);
    assert_eq!(told_here, told, "the title's query");
    let found = |given: &[Given]| given.iter().flat_map(Given::found).collect::<Vec<_>>();
    let (then, now) = (found(&as_ever), found(&here));
    assert!(then[0].len() >= 6, "{:?}", then[0].keys());
    for (n, (then, now)) in then.iter().zip(&now).enumerate() {
        // (A new host list says that there are no targets; one that had none set says nothing of them.)
        let but_targets = |set: &BTreeMap<String, Vec<u8>>| {
            let mut set = set.clone();
            set.remove("OMSetRenderTargets");
            set
        };
        assert_eq!(but_targets(now), but_targets(then), "draw {n}");
    }
    // A barrier on each side of it, and none more anywhere.
    let barriers: Vec<usize> = here.iter().map(|given| given.count("Barrier")).collect();
    assert_eq!(barriers, [as_ever[0].count("Barrier"), 2, 0]);
    let own: Vec<&str> = here[1].calls.iter().map(|call| name(call)).filter(|call| ["Barrier", "DispatchMesh"].contains(call)).collect();
    assert_eq!(own, ["Barrier", "DispatchMesh", "Barrier"]);
    assert!(here[..2].iter().all(|given| given.count("Close") == 1));

    // That list has not run: the first draw of the next recording goes alone too, with nothing before it here.
    let (next, _) = recorded(How::Call { rtx_50: true }, &made, &draws[1..], true);
    assert_eq!(groups(&next), [(true, vec![7]), (false, vec![3, 2])]);
    // Now it has.
    let (after, _) = recorded(How::Call { rtx_50: true }, &made, &draws, true);
    assert!(after.len() == 1 && after[0].calls == as_ever[0].calls);
    // A pipeline made anew of the same programs has a first draw of its own.
    let anew = titles(["0123456789abcdef0123456789abc103", "0123456789abcdef0123456789abc104"]);
    let (again, _) = recorded(How::Call { rtx_50: true }, &anew, &draws, true);
    assert_eq!(groups(&again), [(false, vec![5]), (true, vec![7]), (false, vec![3, 2])]);
}

/// Two of the title's pipelines are new in one list, one of each program: each has a host list of its own.
#[test]
fn each_of_the_two_programs_has_a_host_list_of_its_own() {
    if !in_its_own_process("each_of_the_two_programs_has_a_host_list_of_its_own") {
        return;
    }
    let made =
        [title("0123456789abcdef0123456789abc107", OURS), title("0123456789abcdef0123456789abc108", TWIN), title("0123456789abcdef0123456789abc109", ANOTHER)];
    let (here, _) = recorded(How::Call { rtx_50: true }, &made, &[(2, 5), (1, 4), (0, 7), (2, 6), (1, 3)], true);
    assert_eq!(groups(&here), [(false, vec![5]), (true, vec![4]), (true, vec![7]), (false, vec![6, 3])]);
}

/// Without another host list to be had the draw stays where it is, and the list is no such one.
#[test]
fn a_first_draw_with_no_list_to_go_to_is_drawn_all_the_same() {
    if !in_its_own_process("a_first_draw_with_no_list_to_go_to_is_drawn_all_the_same") {
        return;
    }
    let made = titles(["0123456789abcdef0123456789abc105", "0123456789abcdef0123456789abc106"]);
    crate::firstalone::TEST_ON.set(Some(true));
    let mock = MockList::new();
    let (own, own7) = mock.lists();
    let mut list = test_list(host_list_of(own, own7));
    let this: This = std::ptr::from_mut::<List>(&mut *list).cast();
    for (title, groups) in [(1, 5), (0, 7)] {
        set_pipeline(this, made[title]);
        mesh_draw_with(this, Kind::Direct(groups), |list, s| s.dispatch_mesh(list, groups), || None);
    }
    assert!(list.earlier.is_empty() && !list.host.as_ref().unwrap().is_alone());
    drop(list);
    assert_eq!(Given { alone: false, calls: mock.taken() }.groups(), [5, 7]);
}

/// Three lists of one submission, the second with such a draw: the card has done the first before it is sent, and it before
/// the third; and each finds what the one before it wrote.
#[test]
fn the_card_does_nothing_else_beside_such_a_list() {
    if !in_its_own_process("the_card_does_nothing_else_beside_such_a_list") {
        return;
    }
    const BYTES: u64 = 32 << 20;
    let host = crate::host::host().expect("the software device");
    let buffer = || host.uav_buffer(crate::hostmem::Pool::Textures, BYTES).expect("a buffer");
    let (first, second) = (buffer(), buffer());
    let mut back: Option<ID3D12Resource> = None;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
    // SAFETY: plain calls with a valid out pointer.
    let shape = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..unsafe { first.GetDesc() } };
    unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &shape, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back) }
        .expect("a buffer to read");
    let back = back.unwrap();
    let sent = |number: u32, alone: bool| {
        let lists: Vec<Detached> = (0..3)
            .map(|n| {
                let mut list = host.new_list().expect("a list");
                list.mark_title();
                crate::barriers::everything(&list);
                // SAFETY: open lists and live buffers, the ranges inside them.
                unsafe {
                    match n {
                        0 => {
                            // (Long enough to be seen under way.)
                            for _ in 0..40 {
                                list.list.CopyBufferRegion(&first, 0, &second, 0, BYTES);
                            }
                            let to = first.GetGPUVirtualAddress() + BYTES - 4;
                            list.list.write_immediate(&[D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: to, Value: number }]);
                        }
                        1 => list.list.CopyBufferRegion(&second, 0, &first, 0, BYTES),
                        _ => list.list.CopyBufferRegion(&back, 0, &second, 0, BYTES),
                    }
                }
                crate::barriers::everything(&list);
                if n == 1 && alone {
                    list.runs_alone(crate::firstalone::Alone::for_a_test());
                }
                list.close();
                Detached { host: list, _uploads: Vec::new(), _state: None }
            })
            .collect();
        let before = crate::host::submissions().0;
        crate::firstalone::SEEN.lock().unwrap().clear();
        host.execute_late(lists, vec![0, 1, 2], crate::queues::GRAPHICS, [0; 2]);
        let seen = std::mem::take(&mut *crate::firstalone::SEEN.lock().unwrap());
        let went = crate::host::submissions().0 - before;
        crate::host::settle_for_fence();
        let mut data = std::ptr::null_mut();
        // SAFETY: the copies are done; the last dword is inside the buffer.
        let read = unsafe {
            back.Map(0, None, Some(&mut data)).unwrap();
            let read = data.cast::<u8>().add(BYTES as usize - 4).cast::<u32>().read_unaligned();
            back.Unmap(0, None);
            read
        };
        assert_eq!(read, number, "alone {alone}");
        (went, seen.into_iter().map(|(started, finished)| (started - before, finished - before)).collect::<Vec<_>>())
    };
    assert_eq!(sent(7, false), (1, vec![]), "one submission, as ever");
    // Idle with the first done, then with the second; and the report of a lost card would say so.
    crate::firstalone::TEST_ON.set(Some(true));
    let said = || crate::firstalone::said().expect("said where it is on");
    assert!(said().ends_with("came through with all 0"), "{}", said());
    assert_eq!(sent(11, true), (3, vec![(1, 1), (2, 2)]));
    assert!(said().ends_with("came through with all 1"), "{}", said());
    let next = crate::firstalone::Alone::for_a_test();
    for (idle, how) in [(false, "SENT PERHAPS NOT ALONE"), (true, "SENT ALONE")] {
        next.goes(idle);
        assert!(said().contains(&format!("came through with 1; {how} ")) && said().ends_with("not known to be done: a test's (1 group)"), "{}", said());
    }
    next.ran(Default::default());
    assert!(said().ends_with("came through with all 2"), "{}", said());
    crate::firstalone::TEST_ON.set(Some(false));
    assert_eq!(crate::firstalone::said(), None);
    assert_eq!(sent(13, false), (1, vec![]));
    assert!(!crate::firstalone::any(), "none is left");
}

/// A list that copies 32 MB so many `times`, with such a draw.
fn long_one(host: &crate::host::Host, buffers: &[ID3D12Resource; 2], times: u32) -> Detached {
    let mut list = host.new_list().expect("a list");
    list.mark_title();
    crate::barriers::everything(&list);
    for _ in 0..times {
        // SAFETY: an open list and live buffers of that size.
        unsafe { list.list.CopyBufferRegion(&buffers[0], 0, &buffers[1], 0, 32 << 20) };
    }
    crate::barriers::everything(&list);
    list.runs_alone(crate::firstalone::Alone::for_a_test());
    list.close();
    Detached { host: list, _uploads: Vec::new(), _state: None }
}

fn two_buffers(host: &crate::host::Host) -> [ID3D12Resource; 2] {
    std::array::from_fn(|_| host.uav_buffer(crate::hostmem::Pool::Textures, 32 << 20).expect("a buffer"))
}

/// The queue for compute is never free again: of a submission with five such lists and of the two behind it three in all wait
/// for it, and each list is sent and has run.
#[test]
fn a_queue_that_is_never_free_costs_three_waits_in_all() {
    if !in_its_own_process("a_queue_that_is_never_free_costs_three_waits_in_all") {
        return;
    }
    let host = crate::host::host().expect("the software device");
    let buffers = two_buffers(host);
    // SAFETY: a plain creation.
    let never: ID3D12Fence = unsafe { host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
    host.compute_waits_for(&never);
    let began = std::time::Instant::now();
    for (lists, waited) in [(1, 1), (5, 2), (1, 0)] {
        let before = crate::host::submissions().0;
        crate::firstalone::SEEN.lock().unwrap().clear();
        let sent = (0..lists).map(|_| long_one(host, &buffers, 1)).collect();
        host.execute_late(sent, (0..lists).collect(), crate::queues::GRAPHICS, [0; 2]);
        // (Each such wait is seen twice: before the list and behind it.)
        let seen = crate::firstalone::SEEN.lock().unwrap().len();
        assert_eq!((seen, crate::host::submissions().0 - before), (waited * 2, lists as u64), "{lists} lists");
    }
    assert!(began.elapsed() >= AT_MOST * 3 && crate::firstalone::given_up());
    crate::host::settle_for_fence();
    assert_eq!(crate::host::submissions().0, crate::host::submissions().1, "all have run");
    // SAFETY: a live fence. (The queue is let go before the process ends.)
    unsafe { never.Signal(1) }.expect("a signal");
}

/// The card is lost before the list with such a draw is sent, with it, and behind it: the report of the loss names the draw
/// when the card was lost with it, and only then. The device is the software card's, in a process of its own, and no other
/// is ever taken away here.
#[test]
fn the_report_of_a_lost_card_names_the_draw_it_was_lost_with_alone() {
    use crate::cardwrite::tests::{loses_the_real_one, software_adapter, take_away};
    const CHILD: &str = "LEONIDA_TEST_ALONE_LOSES";
    const REAL: &str = "LEONIDA_TEST_LOSES_THE_CARD";
    if let Some(when) = std::env::var_os(CHILD) {
        assert!(!loses_the_real_one(), "never a real card");
        crate::host::on_failure(|_| {
            // (The report of a lost card itself, not what is to stand in it.)
            eprintln!("reported: {}", crate::host::removal_context());
            std::process::exit(41)
        });
        crate::host::ON_SOFTWARE.store(true, Relaxed);
        crate::shader_replace::open().expect("the replacements");
        let host = crate::host::host().expect("the software device");
        let buffers = two_buffers(host);
        let send = |list| host.execute_late(vec![list], vec![0], crate::queues::GRAPHICS, [0; 2]);
        let sent = || crate::firstalone::said().is_some_and(|said| said.contains("SENT"));
        if when == "with" {
            std::thread::spawn(move || {
                while !sent() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                // (It is prepared and handed to the card by then, and has seconds of work.)
                std::thread::sleep(std::time::Duration::from_millis(300));
                eprintln!("taken away, sent {}", sent());
                take_away(&host.device);
            });
            send(long_one(host, &buffers, 4000));
        } else {
            if when == "behind" {
                send(long_one(host, &buffers, 1));
            }
            // (Recorded before: a device that is gone makes no list.)
            let last = long_one(host, &buffers, 1);
            take_away(&host.device);
            send(last);
        }
        crate::host::settle_for_fence();
        crate::host::fail(format_args!("the loss was not found"));
    }
    if software_adapter().is_none() {
        eprintln!("no software device: not tried");
        return;
    }
    for (when, says) in [
        ("before", "came through with all 0"),
        ("with", "came through with 0; SENT ALONE"),
        ("behind", "came through with all 1"),
    ] {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "list::alone_tests::the_report_of_a_lost_card_names_the_draw_it_was_lost_with_alone", "--nocapture"])
            .envs([(CHILD, when), ("LEONIDA_FIRST_DRAW_ALONE", "1")])
            .env_remove(REAL)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(41), "{when}: {said}");
        let told: Vec<&str> = said.lines().filter(|line| line.starts_with("reported: ")).collect();
        assert!(matches!(told[..], [one] if one.contains(says)), "{when}: {told:?}\n{said}");
        assert_eq!(said.contains("taken away, sent true"), when == "with", "{said}");
    }
}
