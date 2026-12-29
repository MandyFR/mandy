use super::super::super::testgpu::Gpu;
use super::*;

fn shot(frame: u64, yaw: f32) -> Shot {
    let (sin, cos) = yaw.sin_cos();
    let mut projection = [[0.0; 4]; 4];
    (projection[0][0], projection[1][1], projection[2][2], projection[2][3], projection[3][2]) = (1.0, 1.7, 0.1 / 4999.9, -1.0, 500.0 / 4999.9);
    Shot {
        of_world: [[cos, 0.0, sin, 0.0], [0.0, 1.0, 0.0, 0.0], [-sin, 0.0, cos, 0.0], [0.0, 0.0, 0.0, 1.0]],
        projection,
        eye: [0.0; 3],
        axes: [[0.0, 1.0, 0.0], [sin, 0.0, cos]],
        bounds: [0.1, 5000.0],
        jitter: [0.0; 2],
        frame,
        number: frame as u32,
        size: [16, 8],
    }
}

#[test]
fn it_is_there_for_an_rx_9000_with_the_version_these_descriptions_are_of() {
    let of = |versions: &[&str]| versions.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
    for version in ["1.2.1", "1.2.2", "v1.2.1", "Ray Regeneration 1.2.1"] {
        assert!(answer(true, Some(26100), &of(&[version])).is_ok(), "{version}");
    }
    for version in ["1.2.0", "1.1.0", "1.3.0", "2.0.0", "1.2", "", "?"] {
        assert!(answer(true, Some(26100), &of(&[version])).is_err(), "{version}");
    }
    let said = |card, windows, versions: &[&str]| answer(card, windows, &of(versions)).unwrap_err();
    assert_eq!(said(false, Some(26100), &["1.2.1"]), "it needs an AMD Radeon RX 9000 card");
    assert_eq!((said(true, Some(19045), &["1.2.1"]), said(true, None, &["1.2.1"])), ("it needs Windows 11".to_owned(), "it needs Windows 11".to_owned()));
    assert!(said(true, Some(22000), &[]).contains(PART));
    assert!(windows_build().is_some_and(|build| build >= 10240));
}

#[test]
fn nothing_is_done_without_it() {
    assert!(!on());
    assert_eq!(status(), None);
}

#[test]
fn a_fast_turn_keeps_the_history_and_a_cut_a_jump_or_another_size_drops_it() {
    let before = shot(10, 0.0);
    assert!(shot(11, 0.3).follows(&before) && shot(12, 0.0).follows(&before));
    assert!(!shot(13, 0.0).follows(&before) && !shot(9, 0.0).follows(&before) && !shot(11, 0.4).follows(&before));
    assert!(!Shot { eye: [6.0, 0.0, 0.0], ..shot(11, 0.0) }.follows(&before));
    assert!(!Shot { size: [16, 9], ..shot(11, 0.0) }.follows(&before));
    assert!(!Shot { bounds: [0.1, 6000.0], ..shot(11, 0.0) }.follows(&before));
    let now = Shot { eye: [1.5, 2.0, 2.0], ..shot(11, 0.0) };
    assert_eq!((moved(&now, None), moved(&now, Some(&Shot { eye: [1.0, 2.0, 3.0], ..before }))), ([0.0; 3], [-0.5, 0.0, 1.0]));
}

#[test]
fn only_this_titles_kind_of_picture_is_taken() {
    let good = Said { render: [2560, 1440], jitter: [0.3, -0.4], planes: [0.1, 5000.0], vectors_scale: [1.0; 2], pre_exposure: 1.0, reset: false, exposure: false, marks: MARKS };
    assert_eq!(good.fits(), Ok(()));
    for bad in [
        Said { marks: MARKS | 1 << 1, ..good },
        Said { vectors_scale: [-1.0, 1.0], ..good },
        Said { pre_exposure: 0.5, ..good },
        Said { exposure: true, ..good },
        Said { render: [5120, 2160], ..good },
        Said { jitter: [1.5, 0.0], ..good },
    ] {
        assert!(bad.fits().is_err());
    }
}

/// The two programs are the usual engine's, but for the lines that say where their numbers and textures are. (What they do is tried there, on the
/// software adapter: `crates/leonida-gpu/src/regeneration/tests.rs`.)
#[test]
fn the_programs_are_the_usual_engines() {
    let plain = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| !l.starts_with("// (src/render") && !l.starts_with("#define ROOT") && !l.starts_with("[RootSignature") && !l.trim().is_empty())
            .map(|l| l.replace("void split(", "void main(").replace("void compose(", "void main("))
            .collect()
    };
    for (ours, theirs) in [
        (include_str!("../../shaders/regeneration_split.hlsl"), include_str!("../../../../../crates/leonida-gpu/src/regeneration/split.hlsl")),
        (include_str!("../../shaders/regeneration_compose.hlsl"), include_str!("../../../../../crates/leonida-gpu/src/regeneration/compose.hlsl")),
    ] {
        assert_eq!(plain(ours), plain(theirs));
    }
}

/// The programs take what [`Stage::record`] gives them: they are made with that many textures.
#[test]
fn the_card_takes_the_programs() {
    let Some(gpu) = Gpu::get() else { return };
    assert!(Pass::new(&gpu.device, SPLIT, SPLIT_WORDS as u32, 8, 5).is_ok());
    assert!(Pass::new(&gpu.device, COMPOSE, 2, 10, 1).is_ok());
}
