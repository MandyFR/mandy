use super::*;

const A: u64 = 0x1000;
const B: u64 = 0x2000;
const WORD: u64 = 0x77;

/// A list that builds a structure at each address, and one whose instances name them.
fn both(b: &mut Book, named: &[u64]) {
    named.iter().for_each(|&at| b.builds(1, at, true));
    b.names(2, 7, named.to_vec(), &[], 0);
}

fn bad(b: &Book) -> [u64; 3] {
    [b.seen.unsent, b.seen.apart, b.seen.unsure]
}

/// On one queue the order in which the lists go decides, not the one they were recorded in; and in one list what comes first.
#[test]
fn on_one_queue_what_went_before_is_there() {
    let mut b = Book::default();
    both(&mut b, &[A, B]);
    b.went(0, 1);
    b.went(0, 2);
    assert_eq!((bad(&b), b.seen.looked, b.seen.tops, b.seen.last), ([0; 3], 2, 1, None));

    let mut b = Book::default();
    both(&mut b, &[A, B]);
    b.went(0, 2);
    b.went(0, 1);
    assert_eq!((bad(&b), b.seen.last), ([2, 0, 0], Some(7)), "the instances went first");

    let mut b = Book::default();
    b.builds(1, A, true);
    b.names(1, 7, vec![A, B], &[], 0);
    b.builds(1, B, true);
    b.went(0, 1);
    assert_eq!(bad(&b), [1, 0, 0], "one before them in the same list, and one behind");
}

/// Two queues know nothing of each other, but for a word one writes and the other waits for, also by way of a third, or if the card is through with it.
#[test]
fn on_two_queues_somebody_has_to_wait() {
    let one = |f: &dyn Fn(&mut Book)| {
        let mut b = Book::default();
        both(&mut b, &[A]);
        b.went(1, 1);
        f(&mut b);
        b.went(0, 2);
        bad(&b)
    };
    let writes = |b: &mut Book, queue: usize, address, value| {
        let over = b.over(queue);
        b.written(address, value, over, Some(queue), |_| false);
    };
    assert_eq!(one(&|_| {}), [0, 1, 0], "nobody waits");
    let waited = |b: &mut Book| {
        writes(b, 1, WORD, 5);
        b.waits(0, WORD, 5, false);
    };
    assert_eq!(one(&waited), [0; 3], "a word written behind it");
    let first = |b: &mut Book| {
        b.waits(0, WORD, 5, false);
        writes(b, 1, WORD, 4);
        writes(b, 1, WORD, 6);
    };
    assert_eq!(one(&first), [0; 3], "waited for before it is written");
    let open = |b: &mut Book| b.waits(0, WORD, 5, false);
    assert_eq!(one(&open), [0, 0, 1], "nobody has written it yet");
    let third = |b: &mut Book| {
        writes(b, 1, WORD, 5);
        b.waits(2, WORD, 5, false);
        writes(b, 2, WORD + 8, 1);
        b.waits(0, WORD + 8, 1, true);
    };
    assert_eq!(one(&third), [0; 3], "by way of a third");
    let through = |b: &mut Book| {
        b.queues[1].ends.push_back((3, 1));
        b.come([0, 3, 0, 0, 0]);
    };
    assert_eq!(one(&through), [0; 3], "the card is through with it");
    let short = |b: &mut Book| {
        b.queues[1].ends.push_back((3, 1));
        b.come([0, 2, 0, 0, 0]);
    };
    assert_eq!(one(&short), [0, 1, 0], "not that far yet");
    let gone = |b: &mut Book| {
        b.queues[1].ends.push_back((3, 1));
        b.come([u64::MAX; QUEUES]);
    };
    assert_eq!(one(&gone), [0, 1, 0], "a lost card is through with nothing");
    let chain = |b: &mut Book| {
        b.waits(2, WORD, 5, false);
        writes(b, 2, WORD + 8, 1);
        b.waits(0, WORD + 8, 1, false);
    };
    assert_eq!(one(&chain), [0, 0, 1], "who it waited for waits itself, for a word nobody has written yet");
    let end = |b: &mut Book| {
        chain(b);
        writes(b, 1, WORD, 5);
    };
    assert_eq!(one(&end), [0; 3], "and that one is written now");
    let before = |b: &mut Book| {
        b.waits(2, WORD, 5, false);
        writes(b, 2, WORD + 8, 1);
        writes(b, 1, WORD, 5);
        b.waits(0, WORD + 8, 1, false);
    };
    assert_eq!(one(&before), [0; 3], "or was before anybody waited");
    let again = |b: &mut Book| {
        waited(b);
        b.builds(3, A, false);
        b.went(1, 3);
    };
    assert_eq!(one(&again), [0; 3], "built again where it is, behind the word: the first one is there");
    let twice = |b: &mut Book| {
        b.waits(0, WORD, 5, false);
        b.waits(0, WORD, 3, false);
        b.written(WORD, 4, Over::default(), None, |_| false);
    };
    assert_eq!(one(&twice), [0, 0, 1], "of two values of a word the later one is waited for");
}

