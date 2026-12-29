use std::collections::BTreeSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
use windows::core::{PCWSTR, Ref, Result};

use super::super::cvv;
use super::super::testgpu::{Gpu, committed};
use super::*;

const MIB: u64 = 1 << 20;
const PAGE: u64 = 64 << 10;

/// Books of this test's own, for everything its thread makes from here on.
pub(crate) fn own_books() -> &'static Books {
    let books: &'static Books = Box::leak(Box::new(Books::new()));
    TEST_BOOKS.set(Some(books));
    books
}

fn heap(device: &ID3D12Device, bytes: u64) -> ID3D12Heap {
    let desc = D3D12_HEAP_DESC { SizeInBytes: bytes, Properties: cvv::ORDINARY, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, ..Default::default() };
    let mut made = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateHeap(&desc, &mut made) }.expect("a heap");
    made.expect("a heap")
}

fn views_of(device: &ID3D12Device, count: u32, flags: D3D12_DESCRIPTOR_HEAP_FLAGS) -> ID3D12DescriptorHeap {
    let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: count, Flags: flags, NodeMask: 0 };
    // SAFETY: a plain creation.
    unsafe { device.CreateDescriptorHeap(&desc) }.expect("a descriptor heap")
}

fn of_all(books: &Books) -> [[u64; 3]; KINDS] {
    books.there.each_ref().map(|kind| kind.each_ref().map(|n| n.load(Relaxed)))
}

/// Who made the card.
fn maker(device: &ID3D12Device) -> u32 {
    // SAFETY: plain questions.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("a factory");
        factory.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid()).and_then(|card| card.GetDesc1()).expect("the card").VendorId
    }
}

/// What Windows says of this process and a card: beside it. `None`: it has no memory of its own.
fn beside_of(device: &ID3D12Device) -> Option<u64> {
    let (mut kind, mut said) = (D3D12_FEATURE_DATA_ARCHITECTURE::default(), DXGI_QUERY_VIDEO_MEMORY_INFO::default());
    // SAFETY: plain questions, with structures of the kind each takes.
    unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_ARCHITECTURE, (&raw mut kind).cast(), size_of_val(&kind) as u32).expect("an answer");
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("a factory");
        let card: IDXGIAdapter3 = factory.EnumAdapterByLuid(device.GetAdapterLuid()).expect("the card");
        card.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut said).expect("an answer");
    }
    (!kind.UMA.as_bool()).then_some(said.CurrentUsage)
}

/// An object of Direct3D's for the tests without a card: it keeps what is hung on it, says no, or says yes and keeps nothing.
#[implement(ID3D12Object)]
struct Thing {
    how: How,
    kept: Mutex<Option<IUnknown>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    Keeps,
    SaysNo,
    Forgets,
}

