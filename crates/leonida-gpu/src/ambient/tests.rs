//! The estimate on the software adapter, in a room and a sky made by hand; and that nothing is there with ray tracing on.

use super::*;
use crate::rr::software::{Gpu, warp};

const UNORDERED: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
const SIZE: [u32; 2] = [320, 180];
/// What the title's resolve left, which no pass here writes.
const BEFORE: u32 = 0xDEAD_BEEF;

#[test]
fn nothing_is_looked_at_unless_ray_tracing_is_off() {
    assert!(!armed(), "no device was looked at in the tests");
}

#[test]
fn a_program_is_known_by_its_hash_alone() {
    for (i, (hash, role)) in PROGRAMS.iter().enumerate() {
        assert_eq!(Role::of(hash), Some(*role));
        assert!(hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{hash}");
        assert!(PROGRAMS[..i].iter().all(|p| p.0 != *hash), "{hash} twice");
    }
    assert!(ROLES.iter().all(|role| PROGRAMS.iter().any(|p| p.1 == *role)));
    assert_eq!(Role::of("0000000000000000"), None);
    assert_eq!(ROLES.map(|role| role as usize), [0, 1, 2, 3, 4, 5]);
}

#[test]
fn the_share_is_a_number_or_a_word() {
    assert_eq!(share_of(None), Some(SHARE));
    assert_eq!(share_of(Some(" ")), Some(SHARE));
    assert_eq!(share_of(Some("on")), Some(SHARE));
    assert_eq!(share_of(Some("0.5")), Some(0.5));
    assert_eq!(share_of(Some("99")), Some(4.0));
    for off in ["0", "off", "no", "-1", "false"] {
        assert_eq!(share_of(Some(off)), None, "{off}");
    }
}

/// The text's places and the buffers' bytes are of one count.
#[test]
fn the_buffers_end_where_the_shader_says() {
    let [places, sums] = [CELLS + 1, 2 * CELLS + 1];
    let whole = sums + CELLS + 75 * CELLS;
    assert_eq!(CELL_BYTES, (whole + 1 + CELLS) * 16, "{places}");
    let more = POINTS * 3 + 1 + POINTS * 9 + POINTS;
    assert_eq!(POINT_BYTES, (more + 1 + POINTS * 3) * 16);
    for line in [
        "#define PLACES (CELLS + 1)",
        "#define SUMS (PLACES + CELLS)",
        "#define DEPTHS (SUMS + CELLS)",
        "#define WHOLE (DEPTHS + 75 * CELLS)",
        "#define OTHERS (READY + 1)",
        "#define OTHER_Z (OTHERS + POINTS * 9)",
        "#define MORE (OTHER_Z + POINTS)",
        "num32BitConstants=12",
    ] {
        assert!(SOURCE.contains(line), "{line}");
    }
    assert_eq!(WORDS, 12);
}

fn floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

/// The light a word of the title's holds.
fn unpacked(word: u32) -> [f32; 3] {
    let scale = 2f32.powi((word >> 27) as i32 - 24);
    [0, 9, 18].map(|at| (word >> at & 511) as f32 * scale)
}

struct Kit {
    gpu: Gpu,
    passes: Passes,
}

fn kit() -> Option<Kit> {
    let Some(gpu) = warp() else {
        eprintln!("no WARP adapter: not tested");
        return None;
    };
    let passes = make(&gpu.device, |bytes| buffer(&gpu.device, bytes));
    Some(Kit { passes: passes.expect("every pass compiles and is made"), gpu })
}

/// A buffer the passes write, all zeros.
fn buffer(device: &ID3D12Device, bytes: u64) -> Option<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.ok()?;
    made
}

impl Kit {
    fn buffer(&self, bytes: u64) -> ID3D12Resource {
        buffer(&self.gpu.device, bytes).expect("a buffer")
    }

