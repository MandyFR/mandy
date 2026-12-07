//! The offline commands must emit the form the runtime selects for the same container.
#![cfg(windows)]

use leonida_shader::dxbc::{self, FourCC};
use leonida_shader::emit::{self, TranslationForms};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use tempfile::{TempDir, tempdir};

const ASM: &str = include_str!("../../../../tests/semantic/fixtures/cs_empty_forward.asm");
const FORWARD: &str = "LEONIDA_EMPTY_FORWARD_FOR";
const NON_NAN: &str = "LEONIDA_KNOWN_NON_NAN_FOR";
const RDNA: &str = "LEONIDA_HOST_RDNA";
const WAVE: &str = "LEONIDA_HOST_MAX_WAVE";
const RDNA64: &[(&str, &str)] = &[(RDNA, "1"), (WAVE, "64")];

/// A wave64 compute container with a UAV table at s0 and the X group id at s4.
fn container() -> Vec<u8> {
    let code: Vec<u8> = ASM
        .lines()
        .filter_map(|line| line.split_once("; encoding: ["))
        .flat_map(|(_, bytes)| bytes.trim_end_matches(']').split(','))
        .map(|b| u8::from_str_radix(b.trim_start_matches("0x"), 16).unwrap())
        .collect();
    let mut uav = [0u8; 32];
    uav[..8].copy_from_slice(&[0x41, 0, 0, 0, 3, 3, 0, 0]); // UAV, descriptor table
    uav[16] = 1; // buffer view
    uav[20] = 4;
    uav[24..28].fill(0xff);
    compute_container(&code, 0x88, &[uav]) // four user SGPRs, group X enabled
}

fn compute_container(code: &[u8], rsrc2: u32, bindings: &[[u8; 32]]) -> Vec<u8> {
    let mut packet = [0u8; 0x1c];
    packet[0x0c..0x12].copy_from_slice(&[64, 0, 1, 0, 1, 0]);
    packet[0x18..].copy_from_slice(&rsrc2.to_le_bytes());
    let mut meta = vec![0u8; 0x18];
    for binding in bindings {
        meta.extend_from_slice(binding);
    }
    let meta_size = (meta.len() - 0x14) as u32;
    meta[0..4].copy_from_slice(&0x403u32.to_le_bytes());
    meta[4..8].copy_from_slice(&meta_size.to_le_bytes());
    meta[8..12].copy_from_slice(&((code.len() / 4) as u32).to_le_bytes());
    meta[0x14] = 0x40;
    meta[0x16..0x18].copy_from_slice(&(bindings.len() as u16).to_le_bytes());
    let entries = [(0u32, packet.as_slice()), (6, code), (7, &meta)];
    let mut part = vec![0u8; 16 + 16 * entries.len()];
    part[0..4].copy_from_slice(b"FSPX");
    part[4..8].copy_from_slice(&1u32.to_le_bytes());
    part[8..12].copy_from_slice(&(entries.len() as u32).to_le_bytes());
    for (i, (kind, data)) in entries.into_iter().enumerate() {
        let offset = part.len() as u32;
        let header = &mut part[16 + 16 * i..][..16];
        header[0..4].copy_from_slice(&kind.to_le_bytes());
        header[4..8].copy_from_slice(&offset.to_le_bytes());
        header[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
        part.extend_from_slice(data);
    }
    let size = part.len() as u32;
    part[12..16].copy_from_slice(&size.to_le_bytes());
    dxbc::build(&[(FourCC::ACCC, &part)])
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex()[..16].to_owned()
}

/// An empty version-1 capture with one compute pipeline. Retranslation reads only its shader name.
fn capture(root: &Path, hash: &str) {
    let mut frame = b"VICFRAME".to_vec();
    let mut words = |words: &[u32]| frame.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    words(&[1, 0, 0x1002, 0]); // version, empty adapter name, vendor, device
    words(&[0, 0, 0, 0, 1]); // notes, heaps, resources, roots, code blobs
    frame.extend([0; 48]); // one empty code blob (offset, size and hash)
    frame.extend([1u32, 1, 1].into_iter().flat_map(u32::to_le_bytes)); // one pipeline, id 1, one part
    frame.push(1); // Code
    frame.extend(6i32.to_le_bytes()); // D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_CS
    frame.extend(0u32.to_le_bytes()); // first code blob
    let name = format!("compute {hash}");
    frame.extend((name.len() as u32).to_le_bytes());
    frame.extend(name.as_bytes());
    frame.extend([0; 7 * 4]); // empty lists through the end of the frame
    let folder = root.join("capture");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("frame.bin"), frame).unwrap();
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Validate,
    #[cfg(feature = "diagnostics")]
    Replay,
}

