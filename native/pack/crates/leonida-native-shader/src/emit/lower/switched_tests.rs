//! Each switch a thread has for the program it is at is as before behind a panic inside: the maker of the pack goes on with the next one.
use crate::switched::assert_comes_back;

#[test]
fn the_switches_of_the_lowering_come_back_behind_a_panic() {
    use super::*;
    assert_comes_back("rooted", &ROOTED, |f| with_rooted(true, f));
    assert_comes_back("unknown rows", &UNKNOWN_ROWS, |f| with_unknown_rows(true, f));
    assert_comes_back("tables", &TABLES, |f| with_tables(true, f));
    assert_comes_back("helper at entry", &HELPER_AT_ENTRY, |f| with_helper_at_entry(f));
    assert_comes_back("kills going on", &KILLS_GO_ON, |f| with_kills_going_on(f));
    assert_comes_back("own turns", &OWN_TURNS, |f| with_own_turns(f));
    assert_comes_back("made", &MADE, |f| with_made(f));
    assert_comes_back("console branches", &CONSOLE_BRANCHES, |f| with_console_branches(f));
    assert_comes_back("local waves, any", &LOCAL_ANY, |f| with_local_waves_any(f));
    assert_comes_back("local waves", &LOCAL_WAVES, |f| with_local_waves(f));
    assert_comes_back("local waves, inside the other", &LOCAL_WAVES, |f| with_local_waves_any(f));
    assert_comes_back("idle reads", &IDLE_LDS_READS, |f| with_idle_lds_reads(true, f));
    assert_comes_back("typed counts", &TYPED_COUNTS, |f| with_typed_counts(true, f));
    assert_comes_back("agreed branches", &AGREED_BRANCHES, |f| with_agreed_branches(true, f));
    assert_comes_back("first bits of nothing", &FIRST_BITS_OF_NOTHING, |f| with_first_bits_of_nothing(true, f));
    assert_comes_back("exact thirds", &EXACT_THIRDS, |f| with_exact_thirds(Some(7), f));
    assert_comes_back("measured", &MEASURED, |f| with_measured_descriptors(f));
    assert_comes_back("quad mask", &QUAD_MASK, |f| with_quad_mask(f));
}

/// Four are asked for with a yes or a no: one that is on already stays so inside and behind a call that says no, and is off again behind the one that said yes.
#[test]
fn a_switch_that_is_on_stays_on_where_nobody_asks_for_it() {
    use super::*;
    fn stays_on(what: &str, cell: &'static std::thread::LocalKey<std::cell::Cell<bool>>, with: impl Fn(bool, &dyn Fn())) {
        with(true, &|| {
            with(false, &|| assert!(cell.get(), "{what}: off inside"));
            assert!(cell.get(), "{what}: off behind");
        });
        assert!(!cell.get(), "{what}: still on");
    }
    stays_on("idle reads", &IDLE_LDS_READS, |on, f| with_idle_lds_reads(on, f));
    stays_on("typed counts", &TYPED_COUNTS, |on, f| with_typed_counts(on, f));
    stays_on("agreed branches", &AGREED_BRANCHES, |on, f| with_agreed_branches(on, f));
    stays_on("first bits of nothing", &FIRST_BITS_OF_NOTHING, |on, f| with_first_bits_of_nothing(on, f));
}

#[test]
fn the_switches_of_the_translation_come_back_behind_a_panic() {
    use crate::emit::{BY_DEPTH, MESH_LANES, PLAIN, with_kills_by_depth, with_mesh_lanes, without_lean};
    assert_comes_back("plain", &PLAIN, |f| without_lean(f));
    assert_comes_back("mesh lanes", &MESH_LANES, |f| with_mesh_lanes(4, f));
    assert_comes_back("kills by depth", &BY_DEPTH, |f| {
        let _ = with_kills_by_depth(|| {
            f();
            unreachable!()
        });
    });
}