impl ID3D12Object_Impl for Thing_Impl {
    fn GetPrivateData(&self, _: *const GUID, _: *mut u32, _: *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetPrivateData(&self, _: *const GUID, _: u32, _: *const c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetPrivateDataInterface(&self, guid: *const GUID, data: Ref<IUnknown>) -> Result<()> {
        // SAFETY: the caller's number.
        assert_eq!(unsafe { *guid }, TAG);
        match self.how {
            How::Keeps => *self.kept.lock().unwrap() = data.as_ref().cloned(),
            How::SaysNo => return Err(E_NOTIMPL.into()),
            How::Forgets => {}
        }
        Ok(())
    }
    fn SetName(&self, _: &PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

fn thing(how: How) -> ID3D12Object {
    Thing { how, kept: Mutex::new(None) }.into()
}

/// What needs no card: a thing counts with its bytes in whole pages, as what it was called last, until nobody has it, on whatever thread that is.
#[test]
fn a_thing_is_counted_without_a_card_too() {
    let books = own_books();
    let (one, two) = (thing(How::Keeps), thing(How::Keeps));
    counted(Kind::Kept, &one, 3 * PAGE);
    counted(Kind::Kept, &two, PAGE + 1);
    assert_eq!(books.of(Kind::Kept), [2, 5 * PAGE, 0]);
    counted(Kind::KeptShown, &one, 3 * PAGE);
    counted(Kind::KeptShown, &one, 3 * PAGE);
    assert_eq!([books.of(Kind::Kept), books.of(Kind::KeptShown)], [[1, 2 * PAGE, 0], [1, 3 * PAGE, 0]]);
    let again = one.clone();
    drop(one);
    assert_eq!(books.of(Kind::KeptShown), [1, 3 * PAGE, 0], "somebody still has it");
    std::thread::spawn(move || drop((again, two))).join().unwrap();
    assert_eq!((of_all(books), books.refused.load(Relaxed)), ([[0; 3]; KINDS], 0));
}

/// What does not take the mark is not counted, and the log says how many those are: else they would pass for the driver's.
#[test]
fn what_does_not_take_the_mark_is_told_of() {
    let books = own_books();
    let all = [How::SaysNo, How::Forgets, How::Keeps].map(thing);
    all.iter().for_each(|one| counted(Kind::Written, one, PAGE));
    assert_eq!((books.of(Kind::Written), books.refused.load(Relaxed)), ([1, PAGE, 0], 2));
    let line = said(Some(30 * MIB), books);
    assert!(line.ends_with(" (0 MiB). 2 things of ours could not be counted: they are in the rest, here or on the card"), "{line}");
    assert!(!said(Some(30 * MIB), &Books::new()).contains("could not be counted"));
}

#[test]
fn a_piece_that_is_shown_is_told_apart_by_whether_it_stayed_in_reach() {
    assert_eq!([Kind::of_shown(false), Kind::of_shown(true)], [Kind::Shown, Kind::KeptShown]);
}

/// Windows' three numbers, each in its place.
#[test]
fn the_line_has_what_windows_counts_beside_the_card() {
    let line = line_of(Some([7000 * MIB, 6030 * MIB, 4900 * MIB]), &with(&[(Kind::Written, [1, 900 * MIB, 0])]));
    assert!(line.starts_with("beside the card: 4900 MiB as Windows counts. ") && line.contains("(the driver's, a library's or unknown): 4000 MiB"), "{line}");
}

#[test]
fn what_is_made_counts_until_it_goes() {
    let Some(gpu) = Gpu::get() else { return };
    let (books, d) = (own_books(), &gpu.device);
    let a_heap = heap(d, 3 * PAGE);
    counted(Kind::Written, &a_heap, 3 * PAGE);
    assert_eq!(books.of(Kind::Written), [1, 3 * PAGE, 0], "a heap");
    // (A buffer of its own takes whole pages. One on the card is none of these.)
    let [up, back, on_card] = [D3D12_HEAP_TYPE_UPLOAD, D3D12_HEAP_TYPE_READBACK, D3D12_HEAP_TYPE_DEFAULT].map(|kind| {
        let made = committed(d, kind, 1000, D3D12_RESOURCE_FLAG_NONE);
        buffer(kind, &made, 1000);
        made
    });
    assert_eq!([books.of(Kind::Copies), books.of(Kind::ReadBack)], [[1, PAGE, 0]; 2], "a buffer");
    // SAFETY: plain creations.
    let (allocator, list) = unsafe {
        let allocator: ID3D12CommandAllocator = d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
        let list: ID3D12GraphicsCommandList = d.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).expect("a list");
        (allocator, list)
    };
    recording(&allocator, &list);
    assert_eq!([books.of(Kind::Allocators), books.of(Kind::Lists)], [[1, 0, 0]; 2], "a list");
    let state = super::super::screen::draws_nothing(d).expect("a pipeline");
    assert_eq!(books.of(Kind::Pipelines), [1, 0, 0], "a pipeline");
    let (seen, unseen) = (views_of(d, 100, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE), views_of(d, 7, D3D12_DESCRIPTOR_HEAP_FLAG_NONE));
    views(d, &seen);
    views(d, &unseen);
    // SAFETY: a plain question.
    let each = u64::from(unsafe { d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) });
    assert_eq!([books.of(Kind::Seen), books.of(Kind::Unseen)], [[1, 100 * each, 100], [1, 7 * each, 7]], "descriptor heaps");

    // It counts as long as anybody has it, and goes from the books on whatever thread it goes.
    let other = a_heap.clone();
    drop(a_heap);
    assert_eq!(books.of(Kind::Written), [1, 3 * PAGE, 0]);
    std::thread::spawn(move || drop(other)).join().unwrap();
    assert_eq!(books.of(Kind::Written), [0; 3]);
    drop((up, back, on_card, list, allocator, state, seen, unseen));
    assert_eq!(of_all(books), [[0; 3]; KINDS], "nothing is left when all of it is gone");
}

#[test]
fn a_thing_counts_once_and_as_what_it_was_called_last() {
    let Some(gpu) = Gpu::get() else { return };
    let (books, heap) = (own_books(), heap(&gpu.device, PAGE));
    counted(Kind::Kept, &heap, PAGE);
    counted(Kind::Kept, &heap, PAGE);
    assert_eq!(books.of(Kind::Kept), [1, PAGE, 0]);
    counted(Kind::Shown, &heap, PAGE);
    assert_eq!([books.of(Kind::Kept), books.of(Kind::Shown)], [[0; 3], [1, PAGE, 0]]);
    drop(heap);
    assert_eq!(of_all(books), [[0; 3]; KINDS]);
}

#[test]
fn what_is_not_ours_is_never_below_nought() {
    assert_eq!([rest(10, 4), rest(4, 4), rest(4, 10), rest(0, u64::MAX)], [Some(6), Some(0), None, None]);
}

/// Books with these numbers in them.
fn with(all: &[(Kind, [u64; 3])]) -> Books {
    let books = Books::new();
    for (kind, numbers) in all {
        books.there[*kind as usize].iter().zip(numbers).for_each(|(n, to)| n.store(*to, Relaxed));
    }
    books
}

#[test]
fn the_line_names_every_kind_the_sum_and_what_is_not_ours() {
    let all = [
        (Kind::Shown, [30, 385 * MIB, 0]),
        (Kind::KeptShown, [63, 900 * MIB, 0]),
        (Kind::Kept, [12, 700 * MIB, 0]),
        (Kind::Written, [3, 96 * MIB + 1, 0]),
        (Kind::Buffers, [2, 16 * MIB, 0]),
        (Kind::Textures, [1, 54 * MIB, 0]),
        (Kind::Asleep, [2, 10 * MIB, 0]),
        (Kind::Snapshots, [65, 1040 * MIB, 0]),
        (Kind::Copies, [6, 48 * MIB, 0]),
        (Kind::ReadBack, [9, 3 * MIB, 0]),
        (Kind::Allocators, [214, 0, 0]),
        (Kind::Lists, [213, 0, 0]),
        (Kind::Pipelines, [9214, 0, 0]),
        (Kind::Seen, [6, 32 * MIB, 1_048_576]),
        (Kind::Unseen, [12, 2 * MIB, 65_536]),
    ];
    assert_eq!(
        said(Some(4900 * MIB), &with(&all)),
        "beside the card: 4900 MiB as Windows counts. Ours, with how many there are: the title's memory shown to the card in place 385 MiB (30), the title's \
         memory kept in the card's reach from when it was new, shown to it since 900 MiB (63), the title's memory kept in the card's reach from when it was \
         new, not yet shown to it 700 MiB (12), ordinary memory the processor writes and the card reads in place 96 MiB (3), buffers there was no room for on \
         the card 16 MiB (2), textures there was no room for on the card 54 MiB (1), old pictures that left a full card 10 MiB (2), snapshots of \
         textures that left the card 1040 MiB (65), what is on its way to the card by copies 48 MiB (6), what the card writes for the processor to read 3 MiB (9); 3252 MiB in all. Not ours (the driver's, a \
         library's or unknown): 1647 MiB. There are 214 command allocators, 213 lists, 9214 pipelines, 6 descriptor heaps programs see with 1048576 \
         descriptors (32 MiB by estimate, in no sum) and 12 others with 65536 (2 MiB)"
    );
    // What Windows does not count is said. What is not ours is not known then, and not nought.
    let less = said(Some(1000 * MIB), &with(&all[..2]));
    assert!(less.contains("; 1285 MiB in all, 285 MiB more than Windows counts. There are 0 command allocators"), "{less}");
    assert!(said(None, &with(&all)).starts_with("beside the card: Windows does not say how much. Ours, "), "{}", said(None, &with(&all)));
}

#[test]
fn a_kind_there_is_none_of_is_not_named() {
    let line = said(Some(30 * MIB), &with(&[(Kind::ReadBack, [1, 2 * MIB, 0])]));
    assert!(line.starts_with("beside the card: 30 MiB as Windows counts. Ours, with how many there are: what the card writes for the processor to read 2 MiB (1); 2 MiB in all. Not ours (the driver's, a library's or unknown): 28 MiB. "), "{line}");
    let line = said(Some(30 * MIB), &Books::new());
    assert!(line.starts_with("beside the card: 30 MiB as Windows counts. Nothing of ours. Not ours (the driver's, a library's or unknown): 30 MiB. There are 0 command allocators, "), "{line}");
}

#[test]
fn each_moment_of_a_start_comes_once() {
    let mut m = Moments::default();
    let (none, none_at_all): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    let mut at = |made, waiting, world, over| m.come(made, waiting, world, || Some(if over { [6031, 6030] } else { [6030, 6030] }));
    // Nothing is asked for yet; the first are being made; they are there; more are asked for later.
    assert_eq!((at(0, 0, false, false), at(0, 40, false, false), at(39, 1, false, false)), (none.clone(), none.clone(), none.clone()));
    assert_eq!(at(40, 0, false, false), ["the first pipelines are there"]);
    assert_eq!((at(40, 0, false, false), at(50, 3, false, false), at(53, 0, false, false)), (none.clone(), none.clone(), none.clone()));
    assert_eq!(at(60, 2, true, false), ["the world is up"]);
    assert_eq!(at(60, 0, true, true), ["the card is over its budget for the first time"]);
    assert_eq!((at(60, 0, true, false), at(60, 0, true, true)), (none.clone(), none));
    assert_eq!(Moments::default().come(1, 0, true, || Some([5, 4])).len(), 3, "all at once");
    assert_eq!(Moments::default().come(0, 0, false, || None), none_at_all, "Windows does not say");
}

/// Windows counts as beside the card what is counted here, and no longer when it is gone. The title's memory it counts from when it is opened, shown or
/// not, but for what is put away.
#[test]
fn windows_counts_what_is_counted_here() {
    const BYTES: u64 = 256 * MIB;
    let Some(gpu) = Gpu::alone() else { return };
    let (books, device) = (own_books(), &gpu.device);
    let Some(before) = beside_of(device) else { return println!("skipped: the card shares the PC's memory") };
    // (Seen on an RTX 3090. What another maker's driver has Windows count is what the log's line is to tell: it is printed there, and nothing is held to it.)
    let same = |is: (i64, i64), should: (i64, i64), what: &str| match maker(device) {
        0x10de => assert_eq!(is, should, "{what}"),
        other => println!("{other:#06x}, {what}: Windows counts {} sixteenths, and we {}", is.0, is.1),
    };
    // (In steps of a sixteenth of what is made: others' small things come and go.)
    let more = || (beside_of(device).expect("as before") as i64 - before as i64 + BYTES as i64 / 32).div_euclid(BYTES as i64 / 16);
    let ours = || books.there.iter().map(|kind| kind[1].load(Relaxed) as i64).sum::<i64>() / (BYTES as i64 / 16);
    let made = heap(device, BYTES);
    counted(Kind::Written, &made, BYTES);
    same((more(), ours()), (16, 16), "a heap");
    drop(made);
    same((more(), ours()), (0, 0), "and none");

    // SAFETY: memory of this test's, whole granules, which stays as long as the heap over it.
    unsafe {
        let at = VirtualAlloc(None, BYTES as usize, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        let opens: ID3D12Device3 = device.cast().expect("a device that opens memory");
        let heap: ID3D12Heap = opens.OpenExistingHeapFromAddress(at).expect("the title's memory");
        counted(Kind::Kept, &heap, BYTES);
        same((more(), ours()), (16, 16), "opened, and never shown");
        let its = [Some(heap.cast::<ID3D12Pageable>().expect("a heap"))];
        device.Evict(&its).expect("put away");
        same((more(), ours()), (0, 16), "put away");
        device.MakeResident(&its).expect("back");
        same((more(), ours()), (16, 16), "in reach again");
        drop((its, heap));
        same((more(), ours()), (0, 0), "closed");
        let _ = VirtualFree(at, 0, MEM_RELEASE);
    }
}

// ---------------------------------------------------------------------------
// The places
// ---------------------------------------------------------------------------

/// Calls that make memory or have the driver take some, and what counts what they made, once for so many of them.
const MAKERS: [(&[&str], &[&str]); 4] = [
    (&[".CreateHeap", ".CreateCommittedResource", ".OpenExistingHeap"], &["ours::counted(", "ours::buffer("]),
    (&[".CreateDescriptorHeap"], &["ours::views("]),
    (&[".CreateCommandAllocator", ".CreateCommandList"], &["ours::recording("]),
    (&[".CreatePipelineState", ".CreateComputePipelineState", ".CreateGraphicsPipelineState", ".LoadPipeline"], &["ours::pipeline"]),
];

/// Those that count nothing: the file, the function, how many calls, and why.
const LEFT_OUT: &[(&str, &str, usize, &str)] = &[
    ("render/cvv.rs", "heap", 1, "Windows' own kind of heap for this lies on the card"),
    ("render/field.rs", "put_memory", 1, "on the card"),
    ("render/generate.rs", "texture", 1, "on the card"),
    ("render/passes.rs", "texture", 1, "on the card"),
    ("render/rays.rs", "own_buffer", 1, "on the card"),
    ("render/rays.rs", "structure_buffer", 1, "on the card"),
    ("render/sparkles.rs", "counts", 1, "on the card"),
    ("render/textures.rs", "create", 1, "on the card"),
    ("render/views.rs", "new", 1, "on the card; where it cannot be, `cvv::heap` counts it"),
];

/// A file's lines without what is only for tests.
fn without_tests(text: &str) -> Vec<&str> {
    let (mut kept, mut lines) = (Vec::new(), text.lines());
    while let Some(line) = lines.next() {
        if line.trim() != "#[cfg(test)]" {
            kept.push(line);
            continue;
        }
        // The item behind it ends at a line of the same depth that closes it.
        let depth = line.len() - line.trim_start().len();
        for line in lines.by_ref() {
            let (its, end) = (line.len() - line.trim_start().len(), line.trim_end());
            if its == depth && !end.trim_start().starts_with("#[") && (end.ends_with(';') || end.ends_with('}') || end.ends_with(',')) {
                break;
            }
        }
    }
    kept
}

/// The files of this crate that are only for tests, by what the others say of them: a module behind `#[cfg(test)]`, and every module of such a file.
fn only_for_tests(all: &[(PathBuf, String)]) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    loop {
        let before = found.len();
        for (path, text) in all {
            let lines: Vec<&str> = text.lines().map(str::trim).collect();
            let (folder, stem) = (path.parent().expect("a folder"), path.file_stem().expect("a name"));
            for (at, item) in lines.iter().enumerate() {
                let Some((_, name)) = item.strip_suffix(';').filter(|l| !l.starts_with("//")).and_then(|l| l.rsplit_once("mod ")) else { continue };
                let about: Vec<&&str> = lines[..at].iter().rev().take_while(|l| l.starts_with("#[")).collect();
                if !found.contains(path) && !about.iter().any(|l| **l == "#[cfg(test)]") {
                    continue;
                }
                let named = about.iter().find_map(|l| l.strip_prefix("#[path = \"")?.strip_suffix("\"]"));
                found.insert(match named {
                    Some(file) => folder.join(file),
                    None if stem == "mod" || stem == "lib" => folder.join(name).with_extension("rs"),
                    None => folder.join(stem).join(name).with_extension("rs"),
                });
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

fn sources(folder: &Path, into: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(folder).expect("the sources") {
        let path = entry.expect("a file").path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source");
            into.push((path, text));
        }
    }
}

/// The functions of a file and their lines, one behind the other.
fn functions<'a>(lines: &[&'a str]) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut all = vec![("", Vec::new())];
    for line in lines {
        let code = line.split("// ").next().unwrap_or(line);
        let begins = code.trim_start().split_once("fn ").filter(|(before, _)| before.split_whitespace().all(|w| w.starts_with("pub") || matches!(w, "unsafe" | "const" | "extern" | "\"system\"" | "crate::render)" | "in")));
        if let Some((_, rest)) = begins {
            all.push((rest.split(['(', '<']).next().unwrap_or(rest), Vec::new()));
        }
        all.last_mut().expect("one").1.push(code);
    }
    all
}

/// Whatever makes memory beside the card, or has the driver take some, goes through this module.
#[test]
fn every_place_that_makes_something_counts_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut all = Vec::new();
    sources(&root, &mut all);
    let tests = only_for_tests(&all);
    let (mut missing, mut used, mut places) = (Vec::new(), BTreeSet::new(), 0);
    for (path, text) in all.iter().filter(|(path, _)| !tests.contains(path)) {
        let file = path.strip_prefix(&root).expect("a source").to_string_lossy().replace('\\', "/");
        for (name, lines) in functions(&without_tests(text)) {
            let times = |what: &[&str]| lines.iter().map(|l| what.iter().map(|w| l.matches(w).count()).sum::<usize>()).sum::<usize>();
            for (calls, counts) in &MAKERS {
                let made = times(calls);
                places += made;
                // (A list and its allocator are counted by one call.)
                let counted = times(counts) * if calls.contains(&".CreateCommandList") { 2 } else { 1 };
                let left_out = LEFT_OUT.iter().position(|(f, n, ..)| *f == file && *n == name).filter(|_| made > counted && counts.contains(&"ours::counted("));
                used.extend(left_out);
                if made > counted + left_out.map_or(0, |i| LEFT_OUT[i].2) {
                    missing.push(format!("{file}: `{name}` makes {made} with {calls:?} and counts {counted}"));
                }
            }
        }
    }
    println!("{places} calls in {} files", all.len() - tests.len());
    assert!(places > 40, "the calls are looked for in vain: {places}");
    assert!(missing.is_empty(), "made and not counted (render/ours.rs):\n{}", missing.join("\n"));
    let stale: Vec<_> = (0..LEFT_OUT.len()).filter(|i| !used.contains(i)).map(|i| LEFT_OUT[i]).collect();
    assert!(stale.is_empty(), "left out, and there is nothing to leave out any more: {stale:?}");
}

/// Every form of a call is seen: with the type it is to give, and the newer ones with a number behind them.
#[test]
fn the_calls_are_seen_in_every_form() {
    let seen = |call: &str| MAKERS.iter().any(|(calls, _)| calls.iter().any(|c| call.contains(c)));
    for call in [
        "device.CreateCommandList(0, kind, &a, None)",
        "device.CreateCommandList::<ID3D12GraphicsCommandList>(0, kind, &a, None)",
        "device.CreateCommandList1(0, kind, flags)",
        "device.CreateCommittedResource3(&heap)",
        "device.CreateHeap1(&desc)",
        "device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&desc)",
        "device.OpenExistingHeapFromAddress1(at, bytes)",
        "device.CreateGraphicsPipelineState::<ID3D12PipelineState>(&desc)",
    ] {
        assert!(seen(call), "{call}");
    }
    assert!(!seen("device.CreateCommandQueue(&desc)"));
}
