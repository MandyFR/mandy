//! A program at which the converter gives up does nothing to the next one on the same thread: that comes out as if the first had never been there. (One test: the
//! card is one for the whole process.)
#[path = "../../leonida-native-shader/tests/page_boundaries/page_boundary_input.rs"]
#[allow(dead_code)]
mod page_boundary_input;

use leonida_native_pack::{program, set_card};
use leonida_native_shader::{SWITCHES, emit::without_lean};

/// A compute program that divides by way of a reciprocal, bounds and masks, and counts at the place it comes to. The clean-up that NVIDIA's cards have makes another
/// of it.
fn divides() -> Vec<u8> {
    let code = [
        0xBE80_0000 | 5 << 16 | 3 << 8 | 0x80, // s_mov_b32 s5, 0
        0x3D << 26 | 2 << 18 | 8 << 6 | 2, 125 << 25, // s_load_dwordx4 s[8:11], s[4:5], null
        0x7E00_0000 | 1 << 17 | 1 << 9 | 0x81, // v_mov_b32 v1, 1
        0x7E00_0000 | 6 << 9 | 1, // v_cvt_f32_u32 v0, s1
        0x7E00_0000 | 2 << 17 | 6 << 9, // v_cvt_f32_u32 v2, s0
        0x7E00_0000 | 3 << 17 | 0x2A << 9 | 0x102, // v_rcp_f32 v3, v2
        0x08 << 25 | 0x103, // v_mul_f32 v0, v3, v0
        0x10 << 25 | 2 << 9 | 0x100, // v_max_f32 v0, v0, v2
        0x7E00_0000 | 7 << 9 | 0x100, // v_cvt_u32_f32 v0, v0
        0x1B << 25 | 0x9F, // v_and_b32 v0, 31, v0
        0x38 << 26 | 0x32 << 18 | 1 << 13, 0x80 << 24 | 2 << 16 | 1, // buffer_atomic_add v0, v1, s[8:11], 0 idxen
        0xBF81_0000, // s_endpgm
    ];
    let layout = [[0, 0, 4, 0, 0], [3, 0, 1, 0, 4 | 1 << 8]]; // s[0:3] constants, s4 a table (the root's second)
    let used = [[3 | 3 << 8, 0, 0, 4, 4 | 4 << 8 | 1 << 16]]; // an unordered buffer, first in the table, at register 0, of 4 bytes each
    page_boundary_input::container_of(&code, 4, 5 << 1, [8, 8, 1], &layout, &used)
}

#[test]
fn the_next_program_comes_out_the_same_behind_a_panic() {
    // (What is made goes by the converter's switches, too.)
    if SWITCHES.iter().any(|name| std::env::var_os(name).is_some()) {
        return;
    }
    set_card("nvidia-32".parse().expect("a kind of card"));
    let container = divides();
    let next = || -> Vec<Vec<u8>> {
        let made = program(1, &container, false).into_iter();
        made.map(|made| made.unwrap_or_else(|missing| panic!("{}", missing.why)).code).collect()
    };
    let usual = next();
    // (Were the switch left on, this program would show it.)
    assert!(without_lean(next) != usual, "its plain form is the usual one: nothing can be seen by it");
    // As the maker has it where it makes a program's plain form: the converter gives up in the midst, and the thread goes on with the next one.
    let gave_up = std::panic::catch_unwind(|| without_lean(|| -> Vec<Vec<u8>> { panic!("on purpose") }));
    assert!(gave_up.is_err());
    assert!(next() == usual, "the next program was made as the one before it was to be");
}