/// Once the word a queue waits for is written, it waits for nothing: what it still has no wait for is told as that.
#[test]
fn a_wait_that_is_answered_leaves_nothing_open() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    b.went(1, 1);
    b.waits(0, WORD, 5, false);
    let over = b.over(2);
    b.written(WORD, 5, over, None, |_| false);
    b.went(0, 2);
    assert_eq!(bad(&b), [0, 1, 0], "it waited for another queue than the one that built it, and that is known");
}

/// Somebody unseen let a queue go on before the write that is seen now: what is over for that one says nothing of when it went.
#[test]
fn who_went_on_before_the_write_is_not_behind_it() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    b.waits(0, WORD, 5, false);
    b.went(1, 1);
    let over = b.over(1);
    b.written(WORD, 6, over, Some(1), |value| value <= 5);
    b.went(0, 2);
    assert_eq!(bad(&b), [0, 0, 1], "nobody knows");
}

/// A queue that waits for a word is not let go on by what it writes there itself behind that wait.
#[test]
fn nobody_lets_himself_go_on() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    b.waits(0, WORD, 3, false);
    let over = b.over(0);
    b.written(WORD, 5, over, Some(0), |_| false);
    b.went(1, 1);
    let over = b.over(1);
    b.written(WORD, 3, over, Some(1), |_| false);
    b.went(0, 2);
    assert_eq!(bad(&b), [0; 3], "the other one's write did");
}

/// Whoever waited for more and then for less is still behind what it waited for first.
#[test]
fn a_wait_for_less_takes_nothing_back() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    let over = b.over(1);
    b.written(WORD, 1, over, None, |_| false);
    b.went(1, 1);
    let over = b.over(1);
    b.written(WORD, 2, over, None, |_| false);
    b.waits(0, WORD, 2, false);
    b.waits(0, WORD, 1, false);
    b.went(0, 2);
    assert_eq!(bad(&b), [0; 3]);
}

/// Of a word that is written every frame the last values are kept, and no more.
#[test]
fn a_word_does_not_fill_the_memory() {
    let mut b = Book::default();
    (1..=3 * VALUES as u64).for_each(|n| b.written(WORD, n, Over::default(), None, |_| false));
    assert_eq!((b.words[&WORD].len(), b.words[&WORD].back().map(|(is, _)| *is)), (VALUES, Some(3 * VALUES as u64)));
}

/// A word that falls begins anew: what it said before is no answer to who waits for it now.
#[test]
fn a_word_that_falls_begins_anew() {
    let mut b = Book::default();
    b.written(WORD, 10, Over::default(), None, |_| false);
    b.written(WORD, 0, Over::default(), None, |_| false);
    both(&mut b, &[A]);
    b.went(1, 1);
    let over = b.over(1);
    b.written(WORD, 5, over, None, |_| false);
    b.waits(0, WORD, 5, true);
    b.went(0, 2);
    assert_eq!(bad(&b), [0; 3]);
}

/// A word nobody was seen to write: what went by the time it let go on who waited for it may have been over then, and what goes later was not.
#[test]
fn a_wait_for_an_unseen_word_leaves_it_open() {
    let on = [0; QUEUES];
    for there in [false, true] {
        let mut b = Book::default();
        both(&mut b, &[A]);
        assert!(b.goes(1, [1].into_iter(), on, |_, _| true));
        b.waits(0, WORD, 5, there);
        if !there {
            b.names(4, 7, vec![A], &[], 0);
            b.goes(0, [4].into_iter(), on, |_, _| false);
            assert_eq!(bad(&b), [0, 0, 1], "it stands there still");
        }
        let so_far = b.seen.unsure;
        b.goes(0, [2].into_iter(), on, |_, _| true);
        assert_eq!(bad(&b), [0, 0, so_far + 1], "there: {there}");
        b.builds(1, B, true);
        b.names(2, 8, vec![B], &[], 0);
        b.goes(1, [1].into_iter(), on, |_, _| true);
        b.goes(0, [2].into_iter(), on, |_, _| true);
        assert_eq!(bad(&b), [0, 1, so_far + 1], "there: {there}");
    }
}

