// Reads one behind the other had with one read of the drive (`together`):
// included by `queue_tests`.

/// A file object over `bytes` written to a file of its own, and where that is.
fn file_of(bytes: &[u8], name: &str) -> (*mut Instance<File>, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!("leonida-dstorage-{name}-{}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let file = File::new(std::fs::File::open(&path).unwrap(), Some(false), None);
    (Instance::create(Object::new("dstorage file", &FILE_VTABLE), file).cast(), path)
}

/// A read of `size` bytes at `offset` of `file`, unpacked to `out`.
fn read_of(file: *mut Instance<File>, offset: u64, size: usize, options: u64, out: &mut [u8]) -> Request {
    Request {
        options,
        destination: out.as_mut_ptr().cast(),
        destination_size: out.len() as u32,
        source: file.cast(),
        offset,
        ..test_req(size as u32, 0)
    }
}

/// How many reads a worker takes at once of those of `(file, offset, bytes, options)`.
fn taken(reads: &[(*mut Instance<File>, u64, u32, u64)], prepare: impl FnOnce(&mut Lanes)) -> usize {
    let mut out = [0u8; 16];
    let mut lanes = test_lanes(STAGING);
    lanes.lanes.insert(1, Lane::new(2, 128));
    let lane = lanes.lanes.get_mut(&1).unwrap();
    for &(file, offset, bytes, options) in reads {
        let read = read_of(file, offset, bytes as usize, options, &mut out);
        lane.unsubmitted.push(Command::Read(QueuedRequest::new(read), None));
    }
    lanes.submit(1);
    prepare(&mut lanes);
    let (waiting, staged) = (lanes.lanes[&1].reads.len(), lanes.staged);
    let mut first = lanes.start_for(false, &Condvar::new()).unwrap();
    let behind = lanes.start_behind(&mut first);
    let all: Vec<Job> = std::iter::once(first).chain(behind).collect();
    // In the queue's order, each with its own staging, and the worker is busy until the last.
    assert!(all.windows(2).all(|two| two[0].seq + 1 == two[1].seq && two[0].more) && !all[all.len() - 1].more);
    assert_eq!(lanes.staged - staged, all.iter().map(|job| job.staging).sum::<u64>());
    assert_eq!((lanes.lanes[&1].running.len(), lanes.lanes[&1].reads.len()), (all.len(), waiting - all.len()));
    for (n, job) in all.iter().enumerate() {
        assert_eq!(lanes.busy_primaries, 1, "before the end of {n}");
        lanes.finish(job, Ok(()));
    }
    assert_eq!((lanes.busy_primaries, lanes.staged), (0, staged));
    all.len()
}

#[test]
fn a_worker_takes_the_reads_right_behind_its_own() {
    let (a, path) = file_of(&[0; 16], "together-a");
    let (b, other) = file_of(&[0; 16], "together-b");
    const KIB: u32 = 1 << 10;
    // Pieces of 40 KiB, a few bytes between them: six fit into 256 KiB.
    let line = |file, count: u64| (0..count).map(move |n| (file, n * 40 * 1024 + n * 4, 40 * KIB, ZLIB)).collect::<Vec<_>>();
    let nothing = |_: &mut Lanes| {};
    assert_eq!(taken(&line(a, 20), nothing), 6);
    // Only what the workers have no hands for: two of them, and no more than two that wait.
    assert_eq!(taken(&line(a, 3), nothing), 1);
    assert_eq!(taken(&line(a, 4), nothing), 4);
    // Another file, a place farther on or before, another way of packing, nothing to read: there it ends.
    let cut = |with: (*mut Instance<File>, u64, u32, u64)| {
        let mut reads = line(a, 8);
        reads[2] = with;
        taken(&reads, nothing)
    };
    let third = 2 * (40 * 1024 + 4);
    assert_eq!(cut((a, third, 40 * KIB, 0)), 6, "one stored as it is goes with the others");
    assert_eq!(cut((b, third, 40 * KIB, ZLIB)), 2);
    assert_eq!(cut((a, third - 8, 40 * KIB, ZLIB)), 2);
    assert_eq!(cut((a, third + 5 * 1024, 40 * KIB, ZLIB)), 2);
    assert_eq!(cut((a, third, 40 * KIB, 2)), 2, "a texture packed the console's way");
    assert_eq!(cut((a, third, 0, ZLIB)), 2);
    // One that is large by itself is read by itself.
    let large = [(a, 0, 300 * KIB, ZLIB), (a, 300 * 1024, 40 * KIB, ZLIB), (a, 0, KIB, 0), (a, 0, KIB, 0)];
    assert_eq!(taken(&large, nothing), 1);
    // Staging has room for three; and where one waits for staging none goes before it.
    assert_eq!(taken(&line(a, 20), |lanes| lanes.staging = 130 * 1024), 3);
    let blocked = |lanes: &mut Lanes| {
        lanes.lanes.insert(2, Lane::new(2, 8));
        lanes.staged = 1;
        push_read(lanes, 2, 32 << 20);
        lanes.lanes.get_mut(&1).unwrap().clock = 1;
    };
    assert_eq!(taken(&line(a, 20), blocked), 1);
    for (file, path) in [(a, path), (b, other)] {
        // SAFETY: created above; no request holds it any more.
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
        release::<File>(file.cast());
        std::fs::remove_file(path).unwrap();
    }
}

/// `count` pieces of 64 KiB, the last of 1,000 bytes, as an archive has them: their bytes, the file's, and where each is.
#[allow(clippy::type_complexity)]
fn archive_of(count: usize) -> (Vec<Vec<u8>>, Vec<u8>, Vec<(u64, usize, u64)>) {
    let mut seed = 7u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    };
    let (mut unpacked, mut file, mut places) = (Vec::new(), vec![0xEE; 100], Vec::new());
    for n in 0..count {
        let size = if n + 1 == count { 1000 } else { 64 << 10 };
        let bytes: Vec<u8> = (0..size).map(|at| if at % 3 == 0 { n as u8 } else { noise() & 15 }).collect();
        let stored = n % 4 == 3;
        let mut packed = vec![0; zlib_rs::compress_bound(size)];
        let packed = if stored { &bytes[..] } else { &*zlib_rs::compress_slice(&mut packed, &bytes, Default::default()).0 };
        places.push((file.len() as u64, packed.len(), if stored { 0 } else { ZLIB }));
        file.extend_from_slice(packed);
        file.resize(file.len() + n % 5, 0xEE);
        unpacked.push(bytes);
    }
    (unpacked, file, places)
}

