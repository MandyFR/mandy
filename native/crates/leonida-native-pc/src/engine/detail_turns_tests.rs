use super::*;

fn entry(weight: u8, wants: u8, has: u8) -> Entry {
    Entry { weights: [weight, 0], of: 9, wants, has }
}

#[test]
fn an_entry_is_read_as_the_engine_has_it() {
    let bytes = [0, 0, 0, 0, 0, 0, 40, 70, 0x45, 0x23, 0xFE, 0, 0, 0x80 | 3 << 1 | 1, 0xF0 | 6 << 1 | 1, 0xFF];
    let words = [0, 8].map(|at| u64::from_le_bytes(bytes[at..][..8].try_into().unwrap()));
    let it = Entry::new(words);
    assert_eq!((it.weights, it.of, it.wants, it.has), ([40, 70], 0x2_2345, 3, 6));
    // The larger of the two, whichever it is.
    assert_eq!(it.weight(), 70);
    assert_eq!(Entry { weights: [70, 40], ..it }.weight(), 70);
}

#[test]
fn what_goes_back_soon_is_counted() {
    let t = Turns::new();
    let all = || [&t.changes, &t.back, &t.idle].map(|n| n.load(Relaxed));
    let saw = |wants, has, at| t.saw(5, &entry(1, wants, has), || at);
    saw(3, 3, 0);
    saw(3, 3, 100);
    assert_eq!(all(), [0, 0, 0]);
    saw(3, 2, 1000);
    assert_eq!(all(), [1, 0, 0], "a change, but not back to anything");
    saw(3, 3, 1000 + SOON - 1);
    assert_eq!(all(), [2, 1, 1], "nobody had asked for it");
    saw(3, 2, 1000 + 2 * SOON - 1);
    assert_eq!(all(), [3, 1, 1], "that took too long to be for nothing");
    // It went away and came back: there was another use for it.
    saw(1, 2, 1100 + 2 * SOON);
    saw(3, 2, 1200 + 2 * SOON);
    assert_eq!(all(), [5, 2, 1]);
    // What the engine puts into the entry next is another.
    t.saw(5, &Entry { of: 10, ..entry(1, 3, 3) }, || 1300 + 2 * SOON);
    t.saw(6, &entry(1, 3, 3), || 1300 + 2 * SOON);
    assert_eq!(all(), [5, 2, 1]);
}

#[test]
fn entries_next_to_each_other_are_two() {
    let entries = [[0u64; 2]; 3];
    let [first, second, third] = [0, 1, 2].map(|n| place(&entries[n]));
    assert_eq!((second - first, third - first), (1, 2));
    assert_eq!(place((16 * 70_000) as *const _), 70_000);
}

#[test]
fn what_is_new_has_nothing_to_go_back_to() {
    let t = Turns::new();
    let all = || [&t.changes, &t.back, &t.idle].map(|n| n.load(Relaxed));
    t.saw(5, &entry(1, 3, 3), || 1);
    t.saw(5, &entry(1, 3, 0), || 2);
    assert_eq!(all(), [1, 0, 0], "to the coarsest, where it never was");
    // The same textures in another entry are another thing that is shown.
    t.saw(6, &entry(1, 3, 2), || 3);
    assert_eq!(all(), [1, 0, 0]);
    // An entry with no textures is nobody's.
    t.saw(7, &Entry { of: 0, ..entry(1, 3, 3) }, || 4);
    t.saw(7, &Entry { of: 0, ..entry(1, 3, 2) }, || 5);
    assert_eq!(all(), [1, 0, 0]);
}

#[test]
fn what_was_seen_comes_out_of_its_word_as_it_went_in() {
    let seen = Seen { of: 0x3_FFFF, level: 3, before: NONE, wants: 2, at: (1 << 37) - 1 };
    assert_eq!(Seen::of_word(seen.word()), seen);
    let seen = Seen { of: 1, level: 0, before: 3, wants: 7, at: 12 };
    assert_eq!(Seen::of_word(seen.word()), seen);
}

#[test]
fn the_engine_hears_what_it_would_say_itself() {
    // (In the order the engine keeps them: a byte each at 48 and 56, and all else of the word is another thing's.)
    for (a, b) in [(0u64, 0u64), (68, 12), (12, 68), (255, 1), (0, 255)] {
        let entry = [a << 48 | b << 56 | 0xFFFF_FFFF_FFFF, 9 | 3 << 41 | 3 << 49];
        // SAFETY: an entry of the test's own.
        assert_eq!(unsafe { weighs(&entry) }, a.max(b));
    }
}

#[test]
fn the_engine_has_this_function() {
    let Some(file) = crate::engine::mapped::program() else { return };
    let code = crate::engine::mapped::code(&file, WEIGHS, 21).expect("in the file");
    assert_eq!(code[..WEIGHS_ENTRY.len()], WEIGHS_ENTRY);
    // (All of it. The lowest byte of its answer is the larger of the two, and nothing else is done. Where that is the first, the second stays above it: the
    // one caller takes the lowest byte only.)
    assert_eq!(blake3::hash(&code).to_hex().as_str(), "c18baae522e1c61dded466811b11eb77736b0d5498a8cd865f4aaf6434292309");
}