/// What a queue waits for may be what builds it: nobody knows until the word is written.
#[test]
fn a_queue_that_stands_is_not_ahead_of_who_lets_it_go_on() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    b.waits(0, WORD, 5, false);
    b.went(0, 2);
    assert_eq!(bad(&b), [0, 0, 1], "the build goes to another queue later, and then the word is written");
}

/// Who waits for a queue that came past an unseen word knows no more than that one did.
#[test]
fn what_may_be_over_may_be_for_the_next_one_too() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    b.went(2, 1);
    b.waits(1, WORD, 5, true);
    let over = b.over(1);
    b.written(WORD + 8, 1, over, None, |_| false);
    b.waits(0, WORD + 8, 1, true);
    b.went(0, 2);
    assert_eq!(bad(&b), [0, 0, 1]);
}

/// Of the words a queue waits for each is over by itself, also one that has fallen since: what went after it is over.
#[test]
fn a_wait_is_over_by_itself() {
    let on = [0; QUEUES];
    let names = |b: &mut Book, number| b.names(number, 7, vec![A], &[], 0);
    for fell in [false, true] {
        let mut b = Book::default();
        b.waits(0, WORD, 5, false);
        assert!(b.goes(0, [9].into_iter(), on, |_, _| false));
        b.ends(0, 1);
        b.waits(0, WORD + 8, 1, false);
        b.builds(1, A, true);
        b.went(1, 1);
        // (The first is over, the second is not.)
        let done = if fell { [1, 0, 0, 0, 0] } else { on };
        assert!(b.goes(0, [8].into_iter(), done, |address, _| !fell && address == WORD));
        assert_eq!(b.queues[0].waits.keys().collect::<Vec<_>>(), [&(WORD + 8)], "fell: {fell}");
        assert!(b.goes(0, [7].into_iter(), done, |address, _| address == WORD + 8));
        assert!(b.queues[0].waits.is_empty());
        b.builds(3, B, true);
        b.went(1, 3);
        b.names(2, 7, vec![B], &[], 0);
        names(&mut b, 4);
        b.went(0, 2);
        b.went(0, 4);
        assert_eq!(bad(&b), [0, 1, 1], "what went later is behind no wait; what went before may be: {fell}");
    }
}

/// A word falls between the write somebody went on behind and who hears of it through another word.
#[test]
fn a_word_that_fell_said_what_it_said() {
    let mut b = Book::default();
    b.waits(2, WORD, 5, false);
    let over = b.over(2);
    b.written(WORD + 8, 1, over, None, |_| false);
    b.written(WORD, 5, Over::default(), None, |_| false);
    b.written(WORD, 0, Over::default(), None, |_| false);
    both(&mut b, &[A]);
    b.went(3, 1);
    let over = b.over(3);
    b.written(WORD, 5, over, None, |_| false);
    b.waits(0, WORD + 8, 1, true);
    b.went(0, 2);
    assert_eq!(bad(&b), [0, 1, 0], "the first five let it go on, not the second");
}

/// Once the card is gone nothing more is counted: its fences say that all is over.
#[test]
fn nothing_is_counted_once_the_card_is_gone() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    assert!(!b.goes(0, [2, 1].into_iter(), [3, u64::MAX, 0, 0, 0], |_, _| true));
    assert_eq!((b.seen, bad(&b)), (Seen::default(), [0; 3]));
}

/// What was recorded into a list that never went is not in the next one of its number.
#[test]
fn a_list_begun_again_is_empty() {
    let mut b = Book::default();
    both(&mut b, &[A]);
    b.begins(2);
    b.names(2, 8, vec![B], &[], 0);
    b.went(0, 2);
    assert_eq!((b.seen.looked, b.seen.never, b.seen.frame), (1, 1, 8));
}

