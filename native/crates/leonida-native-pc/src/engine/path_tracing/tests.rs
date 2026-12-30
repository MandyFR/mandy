use super::*;
use hooks::{Gate, exposure, key_light_of, light_frame};
use scene::{pair, resolve, ring_entry};

#[test]
fn an_image_that_is_none_is_refused_unseen() {
    // SAFETY: nothing is there, and nothing is touched.
    assert!(!unsafe { install(0) }.unwrap());
    assert!(!unsafe { install(usize::MAX) }.unwrap());
}

#[test]
fn every_byte_of_every_place_counts() {
    let edits = edits();
    let all: Vec<_> = GUARDS.iter().copied().chain(edits.iter().map(|e| (e.at, e.old.as_slice()))).collect();
    for (i, &(at, bytes)) in all.iter().enumerate() {
        assert!(!bytes.is_empty() && at + bytes.len() < image::BYTES);
        for j in 0..bytes.len() {
            let mut n = 0;
            let result = mismatch(&edits, |rva, expected| {
                let (place, is) = all[n];
                assert_eq!(place, rva);
                let mut is = is.to_vec();
                if n == i {
                    is[j] ^= 1;
                }
                n += 1;
                is == expected
            });
            assert_eq!(result, Some(at), "+{at:#x}, byte {j}");
        }
    }
    assert_eq!(mismatch(&edits, |_, _| true), None);
    for (i, e) in edits.iter().enumerate() {
        assert!(edits[..i].iter().all(|other| other.at.abs_diff(e.at) >= 5));
        if (e.at, e.old) == KEPT_FLAGS {
            continue;
        }
        assert_ne!(e.hook, 0);
        let to = (e.at + 5).wrapping_add_signed(i32::from_le_bytes(e.old[1..].try_into().unwrap()) as isize);
        assert!(GUARDS.iter().any(|(at, _)| *at == to), "nobody looks at +{to:#x}");
    }
}

/// `LEONIDA_GAME_DIR`: the program as it is on this PC.
#[test]
fn the_program_has_all_of_them() {
    let Some(file) = super::super::mapped::program() else { return };
    let edits = edits();
    assert_eq!(mismatch(&edits, |rva, code| super::super::mapped::code(&file, rva, code.len()) == Some(code)), None);
}

fn put<T: Copy>(bytes: &mut [u8], at: usize, value: T) {
    assert!(bytes.len() >= at + size_of::<T>());
    // SAFETY: inside the bytes.
    unsafe { bytes.as_mut_ptr().add(at).cast::<T>().write_unaligned(value) };
}

#[test]
fn records_are_those_of_the_rings_place_and_their_size_is_in_twelve_bits() {
    let mut buffer = [0u8; 0x40];
    let mut ring = [0usize; 16];
    ring[2] = buffer.as_ptr() as usize;
    // SAFETY: a ring of this test's.
    let entry = |i| unsafe { ring_entry(ring.as_ptr() as usize, i) };
    assert_eq!([entry(0), entry(16), entry(2)], [None; 3]);
    put(&mut buffer, 8, 10u32);
    put(&mut buffer, 0xc, 0xf074u16);
    assert_eq!(entry(2), None);
    put(&mut buffer, 0x38, 0x7000_1234_0000u64);
    assert_eq!(entry(2), Some((0x7000_1234_0000, 1160, 10)));
    put(&mut buffer, 8, 100_000u32);
    assert_eq!(entry(2), Some((0x7000_1234_0000, 11_600_000, u16::MAX)));
    put(&mut buffer, 0xc, 64u16);
    assert_eq!(entry(2), None);
    put(&mut buffer, 0xc, 116u16);
    put(&mut buffer, 0x38, u64::MAX);
    assert_eq!(entry(2), None);
}

#[test]
fn the_far_structure_is_the_one_in_use() {
    assert_eq!([pair(4, 1, 1), pair(64, 63, 63)], [Some([0, 1]), Some([0, 63])]);
    for (count, selector, expected) in [(4, 0, 0), (4, 2, 1), (1, 1, 1), (65, 1, 1), (4, 257, 1)] {
        assert_eq!(pair(count, selector, expected), None);
    }
}

#[test]
fn both_structures_are_those_of_one_scene() {
    let mut scene = [0u8; 0x400];
    let mut builds = [0u8; 0x70 * 3];
    let [mut a, mut b] = [[0u8; 32]; 2];
    put(&mut a, 24, 10u64);
    put(&mut b, 24, 20u64);
    let views = [a.as_ptr() as usize, 0, b.as_ptr() as usize];
    for at in [4, 0x14, 0x10c] {
        put(&mut scene, at, 3u32);
    }
    put(&mut scene, 8, views.as_ptr() as usize);
    put(&mut scene, 0x18, builds.as_ptr() as usize);
    put(&mut builds, 0x18, 100u64);
    put(&mut builds, 0xf8, 200u64);
    let at = scene.as_ptr() as usize;
    // SAFETY: a scene of this test's.
    let now = || unsafe { resolve(at, 2, 2, |_, _| true) };
    assert_eq!(now(), None);
    put(&mut scene, 0x224, 250f32);
    put(&mut scene, 0x394, 300f32);
    assert_eq!(now(), Some(Scene { handles: [10, 20], roots: [100, 200], near_radius: 300.0 }));
    put(&mut scene, 0x394, f32::NAN);
    assert_eq!(now().unwrap().near_radius, 250.0);
    // SAFETY: as above.
    assert_eq!(unsafe { (resolve(at, 2, 2, |_, i| i == 0), resolve(at, 1, 1, |_, _| true)) }, (None, None));
    put(&mut builds, 0xf8, 0u64);
    assert_eq!(now(), None);
}

