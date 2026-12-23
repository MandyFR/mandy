// The order of the real-time queues (`realtime::ring_order`), on the scheduler's
// own state: included by `queue_tests`.

/// Real-time lanes 1 to `count`, served in the order of their submission.
fn ring(count: u64) -> Lanes {
    let mut lanes = test_lanes(STAGING);
    lanes.ring_order = true;
    for id in 1..=count {
        lanes.lanes.insert(id, Lane::new(2, 128));
    }
    lanes
}

/// The lanes of the next `count` reads started, each finished at once.
fn run(lanes: &mut Lanes, count: usize) -> Vec<u64> {
    let run = |_| {
        let job = lanes.start_at(|| unreachable!("no clock is read")).unwrap();
        lanes.finish(&job, Ok(()));
        job.lane
    };
    (0..count).map(run).collect()
}

#[test]
fn the_ring_is_served_in_the_order_of_its_submission() {
    let batches = |lanes: &mut Lanes| {
        for id in [3, 1, 2] {
            for _ in 0..3 {
                push_read(lanes, id, 64);
            }
        }
    };
    let mut lanes = ring(3);
    batches(&mut lanes);
    assert_eq!(run(&mut lanes, 4), [3, 3, 3, 1]);
    // A batch that comes later waits for those before it, however little its
    // queue has had.
    push_read(&mut lanes, 3, 16);
    assert_eq!(run(&mut lanes, 6), [1, 1, 2, 2, 2, 3]);
    assert_eq!((lanes.batches.due(Instant::now()).is_none(), lanes.waited_in_a_row), (true, 0));
    // Off: by turns.
    let mut lanes = ring(3);
    lanes.ring_order = false;
    batches(&mut lanes);
    assert_eq!(run(&mut lanes, 6), [3, 1, 2, 3, 1, 2]);
}

#[test]
fn a_real_time_queue_the_title_asks_for_goes_before_the_ring_at_once() {
    for reads in [1, 40] {
        let mut lanes = ring(3);
        for id in [1, 2] {
            for _ in 0..8 {
                push_read(&mut lanes, id, 64);
            }
        }
        let oldest = push_status(&mut lanes, 1);
        for _ in 0..reads {
            push_read(&mut lanes, 3, 64);
        }
        let stopped = push_status(&mut lanes, 3);
        assert_eq!(run(&mut lanes, 1), [1], "not asked for yet");
        // The title asks for the oldest batch of the ring first, then stops for the other.
        assert_eq!([&oldest, &stopped].map(|s| asked(s, 5)), [E_PENDING; 2]);
        let expected: &[u64] = if reads == 1 { &[3, 1, 1, 1] } else { &[3, 3, 3, 1, 3, 3, 3, 1] };
        assert_eq!(run(&mut lanes, expected.len()), expected);
        assert_eq!(asked(&stopped, 9), if reads == 1 { S_OK } else { E_PENDING });
    }
    // Past its entry it waits its turn; so it does where it is no real-time queue.
    let mut lanes = ring(2);
    push_read(&mut lanes, 1, 64);
    let entry = push_status(&mut lanes, 2);
    assert_eq!(asked(&entry, 5), S_OK);
    push_read(&mut lanes, 2, 64);
    assert_eq!(run(&mut lanes, 2), [1, 2]);
    let mut lanes = ring(2);
    lanes.lanes.insert(2, Lane::new(1, 128));
    lanes.clock[lanes.lanes[&2].class] = 1;
    for id in [1, 2] {
        push_read(&mut lanes, id, 64);
    }
    let entry = push_status(&mut lanes, 2);
    assert_eq!(asked(&entry, 5), E_PENDING);
    assert_eq!(run(&mut lanes, 1), [1]);
}