fn clean_command(exe: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(exe);
    for (name, _) in std::env::vars_os() {
        let key = name.to_string_lossy().to_ascii_uppercase();
        if (key.starts_with("LEONIDA_") && key != "LEONIDA_DXIL")
            || key.starts_with(concat!("VIC", "TORY_"))
        {
            cmd.env_remove(name);
        }
    }
    cmd.env("LEONIDA_D3D12_WARP", "1").env("LEONIDA_WARP", "1");
    cmd
}

fn run(mode: Mode, root: &Path, target: &[(&str, &str)], forward: &str, nan: &str) -> TempDir {
    let out = tempdir().unwrap();
    let mut cmd = clean_command(env!("CARGO_BIN_EXE_leonida"));
    cmd.envs(target.iter().copied())
        .env(FORWARD, forward)
        .env(NON_NAN, nan);
    match mode {
        Mode::Validate => {
            cmd.args(["translate", "--validate", "--list", "--jobs", "1"])
                .arg(root.join("containers"))
                .env("LEONIDA_EMIT_DUMP", out.path());
        }
        #[cfg(feature = "diagnostics")]
        Mode::Replay => {
            cmd.arg("replay")
                .arg(root.join("capture"))
                .arg("--retranslate")
                .arg(out.path());
        }
    }
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{mode:?}: {stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    if matches!(mode, Mode::Validate) {
        assert!(
            stdout.lines().any(|l| l.ends_with("  validated")),
            "{stdout}"
        );
        assert!(!stdout.contains("validator:"), "{stdout}");
    }
    out
}

fn emitted(out: &TempDir, hash: &str) -> Vec<u8> {
    let file = fs::read_dir(out.path())
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().contains(hash))
        .unwrap_or_else(|| panic!("no emitted DXIL for {hash}"));
    let bytes = fs::read(file.path()).unwrap();
    assert!(
        dxbc::Container::parse(&bytes)
            .unwrap()
            .part(FourCC::DXIL)
            .is_some()
    );
    bytes
}

const REFERENCE_DIR: &str = "NAMED_COMPUTE_REFERENCE_DIR";

/// Run by `rdna_dxil` in a fresh process, before the emitter caches any translation switches.
#[test]
#[ignore = "subprocess used by the named compute tests"]
fn emit_reference_modules() {
    let Some(out) = std::env::var_os(REFERENCE_DIR) else {
        return;
    };
    let bytes = container();
    emit::set_host_rdna(true);
    emit::set_host_max_wave(64);
    for empty_forward in [false, true] {
        for known_non_nan in [false, true] {
            let forms = TranslationForms {
                empty_forward,
                known_non_nan,
                ..Default::default()
            };
            let shader = emit::with_translation_forms(forms, || emit::translate(&bytes)).unwrap();
            fs::write(
                Path::new(&out).join(format!("{empty_forward}-{known_non_nan}.dxil")),
                shader.dxil,
            )
            .unwrap();
        }
    }
}

fn rdna_dxil(empty_forward: bool, known_non_nan: bool) -> &'static [u8] {
    static MODULES: OnceLock<[[Vec<u8>; 2]; 2]> = OnceLock::new();
    let modules = MODULES.get_or_init(|| {
        let out = tempdir().unwrap();
        let output = clean_command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "emit_reference_modules",
                "--ignored",
                "--nocapture",
            ])
            .env(REFERENCE_DIR, out.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        [false, true].map(|forward| {
            [false, true]
                .map(|nan| fs::read(out.path().join(format!("{forward}-{nan}.dxil"))).unwrap())
        })
    });
    &modules[usize::from(empty_forward)][usize::from(known_non_nan)]
}

