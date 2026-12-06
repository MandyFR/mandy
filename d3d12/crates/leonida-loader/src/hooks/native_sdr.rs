//! The 1080p and 1440p Series X profiles pair a 3840x2160 UI layout with the requested output.
//! The title's legacy UI branch scales the layout into that output, using the stock display modes and
//! the Settings preview's stock viewport.
//!
//! Adapted from VIctory's `native_1440p.rs` (GPL-3.0-or-later), originally from DexNom/VIctory.

use super::{OUTPUT_ROW, OwnedPatch, SCANOUT_RESERVATION, apply_all, scanout_pool_bytes};

/// The final video-settings store (8 bytes) followed by `vzeroupper` (3 bytes).
const SETTINGS_STORE: usize = 0x1d70b98;
const STORE_LEN: usize = 11;
const STORE_HASH: &str = "9d8829e6720f7624fd7004b8905ccfd6e1d9c6610ec186100f8350e091344038";
/// The branch target is a run of padding between executable functions.
const THUNK: usize = 0x55ff285;
const THUNK_LEN: usize = 59;
const MODE_LEN: usize = 16;
const MODE_HASH: &str = "abfb5438d8153b6a0b8d08f33f4f0066e5383925b55aacc5f669131f3f51d4cf";

/// Applies the selected output and the UI reservation together for the stock mode table.
///
/// # Safety
/// `base` is the mapped retail 1.0.2.1 image, with no title code running yet.
pub(super) unsafe fn apply(base: usize, output: (u32, u32)) -> usize {
    // SAFETY: forwarded from this function's contract.
    unsafe { apply_with_signatures(base, output, [STORE_HASH, MODE_HASH]) }
}

/// Uses the same verification and write path with explicit signatures for synthetic tests.
///
/// # Safety
/// The mapped image at `base` must contain every range used by the profile.
unsafe fn apply_with_signatures(
    base: usize,
    (width, height): (u32, u32),
    [store_hash, mode_hash]: [&str; 2],
) -> usize {
    // SAFETY: both ranges belong to the checked 1.0.2.1 image at `base`.
    let (store, mode) = unsafe {
        (
            &*((base + SETTINGS_STORE) as *const [u8; STORE_LEN]),
            &*((base + OUTPUT_ROW) as *const [u8; MODE_LEN]),
        )
    };
    if blake3::hash(store).to_hex().as_str() != store_hash || blake3::hash(mode).to_hex().as_str() != mode_hash {
        tracing::warn!(width, height, "Series X output settings skipped: unexpected settings store or stock display mode");
        return 0;
    }
    // Clone the verified store before changing the mapping.
    let Some(patches) = patches(store, (width, height)) else {
        tracing::warn!(width, height, "Series X output settings skipped: relative jump is out of range");
        return 0;
    };
    // SAFETY: forwarded from this function's contract.
    let applied = unsafe { apply_all(base, &patches) };
    if applied != 0 {
        tracing::warn!(width, height, "Series X native output with a 4K UI canvas");
    }
    applied
}

fn jump(from: usize, to: usize) -> Option<[u8; 5]> {
    let next = from.checked_add(5)?;
    let displacement = i32::try_from(to as i128 - next as i128).ok()?;
    let mut bytes = [0xe9; 5];
    bytes[1..].copy_from_slice(&displacement.to_le_bytes());
    Some(bytes)
}

fn patches(store: &[u8; STORE_LEN], output: (u32, u32)) -> Option<[OwnedPatch; 3]> {
    let mut thunk = Vec::with_capacity(THUNK_LEN);
    // Original store into [rsi+0x638], then set the legacy UI flag there.
    thunk.extend_from_slice(&store[..8]);
    thunk.extend_from_slice(&[0xc6, 0x86, 0x38, 0x06, 0, 0, 1]);
    // The verified continuation overwrites RAX before reading it.
    // Store each width/height pair at its offset in the video settings block.
    for ((width, height), offset) in [((3840_u32, 2160_u32), 0x3c), (output, 0x54)] {
        thunk.extend_from_slice(&[0x48, 0xb8]); // mov rax, imm64
        thunk.extend_from_slice(&width.to_le_bytes());
        thunk.extend_from_slice(&height.to_le_bytes());
        thunk.extend_from_slice(&[0x48, 0x89, 0x86, offset, 0x06, 0, 0]); // mov [rsi+offset], rax
    }
    thunk.extend_from_slice(&store[8..]); // vzeroupper
    let return_jump = jump(THUNK.checked_add(thunk.len())?, SETTINGS_STORE.checked_add(STORE_LEN)?)?;
    thunk.extend_from_slice(&return_jump);
    assert!(thunk.len() <= THUNK_LEN);
    thunk.resize(THUNK_LEN, 0xcc);

    let mut branch = vec![0x90; STORE_LEN];
    branch[..5].copy_from_slice(&jump(SETTINGS_STORE, THUNK)?);
    let legacy_pool = scanout_pool_bytes(3840, 2160);
    // At 1080p and 1440p the title uses two legacy surfaces and two targets at the output size.
    let ui_pool = legacy_pool + scanout_pool_bytes(output.0, output.1);
    let reservation = |bytes: u32| [&[0xb9][..], &bytes.to_le_bytes()].concat();
    Some([
        OwnedPatch {
            what: "Series X output: reserve two legacy UI surfaces and two output targets",
            rva: SCANOUT_RESERVATION,
            expect: reservation(legacy_pool),
            new: reservation(ui_pool),
        },
        OwnedPatch {
            what: "Series X output: legacy UI settings code",
            rva: THUNK,
            expect: vec![0xcc; THUNK_LEN],
            new: thunk,
        },
        OwnedPatch {
            what: "Series X output: run the UI settings code on each settings copy",
            rva: SETTINGS_STORE,
            expect: store.to_vec(),
            new: branch,
        },
    ])
}

