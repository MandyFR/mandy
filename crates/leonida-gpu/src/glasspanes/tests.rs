//! What is looked for and how it is found; and on the card, what is left of two panes.

use super::*;
use crate::draw::State;

#[test]
fn the_program_and_the_numbers_are_the_native_engine_s() {
    let theirs = include_str!("../../../../native/crates/leonida-native-pc/src/render/smooth/panes.rs").replace("\r\n", "\n");
    let hash = u64::from_str_radix(CHOOSES, 16).expect("a hash");
    let [a, b, c, d] = [48, 32, 16, 0].map(|by| hash >> by & 0xFFFF);
    for line in [
        format!("const CHOOSES: u64 = 0x{a:04x}_{b:04x}_{c:04x}_{d:04x};"),
        format!("const LAYER: u32 = {};", LAYER.1 / 8),
        format!("const EVERY: u32 = {EVERY};"),
        format!("const COUNTS: u32 = {COUNTS};"),
        format!("const RESTS: u32 = {RESTS};"),
    ] {
        assert!(theirs.contains(&line), "{line}");
    }
    assert!(chooses(CHOOSES) && !chooses("049459e0c78e0d50") && !chooses(""));
}

#[test]
fn what_a_look_found_counts_for_a_while() {
    assert!(!since(0, 5, COUNTS), "none was ever found");
    assert!(since(5, 5, COUNTS) && since(5, 5 + COUNTS, COUNTS) && !since(5, 6 + COUNTS, COUNTS));
    assert!(since(u32::MAX, 3, COUNTS), "the numbers went round");
}

#[test]
fn the_log_says_once_a_minute_how_much_was_done_and_left() {
    let from = Instant::now();
    let at = |s| from + Duration::from_secs(s);
    let mut kept = Kept::default();
    assert_eq!(kept.minute(at(0)), None);
    (kept.looked, kept.evened, kept.left) = (900, 400, 3);
    assert_eq!(kept.minute(at(59)), None);
    assert_eq!(kept.minute(at(60)), Some([900, 400, 3]));
    kept.looked += 3000;
    assert_eq!(kept.minute(at(61)), None);
    assert_eq!(kept.minute(at(121)), None, "a minute without such glass, all looked at");
    kept.left += 2;
    assert_eq!(kept.minute(at(180)), None);
    assert_eq!(kept.minute(at(181)), Some([0, 0, 2]), "left alone all the time: that is said too");
}

/// The compiler Windows has takes the native engine's file, which that engine gives another one, and both passes are made of it.
#[test]
fn both_passes_are_made_here_too() {
    assert_eq!(source(true).matches("[RootSignature(").count(), 2, "one for each");
    for look in [true, false] {
        let code = crate::host::compile(&source(look), s!("main"), s!("cs_5_1"));
        assert!(code.as_ref().is_ok_and(|c| !c.is_empty()), "{:?}", code.err());
    }
    let Some(gpu) = crate::rr::software::warp() else { return eprintln!("no WARP adapter: not made") };
    let made = Made::new(&gpu.device).unwrap();
    assert_eq!(made.last(), 0, "nothing was found yet");
}

#[test]
fn another_layer_is_left_alone() {
    let layer = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 1920,
        Height: 1080,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R32G32_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    assert_eq!(fits(&layer), Ok([1920, 1080]));
    assert_eq!(fits(&D3D12_RESOURCE_DESC { Format: FORMAT, ..layer }), Ok([1920, 1080]));
    for other in [
        D3D12_RESOURCE_DESC { Format: DXGI_FORMAT_R32G32_FLOAT, ..layer },
        D3D12_RESOURCE_DESC { MipLevels: 2, ..layer },
        D3D12_RESOURCE_DESC { DepthOrArraySize: 2, ..layer },
        D3D12_RESOURCE_DESC { SampleDesc: DXGI_SAMPLE_DESC { Count: 2, Quality: 0 }, ..layer },
    ] {
        assert!(fits(&other).is_err(), "{other:?}");
    }
}

const SIZE: [u32; 2] = [64, 40];

/// The title's state with `layer` where its tables have glass, all else in them empty: found as the title binds it, by the heap,
/// the table and the view's record.
struct Bound {
    state: State,
    _heap: Box<crate::descriptor::Heap>,
    _records: Vec<[u64; 4]>,
}

