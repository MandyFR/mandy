use super::{Event, Recording, Tracker};

fn upload(texture: u64) -> Event {
    Event::Upload { texture }
}

fn read(texture: u64) -> Event {
    Event::Read { texture }
}

#[test]
fn rejected_present_keeps_completed_draw_and_drops_noop_candidates() {
    let mut trace = Tracker::new();
    let mut recording = Recording::default();
    trace.submit(0, 1, [upload(9)]);
    recording.candidate(9);
    recording.begin();
    recording.candidate(9);
    recording.end(false);
    assert_eq!(recording.snapshot(), Some(vec![]));
    trace.submit(0, 2, recording.snapshot().unwrap());
    assert!(trace.present(1, true, [3, 0]).is_empty());
    recording.begin();
    recording.candidate(9);
    recording.end(true);
    trace.submit(0, 3, recording.snapshot().unwrap());
    trace.complete(0, 3);
    assert!(trace.present(2, false, [4, 0]).is_empty());
    let proof = trace.present(3, true, [5, 0]);
    assert_eq!(proof.len(), 1);
    assert_eq!((proof[0].texture, proof[0].fence, proof[0].present_frame), (9, 3, 3));
}

#[test]
fn accepted_present_is_remembered_until_the_reading_fence_completes() {
    let mut trace = Tracker::new();
    trace.submit(0, 10, [upload(7)]);
    trace.submit(0, 20, [read(7)]);
    assert!(trace.present(1, true, [20, 0]).is_empty());
    trace.complete(1, 200);
    assert!(trace.present(2, true, [21, 0]).is_empty());
    trace.complete(0, u64::MAX);
    assert!(trace.present(3, true, [22, 0]).is_empty());
    trace.complete(0, 19);
    assert!(trace.present(4, true, [23, 0]).is_empty());
    trace.complete(0, 20);
    assert!(trace.present(5, false, [24, 0]).is_empty());
    let proof = trace.present(6, true, [25, 0]);
    assert_eq!(proof.len(), 1);
    let first = proof[0];
    assert_eq!((first.upload_queue, first.upload_fence, first.reading_queue, first.fence), (0, 10, 0, 20));
    assert_eq!((first.present_frame, first.present_fence), (2, 21));
    assert!(trace.present(7, true, [26, 0]).is_empty());
}

#[test]
fn only_a_draw_before_an_untracked_write_uses_the_previous_upload() {
    let mut trace = Tracker::new();
    trace.submit(0, 1, [upload(1), upload(2), upload(3)]);
    let mut recording = Recording::default();
    recording.invalidate(2);
    recording.begin();
    recording.candidate(1);
    recording.candidate(2);
    recording.candidate(3);
    recording.invalidate(3);
    recording.end(true);
    recording.invalidate(1);
    recording.begin();
    recording.candidate(1);
    recording.end(false);
    trace.submit(0, 2, recording.snapshot().unwrap());
    trace.complete(0, 2);
    let proof = trace.present(1, true, [3, 0]);
    assert_eq!(proof.iter().map(|p| p.texture).collect::<Vec<_>>(), [1]);
}

#[test]
fn a_full_pending_table_reuses_consumed_slots() {
    let mut trace = Tracker::new();
    trace.submit(0, 1, (1..=8192).map(upload));
    trace.submit(0, 2, (1..=8192).map(read));
    trace.complete(0, 2);
    assert_eq!(trace.present(1, true, [3, 0]).len(), 8192);
    trace.submit(0, 3, [upload(9000), read(9000)]);
    trace.complete(0, 3);
    assert_eq!(trace.present(2, true, [4, 0])[0].texture, 9000);
}

#[test]
fn evicted_history_blocks_old_sends_and_copy_completions() {
    let mut trace = Tracker::new();
    trace.submit(0, 2, (1..=8192).map(upload));
    trace.submit(0, 3, [upload(9000)]);
    trace.submit(0, 2, [upload(1)]);
    trace.submit(0, 4, [read(1), read(9000)]);
    trace.complete(1, 400);
    trace.complete(0, 3);
    assert!(trace.present(1, true, [5, 0]).is_empty());
    trace.complete(0, 4);
    let proof = trace.present(2, true, [6, 0]);
    assert_eq!(proof.iter().map(|p| p.texture).collect::<Vec<_>>(), [9000]);
}

#[test]
fn high_submitted_cutoff_does_not_complete_compute() {
    let mut trace = Tracker::new();
    trace.submit(0, 10, [upload(55)]);
    trace.complete(0, 9);
    trace.submit(1, 30, [read(55)]);
    trace.complete(1, 30);
    assert!(trace.present(1, true, [11, 900]).is_empty());
    trace.complete(0, 10);
    trace.submit(1, 31, [read(55)]);
    trace.complete(0, 900);
    assert!(trace.present(2, true, [12, 900]).is_empty());
    trace.complete(1, 31);
    assert!(trace.present(3, true, [13, 30]).is_empty());
    let proof = trace.present(4, true, [14, 31]);
    assert_eq!(proof.len(), 1);
    let first = proof[0];
    assert_eq!((first.upload_queue, first.upload_fence, first.reading_queue, first.fence), (0, 10, 1, 31));
    assert_eq!((first.present_frame, first.present_fence), (4, 14));
}

#[test]
fn synthetic_replay_keeps_both_ordered_generations_and_their_first_present() {
    let mut trace = Tracker::new();
    trace.submit(0, 2, [upload(77), read(77), upload(77), read(77)]);
    assert!(trace.present(20, false, [3, 0]).is_empty());
    assert!(trace.present(21, true, [4, 0]).is_empty());
    trace.complete(0, 2);
    let proof = trace.present(22, true, [5, 0]);
    let rows = proof.iter().map(|row| (row.texture, row.generation, row.fence, row.present_frame, row.present_fence)).collect::<Vec<_>>();
    assert_eq!(rows, [(77, 1, 2, 21, 4), (77, 2, 2, 21, 4)]);
}

#[test]
fn present_copy_fence_excludes_late_draw_and_unrelated_signal() {
    let mut trace = Tracker::new();
    trace.submit(0, 4, [upload(71)]);
    let first_copy_fence = 5;
    trace.submit(0, 6, [read(71)]);
    // Another native sender can signal and complete between our copy and DXGI Present.
    trace.complete(0, 7);
    assert!(trace.present(1, true, [first_copy_fence, 0]).is_empty());
    let proof = trace.present(2, true, [8, 0]);
    assert_eq!(proof.len(), 1);
    assert_eq!((proof[0].fence, proof[0].present_frame, proof[0].present_fence), (6, 2, 8));
}