/// The wait is for the first write that is enough: what the other queue did behind that one is not known to be over.
#[test]
fn a_wait_tells_of_nothing_behind_its_word() {
    let mut b = Book::default();
    b.written(WORD, 5, Over::default(), None, |_| false);
    both(&mut b, &[A]);
    b.went(1, 1);
    b.written(WORD, 6, Over { lists: [0, 1, 0, 0, 0], ..Over::default() }, None, |_| false);
    b.waits(0, WORD, 5, true);
    b.went(0, 2);
    assert_eq!(bad(&b), [0, 1, 0]);
}

/// One built again where it is: the one before it is there until the new one is built. One that begins where another was given back is not there before its own
/// build.
#[test]
fn the_last_one_at_an_address_counts() {
    for (first, wanted) in [(false, 0), (true, 1)] {
        let mut b = Book::default();
        b.builds(1, A, true);
        b.went(0, 1);
        b.builds(3, A, first);
        b.names(2, 9, vec![A], &[], 0);
        b.went(0, 2);
        assert_eq!(bad(&b), [wanted, 0, 0], "first: {first}");
    }
    // (It is there from its first build on, also where it is built again before that one's list goes, in the same list, or for another queue.)
    let mut b = Book::default();
    b.builds(1, A, true);
    b.builds(3, A, false);
    b.names(2, 9, vec![A], &[], 0);
    b.names(4, 9, vec![A], &[], 0);
    b.went(1, 1);
    b.went(0, 2);
    assert_eq!(bad(&b), [0, 1, 0], "only the other queue has it");
    b.went(0, 3);
    b.went(0, 4);
    assert_eq!(bad(&b), [0, 1, 0], "this one has it as well");
    let mut b = Book::default();
    b.builds(1, A, true);
    b.names(1, 9, vec![A], &[], 0);
    b.builds(1, A, false);
    b.went(0, 1);
    assert_eq!((bad(&b), b.seen.looked), ([0; 3], 1));
    // (An older build that goes late does not speak for the newer one.)
    let mut b = Book::default();
    b.builds(1, A, true);
    b.builds(3, A, true);
    b.names(2, 9, vec![A], &[], 0);
    b.went(0, 1);
    b.went(0, 2);
    assert_eq!(bad(&b), [1, 0, 0]);
}

/// What nobody built is an empty one for the card, and is no such case; one that was given back is counted if it ever was a structure, and if the list went.
#[test]
fn what_was_never_built_and_what_is_anothers_are_told_apart() {
    let mut b = Book::default();
    b.builds(1, A, true);
    b.went(0, 1);
    b.names(2, 3, vec![A, B], &[A, B], 0);
    assert_eq!(b.seen.others, 0);
    b.went(0, 2);
    assert_eq!((bad(&b), b.seen.never, b.seen.others), ([0; 3], 1, 1));
    // Whoever reads the report is told that the first of the two is nothing to look for.
    let said = b.seen.to_string();
    assert!(said.contains("; 1 named one nobody built (no harm: they get an empty one of ours instead), 1 one that was given back; "), "{said}");
}

/// Every frame at first, also before there is a world; then one in so many.
#[test]
fn every_frame_is_looked_at_as_the_world_comes_in() {
    assert!(looks(5, None) && looks(5, Some(Duration::from_secs(9))));
    assert!(!ONE_IN.is_multiple_of(2), "what is built every other frame has its turn as well");
    assert!(!looks(5, Some(EVERY_FRAME)) && looks(2 * ONE_IN, Some(EVERY_FRAME)));
}

/// A nought says of how many as well.
#[test]
fn a_nought_says_of_how_many() {
    let mut b = Book::default();
    let said = b.seen.to_string();
    assert!(said.starts_with("0 instances looked at in 0 structures up to frame 0 (each frame for 10 seconds, then one in 31): 0 named"), "{said}");
    both(&mut b, &[A, B]);
    b.went(0, 1);
    b.went(0, 2);
    let said = b.seen.to_string();
    assert!(said.starts_with("2 instances looked at in 1 structures up to frame 7 ") && said.contains(": 0 named a structure whose build had not gone"), "{said}");
    assert!(!said.contains("the last of both"), "{said}");
    b.names(2, 8, vec![A], &[], 5);
    b.builds(1, A, true);
    b.went(0, 2);
    let said = b.seen.to_string();
    assert!(said.starts_with("3 instances looked at in 2 structures up to frame 8 ") && said.contains(": 1 named "), "{said}");
    assert!(said.contains("the last of both in frame 8)") && said.ends_with("; 5 more name nothing of ours"), "{said}");
}