fn bound(layer: usize) -> Bound {
    // (The table begins some records into the heap.)
    const BEGINS: usize = 5;
    let entry = LAYER.1 as usize / 8;
    let (heap, records) = crate::descriptor::test_table_heap(BEGINS + entry + 1);
    let table = records[BEGINS..].as_ptr() as u64;
    crate::descriptor::create_srv(std::ptr::null(), layer as This, std::ptr::null(), records[BEGINS + entry..].as_ptr() as u64);
    let mut state = State::default();
    state.set_heaps(&[std::ptr::from_ref(&*heap).cast()]);
    state.set_table(true, LAYER.0 as u32, table);
    Bound { state, _heap: heap, _records: records }
}

/// The way the title finds it, with no card.
#[test]
fn the_layer_is_found_where_the_title_binds_it() {
    let (layer, _held) = crate::resource::latetwin::device_tests::held_glass(SIZE, 6);
    let found = |state: &State| match state.glass_layer() {
        Some(View::Shader(resource, _)) => Some(resource),
        _ => None,
    };
    let mut bound = bound(layer);
    assert_eq!(found(&bound.state), Some(layer));
    // Another table there, and none.
    let elsewhere = bound._records.as_ptr() as u64;
    bound.state.set_table(true, LAYER.0 as u32, elsewhere);
    assert_eq!(found(&bound.state), None);
    assert_eq!(found(&State::default()), None);
}

/// Points of `size`, row by row.
fn points(size: [u32; 2]) -> impl Iterator<Item = [u32; 2]> {
    (0..size[1]).flat_map(move |y| (0..size[0]).map(move |x| [x, y]))
}

/// A way in the 24 bits the title keeps it in.
fn way(n: [f32; 3]) -> u32 {
    let [a, b, c] = crate::rr::software::pack_normal(n);
    u32::from(a) | u32::from(b) << 8 | u32::from(c) << 16
}

/// Two panes half a degree apart, as a chessboard, with marks above the direction and nothing around.
fn two_panes([x, y]: [u32; 2]) -> [u32; 2] {
    let turned = |by: f32| way([by.sin(), 0.3, -by.cos()]);
    match ((4..60).contains(&x) && (4..36).contains(&y), (x + y) % 2) {
        (false, _) => [0, 0],
        (_, 0) => [turned(0.4) | 0x4000_0000, 0.010_98_f32.to_bits()],
        _ => [turned(0.409) | 0x0300_0000, 0.010_97_f32.to_bits()],
    }
}

fn one_pane(_: [u32; 2]) -> [u32; 2] {
    two_panes([4, 4])
}

/// The bytes of a texture of [`SIZE`] in a buffer of `kind`, its rows as a copy has them.
struct Rows(ID3D12Resource);

const PITCH: u32 = (SIZE[0] * 8).next_multiple_of(256);

impl Rows {
    fn new(kind: D3D12_HEAP_TYPE) -> Rows {
        let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: u64::from(PITCH * SIZE[1]),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let state = if kind == D3D12_HEAP_TYPE_READBACK { D3D12_RESOURCE_STATE_COPY_DEST } else { D3D12_RESOURCE_STATE_GENERIC_READ };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation into our own out value.
        unsafe { crate::host::host().unwrap().device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.unwrap();
        Rows(made.unwrap())
    }

    fn at(&self) -> D3D12_TEXTURE_COPY_LOCATION {
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: FORMAT, Width: SIZE[0], Height: SIZE[1], Depth: 1, RowPitch: PITCH };
        D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: only lent for the copy.
            pResource: unsafe { std::mem::transmute_copy(&self.0) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint } },
        }
    }

    /// Where the processor has the point `at`.
    fn point(&self, [x, y]: [u32; 2]) -> *mut [u32; 2] {
        let mut bytes = std::ptr::null_mut();
        // SAFETY: a buffer of the test's in memory the processor sees, as long as its rows are.
        unsafe {
            self.0.Map(0, None, Some(&mut bytes)).unwrap();
            bytes.cast::<u8>().add((y * PITCH + x * 8) as usize).cast()
        }
    }
}

