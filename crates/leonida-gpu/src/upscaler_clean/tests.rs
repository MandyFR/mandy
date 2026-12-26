use super::*;
use crate::rr::software::{Gpu, half, to_half, warp};

const NAN: f32 = f32::NAN;
const INF: f32 = f32::INFINITY;
const RGBA32: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;

/// `bytes` (`bpp` a texel) of `format` through the pass as [`record`] has it, `render` of them the picture: what the copy
/// holds, and what was counted.
fn through(gpu: &mut Gpu, kind: Kind, format: DXGI_FORMAT, size: [u32; 2], render: [u32; 2], bpp: usize, bytes: &[u8]) -> (Vec<u8>, [u32; COUNTS]) {
    let device = gpu.device.clone();
    let pass = Pass::new(&device).expect("the pass");
    let key = Key { kind, queue: 0, format: float_format(format).expect("a format of floats"), size };
    let given = gpu.input(size, format, bpp, bytes);
    let job = Job { given, copy: texture(&device, key).expect("the copy"), key };
    let constants = job.constants(render);
    let table = pass.write_views(&device, &job, 4);
    let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    let l = &gpu.list;
    // SAFETY: an open list of ours; everything named lives until it has run, in `Gpu::bytes`.
    unsafe {
        l.ResourceBarrier(&[transition(&job.copy, REST, unordered)]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pipeline);
        l.SetComputeRootUnorderedAccessView(2, pass.count.GetGPUVirtualAddress());
        l.SetComputeRoot32BitConstants(0, CONSTANTS as u32, constants.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, table);
        l.Dispatch(job.groups()[0], job.groups()[1], 1);
        l.ResourceBarrier(&[transition(&job.copy, unordered, REST), transition(&pass.count, unordered, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyBufferRegion(&pass.read_back, 0, &pass.count, 0, (COUNTS * 4) as u64);
    }
    let [out] = gpu.bytes([(&job.copy, REST)], size, bpp);
    (out, pass.seen())
}

const SIDE: usize = 24;
type Picture = Vec<[f32; 4]>;

fn at(x: usize, y: usize) -> usize {
    y * SIDE + x
}

/// [`through`] for a square picture of [`SIDE`], `render` of it the title's picture.
fn cleaned(kind: Kind, picture: &Picture, render: [u32; 2]) -> Option<(Picture, [u32; COUNTS])> {
    let mut gpu = warp()?;
    let bytes: Vec<u8> = picture.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let (out, counts) = through(&mut gpu, kind, RGBA32, [SIDE as u32; 2], render, 16, &bytes);
    let floats: Vec<f32> = out.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    Some((floats.chunks_exact(4).map(|c| c.try_into().unwrap()).collect(), counts))
}

const WHOLE: [u32; 2] = [SIDE as u32; 2];
const ROAD: [f32; 4] = [40.0, 30.0, 20.0, 1.0];

#[test]
fn a_broken_colour_takes_the_mean_of_the_sound_ones_around_it() {
    let mut picture = vec![ROAD; SIDE * SIDE];
    for (x, y, broken) in [
        (4, 4, [NAN, 30.0, 20.0, 1.0]),
        (10, 4, [40.0, INF, 20.0, 1.0]),
        (16, 4, [40.0, 30.0, -INF, 1.0]),
        (4, 14, [NAN; 4]),
        // The corners and an edge.
        (0, 0, [NAN; 4]),
        (SIDE - 1, 0, [INF; 4]),
        (0, SIDE - 1, [-INF; 4]),
        (SIDE - 1, SIDE - 1, [NAN; 4]),
        (12, SIDE - 1, [INF, 0.0, 0.0, 1.0]),
    ] {
        picture[at(x, y)] = broken;
    }
    // A lone spark beside one: not made wider, and left alone itself.
    let spark = [65504.0, 65504.0, 65504.0, 1.0];
    picture[at(5, 4)] = spark;
    let Some((seen, counts)) = cleaned(Kind::Colour, &picture, WHOLE) else { return };
    let mut wanted = vec![ROAD; SIDE * SIDE];
    wanted[at(5, 4)] = spark;
    // (A broken alpha is 0.)
    for (x, y) in [(4, 14), (0, 0), (SIDE - 1, 0), (0, SIDE - 1), (SIDE - 1, SIDE - 1)] {
        wanted[at(x, y)][3] = 0.0;
    }
    assert_eq!(seen, wanted);
    assert_eq!(counts, [9, 5, 0], "each once, and those of the upper half");
}

#[test]
fn a_whole_broken_neighbourhood_is_filled_from_further_away_or_is_black() {
    let mut picture = vec![ROAD; SIDE * SIDE];
    for y in 5..8 {
        for x in 5..8 {
            picture[at(x, y)] = [NAN, 1.0, 1.0, 1.0];
        }
    }
    let Some((seen, counts)) = cleaned(Kind::Colour, &picture, WHOLE) else { return };
    assert_eq!(seen, vec![ROAD; SIDE * SIDE], "the middle one's sound ones are two texels away");
    assert_eq!(counts, [9, 9, 0]);
    let (seen, counts) = cleaned(Kind::Colour, &vec![[NAN; 4]; SIDE * SIDE], WHOLE).unwrap();
    assert_eq!(seen, vec![[0.0; 4]; SIDE * SIDE], "nothing sound to take");
    assert_eq!(counts, [(SIDE * SIDE) as u32, (SIDE * SIDE / 2) as u32, 0]);
}

#[test]
fn the_dark_beside_a_spark_stays_as_dark() {
    let dark = [1.0 / 1024.0, 1.0 / 2048.0, 0.0, 1.0];
    let mut picture = vec![dark; SIDE * SIDE];
    picture[at(9, 9)] = [NAN, 0.0, 0.0, 1.0];
    picture[at(10, 9)] = [65504.0, 65504.0, 65504.0, 1.0];
    let Some((seen, _)) = cleaned(Kind::Colour, &picture, WHOLE) else { return };
    assert_eq!(seen[at(9, 9)], dark);
}

#[test]
fn what_lies_past_the_picture_is_not_taken_into_it_nor_counted() {
    let render = [16, 12];
    let left_there = [900.0, 900.0, 900.0, 1.0];
    let mut picture: Picture =
        (0..SIDE * SIDE).map(|i| if i % SIDE < 16 && i / SIDE < 12 { ROAD } else { left_there }).collect();
    picture[at(15, 11)] = [NAN, 0.0, 0.0, 1.0];
    picture[at(20, 20)] = [NAN, 0.0, 0.0, 1.0];
    let Some((seen, counts)) = cleaned(Kind::Colour, &picture, render) else { return };
    assert_eq!(seen[at(15, 11)], ROAD);
    assert_eq!(seen[at(20, 5)], left_there, "copied all the same");
    assert!(seen.iter().flatten().all(|v| v.is_finite()));
    assert_eq!(counts, [1, 0, 0]);
}

#[test]
fn a_broken_vector_is_0_by_component_and_takes_nothing_from_its_neighbours() {
    let still = [-3.0, 2.0, 0.0, 1.0];
    let mut picture = vec![still; SIDE * SIDE];
    picture[at(3, 3)][0] = NAN;
    picture[at(0, 0)][1] = INF;
    picture[at(23, 23)][0] = -INF;
    let Some((seen, counts)) = cleaned(Kind::Vectors, &picture, WHOLE) else { return };
    picture[at(3, 3)][0] = 0.0;
    picture[at(0, 0)][1] = 0.0;
    picture[at(23, 23)][0] = 0.0;
    assert_eq!(seen, picture);
    assert_eq!(counts, [0, 0, 3]);
}

/// Every half that is a number, each negative one and each too small for the shader's own arithmetic among them.
fn halves() -> Vec<u8> {
    let sound = |v: u16| if half(v).is_finite() { v } else { to_half(1.0) };
    (0..=u16::MAX).flat_map(|v| sound(v).to_le_bytes()).collect()
}

#[test]
fn a_sound_picture_goes_through_to_the_bit() {
    let Some(mut gpu) = warp() else { return };
    let rgba = halves();
    let (seen, counts) = through(&mut gpu, Kind::Colour, DXGI_FORMAT_R16G16B16A16_FLOAT, [128, 128], [128, 128], 8, &rgba);
    assert!(seen == rgba, "RGBA16F");
    assert_eq!(counts, [0; COUNTS]);
    drop(gpu);

    let mut gpu = warp().unwrap();
    let (seen, counts) = through(&mut gpu, Kind::Vectors, DXGI_FORMAT_R16G16_FLOAT, [256, 128], [256, 128], 4, &rgba);
    assert!(seen == rgba, "RG16F");
    assert_eq!(counts, [0; COUNTS]);
    drop(gpu);

    // Each value of the 11 and 10 bit floats (an exponent of 31 is none).
    let packed: Vec<u8> = (0..2048u32)
        .flat_map(|v| {
            let (red, blue) = (if v >> 6 == 31 { 0 } else { v }, v & 1023);
            let blue = if blue >> 5 == 31 { 0 } else { blue };
            (red | red << 11 | blue << 22).to_le_bytes()
        })
        .collect();
    let mut gpu = warp().unwrap();
    let (seen, counts) = through(&mut gpu, Kind::Colour, DXGI_FORMAT_R11G11B10_FLOAT, [64, 32], [64, 32], 4, &packed);
    assert!(seen == packed, "R11G11B10F");
    assert_eq!(counts, [0; COUNTS]);
}

#[test]
fn a_broken_texel_of_an_11_bit_colour_is_filled() {
    let Some(mut gpu) = warp() else { return };
    // 1 in each channel, and one texel of infinities.
    let one = 0x3C0u32 | 0x3C0 << 11 | 0x1E0 << 22;
    let mut texels = vec![one; 64];
    texels[27] = 0x7C0 | 0x7C0 << 11 | 0x3E0 << 22;
    let bytes: Vec<u8> = texels.iter().flat_map(|v| v.to_le_bytes()).collect();
    let (seen, counts) = through(&mut gpu, Kind::Colour, DXGI_FORMAT_R11G11B10_FLOAT, [8, 8], [8, 8], 4, &bytes);
    assert!(seen.chunks_exact(4).all(|b| b == one.to_le_bytes()));
    assert_eq!(counts, [1, 1, 0]);
}

#[test]
fn the_switch_is_on_by_itself_and_off_for_0() {
    use leonida_core::switch::on_by_default;
    // (A name of the test's own: the process's variables are every test's.)
    let name = format!("{SWITCH}_TEST");
    let with = |value: &str| {
        // SAFETY: no other thread reads or writes this name.
        unsafe { std::env::set_var(&name, value) };
        on_by_default(&name)
    };
    assert!(on_by_default(&name));
    assert!(with("1") && with(""));
    assert!(!with("0") && !with("off"));
    // SAFETY: as above.
    unsafe { std::env::remove_var(&name) };
}

#[test]
fn only_floats_are_copied() {
    for (made, seen) in [
        (DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R11G11B10_FLOAT),
        (DXGI_FORMAT_R16G16B16A16_TYPELESS, DXGI_FORMAT_R16G16B16A16_FLOAT),
        (DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT),
        (DXGI_FORMAT_R32G32B32A32_TYPELESS, DXGI_FORMAT_R32G32B32A32_FLOAT),
        (DXGI_FORMAT_R16G16_TYPELESS, DXGI_FORMAT_R16G16_FLOAT),
        (DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32_FLOAT),
    ] {
        assert_eq!(float_format(made), Some(seen), "{made:?}");
    }
    for other in [
        DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R16G16B16A16_UNORM,
        DXGI_FORMAT_R16G16_SNORM,
        DXGI_FORMAT_R16G16_UNORM,
        DXGI_FORMAT_R9G9B9E5_SHAREDEXP,
        DXGI_FORMAT_R32_UINT,
    ] {
        assert_eq!(float_format(other), None, "{other:?}");
    }
}

#[test]
fn a_copy_serves_its_own_input_and_queue_and_sizes_near_its_own() {
    let key = |kind, queue, size| Key { kind, queue, format: DXGI_FORMAT_R16G16_FLOAT, size };
    let made = key(Kind::Vectors, 0, [1707, 960]);
    assert!(made.serves(made));
    assert!(made.serves(key(Kind::Vectors, 0, [1488, 837])), "a smaller one");
    assert!(!made.serves(key(Kind::Vectors, 0, [1707, 961])), "a larger one");
    assert!(!made.serves(key(Kind::Vectors, 0, [853, 480])), "far smaller: the memory goes back");
    assert!(!made.serves(key(Kind::Colour, 0, [1707, 960])));
    assert!(!made.serves(key(Kind::Vectors, 1, [1707, 960])), "a list of the other queue may run at the same time");
    assert!(!made.serves(Key { format: DXGI_FORMAT_R32G32_FLOAT, ..made }));
    assert!(made.same_place(key(Kind::Vectors, 0, [853, 480])), "and is replaced by it");
}

#[test]
fn the_log_says_broken_texels_at_once_then_by_the_minute_and_none_once() {
    let start = Instant::now();
    let after = |s| start + Duration::from_secs(s);
    let mut count = Count::new();
    assert_eq!(count.frame(start, [0; COUNTS]), None);
    assert_eq!(count.frame(after(1), [2, 1, 0]), Some(([2, 1, 0], 2)));
    assert_eq!(count.frame(after(2), [5, 1, 1]), None);
    assert_eq!(count.frame(after(61), [5, 1, 1]), Some(([3, 0, 1], 2)));
    assert_eq!(count.frame(after(200), [5, 1, 1]), None, "none since: nothing to say");

    let mut clean = Count::new();
    assert_eq!(clean.frame(start, [0; COUNTS]), None);
    assert_eq!(clean.frame(after(60), [0; COUNTS]), Some(([0; COUNTS], 2)));
    assert_eq!(clean.frame(after(120), [0; COUNTS]), None);
    assert_eq!(clean.frame(after(130), [0, 0, 4]), Some(([0, 0, 4], 2)));
}

/// What one picture takes at 1440p with DLSS Quality, by the software adapter's sizes.
#[test]
fn the_copies_of_a_1440p_picture_at_quality_take_under_21_mb() {
    let Some(gpu) = warp() else { return };
    let of = |kind, format| {
        let key = Key { kind, queue: 0, format, size: [1707, 960] };
        allocated(&gpu.device, &texture(&gpu.device, key).unwrap())
    };
    let vectors = of(Kind::Vectors, DXGI_FORMAT_R16G16_FLOAT);
    let [wide, packed] = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R11G11B10_FLOAT].map(|f| of(Kind::Colour, f) + vectors);
    println!("RGBA16F colour: {wide} bytes, R11G11B10F: {packed} bytes, both with the vectors");
    assert!(packed < wide && wide < 21_000_000, "{wide} {packed}");
}
