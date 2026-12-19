//! `LEONIDA_RAY_BUDGET_FULL`'s translator rule (`emit::ray_budget`), on whole containers written
//! by hand (`half_pairs/containers.rs`): with the switch off or on, a program other than the ray
//! budget's cull translates byte for byte as without the rule and keeps its cache key (the rule
//! is keyed by that one program's hash). The change of the cull's code itself is checked word for
//! word in `emit/ray_budget.rs`.
//! In a test binary of its own: the switch is process-wide.

#[path = "half_pairs/containers.rs"]
mod containers;

use leonida_shader::emit::{self, ray_budget};

fn translated(container: &[u8]) -> Option<Vec<u8>> {
    emit::translate(container).ok().map(|s| s.dxil)
}

#[test]
fn the_switch_changes_no_other_program() {
    let others = [
        containers::packing_pixel_container(),
        containers::packing_vertex_container(),
    ];
    let rules = [9u8; 32];

    ray_budget::set_full(false);
    let off: Vec<_> = others.iter().map(|c| translated(c)).collect();
    assert!(
        off.iter().all(Option::is_some),
        "the hand-written containers translate"
    );
    for c in &others {
        assert!(!ray_budget::found(c));
        assert!(!ray_budget::changes(c));
        assert_eq!(ray_budget::keyed(c, rules), rules);
    }

    ray_budget::set_full(true);
    let on: Vec<_> = others.iter().map(|c| translated(c)).collect();
    let keys: Vec<_> = others.iter().map(|c| ray_budget::keyed(c, rules)).collect();
    let changes: Vec<_> = others.iter().map(|c| ray_budget::changes(c)).collect();
    ray_budget::set_full(false);

    assert_eq!(on, off);
    assert_eq!(keys, [rules; 2]);
    assert_eq!(changes, [false; 2]);
}
