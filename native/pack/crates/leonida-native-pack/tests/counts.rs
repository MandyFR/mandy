//! What an Intel card's PC makes anew for its typed counts, by whole packs of made-up programs. (One test: the card is one for the whole process.)
#[path = "../../leonida-native-shader/tests/page_boundaries/page_boundary_input.rs"]
#[allow(dead_code)]
mod page_boundary_input;

use leonida_native_pack::{Card, make, program, set_card};

/// `v0` = s1 goes to element s0 of the buffer the table in `s4` names first, by the atomic of number `op`.
const fn counts(op: u32) -> [u32; 7] {
    [
        0xBE80_0000 | 5 << 16 | 3 << 8 | 0x80, // s_mov_b32 s5, 0
        0x3D << 26 | 2 << 18 | 8 << 6 | 2, 125 << 25, // s_load_dwordx4 s[8:11], s[4:5], null
        0x7E00_0000 | 1 << 17 | 1 << 9, // v_mov_b32 v1, s0
        0x7E00_0000 | 1 << 9 | 1, // v_mov_b32 v0, s1
        0x38 << 26 | op << 18 | 1 << 13, 0x80 << 24 | 2 << 16 | 1, // buffer_atomic_<op> v0, v1, s[8:11], 0 idxen
    ]
}
/// All that the title does in buffers of a format: add, the unsigned smaller and larger, or. (Of the 797 programs that are others 305 have no add.)
const ADD: u32 = 0x32;
const OTHERS: [u32; 3] = [0x36, 0x38, 0x3A];

/// A compute program of `code`, whose container says of each of `buffers` what it is: `PSV0`'s type (6 an unordered one with a format, 7 a raw one) and kind
/// (10 a buffer with a format, 11 one without), at a register of its own. The code may reach the first.
fn container(code: &[u32], buffers: &[(u32, u32)]) -> Vec<u8> {
    let layout = [[0, 0, 4, 0, 0], [3, 0, 1, 0, 4 | 1 << 8]]; // s[0:3] constants, s4 a table (the root's second)
    let used = [[3 | 3 << 8, 0, 0, 4, 4 | 4 << 8 | 1 << 16]]; // an unordered buffer, first in the table, at register 0, of 4 bytes each
    let used = if code.is_empty() { &[][..] } else { &used[..] };
    let whole = page_boundary_input::container_of(&[code, &[0xBF81_0000]].concat(), 4, 5 << 1, [1, 1, 1], &layout, used);
    let word = |at: usize| u32::from_le_bytes(whole[at..at + 4].try_into().unwrap());
    // (One part so far: its place stands at 32, the part from there on.)
    assert_eq!((word(28), word(32)), (1, 36));
    let mut psv: Vec<u32> = vec![0, buffers.len() as u32];
    if !buffers.is_empty() {
        psv.push(24); // (An entry's length since that part says kinds.)
    }
    (0..).zip(buffers).for_each(|(register, &(resource, kind))| psv.extend([resource, 0, register, register, kind, 0]));
    let first = whole[36..].to_vec();
    let mut out = whole[..28].to_vec();
    let parts = [2, 40, 40 + first.len() as u32];
    out.extend(parts.iter().flat_map(|w| w.to_le_bytes()));
    out.extend(first);
    out.extend(b"PSV0");
    out.extend([4 * psv.len() as u32].iter().chain(&psv).flat_map(|w| w.to_le_bytes()));
    let size = out.len() as u32;
    out[24..28].copy_from_slice(&size.to_le_bytes());
    out
}

#[test]
fn an_intel_card_alone_makes_anew_what_counts_in_a_buffer_of_a_format() {
    if std::env::vars().any(|(name, _)| name.starts_with("LEONIDA_NATIVE_SHADER_")) {
        return;
    }
    let (typed, raw) = ((6, 10), (7, 11));
    let mut programs = vec![
        (0x11, container(&counts(ADD), &[typed])),
        // (It counts in the other one: made anew for nothing, and comes out as it was. No list says of a program which it is.)
        (0x12, container(&counts(ADD), &[raw, typed])),
        (0x13, container(&counts(ADD), &[raw])),
        (0x14, container(&[], &[typed])),
        (0x15, container(&[], &[])),
    ];
    programs.extend((0x21..).zip(OTHERS.map(|op| container(&counts(op), &[typed]))));
    let changed = 2 + OTHERS.len();
    let nvidia = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, mac: false, rays: true, barycentrics: true };
    let amd = Card { nvidia: false, amd: true, lanes: 64, ..nvidia };
    let intel = Card { nvidia: false, intel: true, ..nvidia };
    let at = std::env::temp_dir().join(format!("leonida-pack-counts-{}", std::process::id()));
    for (card, anew) in [(intel, changed), (Card { rays: false, ..intel }, changed), (nvidia, 0), (Card { nvidia: false, ..nvidia }, 0), (Card { rdna3: true, ..amd }, programs.len()), (amd, programs.len())] {
        let of = |name: &str, before| {
            let work = at.join(format!("work-{name}"));
            std::fs::create_dir_all(&work).unwrap();
            let out = at.join(name);
            let went = make(&programs, card, before, &work, &out, 2, &|_| Ok(()), &|_, _| ()).unwrap();
            assert!(went.missing.is_empty(), "{card}: {}", went.missing.iter().map(|m| m.why.as_str()).collect::<Vec<_>>().join("; "));
            assert_eq!(went.made[..].iter().sum::<usize>(), programs.len(), "{card}");
            (out, went.taken)
        };
        let (old, taken) = of("old", None);
        assert_eq!(taken, 0);
        assert_eq!(of("behind-5", Some((old.as_path(), 5))).1, programs.len() - anew, "{card}: behind a pack of number 5");
        // (A Radeon's are all made anew behind that one too.)
        let kept = if card.amd { 0 } else { programs.len() };
        assert_eq!(of("behind-6", Some((old.as_path(), 6))).1, kept, "{card}: behind one of number 6");
        // The same code, by what its container says of the buffer: two programs on an Intel card, one on every other.
        set_card(card);
        let code = |n: usize| program(programs[n].0, &programs[n].1, false).into_iter().next().unwrap().map(|made| made.code).ok().unwrap();
        assert_eq!((code(0) != code(2), code(1) != code(2)), (card.intel, false), "{card}");
        std::fs::remove_dir_all(&at).unwrap();
    }
}