fn check_selection(mode: Mode) {
    let root = tempdir().unwrap();
    let bytes = container();
    let name = hash(&bytes);
    let inputs = root.path().join("containers");
    fs::create_dir(&inputs).unwrap();
    fs::write(inputs.join(format!("{name}.cdxil")), &bytes).unwrap();
    capture(root.path(), &name);
    let off = run(mode, root.path(), RDNA64, "0", "0");
    let ordinary = emitted(&off, &name);
    assert!(ordinary == rdna_dxil(false, false));
    for (forward, nan) in [(true, false), (false, true), (true, true)] {
        let prefix = &name[..8];
        let on = run(
            mode,
            root.path(),
            RDNA64,
            if forward { prefix } else { "0" },
            if nan { prefix } else { "0" },
        );
        let expected = rdna_dxil(forward, nan);
        assert!(ordinary != expected);
        assert!(
            emitted(&on, &name) == expected,
            "{mode:?}: forward={forward} non_nan={nan}"
        );
    }

    let unlisted = run(mode, root.path(), RDNA64, "ffffffff", "ffffffff");
    assert!(emitted(&unlisted, &name) == ordinary);
    for target in [
        &[(WAVE, "32"), (RDNA, "1")][..],
        &[(WAVE, "64"), (RDNA, "0")],
        &[("LEONIDA_HOST_WAVE", "32"), (RDNA, "1")],
    ] {
        let off = run(mode, root.path(), target, "0", "0");
        let on = run(mode, root.path(), target, &name, &name);
        assert!(
            emitted(&on, &name) == emitted(&off, &name),
            "{mode:?} {target:?}"
        );
    }
    let default = emitted(&run(mode, root.path(), &[], &name, &name), &name);
    match mode {
        Mode::Validate => {
            assert!(default == emitted(&run(mode, root.path(), &[], "0", "0"), &name))
        }
        #[cfg(feature = "diagnostics")]
        Mode::Replay => assert!(default == rdna_dxil(true, true)),
    }
}

#[test]
fn fixture_has_two_independent_dxil_changes() {
    let mut variants = std::collections::HashSet::new();
    for (empty_forward, known_non_nan) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        assert!(
            variants.insert(rdna_dxil(empty_forward, known_non_nan)),
            "forward={empty_forward} non_nan={known_non_nan}"
        );
    }
}

#[test]
fn validate_selects_named_compute_forms() {
    check_selection(Mode::Validate);
}

#[cfg(feature = "diagnostics")]
#[test]
fn replay_selects_named_compute_forms() {
    check_selection(Mode::Replay);
}

#[test]
fn validate_distinguishes_selected_containers_with_identical_code() {
    let root = tempdir().unwrap();
    let selected = container();
    let mut other = selected.clone();
    other[4] = 1; // different DXBC header, identical native code
    let (named, unnamed) = (hash(&selected), hash(&other));
    let inputs = root.path().join("containers");
    fs::create_dir(&inputs).unwrap();
    // An executable can hold several containers with unrelated bytes between and after them.
    let embedded = [&selected[..], b"padding", &other, b"tail"].concat();
    fs::write(inputs.join("embedded"), embedded).unwrap();
    let off = run(Mode::Validate, root.path(), RDNA64, "0", "0");
    assert_eq!(
        fs::read_dir(off.path()).unwrap().count(),
        1,
        "both wrappers use the same form"
    );
    let out = run(Mode::Validate, root.path(), RDNA64, &named, "0");
    assert!(emitted(&out, &named) == rdna_dxil(true, false));
    assert!(emitted(&out, &unnamed) == rdna_dxil(false, false));
}

/// An SGD5 record with literal, uncompressed DEFLATE blocks.
fn packed(blocks: &[&[u8]]) -> Vec<u8> {
    let mut deflate = Vec::new();
    let mut unpacked = 0;
    for (i, &bytes) in blocks.iter().enumerate() {
        let size = u16::try_from(bytes.len()).unwrap();
        deflate.push(u8::from(i + 1 == blocks.len()));
        deflate.extend(size.to_le_bytes());
        deflate.extend((!size).to_le_bytes());
        deflate.extend(bytes);
        unpacked += u32::from(size);
    }
    let size = 12 + deflate.len() as u32;
    let mut record = b"SGD5\x00\x3c".to_vec();
    for n in [size, 0x000d_dce7, size, unpacked] {
        record.extend(n.to_le_bytes());
    }
    record.extend(deflate);
    record
}

/// Compare every dumped container's identity and its full emitted DXIL digest.
fn emitted_hashes(out: &TempDir) -> Vec<(String, blake3::Hash)> {
    let mut hashes: Vec<_> = fs::read_dir(out.path())
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap();
            let id = name
                .rsplit(|c: char| !c.is_ascii_hexdigit())
                .find(|s| s.len() == 16)
                .unwrap();
            (id.to_owned(), blake3::hash(&fs::read(path).unwrap()))
        })
        .collect();
    hashes.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    hashes
}