#[test]
fn what_is_read_together_is_what_each_would_have_read() {
    let (unpacked, bytes, places) = archive_of(8);
    /// The bytes and the results of the reads at `places`, all with one span.
    fn together(file: *mut Instance<File>, places: &[(u64, usize, u64)], unpacked: &[Vec<u8>]) -> Vec<(Result<(), HRESULT>, Vec<u8>)> {
        let mut outs: Vec<Vec<u8>> = unpacked.iter().map(|bytes| vec![0xA5; bytes.len()]).collect();
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(2, 128));
        let lane = lanes.lanes.get_mut(&1).unwrap();
        for (&(at, size, options), out) in places.iter().zip(&mut outs) {
            let read = read_of(file, at, size, options, out);
            lane.unsubmitted.push(Command::Read(QueuedRequest::new(read), Some(Destination::Title)));
        }
        lanes.submit(1);
        let mut first = lanes.start().unwrap();
        let behind = lanes.start_behind(&mut first);
        assert_eq!(behind.len(), places.len() - 1, "all of them together");
        let span = together::Span::of(&behind);
        let results: Vec<_> = std::iter::once(&first)
            .chain(&behind)
            .map(|job| serve(&job.request, job.into.as_ref(), span.as_ref()).map(drop))
            .collect();
        results.into_iter().zip(outs).collect()
    }
    let good = || unpacked.iter().map(|bytes| (Ok(()), bytes.clone()));
    let (file, path) = file_of(&bytes, "together");
    for (n, (had, want)) in together(file, &places, &unpacked).into_iter().zip(good()).enumerate() {
        assert!(had == want, "piece {n}: {:?}", had.0);
    }
    release::<File>(file.cast());
    std::fs::remove_file(path).unwrap();

    // A damaged piece fails alone.
    let mut damaged = bytes.clone();
    let (at, size, _) = places[2];
    damaged[at as usize..at as usize + size].fill(0x11);
    let (file, path) = file_of(&damaged, "together-damaged");
    for (n, (had, want)) in together(file, &places, &unpacked).into_iter().zip(good()).enumerate() {
        assert!(if n == 2 { had.0 == Err(INVALID_DATA) } else { had == want }, "piece {n}: {:?}", had.0);
    }
    release::<File>(file.cast());
    std::fs::remove_file(path).unwrap();

    // The file ends within the last: what the one read cannot have, the others have by themselves.
    let (file, path) = file_of(&bytes[..places[7].0 as usize + 5], "together-short");
    for (n, (had, want)) in together(file, &places, &unpacked).into_iter().zip(good()).enumerate() {
        assert!(if n == 7 { had.0 == Err(END_OF_FILE) } else { had == want }, "piece {n}: {:?}", had.0);
    }
    release::<File>(file.cast());
    std::fs::remove_file(path).unwrap();
}

