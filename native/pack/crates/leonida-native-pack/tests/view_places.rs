//! Which programs an NVIDIA card's PC makes anew since their places in the heap of views end, by whole packs of made-up programs. (One test: the card is one
//! for the whole process.)
#[path = "../../leonida-native-shader/tests/page_boundaries/page_boundary_input.rs"]
#[allow(dead_code)]
mod page_boundary_input;

use leonida_native_pack::{Card, make, program, set_card};
use leonida_native_shader::emit;

/// s1 is added at byte s0 of the buffer that descriptor number s0 of the heap at `s4` names.
const ADDS: [u32; 10] = [
    0x8000_0000 | 0x1E << 23 | 6 << 16 | 0x85 << 8, // s_lshl_b32 s6, s0, 5
    0x8000_0000 | 4 << 16 | 6 << 8 | 4, // s_add_u32 s4, s4, s6
    0xBE80_0000 | 5 << 16 | 3 << 8 | 0x80, // s_mov_b32 s5, 0
    0x3D << 26 | 2 << 18 | 8 << 6 | 2, 125 << 25, // s_load_dwordx4 s[8:11], s[4:5], null
    0x7E00_0000 | 1 << 17 | 1 << 9, // v_mov_b32 v1, s0
    0x7E00_0000 | 1 << 9 | 1, // v_mov_b32 v0, s1
    0x38 << 26 | 0x32 << 18 | 1 << 12, 0x80 << 24 | 2 << 16 | 1, // buffer_atomic_add v0, v1, s[8:11], 0 offen
    0xBF80_0000, // s_nop 0
];

/// A compute program of `code`, with constants in s[0:3] and in s4 the whole heap of views where it `has` that.
fn container(code: &[u32], has: bool) -> Vec<u8> {
    let layout = [[0, 0, 4, 0, 0], [5, 0, 1, 0, 4 | 1 << 8]];
    page_boundary_input::container_of(&[code, &[0xBF81_0000]].concat(), 4, 5 << 1, [1, 1, 1], &layout[..1 + usize::from(has)], &[])
}

#[test]
fn an_nvidia_card_alone_makes_anew_what_works_out_places_in_the_heap() {
    if std::env::vars().any(|(name, _)| name.starts_with("LEONIDA_NATIVE_SHADER_")) {
        return;
    }
    // (The second has the heap and takes nothing from it: made anew for nothing, and comes out as it was.)
    let programs = [(0x11, container(&ADDS, true)), (0x12, container(&[], true)), (0x13, container(&[], false))];
    let nvidia = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, mac: false, rays: true, barycentrics: true };
    let amd = Card { nvidia: false, amd: true, lanes: 64, ..nvidia };
    let at = std::env::temp_dir().join(format!("leonida-pack-places-{}", std::process::id()));
    for (card, anew) in [(nvidia, 2), (Card { nvidia: false, intel: true, ..nvidia }, 0), (Card { nvidia: false, ..nvidia }, 0), (amd, 0)] {
        let of = |name: &str, before| {
            let work = at.join(format!("work-{name}"));
            std::fs::create_dir_all(&work).unwrap();
            let out = at.join(name);
            let went = make(&programs, card, before, &work, &out, 2, &|_| Ok(()), &|_, _| ()).unwrap();
            assert!(went.missing.is_empty(), "{card}: {}", went.missing.iter().map(|m| m.why.as_str()).collect::<Vec<_>>().join("; "));
            (out, went.taken)
        };
        let old = of("old", None).0;
        if !card.amd {
            assert_eq!(of("behind-6", Some((old.as_path(), 6))).1, programs.len() - anew, "{card}: behind a pack of number 6");
        }
        assert_eq!(of("behind-7", Some((old.as_path(), 7))).1, programs.len(), "{card}: behind one of this number");
        // The place has an end on every card: with none asked for the program is another, and one that takes nothing from the heap is not.
        set_card(card);
        let code = |n: usize| program(programs[n].0, &programs[n].1, false).into_iter().next().unwrap().map(|made| made.code).ok().unwrap();
        let ends = [code(0), code(1)];
        emit::set_view_title_limit(0);
        assert_eq!((code(0) != ends[0], code(1) != ends[1]), (true, false), "{card}");
        std::fs::remove_dir_all(&at).unwrap();
    }
}