    /// A texture a pass writes, holding `bytes` before it.
    fn written(&mut self, size: [u32; 2], format: DXGI_FORMAT, bpp: usize, bytes: &[u8]) -> ID3D12Resource {
        let from = self.gpu.input(size, format, bpp, bytes);
        let to = self.gpu.texture(size, format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_DEST);
        // SAFETY: an open list of ours; two textures of ours of one shape (`from` is leaked: a test's).
        unsafe {
            self.gpu.list.ResourceBarrier(&[crate::host::transition(&from, decode::READ, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            self.gpu.list.CopyResource(&to, &from);
            self.gpu.list.ResourceBarrier(&[crate::host::transition(&to, D3D12_RESOURCE_STATE_COPY_DEST, UNORDERED)]);
        }
        std::mem::forget(from);
        to
    }

    /// Records `run` as [`record`] does.
    fn record(&mut self, run: &Run<'_>) {
        // SAFETY: an open list of ours; views of live textures in a heap that is leaked, so that it outlives the run.
        unsafe {
            let heap = self
                .gpu
                .device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            describe(&self.gpu.device, &heap, run);
            let l = &self.gpu.list;
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            for &(of, [x, y, z]) in run.passes {
                let pass = self.passes.of(of);
                l.SetComputeRootSignature(&pass.root);
                l.SetPipelineState(&pass.pso);
                l.SetComputeRoot32BitConstants(0, WORDS as u32, run.words.as_ptr().cast(), 0);
                l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
                l.SetComputeRootUnorderedAccessView(2, self.passes.cells.GetGPUVirtualAddress());
                l.SetComputeRootUnorderedAccessView(3, run.third(&self.passes.points));
                l.Dispatch(x, y, z);
                l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
            }
            std::mem::forget(heap);
        }
    }

    fn keep(&mut self, light: &ID3D12Resource) {
        self.record(&Run {
            depth: None,
            frame: None,
            writes: [Some((light, DXGI_FORMAT_R16G16B16A16_FLOAT, false)), None],
            places: None,
            words: words(SHARE, [SIZE[0], SIZE[1], 1], 0),
            passes: &[(Of::Keep, [64, 36, 1]), (Of::Mean, [1, 1, 1])],
        });
    }

    fn resolve(&mut self, depth: &ID3D12Resource, writes: [Option<Seen<'_>>; 2], frame: Option<(&ID3D12Resource, u64)>) {
        let bound = u32::from(writes[0].is_some()) * PACKED | u32::from(writes[1].is_some()) * PLAIN | u32::from(frame.is_some()) * KNOWN;
        self.record(&Run {
            depth: Some((depth, DXGI_FORMAT_R32_FLOAT, false)),
            frame,
            writes,
            places: None,
            words: words(SHARE, [SIZE[0], SIZE[1], 1], bound),
            passes: &[
                (Of::Place, [8, 9, 1]),
                (Of::Gather, [5, 90, 1]),
                (Of::GatherMore, [450, 1, 1]),
                (Of::Raise, [SIZE[0].div_ceil(8), SIZE[1].div_ceil(8), 1]),
            ],
        });
    }

    /// The light the surfaces send out: `of` each pixel.
    fn light(&mut self, of: impl Fn(u32, u32) -> f32) -> ID3D12Resource {
        let halves = (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))).flat_map(|(x, y)| {
            let v = crate::rr::software::to_half(of(x, y)).to_le_bytes();
            [v, v, v, [0, 0]].concat()
        });
        let bytes: Vec<u8> = halves.collect();
        self.written(SIZE, DXGI_FORMAT_R16G16B16A16_FLOAT, 8, &bytes)
    }

    /// The title's depth of what is `metres` away.
    fn depth(&mut self, metres: impl Fn(u32, u32) -> Option<f32>) -> ID3D12Resource {
        let bytes = floats((0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))).map(|(x, y)| metres(x, y).map_or(0.0, |z| 0.1 / z)));
        self.gpu.input(SIZE, DXGI_FORMAT_R32_FLOAT, 4, &bytes)
    }

    fn resolved(&mut self) -> ID3D12Resource {
        let bytes: Vec<u8> = (0..SIZE[0] * SIZE[1]).flat_map(|_| BEFORE.to_le_bytes()).collect();
        self.written(SIZE, DXGI_FORMAT_R32_UINT, 4, &bytes)
    }

    fn words_of(&mut self, texture: &ID3D12Resource) -> Vec<u32> {
        let [bytes] = self.gpu.bytes([(texture, UNORDERED)], SIZE, 4);
        bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }
}

const PACKED_LIGHT: DXGI_FORMAT = DXGI_FORMAT_R32_UINT;