/// The bytes are read at the first piece that wants them, from there on, once.
#[test]
fn the_one_read_begins_where_the_first_piece_wants_it() {
    let bytes: Vec<u8> = (0..60u8).collect();
    let (file, path) = file_of(&bytes, "together-lazy");
    let mut out = [0u8; 20];
    let mut lanes = test_lanes(STAGING);
    lanes.lanes.insert(1, Lane::new(2, 128));
    for at in [0, 20, 40] {
        let read = read_of(file, at, 20, 0, &mut out);
        lanes.lanes.get_mut(&1).unwrap().unsubmitted.push(Command::Read(QueuedRequest::new(read), None));
    }
    lanes.submit(1);
    lanes.primary_workers = 1;
    let mut first = lanes.start().unwrap();
    let behind = lanes.start_behind(&mut first);
    let span = together::Span::of(&behind).unwrap();
    assert_eq!(span.bytes(&behind[0].request), Some(&bytes[20..40]));
    assert_eq!(span.bytes(&behind[1].request), Some(&bytes[40..60]));
    assert_eq!(span.bytes(&first.request), None, "before what was read: it reads by itself");
    assert_eq!(together::Span::of(&[]).is_none(), true);
    drop((span, first, behind));
    release::<File>(file.cast());
    std::fs::remove_file(path).unwrap();
}

/// Through the scheduler's own workers: every byte in its place, every status written.
#[test]
fn the_workers_read_a_long_line_together() {
    let _alone = alone_on_the_scheduler();
    let (unpacked, bytes, places) = archive_of(120);
    let (file, path) = file_of(&bytes, "together-line");
    let desc = QueueDesc { source_type: 0, capacity: 512, priority: 2, name: std::ptr::null(), unknown: 1 };
    let mut raw = std::ptr::null_mut();
    assert_eq!(create_queue(std::ptr::null(), &desc, std::ptr::null(), &mut raw), S_OK);
    let queue: *mut Instance<Queue> = raw.cast();
    let array = status_array_for_test(2);
    let mut outs: Vec<Vec<u8>> = unpacked.iter().map(|bytes| vec![0xA5; bytes.len()]).collect();
    for (n, (&(at, size, options), out)) in places.iter().zip(&mut outs).enumerate() {
        enqueue_request(queue, &read_of(file, at, size, options, out));
        if n == 60 {
            enqueue_status(queue, array, 0);
        }
    }
    enqueue_status(queue, array, 1);
    submit(queue);
    while !is_complete(array, 1) {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!([0, 1].map(|n| status_result(array, n)), [S_OK; 2]);
    assert!(outs == unpacked);
    // SAFETY: created above; the queue's reads have ended.
    assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
    close(queue);
    release::<Queue>(queue.cast());
    release(array);
    release::<File>(file.cast());
    std::fs::remove_file(path).unwrap();
}