#[test]
fn the_ring_and_what_goes_before_it_pass_no_read_that_waits_for_room() {
    let mut lanes = ring(3);
    (lanes.staging, lanes.staged) = (64, 32);
    // The oldest does not fit: the next oldest passes it, not the one asked for.
    for (id, size) in [(1, 64), (2, 16), (3, 16)] {
        push_read(&mut lanes, id, size);
    }
    let entry = push_status(&mut lanes, 3);
    assert_eq!(asked(&entry, 5), E_PENDING);
    assert_eq!(run(&mut lanes, 1), [2]);
    assert!(lanes.blocked.is_some_and(|b| b.lane == 1));
    // Too large for the room there is, the one asked for passes nobody.
    let mut lanes = ring(2);
    (lanes.staging, lanes.staged) = (64, 32);
    push_read(&mut lanes, 1, 16);
    push_read(&mut lanes, 2, 64);
    let entry = push_status(&mut lanes, 2);
    assert_eq!(asked(&entry, 5), E_PENDING);
    assert_eq!(run(&mut lanes, 1), [1]);
}

#[test]
fn the_other_classes_have_the_same_turns_whatever_the_order_of_the_ring() {
    let classes = |ring_order: bool, wait: bool| {
        let mut lanes = ring(4);
        (lanes.ring_order, lanes.waited_first) = (ring_order, false);
        for (id, priority) in [(5, -1), (6, 0), (7, 1)] {
            lanes.lanes.insert(id, Lane::new(priority, 4096));
            for _ in 0..40 {
                push_read(&mut lanes, id, 64);
            }
        }
        // The ring always has work, and the title waits for one of it always.
        let mut kept = Vec::new();
        (0..3000u64)
            .map(|n| {
                push_read(&mut lanes, 1 + n % 4, 64);
                if wait {
                    let entry = push_status(&mut lanes, 1 + (n + 1) % 4);
                    asked(&entry, n + 1);
                    kept.push(entry);
                }
                let job = lanes.start().unwrap();
                lanes.finish(&job, Ok(()));
                lanes.lanes[&job.lane].class
            })
            .collect::<Vec<_>>()
    };
    let turns = classes(false, false);
    assert_eq!(turns, classes(true, false));
    assert_eq!(turns, classes(true, true));
    let of = |class| turns.iter().filter(|&&c| c == class).count();
    assert!((0..REAL_TIME).all(|class| of(class) > 0), "{:?}", [0, 1, 2, 3].map(of));
}

#[test]
fn a_ring_queue_closed_with_reads_waiting_leaves_the_others_their_order() {
    // The oldest is closed while it waits for room, and one asked for.
    let mut lanes = ring(4);
    (lanes.staging, lanes.staged) = (64, 32);
    push_read(&mut lanes, 1, 64);
    for id in [2, 3, 4] {
        push_read(&mut lanes, id, 16);
        push_read(&mut lanes, id, 16);
    }
    let entry = push_status(&mut lanes, 3);
    assert_eq!(asked(&entry, 5), E_PENDING);
    assert_eq!(run(&mut lanes, 1), [2]);
    for id in [1, 3] {
        lanes.lanes.remove(&id);
    }
    assert_eq!(run(&mut lanes, 3), [2, 4, 4]);
    assert_eq!(lanes.staged, 32);
    assert!(lanes.blocked.is_none() && lanes.start().is_none());
    assert_eq!(asked(&entry, 9), E_PENDING, "a closed queue's entry never completes");
}