/// A wall two metres off whose left half a lamp lights: the title's resolve left nothing but garbage, and no point of the
/// wall is black, the lit side is the brighter, and the sky above it stays empty. The first frame has no light yet to go by,
/// so the title's stands.
#[test]
fn a_room_is_lit_by_what_the_picture_shows_and_the_sky_is_left_empty() {
    let Some(mut kit) = kit() else { return };
    let light = kit.light(|x, _| if x < 160 { 1.0 } else { 0.0 });
    let depth = kit.depth(|_, y| (y >= 20).then_some(2.0));
    let out = [kit.resolved(), kit.resolved()];
    kit.resolve(&depth, [Some((&out[0], PACKED_LIGHT, false)), None], None);
    // (The depth of one frame places the light the next keeps.)
    for _ in 0..3 {
        kit.keep(&light);
        kit.resolve(&depth, [Some((&out[1], PACKED_LIGHT, false)), None], None);
    }
    let [bytes0, bytes1] = kit.gpu.bytes([(&out[0], UNORDERED), (&out[1], UNORDERED)], SIZE, 4);
    let words = |bytes: &[u8]| -> Vec<u32> { bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect() };
    assert!(words(&bytes0).iter().all(|&w| w == BEFORE), "nothing to go by yet");
    let lit = words(&bytes1);
    let at = |x: u32, y: u32| unpacked(lit[(y * SIZE[0] + x) as usize]);
    for y in (30..SIZE[1]).step_by(7) {
        for x in (0..SIZE[0]).step_by(9) {
            let [r, g, b] = at(x, y);
            assert!((0.05..1.0).contains(&g), "({x}, {y}): {g}");
            assert!((r - g).abs() < 0.02 && (b - g).abs() < 0.02, "({x}, {y}): grey light gives grey");
        }
    }
    assert!(at(40, 100)[1] > 1.2 * at(280, 100)[1], "{:?} beside the light, {:?} away from it", at(40, 100), at(280, 100));
    assert_eq!(at(100, 5), [0.0; 3], "the sky");
}