fn check_padded(mode: Mode, pack: bool) {
    let root = tempdir().unwrap();
    let inputs = root.path().join("containers");
    fs::create_dir(&inputs).unwrap();
    let mut bytes = container();
    let declared = hash(&bytes);
    bytes.extend([0; 16]);
    let full = hash(&bytes);
    if pack {
        fs::write(inputs.join("shaders.sgd"), packed(&[&bytes])).unwrap();
    } else {
        let file = match mode {
            Mode::Validate => inputs.join("input.cdxil"),
            #[cfg(feature = "diagnostics")]
            Mode::Replay => inputs.join(format!("{full}.cdxil")),
        };
        fs::write(file, bytes).unwrap();
    }
    capture(root.path(), &full);
    let actual = [&full, &declared]
        .map(|selector| emitted_hashes(&run(mode, root.path(), RDNA64, selector, "0")));
    let expected =
        [true, false].map(|forward| vec![(full.clone(), blake3::hash(rdna_dxil(forward, false)))]);
    assert_eq!(
        actual, expected,
        "{mode:?} packed={pack}, full/header selection"
    );
}

#[test]
fn validate_padded_raw_container_uses_all_supplied_bytes() {
    check_padded(Mode::Validate, false);
}

#[test]
fn validate_padded_packed_container_uses_all_unpacked_bytes() {
    check_padded(Mode::Validate, true);
}

#[test]
fn validate_finds_a_shader_with_record_shaped_private_data() {
    let ordinary = container();
    let program = dxbc::Container::parse(&ordinary)
        .unwrap()
        .part(FourCC::ACCC)
        .unwrap()
        .data;
    let private: Vec<u8> = [16, 0x000d_dce7, 16, 4, u32::MAX]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let raw = dxbc::build(&[(FourCC::ACCC, program), (FourCC(*b"PRIV"), &private)]);
    let end = compute_container(&0xbf81_0000u32.to_le_bytes(), 0, &[]); // s_endpgm
    let mut frame = packed(&[&end]);
    assert!(frame.len() <= 0x140);
    frame.resize(0x140, 0);

    let root = tempdir().unwrap();
    let inputs = root.path().join("containers");
    fs::create_dir(&inputs).unwrap();
    let mixed = inputs.join("mixed.bin");
    let separate = inputs.join("other.cdxil");
    fs::write(&mixed, &raw).unwrap();
    fs::write(&separate, &end).unwrap();
    let check = || emitted_hashes(&run(Mode::Validate, root.path(), RDNA64, "0", "0"));
    let expected = check();
    assert_eq!(expected.len(), 2);
    let outside = root.path().join("loose.cdxil");
    fs::rename(separate, &outside).unwrap();
    // An earlier header points into the later shader at its private part.
    // Its offset does not own the later shader's independent header and table.
    let mut prefix = raw[..36].to_vec();
    let extent = (prefix.len() + raw.len()) as u32;
    let private_part = dxbc::Container::parse(&raw).unwrap().part(FourCC(*b"PRIV")).unwrap().offset;
    let alleged_part = (prefix.len() + private_part) as u32;
    prefix[24..28].copy_from_slice(&extent.to_le_bytes());
    prefix[28..32].copy_from_slice(&1u32.to_le_bytes());
    prefix[32..36].copy_from_slice(&alleged_part.to_le_bytes());
    for (input, offset) in [
        ([&frame[..], &raw].concat(), 0x140),
        ([&raw[..], &frame].concat(), 0),
        ([&frame[..], &prefix, &raw].concat(), 0x140 + prefix.len()),
    ] {
        fs::write(&mixed, input).unwrap();
        assert_eq!(check(), expected);
        let survey = clean_command(env!("CARGO_BIN_EXE_leonida"))
            .args(["shader-info", "--verbose"])
            .args([&mixed, &outside])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&survey.stdout);
        let stderr = String::from_utf8_lossy(&survey.stderr);
        assert!(
            survey.status.success() && !stderr.contains("corrupt record"),
            "{stderr}"
        );
        assert!(
            stdout.contains(&format!("mixed.bin@{offset:#x} #{}", hash(&raw))),
            "{stdout}"
        );
        assert!(stdout.contains("3 (in 2 files)"), "{stdout}");
        #[cfg(feature = "diagnostics")]
        {
            // An empty capture cache forces replay to find the container in this file.
            let recording = tempdir().unwrap();
            let id = hash(&raw);
            capture(recording.path(), &id);
            let config = recording.path().join("leonida.toml");
            fs::write(&config, "").unwrap();
            let paths = [
                ("LEONIDA_CONFIG", config.to_str().unwrap()),
                ("LEONIDA_TEST_TITLES", mixed.to_str().unwrap()),
            ];
            let replay = run(Mode::Replay, recording.path(), &paths, "0", "0");
            let reference = expected.iter().find(|(name, _)| name == &id).unwrap();
            assert_eq!(emitted_hashes(&replay), std::slice::from_ref(reference));
            let kept = recording.path().join("containers").join(format!("{id}.cdxil"));
            assert_eq!(fs::read(kept).unwrap(), raw);
        }
    }
}