/// Six queues of the ring filled through the title's own calls, two of them
/// closed at once: the bytes and entries of the others all come.
fn ring_through_the_workers(round: usize) {
    const READS: usize = 24;
    let source: Vec<u8> = (0..4096u32).map(|i| i as u8 | 1).collect();
    let queues: Vec<QueueRef> = (0..6)
        .map(|_| {
            let desc = QueueDesc { source_type: 0, capacity: 64, priority: 2, name: std::ptr::null(), unknown: 1 };
            let mut raw = std::ptr::null_mut();
            assert_eq!(create_queue(std::ptr::null(), &desc, std::ptr::null(), &mut raw), S_OK);
            raw.cast_const().cast()
        })
        .collect();
    let entries: Vec<Array> = queues.iter().map(|_| status_array_for_test(1)).collect();
    let mut into: Vec<Vec<u8>> = queues.iter().map(|_| vec![0; READS * source.len()]).collect();
    for ((&queue, &entry), bytes) in queues.iter().zip(&entries).zip(&mut into) {
        for out in bytes.chunks_mut(source.len()) {
            let request = Request {
                options: MEMORY_SOURCE,
                destination: out.as_mut_ptr().cast(),
                source: source.as_ptr().cast(),
                ..test_req(source.len() as u32, 0)
            };
            enqueue_request(queue, &request);
        }
        enqueue_status(queue, entry, 0);
        submit(queue);
    }
    let closed = [round % 6, (round + 3) % 6];
    for at in closed {
        close(queues[at]);
    }
    let from = Instant::now();
    for at in (0..6).filter(|at| !closed.contains(at)) {
        while !is_complete(entries[at], 0) {
            assert!(from.elapsed() < Duration::from_secs(20), "queue {at} never ends");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(status_result(entries[at], 0), S_OK);
        assert!(into[at].chunks(source.len()).all(|out| out == source), "queue {at}");
    }
    for (queue, entry) in queues.into_iter().zip(entries) {
        release(queue.cast_mut());
        release(entry);
    }
}

#[test]
fn ring_queues_complete_through_the_workers_while_others_are_closed() {
    let _alone = alone_on_the_scheduler();
    (0..8).for_each(ring_through_the_workers);
}

/// (More than two workers: the first two have their share of the reads sooner
/// or later.)
#[test]
fn the_first_workers_run_real_time_reads_above_the_titles_threads() {
    let _alone = alone_on_the_scheduler();
    let from = Instant::now();
    while shield::on() && shield::run_so() == 0 {
        assert!(from.elapsed() < Duration::from_secs(20), "none of them did");
        ring_through_the_workers(0);
    }
}

/// The title's ring in made-up time: sixteen queues it fills and takes back in
/// order, four workers whose reads take their size. The same reads in the same
/// time in all, and each batch of a burst back sooner. A ring filled again at
/// once keeps its sixteen batches under way whatever their order, and so their
/// wait, but for the longest.
#[test]
fn a_ring_taken_back_in_order_gets_its_batches_sooner_for_the_same_reads() {
    const SLOTS: u64 = 16;
    const BATCHES: u64 = 400;
    // (The waits from Submit to the taking back, their mean and at 95 %; the
    // whole time; the reads.)
    let play = |ring_order: bool, refill: bool| {
        let mut lanes = ring(SLOTS);
        (lanes.ring_order, lanes.waited_first) = (ring_order, true);
        let mut seed = 7u64;
        let mut size = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            1000 + (seed >> 33) as u32 % 3000
        };
        let mut submit = |lanes: &mut Lanes, batch: u64| {
            let id = 1 + batch % SLOTS;
            for _ in 0..5 + size() % 20 {
                push_read(lanes, id, size());
            }
            push_status(lanes, id)
        };
        let mut out: VecDeque<(u64, Status)> = VecDeque::new();
        let (mut now, mut next, mut reads, mut waits) = (0, 0, 0, Vec::new());
        let mut busy: Vec<(u64, Job)> = Vec::new();
        loop {
            while next < BATCHES && (out.len() as u64) < SLOTS && (refill || next % SLOTS != 0 || out.is_empty()) {
                out.push_back((now, submit(&mut lanes, next)));
                next += 1;
            }
            while busy.len() < 4 && let Some(job) = lanes.start_at(|| now) {
                reads += 1;
                busy.push((now + u64::from(job.request.source_size), job));
            }
            let Some(first) = (0..busy.len()).min_by_key(|&i| (busy[i].0, busy[i].1.seq)) else { break };
            let (end, job) = busy.swap_remove(first);
            now = end;
            lanes.finish(&job, Ok(()));
            while out.front().is_some_and(|(_, entry)| asked(entry, now) == S_OK) {
                waits.push(now - out.pop_front().unwrap().0);
            }
        }
        assert_eq!(waits.len() as u64, BATCHES);
        waits.sort_unstable();
        (waits.iter().sum::<u64>() / BATCHES, waits[waits.len() * 95 / 100], now, reads)
    };
    for refill in [false, true] {
        let (by_turns, in_order) = (play(false, refill), play(true, refill));
        println!("refilled at once {refill}: wait mean, at 95 %, whole time, reads: by turns {by_turns:?}, in order {in_order:?}");
        assert_eq!(by_turns.3, in_order.3);
        assert!(in_order.1 < by_turns.1);
        assert!(in_order.0 * 100 < by_turns.0 * if refill { 101 } else { 70 });
        assert!(in_order.2.abs_diff(by_turns.2) * 100 < by_turns.2, "the workers have as much to do");
    }
}