/// Of its two places the light goes to the one the title's constants say, the other is not touched; without them, to the
/// one there is.
#[test]
fn the_light_goes_where_the_title_keeps_it() {
    for (says_packed, both) in [(Some(true), true), (Some(false), true), (None, false)] {
        let Some(mut kit) = kit() else { return };
        let light = kit.light(|_, _| 1.0);
        let depth = kit.depth(|_, _| Some(3.0));
        let packed = kit.resolved();
        let before: Vec<u8> = (0..SIZE[0] * SIZE[1]).flat_map(|_| 0x7BFF_u32.to_le_bytes()).collect();
        let plain = kit.written(SIZE, DXGI_FORMAT_R11G11B10_FLOAT, 4, &before);
        let frame = kit.gpu.buffer(1024, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: a mapped buffer of ours, written inside its length: the constants at byte 256, their word at 44.
        unsafe {
            let mut at = std::ptr::null_mut();
            frame.Map(0, None, Some(&mut at)).unwrap();
            at.cast::<u8>().add(256 + 44).cast::<u32>().write(u32::from(says_packed == Some(true)));
            frame.Unmap(0, None);
        }
        let writes = [Some((&packed, PACKED_LIGHT, false)), both.then_some((&plain, DXGI_FORMAT_R11G11B10_FLOAT, false))];
        for _ in 0..2 {
            kit.keep(&light);
            kit.resolve(&depth, writes, says_packed.map(|_| (&frame, 256)));
        }
        let [p, q] = kit.gpu.bytes([(&packed, UNORDERED), (&plain, UNORDERED)], SIZE, 4);
        let middle = ((90 * SIZE[0] + 160) * 4) as usize;
        let word = |bytes: &[u8]| u32::from_le_bytes(bytes[middle..middle + 4].try_into().unwrap());
        let to_packed = says_packed != Some(false);
        assert_eq!(word(&p) != BEFORE, to_packed, "{says_packed:?}");
        assert_eq!(word(&q) != 0x7BFF, !to_packed, "{says_packed:?}");
        if to_packed {
            let [_, g, _] = unpacked(word(&p));
            assert!((0.6..=0.85).contains(&g), "a wall that sends out 1 everywhere, by {SHARE}: {g}");
        }
    }
}

/// A sky of 30 in the reflections of a room that sends out 0.25: no more than half of that is left, and a black one stays
/// black.
#[test]
fn a_sky_no_ray_should_have_found_does_not_shine_on_a_room_s_floor() {
    let Some(mut kit) = kit() else { return };
    let light = kit.light(|_, _| 0.25);
    let depth = kit.depth(|_, _| Some(3.0));
    let out = kit.resolved();
    let half = |v: f32| crate::rr::software::to_half(v).to_le_bytes();
    let sky: Vec<u8> = (0..SIZE[0] * SIZE[1]).flat_map(|i| [half(if i % 2 == 0 { 30.0 } else { 0.0 }); 4].concat()).collect();
    let reflected = kit.written(SIZE, DXGI_FORMAT_R16G16B16A16_FLOAT, 8, &sky);
    for _ in 0..2 {
        kit.keep(&light);
        kit.resolve(&depth, [Some((&out, PACKED_LIGHT, false)), None], None);
    }
    kit.record(&Run {
        depth: None,
        frame: None,
        writes: [Some((&reflected, DXGI_FORMAT_R16G16B16A16_FLOAT, false)), None],
        places: None,
        words: words(REFLECTED_SHARE, [SIZE[0], SIZE[1], 1], 0),
        passes: &[(Of::Mirrored, [40, 23, 1])],
    });
    let [bytes] = kit.gpu.bytes([(&reflected, UNORDERED)], SIZE, 8);
    let green = |i: usize| crate::rr::software::half(u16::from_le_bytes([bytes[i * 8 + 2], bytes[i * 8 + 3]]));
    let row = (90 * SIZE[0]) as usize;
    assert!((0.1..=0.13).contains(&green(row)), "{}", green(row));
    assert_eq!(green(row + 1), 0.0);
}

/// The air of a room that sends out 0.25, full of a sky of 30: held to the light around, through a volume's own view.
#[test]
fn the_air_of_a_room_is_no_brighter_than_the_room() {
    let Some(mut kit) = kit() else { return };
    let light = kit.light(|_, _| 0.25);
    let depth = kit.depth(|_, _| Some(3.0));
    let out = kit.resolved();
    for _ in 0..2 {
        kit.keep(&light);
        kit.resolve(&depth, [Some((&out, PACKED_LIGHT, false)), None], None);
    }
    let size = [16u32, 8, 4];
    let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: size[2] as u16,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let back = kit.gpu.buffer(256 * 8 * 4, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
    // SAFETY: plain creations into our own out values; an open list of ours; a live volume and a buffer that holds its
    // rows; the heaps are leaked, so that they outlive the run.
    let air = unsafe {
        let mut made: Option<ID3D12Resource> = None;
        kit.gpu.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, UNORDERED, None, &mut made).unwrap();
        let air = made.unwrap();
        let [seen, aside] = [D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, D3D12_DESCRIPTOR_HEAP_FLAG_NONE].map(|flags| {
            let heap = kit.gpu.device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 1,
                Flags: flags,
                NodeMask: 0,
            });
            let heap = heap.unwrap();
            let at = heap.GetCPUDescriptorHandleForHeapStart();
            kit.gpu.device.CreateUnorderedAccessView(&air, None::<&ID3D12Resource>, Some(&volume(format)), at);
            heap
        });
        let l = &kit.gpu.list;
        l.SetDescriptorHeaps(&[Some(seen.clone())]);
        let (on_card, on_cpu) = (seen.GetGPUDescriptorHandleForHeapStart(), aside.GetCPUDescriptorHandleForHeapStart());
        l.ClearUnorderedAccessViewFloat(on_card, on_cpu, &air, &[30.0; 4], &[]);
        l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
        std::mem::forget((seen, aside));
        air
    };
    kit.record(&Run {
        depth: None,
        frame: None,
        writes: [Some((&air, format, true)), None],
        places: None,
        words: words(SHARE, size, 0),
        passes: &[(Of::Air, [2, 1, 2])],
    });
    // SAFETY: as above; the buffer is mapped for its own length and read inside it.
    let greens: Vec<f32> = unsafe {
        let l = &kit.gpu.list;
        l.ResourceBarrier(&[crate::host::transition(&air, UNORDERED, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&back),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: 16, Height: 8, Depth: 4, RowPitch: 256 },
                },
            },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&air),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        kit.gpu.run();
        let mut at = std::ptr::null_mut();
        back.Map(0, None, Some(&mut at)).unwrap();
        let bytes = std::slice::from_raw_parts(at.cast::<u8>(), 256 * 8 * 4);
        let green = |row: usize, x: usize| crate::rr::software::half(u16::from_le_bytes([bytes[row * 256 + x * 8 + 2], bytes[row * 256 + x * 8 + 3]]));
        let greens = (0..32).flat_map(|row| (0..16).map(move |x| (row, x))).map(|(row, x)| green(row, x)).collect();
        back.Unmap(0, None);
        greens
    };
    assert_eq!(greens.len(), 512);
    assert!(greens.iter().all(|g| (0.2..=0.26).contains(g)), "{:?}", &greens[..16]);
}

