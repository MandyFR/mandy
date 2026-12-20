//! The `no_vignette` option's translator rule (`emit::vignette`), on whole containers written
//! by hand (`half_pairs/containers.rs`): with the option off every translation and cache key is
//! the one made without the rule; with it on, only a program of the composite's shape gets
//! another key, and the others translate byte for byte as with it off.
//! In a test binary of its own: the option is a process-wide switch.

#[path = "half_pairs/containers.rs"]
mod containers;

use leonida_shader::emit::{self, vignette};

const NOP: u32 = 0xbf80_0000;

/// `s_buffer_load_dwordx4 s[8:11], s[0:3], 0x220` ; `s_waitcnt` ; `s_cmp_eq_u32 s11, 0` ;
/// `branch` over 83 `s_nop`: the vignette's guard and a block in its place.
fn guard(branch: u32) -> Vec<u32> {
    let mut words = vec![0xf428_0200, 0xfa00_0220, 0xbf8c_0000, 0xbf06_800b, branch];
    words.extend(std::iter::repeat_n(NOP, 83));
    words
}

fn translated(container: &[u8]) -> Option<Vec<u8>> {
    emit::translate(container).ok().map(|s| s.dxil)
}

#[test]
fn the_option_changes_only_the_composite_shape_and_nothing_while_off() {
    let composite = containers::pixel_container_after(&guard(0xbf85_0053));
    let others = [
        containers::packing_pixel_container(),
        containers::packing_vertex_container(),
        // (the guard's branch over another length: not the composite's)
        containers::pixel_container_after(&guard(0xbf85_0052)),
    ];
    let rules = [3u8; 32];

    // Off (as at every start without the option).
    assert!(!vignette::left_out());
    let off: Vec<_> = others.iter().map(|c| translated(c)).collect();
    assert!(off[0].is_some() && off[1].is_some(), "the hand-written containers translate");
    for c in others.iter().chain([&composite]) {
        assert!(!vignette::changes(c));
        assert_eq!(vignette::keyed(c, rules), rules);
    }

    // On.
    vignette::leave_out(true);
    let on: Vec<_> = others.iter().map(|c| translated(c)).collect();
    let changes: Vec<bool> = others.iter().map(|c| vignette::changes(c)).collect();
    let composite_changes = vignette::changes(&composite);
    let keys: Vec<_> = others.iter().map(|c| vignette::keyed(c, rules)).collect();
    let composite_key = vignette::keyed(&composite, rules);
    vignette::leave_out(false);

    // Every other program: the same DXIL byte for byte and the same key.
    assert_eq!(on, off);
    assert_eq!(changes, [false; 3]);
    assert_eq!(keys, [rules; 3]);
    // The composite's shape: a key of its own. (Its translation is not compared here: this
    // hand-written container reads its constants through a descriptor the translator does not
    // take, and the change of its code is checked word for word in `emit/vignette.rs`.)
    assert!(composite_changes);
    assert_ne!(composite_key, rules);

    // Off again: as before the option was on.
    assert!(!vignette::changes(&composite));
    assert_eq!(vignette::keyed(&composite, rules), rules);
}