#[cfg(test)]
pub(super) fn assert_retail_expectations<'a>(read: impl Fn(usize, usize) -> &'a [u8]) {
    let store = read(SETTINGS_STORE, STORE_LEN);
    assert_eq!(blake3::hash(store).to_hex().as_str(), STORE_HASH, "video-settings store");
    let mode = read(OUTPUT_ROW, MODE_LEN);
    assert_eq!(blake3::hash(mode).to_hex().as_str(), MODE_HASH, "stock mode row");
    let [pool, thunk, _] = patches(store.try_into().unwrap(), (2560, 1440)).expect("the profile jumps fit");
    assert_eq!(read(thunk.rva, thunk.expect.len()), thunk.expect, "video-settings thunk padding");
    assert_eq!(read(pool.rva, pool.expect.len()), pool.expect, "stock scanout reservation");
}

#[test]
fn native_sdr_profiles_keep_a_4k_ui_canvas_at_1080p_and_1440p() {
    let stock = [0x11; STORE_LEN];
    let destination = |from: i64, bytes: &[u8]| from + 5 + i64::from(i32::from_le_bytes(bytes[1..5].try_into().unwrap()));
    for (output, reservation_mib) in [((1920, 1080), 82), ((2560, 1440), 94)] {
        let [pool, thunk, store] = patches(&stock, output).expect("the profile jumps fit");
        assert_eq!(pool.rva, SCANOUT_RESERVATION);
        assert_eq!(u32::from_le_bytes(pool.new[1..5].try_into().unwrap()), reservation_mib << 20);
        assert_eq!(thunk.rva, THUNK);
        assert_eq!(thunk.new[..8], stock[..8]);
        assert_eq!(thunk.new[14], 1); // The legacy UI flag.
        let dimensions = |i: usize| u32::from_le_bytes(thunk.new[i..i + 4].try_into().unwrap());
        assert_eq!((dimensions(17), dimensions(21)), (3840, 2160));
        assert_eq!((dimensions(34), dimensions(38)), output);
        assert_eq!(thunk.new[49..52], stock[8..]);
        assert_eq!(destination(store.rva as i64, &store.new), THUNK as i64);
        assert_eq!(destination((THUNK + 52) as i64, &thunk.new[52..]), (SETTINGS_STORE + STORE_LEN) as i64);
    }
}

#[test]
fn relative_jump_checks_both_signed_limits_and_the_next_instruction() {
    let positive = i32::MAX as usize + 5;
    assert_eq!(jump(0, positive).unwrap()[1..], i32::MAX.to_le_bytes());
    assert!(jump(0, positive + 1).is_none());
    let negative = (i32::MAX as usize + 1) - 5;
    assert_eq!(jump(negative, 0).unwrap()[1..], i32::MIN.to_le_bytes());
    assert!(jump(negative + 1, 0).is_none());
    assert!(jump(usize::MAX, usize::MAX).is_none());
}

#[test]
fn any_mismatched_mapped_region_leaves_the_profile_unapplied() {
    let output = (1920, 1080);
    let store = [0x11; STORE_LEN];
    let mode = [0x22; MODE_LEN];
    let store_hash = blake3::hash(&store).to_hex();
    let mode_hash = blake3::hash(&mode).to_hex();
    let signatures = [store_hash.as_str(), mode_hash.as_str()];
    let patches = patches(&store, output).unwrap();
    let mut image = vec![0_u8; OUTPUT_ROW + MODE_LEN];
    image[OUTPUT_ROW..OUTPUT_ROW + MODE_LEN].copy_from_slice(&mode);
    for patch in &patches {
        image[patch.rva..patch.rva + patch.expect.len()].copy_from_slice(&patch.expect);
    }
    let ranges = [
        (SETTINGS_STORE, STORE_LEN),
        (OUTPUT_ROW, MODE_LEN),
        (THUNK, THUNK_LEN),
        (SCANOUT_RESERVATION, patches[0].expect.len()),
    ];
    let observed = |bytes: &[u8]| ranges.map(|(at, len)| bytes[at..at + len].to_vec());
    for (rva, _) in ranges {
        image[rva] ^= 1;
        let before = observed(&image);
        // SAFETY: `image` covers every mapped range, and the synthetic instructions are never executed.
        let applied = unsafe { apply_with_signatures(image.as_mut_ptr() as usize, output, signatures) };
        assert_eq!(applied, 0, "mismatch at {rva:#x}");
        assert_eq!(observed(&image), before, "mismatch at {rva:#x} changed another region");
        image[rva] ^= 1;
    }
    // SAFETY: the same private image now has all four expected regions.
    assert_eq!(unsafe { apply_with_signatures(image.as_mut_ptr() as usize, output, signatures) }, patches.len());
    for patch in &patches {
        assert_eq!(image[patch.rva..patch.rva + patch.new.len()], patch.new, "{}", patch.what);
    }
    assert_eq!(image[OUTPUT_ROW..OUTPUT_ROW + MODE_LEN], mode);
}