/// A phone's screen by day, and lamps by night.
#[test]
fn a_place_has_much_light_by_day_and_little_at_night() {
    let hours = [(0.0, 0.125), (5.9, 0.125), (6.5, 1.118_034), (7.0, 10.0), (12.0, 10.0), (19.0, 10.0), (19.75, 0.373_837), (20.0, 0.125), (23.9, 0.125)];
    for (hour, part) in hours.map(|(h, part)| (Some(h), part)).into_iter().chain([(None, 0.125)]) {
        assert!((part_measured(hour) - part).abs() < 1e-5, "{hour:?}: {}", part_measured(hour));
    }
}

/// The hour goes from noon to the night: for a second or two what the pass gave at noon is known for its own.
#[test]
fn light_given_before_the_hour_lowered_it_is_known_for_a_while() {
    let start = Instant::now();
    let mut past = Past::NONE;
    let mut over = |part, ms| past.over(part, start + Duration::from_millis(ms));
    assert_eq!([over(BY_DAY, 0), over(BY_DAY, 1500)], [0.0; 2], "as light as before");
    let jumped = AT_NIGHT + 2.0 * (BY_DAY - AT_NIGHT);
    assert_eq!([over(AT_NIGHT, 1520), over(AT_NIGHT, 2490), over(AT_NIGHT, 2510), over(AT_NIGHT, 3500)], [jumped; 4]);
    assert_eq!([over(AT_NIGHT, 3520), over(AT_NIGHT, 9000)], [0.0; 2], "it is all the title's own again");
    assert_eq!([over(BY_DAY, 9010), over(BY_DAY, 60_000)], [0.0; 2], "lighter: nothing to take back");
    assert_eq!(over(AT_NIGHT, 90_000), jumped, "after a pause too");
}