#[test]
fn the_suns_light_is_its_strength_and_colour_whatever_the_length_of_its_place() {
    let towards = [0.0, 0.6, 0.8];
    for scale in [0.01, 1.0, 10000.0] {
        let sun = towards.map(|n| n * scale);
        let key = key_light_of(towards, sun, 10.0, [0.2, 0.3, 0.5]).unwrap();
        assert_eq!((key.radiance, key.is_sun), ([2., 3., 5.], true));
        assert!(!key_light_of([0., 0., 1.], sun, 1., [1.; 3]).unwrap().is_sun);
    }
    for bad in [[0.; 3], [f32::NAN; 3], [f32::INFINITY; 3]] {
        assert!(key_light_of(bad, towards, 1., towards).is_none());
        assert!(!key_light_of(towards, bad, 1., towards).unwrap().is_sun);
    }
    assert!(key_light_of(towards, towards, f32::NAN, towards).is_none());
}

#[test]
fn a_target_is_given_only_after_it_was_filled() {
    let g = Gate::new();
    assert!(!g.latched(0));
    for (serial, bound, filled) in [(1, false, true), (2, true, true), (3, true, false), (4, false, true), (5, true, true)] {
        assert_eq!(g.latch(serial, 0), bound);
        g.wrote(filled.then_some(0));
        assert_eq!([g.latched(serial), g.latched(serial + 1)], [bound, false]);
    }
    assert!(!g.latch(6, 1), "what was in it before a reset is of another picture");
    g.clear();
    assert!(!g.latched(5) && !g.latch(6, 0));
}

#[test]
fn what_was_given_is_filled_also_when_nothing_is_wanted_any_more() {
    let gates = [Gate::new(), Gate::new()];
    light_frame::<()>(&gates, 1, 0, [false; 2], || panic!(), |_, _, _| panic!());
    let (mut asked, mut done) = (0, Vec::new());
    let scene = || {
        asked += 1;
        Some(42)
    };
    light_frame(&gates, 2, 0, [true; 2], scene, |scene, i, trace| {
        assert_eq!(scene, 42);
        done.push((i, trace));
        true
    });
    assert_eq!((asked, &done[..]), (1, &[(0, true), (1, true)][..]));
    assert!(gates[1].latch(3, 0));
    done.clear();
    light_frame(&gates, 3, 0, [false; 2], || Some(()), |_, i, trace| {
        done.push((i, trace));
        true
    });
    assert_eq!(done, [(1, false)]);
    assert!(gates[1].latched(3) && gates.iter().all(|g| !g.latch(4, 0)));
    light_frame::<()>(&gates, 4, 0, [true; 2], || None, |_, _, _| panic!());
    assert!(gates.iter().all(|g| !g.latch(5, 0)));
}

#[test]
fn the_exposure_is_that_buffers_own_view() {
    let mut buffer = [0u8; 64];
    let mut view = [0u8; 32];
    let (b, v) = (buffer.as_ptr() as usize, view.as_ptr() as usize);
    put(&mut buffer, 8, 3u32);
    put(&mut buffer, 12, 0xf00cu16);
    put(&mut buffer, 0x28, v);
    put(&mut view, 0x18, 42u64);
    // SAFETY: a buffer and a view of this test's.
    let now = || unsafe { exposure(b) };
    assert_eq!(now(), None);
    put(&mut view, 8, b);
    assert_eq!(now(), Some((v, Exposure { view: 42, bytes: 36 })));
    put(&mut buffer, 12, 0xf000u16);
    assert_eq!(now(), None);
}

#[test]
fn a_changed_program_stays_as_it_is_and_a_refused_change_takes_the_others_back() {
    let sites = edits();
    let end = GUARDS.iter().map(|(at, code)| at + code.len()).chain(sites.iter().map(|e| e.at + 5)).max().unwrap();
    // (Only the pages that are touched are there.)
    let mut program = vec![0u8; end];
    let base = program.as_mut_ptr() as usize;
    // SAFETY: bytes of this test's alone, here and below.
    assert!(!unsafe { apply_all(base, &sites, |_| panic!("another program is changed")) }.unwrap());
    for &(at, bytes) in GUARDS {
        program[at..at + bytes.len()].copy_from_slice(bytes);
    }
    for e in &sites {
        program[e.at..e.at + 5].copy_from_slice(&e.old);
    }
    let last = sites.last().unwrap().at;
    program[last + 4] ^= 1;
    assert!(!unsafe { apply_all(base, &sites, |_| panic!("half of it is changed")) }.unwrap());
    program[last + 4] ^= 1;
    let mut written = 0;
    let done = unsafe {
        apply_all(base, &sites, |e| {
            if e.at == last {
                return Err("refused".into());
            }
            ((base + e.at) as *mut u8).write(0xcc);
            written += 1;
            Ok(())
        })
    };
    assert_eq!((done, written), (Ok(false), sites.len() - 1));
    assert_eq!(mismatch(&sites, |at, expected| program[at..at + expected.len()] == *expected), None);
}

#[test]
fn records_count_for_their_own_scene_and_epoch() {
    let good = Hits { epoch: 9, roots: [10, 20], records: 0x70_0000, bytes: 1160, count: 10, ring: 2 };
    assert!(good.valid_for([10, 20], 9) && !good.valid_for([20, 10], 9) && !good.valid_for([10, 20], 10));
    for bad in [Hits { bytes: 1159, ..good }, Hits { count: 0, ..good }, Hits { records: u64::MAX - 1, ..good }, Hits { records: 0, ..good }] {
        assert!(!bad.valid_for(good.roots, 9));
    }
}