#[test]
fn validate_finds_raw_shaders_after_either_packing_of_the_same_record() {
    let root = tempdir().unwrap();
    let inputs = root.path().join("containers");
    fs::create_dir(&inputs).unwrap();
    let file = inputs.join("mixed.bin");
    let raw = compute_container(&0xbf81_0000u32.to_le_bytes(), 0, &[]); // s_endpgm
    fs::write(&file, &raw).unwrap();
    let raw_id = hash(&raw);
    let raw_dxil = emitted(&run(Mode::Validate, root.path(), RDNA64, "0", "0"), &raw_id);
    let mut bytes = container();
    bytes.extend([0; 16]);
    let full = hash(&bytes);
    let mut expected = vec![
        (full.clone(), blake3::hash(rdna_dxil(true, false))),
        (raw_id, blake3::hash(&raw_dxil)),
    ];
    expected.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for record in [packed(&[&bytes[..2], &bytes[2..]]), packed(&[&bytes])] {
        fs::write(&file, [record.as_slice(), raw.as_slice()].concat()).unwrap();
        assert_eq!(
            emitted_hashes(&run(Mode::Validate, root.path(), RDNA64, &full, "0")),
            expected
        );
    }
}

#[cfg(feature = "diagnostics")]
#[test]
fn replay_padded_container_uses_all_supplied_bytes() {
    check_padded(Mode::Replay, false);
}

#[test]
fn census_counts_the_blocks_written_in_each_form() {
    let root = tempdir().unwrap();
    let inputs = root.path().join("containers");
    fs::create_dir(&inputs).unwrap();
    let bytes = container();
    let name = hash(&bytes);
    fs::write(inputs.join("compute.cdxil"), bytes).unwrap();
    let table = root.path().join("census.tsv");
    let target = [
        (RDNA, "1"),
        (WAVE, "64"),
        ("LEONIDA_SHADER_CENSUS", table.to_str().unwrap()),
    ];
    for (selector, selected) in [("0", false), (&name[..], true), ("ffffffff", false)] {
        let out = run(Mode::Validate, root.path(), &target, selector, "0");
        assert!(emitted(&out, &name) == rdna_dxil(selected, false));
    }
    let table = fs::read_to_string(table).unwrap();
    let rows: Vec<_> = table.lines().collect();
    let counts: Vec<u32> = rows
        .iter()
        .map(|line| {
            line.split('\t')
                .find_map(|f| f.strip_prefix("blocks="))
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    // The validated DXIL has two empty forward blocks only in the ordinary form.
    assert_eq!(counts, [6, 4, 6]);
    assert_eq!(rows[0], rows[2], "the unlisted form keeps the stock census");
}

fn check_unmatched_nan(mask: &str) {
    let root = tempdir().unwrap();
    let inputs = root.path().join("containers");
    fs::create_dir(&inputs).unwrap();
    let bytes = compute_container(&0xbf81_0000u32.to_le_bytes(), 0, &[]); // s_endpgm
    let name = hash(&bytes);
    fs::write(inputs.join("end.cdxil"), bytes).unwrap();
    let target = [(RDNA, "1"), (WAVE, "64"), ("LEONIDA_SHADER_OPT", mask)];
    let off = emitted(&run(Mode::Validate, root.path(), &target, "0", "0"), &name);
    let on = emitted(
        &run(Mode::Validate, root.path(), &target, "0", &name),
        &name,
    );
    assert!(
        on == off,
        "mask {mask}, off {} bytes, on {} bytes",
        off.len(),
        on.len()
    );
}

#[test]
fn unmatched_nan_mask_zero_is_byte_identical() {
    check_unmatched_nan("0");
}

#[test]
fn unmatched_nan_mask_one_is_byte_identical() {
    check_unmatched_nan("1");
}