/// Places the title measured no light at, in a picture whose surfaces send out 0.25: by day they have ten times the
/// light around, at night an eighth of it, also where the light of noon is still in them. One that is brighter is left, what is no number is no light, and neither the other
/// coefficients nor what lies past the places counted is touched. Before there is a picture nothing is.
#[test]
fn the_light_measured_at_places_is_no_less_than_the_light_around() {
    let Some(mut kit) = kit() else { return };
    let half = crate::rr::software::to_half;
    const COUNT: usize = 40;
    const AT: usize = 256;
    let one = MEASURED_BYTES as usize / 2;
    // Dark places, a bright one, one of no numbers; every other coefficient a mark.
    let mut before = vec![0x1234_u16; AT / 2 + one * (COUNT + 1)];
    for i in 0..=COUNT {
        let mean = match i {
            3 => half(90.0),
            5 => 0x7E00,
            _ => 0,
        };
        before[AT / 2 + one * i..][..3].fill(mean);
    }
    let bytes = (before.len() * 2) as u64;
    let light = kit.light(|_, _| 0.25);
    let mut backs = Vec::new();
    // The last: at night, by the light the pass gave at noon, half gone.
    let around = 0.25 * SHARE * MEASURED_TIMES * 3.544_907_7;
    for (frames, hour, was, mut past) in [
        (0, Some(12.0), 0, Past::NONE),
        (1, Some(12.0), 0, Past::NONE),
        (1, Some(23.0), 0, Past::NONE),
        (1, Some(23.0), half((around * BY_DAY * 0.5).floor()), Past { most: BY_DAY, ..Past::NONE }),
    ] {
        for _ in 0..frames {
            kit.keep(&light);
        }
        let up = kit.gpu.buffer(bytes, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let back = kit.gpu.buffer(bytes, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        let places = kit.buffer(bytes);
        // SAFETY: a mapped buffer of ours, written inside its length; an open list of ours; the buffers are leaked, so that
        // they outlive the run.
        unsafe {
            let mut at = std::ptr::null_mut();
            up.Map(0, None, Some(&mut at)).unwrap();
            let past_them = AT / 2 + one * COUNT;
            let given: Vec<u16> = before.iter().enumerate().map(|(i, &v)| if v == 0 && i < past_them { was } else { v }).collect();
            at.cast::<u16>().copy_from_nonoverlapping(given.as_ptr(), given.len());
            up.Unmap(0, None);
            kit.gpu.list.CopyResource(&places, &up);
            kit.gpu.list.ResourceBarrier(&[crate::host::transition(&places, D3D12_RESOURCE_STATE_COPY_DEST, UNORDERED)]);
            kit.record(&Run {
                depth: None,
                frame: None,
                writes: [None, None],
                places: Some((&places, AT as u64)),
                words: words_measured(SHARE, COUNT as u32, hour, &mut past, Instant::now()),
                passes: &[(Of::Measured, [2, 1, 1])],
            });
            kit.gpu.list.ResourceBarrier(&[crate::host::transition(&places, UNORDERED, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            kit.gpu.list.CopyResource(&back, &places);
        }
        std::mem::forget((up, places));
        backs.push(back);
    }
    kit.gpu.run();
    // SAFETY: each buffer is mapped for its own length and read inside it, the run over.
    let found = backs.iter().map(|back| unsafe {
        let mut at = std::ptr::null_mut();
        back.Map(0, None, Some(&mut at)).unwrap();
        let after = std::slice::from_raw_parts(at.cast::<u16>(), before.len()).to_vec();
        back.Unmap(0, None);
        after
    });
    let found: Vec<Vec<u16>> = found.collect();
    assert!(found[0] == before, "nothing to go by yet");
    for (after, part) in [(&found[1], BY_DAY), (&found[2], AT_NIGHT), (&found[3], AT_NIGHT)] {
        assert_eq!(after[..AT / 2], before[..AT / 2]);
        assert_eq!(after[AT / 2 + one * COUNT..], before[AT / 2 + one * COUNT..], "past the places counted");
        for i in 0..COUNT {
            let [is, was] = [after, &before].map(|v| &v[AT / 2 + one * i..][..one]);
            assert_eq!(is[3..], was[3..], "the rest of place {i}");
            let least = if i == 3 { 90.0 } else { around * part };
            for c in &is[..3] {
                let c = crate::rr::software::half(*c);
                assert!((c - least).abs() < 0.02 * least, "place {i}: {c} for {least}");
            }
        }
    }
}

/// What is no number, and what is without end, is no light: not kept, not shown.
#[test]
fn what_is_no_number_does_not_get_into_the_light() {
    let Some(mut kit) = kit() else { return };
    let bytes: Vec<u8> = (0..SIZE[0] * SIZE[1])
        .flat_map(|i| {
            let v: u16 = [0x7E00, 0x7C00, 0x3C00, 0xFC00][i as usize % 4];
            [v.to_le_bytes(); 4].concat()
        })
        .collect();
    let light = kit.written(SIZE, DXGI_FORMAT_R16G16B16A16_FLOAT, 8, &bytes);
    let depth = kit.depth(|x, _| (x % 50 != 0).then_some(1.0 + x as f32));
    let out = kit.resolved();
    for _ in 0..3 {
        kit.keep(&light);
        kit.resolve(&depth, [Some((&out, PACKED_LIGHT, false)), None], None);
    }
    let lit = kit.words_of(&out);
    let most = lit.iter().map(|&w| unpacked(w)[1]).fold(0.0, f32::max);
    assert!(lit.iter().all(|&w| w != BEFORE) && most > 0.0 && most < 60.0, "{most}");
}