/// A frame of the title's, whose glass is `drawn`, in its `layout`: what the layer holds behind the choice of its rays. `sent`:
/// what the barriers of the lists sent so far left the layer in.
fn frame(card: &crate::resource::latetwin::device_tests::Card, layout: u32, sent: &[u32], drawn: fn([u32; 2]) -> [u32; 2]) -> Vec<[u32; 2]> {
    use crate::barriers::{ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, WHOLE, around, record_textures};
    let (layer, _held) = crate::resource::latetwin::device_tests::held_glass(SIZE, layout);
    let copy = crate::resource::host_copy(layer as This).expect("a host copy");
    let layout = crate::barriers::made_in(layout, false);
    sent.iter().for_each(|&layout| copy.stated(WHOLE, layout));
    let mut bound = bound(layer);
    let (from, to) = (Rows::new(D3D12_HEAP_TYPE_UPLOAD), Rows::new(D3D12_HEAP_TYPE_READBACK));
    // SAFETY: a point of the buffer, which no list uses yet.
    points(SIZE).for_each(|at| unsafe { from.point(at).write_unaligned(drawn(at)) });
    let list = crate::host::host().unwrap().new_list().expect("a list");
    let copied = |access, into: &D3D12_TEXTURE_COPY_LOCATION, of: &D3D12_TEXTURE_COPY_LOCATION| {
        let [there, back] = around(&copy.texture, WHOLE, layout, access);
        record_textures(&list.list, &[there]);
        // SAFETY: an open list and objects that live until it has run.
        unsafe { list.list.CopyTextureRegion(into, 0, 0, 0, of, None) };
        record_textures(&list.list, &[back]);
    };
    let whole = crate::rr::water::whole(&copy.texture);
    copied(ACCESS_COPY_DEST, &whole, &from.at());
    let evened = || KEPT.lock().unwrap().evened;
    let before = evened();
    bound.state.one_picture_in_double_glass(&list);
    let written = (evened() > before).then_some(layout);
    assert_eq!(list.layout_of_its_own(&copy), written, "the list says what it wrote, for the other queue");
    copied(ACCESS_COPY_SOURCE, &to.at(), &whole);
    list.close();
    card.run(windows::core::Interface::cast(&*list.list).expect("a list to send"));
    // SAFETY: the list has run.
    points(SIZE).map(|at| unsafe { to.point(at).read_unaligned() }).collect()
}

/// From the title's tables to the picture: the passes run, the first frame only finds that there is such glass, from the second on
/// all points of it have one direction, and nothing else changes.
#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn two_panes_get_one_direction_from_the_second_frame_on() {
    let card = crate::resource::latetwin::device_tests::Card::new();
    let from = std::time::Instant::now();
    while made().is_none() {
        assert!(from.elapsed().as_secs() < 30, "the passes are made");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let drawn = |of: fn([u32; 2]) -> [u32; 2]| points(SIZE).map(of).collect::<Vec<_>>();
    // Shader resource, any use, any read of the direct queue.
    for layout in [6, 0, 19] {
        // The list that makes the layer readable is sent by now, or not: then those before left it a target.
        let read = crate::barriers::made_in(layout, false);
        for sent in [vec![read], vec![read, 2]] {
            *KEPT.lock().unwrap() = Kept { between: None, looked: made().unwrap().last() + 2 * COUNTS, evened: 0, left: 0, said: None };
            assert!(frame(&card, layout, &sent, one_pane) == drawn(one_pane), "one pane is as it was");
            assert!(frame(&card, layout, &sent, one_pane) == drawn(one_pane), "layout {layout}: and stays so");
            assert_eq!(KEPT.lock().unwrap().evened, 0, "layout {layout}: no double glass was seen");
            assert!(frame(&card, layout, &sent, two_panes) == drawn(two_panes), "nothing is known yet");
            let after = frame(&card, layout, &sent, two_panes);
            assert_eq!(KEPT.lock().unwrap().evened, 1, "layout {layout}");
            let mut ways = std::collections::BTreeSet::new();
            for (at, is) in points(SIZE).zip(after) {
                let was = two_panes(at);
                assert_eq!([is[0] >> 24, is[1]], [was[0] >> 24, was[1]], "marks and depth stay: {at:?}");
                // (At the edge a point may have nothing to both sides.)
                if (5..59).contains(&at[0]) && (5..35).contains(&at[1]) {
                    ways.insert(is[0] & 0xFF_FFFF);
                }
            }
            assert_eq!(ways.len(), 1, "layout {layout}: {ways:x?}");
        }
    }
    // A target is not what the title's program reads: a list beside this one has it elsewhere by now.
    let looked = KEPT.lock().unwrap().looked;
    for _ in 0..2 {
        assert!(frame(&card, 2, &[2], two_panes) == drawn(two_panes), "left as the title drew it");
        // Two that a shader reads: either may be the one.
        assert!(frame(&card, 6, &[1, 6, 2], two_panes) == drawn(two_panes), "left as the title drew it");
    }
    assert_eq!(KEPT.lock().unwrap().looked, looked, "nothing was recorded");
}
