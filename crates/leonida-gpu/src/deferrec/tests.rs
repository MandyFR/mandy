//! What needs no list; the lists are in `barriers/recorder/deferred_tests.rs`.

use super::{Owner, chunk_of, longest_first, workers_of};

#[test]
fn the_settings_are_read_within_bounds() {
    for (asked, want) in [(None, 256), (Some("64"), 64), (Some(" 1024 "), 1024), (Some("0"), 16), (Some("999999"), 4096), (Some("x"), 256)] {
        assert_eq!(chunk_of(asked), want, "{asked:?}");
    }
    for (asked, processors, want) in
        [(None, 2, 2), (None, 12, 4), (None, 22, 6), (None, 64, 6), (Some("1"), 22, 1), (Some("0"), 22, 1), (Some("99"), 22, 16), (Some(""), 22, 6)]
    {
        assert_eq!(workers_of(asked, processors), want, "{asked:?} on {processors}");
    }
}

#[test]
fn one_thread_at_a_time_makes_what_waits() {
    let mut owner = Owner::default();
    assert!(!owner.taken(), "nothing waits");
    assert!(owner.handed(), "a thread is asked for the first");
    assert!(!owner.handed(), "and not for what follows until it is made");
    assert!(owner.taken(), "a waiter or a thread of ours, whoever is first");
    assert!(!owner.taken(), "and nobody else");
    assert!(!owner.handed(), "what comes meanwhile is the same thread's");
    owner = Owner::default();
    assert!(owner.handed());
}

#[test]
fn the_longest_list_is_helped_first_and_those_begun_are_not() {
    assert_eq!(longest_first(&[3, 0, 9, 3, 1]), [2, 0, 3, 4]);
    assert!(longest_first(&[0, 0]).is_empty());
    assert!(longest_first(&[]).is_empty());
}
