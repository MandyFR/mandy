use std::sync::atomic::{AtomicI32, Ordering::SeqCst};

use super::*;

#[test]
fn the_switch_is_off_unless_asked() {
    assert_eq!([pieces(None), pieces(Some("")), pieces(Some(" 0 ")), pieces(Some("off")), pieces(Some("lots")), pieces(Some("6"))], [0; 6]);
    assert_eq!([pieces(Some("1")), pieces(Some(" On ")), pieces(Some("2"))], [2; 3]);
    assert_eq!([pieces(Some("3")), pieces(Some("4")), pieces(Some("5"))], [3, 4, 5]);
}

// The places in the title.

#[test]
fn byte_signature_verification_fails_closed_on_mismatched_bytes() {
    let site = CallSitePatch { name: "site", rva: 0x10, target: 0x1234_5678 };
    let mut image = vec![0u8; 0x100];
    image[0x10..0x15].copy_from_slice(&site.expected());
    let base = image.as_ptr() as usize;
    let check = ByteCheck { name: "check", rva: 0x10, expected: Code::of(&site.expected()[..3]) };
    // SAFETY: inside `image`.
    unsafe {
        assert!(verify_call_sites(base, &[site]).is_ok());
        assert!(verify_byte_checks(base, &[check]).is_ok());
        let err = verify_call_sites(base, &[site, CallSitePatch { rva: 0x20, ..site }]).unwrap_err();
        assert!(err.contains("title+0x20"), "{err}");
        assert!(verify_byte_checks(base, &[check, ByteCheck { rva: 0x11, ..check }]).is_err());
        assert!(verify_call_sites(base, &[CallSitePatch { target: 0x1234_5679, ..site }]).is_err());
    }
}

#[test]
fn a_group_with_one_wrong_site_replaces_nothing() {
    let site = CallSitePatch { name: "site", rva: 0x10, target: 0x1234_5678 };
    let mut image = vec![0u8; 0x100];
    image[0x10..0x15].copy_from_slice(&site.expected());
    let before = image.clone();
    let other = CallSitePatch { name: "other", rva: 0x40, ..site };
    let hook = SiteHook::Call(call_body as *const () as usize);
    // SAFETY: `image` is the test's; the second site is not as expected, so nothing is written.
    let err = unsafe { install_sites(image.as_ptr() as usize, &[(site, hook), (other, hook)]) }.unwrap_err();
    assert!(err.contains("other"), "{err}");
    assert_eq!(image, before);
}

#[test]
fn the_steps_of_a_phase_are_in_its_order_and_the_cuts_among_them() {
    for phase in [0, 1] {
        let places = steps::places(phase);
        assert!(places.windows(2).all(|two| two[0].rva + 5 <= two[1].rva), "in the phase's order");
        assert!(places.len() < steps::STEPS && stub(phase, places.len() as u8) < STUBS);
    }
    let at = |phase: u8, step: u8| steps::places(phase)[usize::from(step) - 1];
    for (phase, step, site, begins) in [
        (0, steps::CUT_A1, SITE_LIGHT_4E70, SITE_LIGHT_4E70.rva),
        (0, steps::CUT_A2, SITE_LIGHT_5120, LIGHT_A2),
        (0, steps::CUT_B, SITE_LIGHT_49, LIGHT_B),
        (0, steps::CUT_C, SITE_LIGHT_63B4, LIGHT_C),
        (1, steps::CUT_P11, SITE_P11_6D, P11_B),
    ] {
        assert_eq!((at(phase, step).rva, at(phase, step).target), (site.rva, site.target), "{}", site.name);
        // A piece is entered at or ahead of the place that ends the one before it, behind that one's last.
        assert!(begins <= site.rva && begins > at(phase, step - 1).rva, "{}", site.name);
    }
    // A1 is entered behind that call, which the first piece makes.
    assert_eq!(LIGHT_A1, SITE_LIGHT_4E70.rva + 5);
    for (phase, site) in [(0, SITE_LIGHT_3F), (1, SITE_P11_58)] {
        assert_eq!((at(phase, 1).rva, at(phase, 1).target), (site.rva, site.target));
    }
    // The mirrors' pass of the third piece lies in the step the end of the phase waits for.
    let inside = steps::places(0).iter().filter(|place| place.rva < SITE_LIGHT_49B.rva).count() as u8;
    assert_eq!((at(0, inside).rva, at(0, inside + 1).rva), (0x15B_61ED, 0x15B_62DC));
    // Every step is in one piece, whatever the pieces.
    for (phase, pieces) in [(0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (1, 1), (1, 2)] {
        let (bounds, n) = steps::bounds(phase, pieces);
        assert_eq!(n, usize::from(pieces));
        assert_eq!((bounds[0], bounds[n]), (0, steps::steps_of(phase)));
        assert!(bounds[..=n].is_sorted());
        for &cut in &bounds[1..n] {
            assert_ne!(steps::cut_of(phase, cut), 0);
        }
    }
    assert_eq!([1, steps::CUT_A1, steps::CUT_A2, steps::CUT_B, 63].map(|step| steps::stretch_of(0, step)), [0, 1, 2, 3, 4]);
}

#[test]
fn lighting_49_target_accepts_original_and_tls_relocated_load_and_fails_closed_otherwise() {
    assert_eq!(LIGHT_49_TARGET_CHECK.prefix.length(), 6);
    // Six bytes of ours before the load.
    let prefix = [1u8, 2, 3, 4, 5, 6];
    let check = TlsLoadCheck { name: "light_49", rva: 0x10, prefix: Code::of(&prefix) };
    let original = TLS_RCX_LOAD;
    let mut image = vec![0xCCu8; 0x80];
    image[0x10..0x16].copy_from_slice(&prefix);
    image[0x16..0x1F].copy_from_slice(&original);
    // A valid thunk for `rcx` (index = 2 -> disp = 16) at offset 0x40.
    let mut rcx_thunk = [0u8; TLS_RCX_THUNK_LEN];
    rcx_thunk[..TLS_LOAD_LEN].copy_from_slice(&TLS_RCX_LOAD);
    rcx_thunk[TLS_LOAD_LEN..TLS_LOAD_LEN + 3].copy_from_slice(&TLS_RCX_THUNK_LEA);
    rcx_thunk[12..16].copy_from_slice(&16u32.to_le_bytes());
    rcx_thunk[16] = 0xC3;
    image[0x40..0x40 + TLS_RCX_THUNK_LEN].copy_from_slice(&rcx_thunk);
    // SAFETY: `image` covers offsets 0..0x80 in every call below.
    let verify = |image: &Vec<u8>| unsafe { verify_tls_load_check(image.as_ptr() as usize, &check) };

    // Unrelocated (TLS index 0): the build's `mov rcx, gs:[0x58]`.
    assert!(verify(&image).is_ok());

    // As the loader rewrites it: `call thunks[rcx]; nop4`.
    let rel = ((0x40isize - (0x16isize + 5)) as i32).to_le_bytes();
    image[0x16] = 0xE8;
    image[0x17..0x1B].copy_from_slice(&rel);
    image[0x1B..0x1F].copy_from_slice(&TLS_LOAD_RELOCATED_TAIL);
    assert!(verify(&image).is_ok());

    // Zero displacement must fail closed even with a valid tail.
    image[0x17..0x1B].copy_from_slice(&0i32.to_le_bytes());
    assert!(verify(&image).is_err());

    // A call to a wrong-register or zero-disp thunk must fail closed.
    image[0x17..0x1B].copy_from_slice(&rel);
    image[0x40 + 3] = 0x04; // `mov rax, gs:[0x58]` instead of `rcx`
    assert!(verify(&image).is_err());
    image[0x40 + 3] = 0x0C;
    image[0x40 + 12..0x40 + 16].copy_from_slice(&0u32.to_le_bytes());
    assert!(verify(&image).is_err());
    image[0x40 + 12..0x40 + 16].copy_from_slice(&16u32.to_le_bytes());
    assert!(verify(&image).is_ok());

    // Corrupted tail of the rewritten load.
    image[0x1E] = 0x01;
    let err = verify(&image).unwrap_err();
    assert!(err.contains("light_49") && err.contains("0x10"), "unexpected error: {err}");
    image[0x16..0x1F].copy_from_slice(&original);
    assert!(verify(&image).is_ok());

    // Corrupted strict prefix.
    image[0x12] ^= 0x01;
    assert!(verify(&image).is_err());
    image[0x12] ^= 0x01;

    // Wrong register (`mov rax, gs:[0x58]`) and other corrupt forms must fail closed.
    for bad in [
        [0x90; 9],
        [0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0x00, 0x00, 0x00],
        [0x65, 0x48, 0x8B, 0x0C, 0x25, 0x59, 0x00, 0x00, 0x00],
        [0x65, 0x48, 0x8B, 0x24, 0x25, 0x58, 0x00, 0x00, 0x00],
        [0x65, 0x4C, 0x8B, 0x0C, 0x25, 0x58, 0x00, 0x00, 0x00],
        [0xE9, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x1F, 0x40, 0x00],
        [0xE8, 0x00, 0x00, 0x00, 0x00, 0x90, 0x90, 0x90, 0x90],
    ] {
        image[0x16..0x1F].copy_from_slice(&bad);
        assert!(verify(&image).is_err(), "{bad:02x?}");
    }
    assert!(!is_tls_rcx_load_at(image.as_ptr() as usize + 0x16, &original[..8]));
}

/// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its executable); skipped without.
#[test]
fn every_place_is_the_builds() {
    let Some(file) = leonida_core::title_code::player_copy() else { return };
    let mut looked = 0;
    let mut is = |name: &str, rva: usize, expected: Code| {
        assert!(leonida_core::title_code::in_file(&file, rva, expected.length()).is_some_and(|found| expected.is(found)), "{name} at title+{rva:#x}");
        looked += 1;
    };
    for check in [&CALLED_CHECKS[..], &FREE_PHASE_CHECKS, &LIGHT_TARGET_CHECKS, &P11_TARGET_CHECKS].concat() {
        is(check.name, check.rva, check.expected);
    }
    for (rva, entry) in [APPLY_STATE, MAKE_COMPOSITES] {
        is("a function stood in for", rva, entry);
    }
    for (rva, upper, registers) in STENCIL_LOADS {
        is("a load of the stencil value", rva, Code::of(&stencil_load(upper, registers)[0]));
    }
    for (site, _) in [hooks(0), hooks(1)].concat() {
        is(site.name, site.rva, Code::of(&site.expected()));
    }
    is(LIGHT_49_TARGET_CHECK.name, LIGHT_49_TARGET_CHECK.rva, LIGHT_49_TARGET_CHECK.prefix);
    is("its load", LIGHT_49_TARGET_CHECK.rva + LIGHT_49_TARGET_CHECK.prefix.length(), Code::of(&TLS_RCX_LOAD));
    assert_eq!(looked, 31 + 2 + 19 + 9 + 2 + 5 + (63 + 2) + 30 + 2);
}

/// The word the nested scene of the first piece clears, `0x9dd8f64`, is never
/// anything but 0: no frame need stay whole for it. With the player's own copy.
#[test]
fn the_word_the_nested_scene_clears_is_always_0() {
    const WORD: usize = 0x9DD_8F64;
    let Some(file) = leonida_core::title_code::player_copy() else { return };
    // Behind what the file has of its data: 0 when the title starts.
    assert!(leonida_core::title_code::in_file(&file, WORD, 1).is_none());
    // Every four bytes of the code that lead there (behind the displacement there may be a byte of a value).
    const FROM: usize = 0x1000;
    let text = leonida_core::title_code::in_file(&file, FROM, 0x5F3_E000).expect("the title's code");
    let at: Vec<usize> = (0..text.len() - 4)
        .filter(|&i| {
            let far = i32::from_le_bytes([text[i], text[i + 1], text[i + 2], text[i + 3]]);
            let to = (FROM + i + 4).wrapping_add_signed(far as isize);
            to == WORD || to + 1 == WORD
        })
        .map(|i| FROM + i)
        .collect();
    // Three comparisons with 0, in the functions that choose the shadows' names; the two that write it.
    let names = [0x20_6A62, 0x41_CF4E, 0x41_D1DE, 0x13C_022C, 0x577_9DE8];
    // One that writes the byte behind it, and two in the middle of instructions that have no address.
    let not = [0x3A_9000, 0x337_2AA2, 0x557_8A42];
    assert_eq!(at.iter().filter(|at| !not.contains(at)).copied().collect::<Vec<_>>(), names, "who names it: {at:x?}");
    // `xor ecx, ecx` with what follows up to `mov [word], cl`; and `mov byte [word], 0`.
    for (rva, code) in [(0x13C_0211, Code::new(31, 0x8286_e997_8a72_578e)), (0x577_9DE6, Code::new(7, 0x8375_fb53_5675_017b))] {
        assert!(leonida_core::title_code::in_file(&file, rva, code.length()).is_some_and(|found| code.is(found)), "title+{rva:#x}");
    }
}

// The title's list.

#[test]
fn split_set_reuse_is_skipped_while_any_part_is_in_flight() {
    let in_flight = AtomicU32::new(0);
    assert!(claim_split_set(&in_flight, 0b111));
    assert!(!claim_split_set(&in_flight, 0b11));
    in_flight.fetch_and(!0b11, SeqCst);
    assert!(!claim_split_set(&in_flight, 0b11), "the last still runs");
    in_flight.fetch_and(!0b100, SeqCst);
    assert!(claim_split_set(&in_flight, 0b11));
}

/// A fake `run_phases` list: the 128-entry ring at `+0x50`, its indices
/// at `+0x450..`, and the per-phase parallel flags at `[+0x530]`.
struct FakeList {
    words: Box<[UnsafeCell<u64>]>,
    flags: Vec<u32>,
}

impl FakeList {
    fn new(ring: &[usize]) -> Self {
        Self::from(ring, 0)
    }

    /// With the ring's last taken place at `read`.
    fn from(ring: &[usize], read: usize) -> Self {
        let list = Self { words: (0..0x540 / 8).map(|_| UnsafeCell::new(0)).collect(), flags: vec![1; 128] };
        for (j, &phase) in ring.iter().enumerate() {
            list.set_u64(0x50 + (read + 1 + j) % 128 * 8, phase as u64);
        }
        list.set_u32(0x450, (read + ring.len()) as u32 % 128);
        list.set_u32(0x454, read as u32);
        list.set_u32(0x458, ring.len() as u32);
        list.set_u64(0x530, list.flags.as_ptr() as u64);
        list
    }

    fn addr(&self) -> usize {
        self.words[0].get() as usize
    }

    fn set_u64(&self, at: usize, v: u64) {
        // SAFETY: inside `words`.
        unsafe { ((self.words.as_ptr() as usize + at) as *mut u64).write(v) }
    }

    fn set_u32(&self, at: usize, v: u32) {
        // SAFETY: inside `words`.
        unsafe { ((self.words.as_ptr() as usize + at) as *mut u32).write(v) }
    }

    fn u32(&self, at: usize) -> usize {
        // SAFETY: inside `words`.
        unsafe { ((self.words.as_ptr() as usize + at) as *const u32).read() as usize }
    }

    /// As the title's loop takes them (`title+0x43c4099`): the place one on,
    /// round at 128, until the count is used up.
    fn ring(&self) -> Vec<usize> {
        let (read, count) = (self.u32(0x454), self.u32(0x458));
        assert_eq!((read + count) % 128, self.u32(0x450), "the place last written");
        let place = |j: usize| self.words.as_ptr() as usize + 0x50 + (read + 1 + j) % 128 * 8;
        // SAFETY: inside `words`.
        (0..count).map(|j| unsafe { (place(j) as *const usize).read() }).collect()
    }
}

fn fake_phase(dep_sem: usize, fn_ptr: usize, phase_id: u32) -> Box<RagePhase> {
    Box::new(RagePhase { dep_sem, fn_ptr, this_ptr: 0x7700, arg_u32: 3, phase_id, _pad: [0; 4] })
}

fn at(p: &RagePhase) -> usize {
    std::ptr::from_ref(p) as usize
}

/// `n` phases of other kinds.
fn fake_others(base: usize, n: usize) -> Vec<Box<RagePhase>> {
    (0..n).map(|i| fake_phase(0, base + 0x100 * i, 12 + i as u32 % 100)).collect()
}

/// Nothing of a frame before, whatever a test before left, until this is dropped.
fn nothing_in_flight() -> std::sync::MutexGuard<'static, ()> {
    let one = one_at_a_time();
    for split in &SPLITS {
        split.in_flight.store(0, SeqCst);
        split.placed.store(0, SeqCst);
        split.takes.iter().for_each(|us| us.store(0, SeqCst));
    }
    no_pieces_for_a_test();
    steps::forget();
    TLS_REPLAYED.set(0);
    one
}

/// This thread records piece `piece` of `pieces` of `phase`, in a frame of its own.
fn as_piece(phase: u8, piece: u8, pieces: u8) -> Here {
    if pieces >= 2 {
        names::PHASES[usize::from(phase)].frame_started(phase, pieces);
        steps::frame_started(phase);
    }
    let here = Here::of(phase, piece, pieces);
    steps::begin(here);
    here
}

const IMAGE: usize = 0x10_0000_0000;

/// The steps of `phase` that are done.
fn done(phase: u8) -> u64 {
    (0..steps::steps_of(phase)).filter(|&step| steps::done(phase, 1 << step)).fold(0, |bits, step| bits | 1 << step)
}

#[test]
fn a_split_takes_the_exact_record_and_waits_until_the_frame_before_is_done() {
    let _one = nothing_in_flight();
    for (phase, pieces, id) in [(0usize, 2u8, 1), (0, 4, 1), (0, 5, 1), (1, 2, 0x0B)] {
        let split = &SPLITS[phase];
        split.placed.store(pieces, SeqCst);
        let others = fake_others(IMAGE, 3);
        let first = fake_phase(0, IMAGE + split.function, id);
        let dup = fake_phase(0, IMAGE + split.function, id);
        let ring = [at(&others[0]), at(&first), at(&others[1]), at(&dup), at(&others[2])];
        let list = FakeList::new(&ring);
        assert_eq!(inject(phase, list.addr(), IMAGE, pieces), Ok(()));
        let made: Vec<usize> = (1..usize::from(pieces)).map(|piece| split.records[piece].addr()).collect();
        assert_eq!(list.ring(), [&ring[..2], &made, &ring[2..]].concat());
        assert_eq!(split.source.load(SeqCst), at(&first));
        assert_eq!(split.in_flight.load(SeqCst), (1 << pieces) - 1);

        // The second record of the same function is nobody's piece: the title's alone.
        assert!(begin(at(&dup), split.function, 0, 0).is_none());
        assert!(begin(at(&others[0]), 0x100, 0, 0).is_none(), "another phase");
        // The one put in pieces is the first, exactly once.
        let part = begin(at(&first), split.function, 0, 0).unwrap();
        assert_eq!((usize::from(part.here.phase), part.here.piece, part.here.pieces), (phase, 0, pieces));
        drop(part);
        assert!(begin(at(&first), split.function, 0, 0).is_none());

        // A later piece is still in flight: the next frame stays whole and its list is left alone.
        let next = FakeList::new(&ring);
        assert_eq!(inject(phase, next.addr(), IMAGE, pieces), Err(Whole::Running));
        assert_eq!(next.ring(), ring);
        for (piece, &record) in (1..).zip(&made) {
            let part = begin(record, 0, 0, 0).unwrap();
            assert_eq!(part.here.piece, piece);
        }
        // Done: the next frame splits again.
        assert_eq!(split.in_flight.load(SeqCst), 0);
        assert_eq!(inject(phase, next.addr(), IMAGE, pieces), Ok(()));
        split.in_flight.store(0, SeqCst);
        // A frame that is whole: the phase is looked at, a second one beside it is not.
        split.pieces.store(0, SeqCst);
        split.source.store(0, SeqCst);
        let whole = begin(at(&first), split.function, 0, 0).unwrap();
        assert!(whole.here.whole && begin(at(&dup), split.function, 0, 0).is_none());
        drop(whole);
        assert!(begin(at(&dup), split.function, 0, 0).is_some());
        split.placed.store(0, SeqCst);
        assert!(begin(at(&first), split.function, 0, 0).is_none(), "not asked for");
    }
}

#[test]
fn phase_11s_second_piece_waits_for_what_the_phase_waits_for() {
    let _one = nothing_in_flight();
    SPLITS[1].placed.store(2, SeqCst);
    let sem = AtomicI32::new(0);
    let p11 = fake_phase(sem.as_ptr() as usize, IMAGE + P11_FN, 0x0B);
    let others = fake_others(IMAGE, 4);
    let mut ring: Vec<usize> = others.iter().map(|p| at(p)).collect();
    ring.insert(1, at(&p11));
    assert_eq!(inject(1, FakeList::new(&ring).addr(), IMAGE, 2), Ok(()));
    let second = SPLITS[1].records[1].addr();
    let first = at(&p11);
    std::thread::scope(|s| {
        let waits = s.spawn(|| {
            let part = begin(second, 0, 0, 0).unwrap();
            assert_eq!(part.blocked_us(), 0, "it waited before its time counts");
            steps::waited_us()
        });
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(!waits.is_finished());
        // The thread that has the first piece is past the semaphore, and past the prologue.
        let first = begin(first, P11_FN, 0, 0);
        assert!(first.is_some() && !steps::at(1, 1));
        assert!(waits.join().unwrap() > 10_000);
    });
}

/// The steps of lighting that the piece at `record` has.
fn passes(record: usize, light: usize, pieces: u8) -> Vec<String> {
    let piece = if record == light { Some(0) } else { SPLITS[0].piece_of(record) };
    let Some(piece) = piece else { return vec![format!("{record:#x}")] };
    let (bounds, _) = steps::bounds(0, pieces);
    (bounds[usize::from(piece)]..bounds[usize::from(piece) + 1]).map(|step| format!("step {step}")).collect()
}

#[test]
fn the_passes_are_submitted_in_the_whole_phases_order_wherever_the_ring_wraps() {
    let _one = nothing_in_flight();
    let light = fake_phase(0, IMAGE + LIGHT_FN, 1);
    let others = fake_others(IMAGE, 60);
    for pieces in 2..=4u8 {
        for read in [0, 60, 100, 125, 126, 127] {
            for place in [0, 1, 30, 59, 60] {
                let mut ring: Vec<usize> = others.iter().map(|p| at(p)).collect();
                ring.insert(place, at(&light));
                // The title's list ends with a null.
                ring.push(0);
                let whole: Vec<String> = ring
                    .iter()
                    .flat_map(|&p| if p == at(&light) { (0..64).map(|step| format!("step {step}")).collect() } else { vec![format!("{p:#x}")] })
                    .collect();
                let list = FakeList::from(&ring, read);
                SPLITS[0].in_flight.store(0, SeqCst);
                assert_eq!(inject(0, list.addr(), IMAGE, pieces), Ok(()));
                // The render thread makes the tasks, waits for them and submits them in this order.
                let submitted: Vec<String> = list.ring().into_iter().flat_map(|p| passes(p, at(&light), pieces)).collect();
                assert_eq!(submitted, whole, "{pieces} pieces, read {read}, at {place}");
            }
        }
        // Each piece is the same phase on the same object, and waits for nothing the title knows.
        for piece in 1..usize::from(pieces) {
            // SAFETY: no thread records in a test.
            let record = unsafe { &*SPLITS[0].records[piece].0.get() };
            assert_eq!((record.dep_sem, record.this_ptr, record.arg_u32, record.phase_id), (0, 0x7700, 3, 1));
            assert_eq!(record.fn_ptr, entry(0, piece));
        }
    }
    SPLITS[0].in_flight.store(0, SeqCst);
}

#[test]
fn a_list_that_is_not_as_expected_is_left_alone() {
    let _one = nothing_in_flight();
    let light = fake_phase(0, IMAGE + LIGHT_FN, 1);
    let sem = AtomicI32::new(-1);
    let waiting = fake_phase(sem.as_ptr() as usize, IMAGE + LIGHT_FN, 1);
    let others = fake_others(IMAGE, 120);
    let with = |light: Option<&RagePhase>, n: usize| {
        let ring: Vec<usize> = others[..n].iter().map(|p| at(p)).chain(light.map(at)).collect();
        FakeList::new(&ring)
    };
    let stays = |list: FakeList, why: &str| {
        let before = list.ring();
        assert_eq!(inject(0, list.addr(), IMAGE, 3), Err(Whole::List), "{why}");
        assert_eq!(list.ring(), before, "{why}");
        assert_eq!((SPLITS[0].in_flight.load(SeqCst), SPLITS[0].pieces.load(SeqCst)), (0, 0), "{why}");
    };
    stays(with(Some(&waiting), 8), "lighting that waits for something");
    stays(with(None, 8), "no lighting");
    stays(with(Some(&light), 2), "too few phases");
    stays(with(Some(&light), 119), "no room");
    let mut serial = with(Some(&light), 8);
    serial.flags[1] = 0x8000_0000;
    stays(serial, "lighting recorded by the render thread");
    let none = with(Some(&light), 8);
    none.set_u64(0x530, 0);
    stays(none, "no flags");
    let other = with(Some(&light), 8);
    other.set_u32(0x450, 77);
    assert_eq!(inject(0, other.addr(), IMAGE, 3), Err(Whole::List), "places that do not add up");
    assert_eq!(inject(0, 0, IMAGE, 3), Err(Whole::List));
    // And as it is expected:
    assert_eq!(inject(0, with(Some(&light), 8).addr(), IMAGE, 3), Ok(()));
    SPLITS[0].in_flight.store(0, SeqCst);
}

#[test]
fn a_piece_weighs_what_is_left_of_its_phase_and_stays_behind_what_it_waits_for() {
    let _one = nothing_in_flight();
    let split = &SPLITS[0];
    let [second, third] = pieces_for_a_test(0x7000, [4_000, 5_000, 6_000], false);
    let of = |record, function| rank(record, function).map(|r| (r.us, r.first, r.behind));
    steps::frame_started(0);
    let early = names::PHASES[0].early_for_a_test();
    early.iter().for_each(|steps| steps.store(0, SeqCst));
    assert_eq!(of(0x7000, 0x1234), Some((15_000, true, false)));
    assert_eq!((of(0x8000, second), of(0x8000, third)), (Some((11_000, false, true)), Some((6_000, false, true))));
    assert_eq!(of(0x8000, 0x1234), None, "another phase");
    // Each needs all before it begun, and what it needed in its first moments done.
    split.begun.store(0b001, SeqCst);
    assert_eq!((of(0x8000, second), of(0x8000, third)), (Some((11_000, false, false)), Some((6_000, false, true))));
    split.begun.store(0b011, SeqCst);
    assert_eq!(of(0x8000, third), Some((6_000, false, false)));
    early[2].store(1 << 20, SeqCst);
    assert_eq!(of(0x8000, third), Some((6_000, false, true)));
    steps::say_done(0, 1 << 20);
    assert_eq!(of(0x8000, third), Some((6_000, false, false)));
    early[2].store(0, SeqCst);
    // Not measured yet: a guess each.
    split.takes.iter().for_each(|us| us.store(0, SeqCst));
    assert_eq!(of(0x7000, 0).unwrap().0, 3 * PIECE_GUESS_US);
    no_pieces_for_a_test();
    assert_eq!(of(0x7000, second), None, "a frame that is whole");
}

// The waits.

#[test]
fn a_piece_waits_for_steps_ahead_of_it_and_the_wait_is_no_work_of_its_own() {
    let _one = nothing_in_flight();
    let first = as_piece(0, 0, 4);
    let (started, begun) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        let waits = s.spawn(move || {
            let here = Here::of(0, 3, 4);
            steps::begin(here);
            assert!(!steps::wait(&here, 0, held::Why::Memory));
            started.send(()).unwrap();
            assert!(steps::wait(&here, 0b11, held::Why::Memory));
            // Its own steps are not waited for.
            names::needs(&here, steps::between(here.from, here.to), held::Why::Memory);
            assert!(steps::worked_us() < 20_000);
            steps::waited_us()
        });
        // A loaded machine starts a thread late.
        begun.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!steps::at(0, 1));
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!waits.is_finished(), "one of the two steps is not enough");
        assert!(!steps::at(0, 2));
        assert!(waits.join().unwrap() > 20_000);
    });
    assert_eq!(done(0), 0b11);
    // A place come by again, or one of the other phase's, is none.
    assert!(!steps::at(0, 1) && !steps::at(1, 5));
    assert_eq!((done(0), steps::here().unwrap().step), (0b11, 2));
    steps::left(&first);
    assert_eq!(done(0), steps::before(steps::CUT_A2));
    steps::forget();
}

/// The loads that are changed give the same for each value the title has, which is a
/// byte, and keep a mark whole: run as they are, and as they were.
#[test]
fn a_stencil_value_kept_by_a_pass_keeps_its_mark() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
    let mut context = vec![0u32; (names::STENCIL_VALUE_AT + 4) / 4];
    // SAFETY: plain memory of our own, written before it is run and freed behind it.
    let page = unsafe { VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) }.cast::<u8>();
    assert!(!page.is_null());
    // `mov rax, rcx`; the load, of `[rax + ..]` in all five; the register it loads to `eax`; `ret`.
    let run = |load: &[u8], upper: bool, registers: u8, context: usize| {
        assert_eq!(registers & 0xC7, 0x80, "of rax");
        let to = registers >> 3 & 7;
        let back = if upper { vec![0x44, 0x89, 0xC0 | to << 3] } else { vec![0x89, 0xC0 | to << 3] };
        // (r13 is its caller's: kept around it.)
        let code = [&[0x41, 0x55, 0x48, 0x89, 0xC8][..], load, &back, &[0x41, 0x5D, 0xC3]].concat();
        // SAFETY: this code as described, at its start; the context is as long as it reads.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), page, code.len());
            std::mem::transmute::<*mut u8, extern "system" fn(usize) -> u32>(page)(context)
        }
    };
    let mark = 0xFEFE_FEFE;
    for (rva, upper, registers) in STENCIL_LOADS {
        let [byte, whole] = stencil_load(upper, registers);
        assert_eq!(byte.len(), whole.len());
        for value in (0..=0xFF).chain([mark]) {
            *context.last_mut().unwrap() = value;
            let at = context.as_ptr() as usize;
            assert_eq!(run(&whole, upper, registers, at), value, "title+{rva:#x}");
            assert_eq!(run(&byte, upper, registers, at), value & 0xFF, "title+{rva:#x}, as it was");
        }
    }
    // SAFETY: the page taken above.
    unsafe { VirtualFree(page.cast(), 0, MEM_RELEASE) };
}

#[test]
fn a_waiter_of_an_older_frame_goes() {
    let _one = nothing_in_flight();
    steps::frame_started(0);
    std::thread::scope(|s| {
        let waits = s.spawn(|| {
            let here = Here::of(0, 1, 2);
            steps::begin(here);
            steps::wait(&here, 1, held::Why::Memory)
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!waits.is_finished());
        steps::frame_started(0);
        assert!(waits.join().unwrap());
    });
}

#[test]
fn each_piece_ends_at_its_cut_and_says_so() {
    let _one = nothing_in_flight();
    let base = BASE.swap(0x7000_0000, SeqCst);
    let epilog = 0x7000_0000 + LIGHT_EPILOG;
    // At 4E70 the title's call is made there, and the title goes on behind it.
    static ENDED: AtomicU32 = AtomicU32::new(0);
    // (The thread's context, ahead of what is noted of the cut: else it does not count.)
    extern "system" fn end_block(of: usize) {
        let ahead = steps::here().is_none_or(|here| here.from >= steps::CUT_A1 || here.step < steps::CUT_A1);
        ENDED.fetch_add(u32::from(of == context() && ahead), SeqCst);
    }
    LIGHT_4E70_TARGET.store(end_block as *const () as usize, SeqCst);
    LIGHT_4E70_RESUME.store(0x7000_0000 + LIGHT_A1, SeqCst);
    let on = 0x7000_0000 + LIGHT_A1;
    // (piece, pieces) -> where it goes at 4E70, 5120, 49 and 63B4.
    for (piece, pieces, ends) in [
        (0, 1, [on, 0, 0, 0]),
        (0, 2, [on, 0, epilog, 0]),
        (1, 2, [on, 0, 0, 0]),
        (0, 3, [on, 0, epilog, 0]),
        (1, 3, [on, 0, 0, epilog]),
        (2, 3, [on, 0, 0, 0]),
        (0, 4, [on, epilog, 0, 0]),
        (1, 4, [on, 0, epilog, 0]),
        (2, 4, [on, 0, 0, epilog]),
        (3, 4, [on, 0, 0, 0]),
        (0, 5, [epilog, 0, 0, 0]),
        (1, 5, [on, epilog, 0, 0]),
        (2, 5, [on, 0, epilog, 0]),
        (3, 5, [on, 0, 0, epilog]),
        (4, 5, [on, 0, 0, 0]),
    ] {
        let here = as_piece(0, piece, pieces);
        let calls = ENDED.load(SeqCst);
        let first = on_light_at_4e70();
        assert_eq!(ENDED.load(SeqCst), calls + 1);
        assert_eq!([first, on_light_at_5120(), on_light_at_49(), on_light_at_63b4()], ends, "piece {piece} of {pieces}");
        if ends != [on, 0, 0, 0] {
            assert_eq!(done(0), steps::between(here.from, here.to), "piece {piece} of {pieces}");
            assert!(steps::here().is_none(), "the title's epilogue is no piece's");
        }
        steps::forget();
    }
    as_piece(1, 1, 2);
    assert_eq!(on_p11_at_6d(), 0, "phase 11's second piece goes on");
    steps::forget();
    let calls = ENDED.load(SeqCst);
    assert_eq!((on_light_at_4e70(), ENDED.load(SeqCst)), (0, calls), "who is not looked at calls it as the title does");
    BASE.store(base, SeqCst);
}

#[test]
fn the_nested_scenes_piece_has_the_registers_the_title_works_out() {
    // As `0x15b4dd8..0x15b4e4b` does, for what is asked in each case.
    for bits in 0..16u8 {
        let [dil, nested, second, leaves_out] = [0, 1, 2, 3].map(|n| bits >> n & 1);
        let asked = Cell::new(0u8);
        let ask = |n: u8, says: u8| {
            let asked = &asked;
            move || {
                asked.set(asked.get() | 1 << n);
                says
            }
        };
        let made = light_a1_registers(dil.into(), [ask(0, nested), ask(1, second), ask(2, leaves_out)]);
        let bpl = if nested != 0 { second } else { 0 };
        assert_eq!(made, Registers { rdi: dil.into(), rsi: (dil ^ 1).into(), rbp: bpl.into(), r14: leaves_out.into() });
        assert_eq!(asked.get(), if nested != 0 { 0b111 } else { 0b101 }, "the second bit is asked for behind the first alone");
    }
}

#[test]
fn a_piece_that_ends_by_any_path_lets_the_others_go() {
    let _one = nothing_in_flight();
    SPLITS[0].placed.store(3, SeqCst);
    let light = fake_phase(0, IMAGE + LIGHT_FN, 1);
    let others = fake_others(IMAGE, 4);
    let ring: Vec<usize> = others.iter().map(|p| at(p)).chain([at(&light)]).collect();
    assert_eq!(inject(0, FakeList::new(&ring).addr(), IMAGE, 3), Ok(()));
    let first = at(&light);
    let unwound = std::panic::catch_unwind(|| {
        let part = begin(first, LIGHT_FN, 0, 0);
        assert!(part.is_some() && steps::here().is_some());
        panic!("a piece that unwinds ahead of its cut");
    });
    assert!(unwound.is_err() && steps::here().is_none());
    assert_eq!(done(0), steps::before(steps::CUT_B), "who waits for it goes on");
    assert_eq!(SPLITS[0].in_flight.load(SeqCst), 0b110);
    drop(begin(SPLITS[0].records[1].addr(), 0, 0, 0));
    drop(begin(SPLITS[0].records[2].addr(), 0, 0, 0));
    assert_eq!(SPLITS[0].in_flight.load(SeqCst), 0);
    // Its names went with it: the phase is looked at again.
    names::PHASES[0].frame_ended(0, 3, "lighting");
    assert!(matches!(names::PHASES[0].stays_whole(0, [3, 4]), Some(names::Whole::Again)));
}

// What the pieces share, in every order their steps can come in.

/// Something a piece does to the title's own memory or to another piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Read(usize),
    Write(usize),
    Done(u64),
    Wait(u64),
}

/// What the lighting phase does to the words its pieces share, by where in the
/// phase: the writes and reads found in the code its passes call. 0: the slots
/// `0x8769d2c`, `0x8769dc4`; 1: `0x8d422a0`, `0x8d422b0`; 2: the batch
/// renderer's, which the mirrors' pass uses too.
const SHARED: [(usize, Step); 7] = [
    (0x15B_57E3, Step::Write(0)),
    (0x15B_57F2, Step::Read(1)),
    (0x15B_621B, Step::Write(2)),
    (0x15B_64FF, Step::Read(0)),
    (0x15B_64FF, Step::Write(1)),
    (0x15B_6C63, Step::Read(2)),
    (0x15B_6C75, Step::Write(2)),
];

/// The steps of each of `pieces`, in the phase's order, with the waits `needs`.
fn program(pieces: u8, needs: &[(u8, u64)]) -> Vec<Vec<Step>> {
    let (bounds, n) = steps::bounds(0, pieces);
    let rva = |step: u8| if step == 0 { 0 } else { steps::places(0)[usize::from(step) - 1].rva };
    let waited: u64 = needs.iter().fold(0, |all, need| all | need.1);
    (0..n)
        .map(|piece| {
            let (from, to) = (bounds[piece], bounds[piece + 1]);
            let mut out = Vec::new();
            for step in from..to {
                if step > from {
                    out.push(Step::Done(1 << (step - 1)));
                }
                out.extend(needs.iter().filter(|need| need.0 == step).map(|need| need.1 & steps::before(from)).filter(|&w| w != 0).map(Step::Wait));
                let next = if step == 63 { usize::MAX } else { rva(step + 1) };
                out.extend(SHARED.iter().filter(|s| (rva(step)..next).contains(&s.0)).map(|s| s.1));
            }
            out.push(Step::Done(1 << (to - 1)));
            // (A step nobody waits for tells no orders apart.)
            out.retain(|step| !matches!(step, Step::Done(bit) if bit & waited == 0));
            out
        })
        .collect()
}

/// Runs the pieces in every order their steps can come in. `Ok` if each read
/// finds the write it finds in the whole phase; what went wrong if one does
/// not, or if no piece can go on.
fn every_order(pieces: &[Vec<Step>]) -> Result<usize, String> {
    // The write each step makes or finds in the whole phase: the pieces one after the other.
    let (mut last, mut made) = ([0u32; 3], 0);
    let mut whole: Vec<Vec<u32>> = Vec::new();
    for steps in pieces {
        let mut of = Vec::new();
        for step in steps {
            of.push(match *step {
                Step::Read(word) => last[word],
                Step::Write(word) => {
                    made += 1;
                    last[word] = made;
                    made
                }
                _ => 0,
            });
        }
        whole.push(of);
    }
    let mut seen = std::collections::HashSet::new();
    let mut left = vec![(vec![0usize; pieces.len()], [0u32; 3], 0u64)];
    while let Some(state) = left.pop() {
        if !seen.insert(state.clone()) {
            continue;
        }
        let (at, words, done) = state;
        let mut went = false;
        for (p, steps) in pieces.iter().enumerate() {
            let Some(&step) = steps.get(at[p]) else { continue };
            let (mut words, mut done) = (words, done);
            let write = whole[p][at[p]];
            match step {
                Step::Read(word) if words[word] != write => {
                    return Err(format!("piece {p} finds word {word} as write {} left it, not {write}", words[word]));
                }
                Step::Wait(steps) if done & steps != steps => continue,
                Step::Write(word) => words[word] = write,
                Step::Done(steps) => done |= steps,
                _ => {}
            }
            let mut at = at.clone();
            at[p] += 1;
            left.push((at, words, done));
            went = true;
        }
        if !went && at.iter().zip(pieces).any(|(&a, steps)| a < steps.len()) {
            return Err("every piece waits".into());
        }
    }
    Ok(seen.len())
}

#[test]
fn in_every_order_the_pieces_read_what_the_whole_phase_reads() {
    for pieces in 2..=4 {
        let orders = every_order(&program(pieces, &steps::NEEDS)).unwrap_or_else(|e| panic!("{pieces} pieces: {e}"));
        assert!(orders > 10, "{pieces} pieces: {orders} states");
    }
}

#[test]
fn without_one_of_the_waits_some_order_goes_wrong() {
    for pieces in 2..=4 {
        for left_out in 0..steps::NEEDS.len() {
            let mut needs = steps::NEEDS.to_vec();
            needs.remove(left_out);
            let ran = every_order(&program(pieces, &needs));
            // (In two pieces the mirrors and the phase's end are in one.)
            assert_eq!(ran.is_ok(), pieces == 2 && left_out == 1, "{pieces} pieces without {left_out}: {ran:?}");
        }
    }
    // One step short: the last read of what C writes is in the last step waited for.
    let mut needs = steps::NEEDS.to_vec();
    needs[0].1 &= !(1 << (63 - needs[0].1.leading_zeros()));
    assert!(every_order(&program(4, &needs)).unwrap_err().contains("word 1"));
}

// What a later piece is given.

#[test]
fn read_light_a2_dil_matches_the_titles_conjunction_and_handles_null() {
    let null_slot: usize = 0;
    // SAFETY: `null_slot` is a valid stack `usize` holding null.
    assert_eq!(unsafe { read_light_a2_dil(&null_slot) }, 0);

    let mut backing = vec![0u64; 0x260 / 8];
    let slot: usize = backing.as_mut_ptr() as usize;
    for (far, near, dil) in [(0u64, 0u32, 0), (0x1234, 0, 0), (0x1234, 1, 1), (0, 1, 0)] {
        // SAFETY: `backing` covers `+0x8` (u32) and `+0x248` (u64).
        unsafe {
            ((slot + 0x248) as *mut u64).write(far);
            ((slot + 0x8) as *mut u32).write(near);
            assert_eq!(read_light_a2_dil(&slot), dil);
        }
    }
}

#[test]
fn clear_p11_rt_active_flag_clears_only_active_state() {
    // SAFETY: null is a safe no-op.
    unsafe { clear_p11_rt_active_flag(0) };
    let mut gctx = vec![0u8; 0x12380];
    let base = gctx.as_mut_ptr() as usize;
    // SAFETY: `gctx` covers offset `+0x1237c`.
    unsafe {
        let flag = (base + 0x1237C) as *mut u8;
        flag.write(1);
        clear_p11_rt_active_flag(base);
        assert_eq!(flag.read(), 0);
        // Other values stay, as `cmp byte [rcx+0x1237c], 1; jne` leaves them.
        flag.write(2);
        clear_p11_rt_active_flag(base);
        assert_eq!(flag.read(), 2);
    }
}

#[test]
fn the_line_in_the_log_says_how_many_frames_were_split_and_why_not() {
    let _one = nothing_in_flight();
    let split = &SPLITS[0];
    split.placed.store(4, SeqCst);
    report_line(0, split);
    // Two frames in pieces, one whole.
    let frames: [(bool, &[(u64, u64)]); 3] = [
        (true, &[(4_000, 12_000), (4_500, 10_500), (5_000, 15_000), (9_000, 17_000)]),
        (true, &[(6_000, 20_000)]),
        (false, &[(5_000, 37_000)]),
    ];
    for (split_frame, spans) in frames {
        split.counts.frame_started();
        for &(from, to) in spans {
            split.counts.recorded(from, to, to - from);
        }
        split.counts.frame_ended(split_frame);
    }
    // A frame without the phase counts for nothing.
    split.counts.frame_started();
    split.counts.frame_ended(false);
    split.counts.whole[Whole::Learning as usize].store(1, SeqCst);
    for (at, us) in split.counts.piece[3].iter().zip([18_000, 16_000, 1_000]) {
        at.store(us, SeqCst);
    }
    split.counts.no_barrier[1].store(1, SeqCst);
    let line = report_line(0, split);
    for says in [
        "lighting in 4 pieces in 2 frames, 5.00 to 18.50 ms, 23.00 ms of work",
        "9.0+8.0 (0.5)",
        "whole in 1 frames (1 looked at first), 5.00 to 37.00 ms, 32.00 ms of work",
        "1 pieces without their barrier (no context 0, no list 1)",
        "wrong: 0 names",
    ] {
        assert!(line.contains(says), "{says:?} in {line}");
    }
    assert!(report_line(0, split).contains("in 0 frames"), "each line is about its own time");
    split.placed.store(0, SeqCst);
    for (i, (why, _)) in WHOLES.iter().enumerate() {
        assert_eq!(*why as usize, i);
    }
}

#[test]
fn only_an_earlier_piece_of_the_same_phase_lost_its_turn_at_a_block() {
    // A, A2, B, C; phase 11's A and B; another phase.
    let order = [0x11, 0x12, 0x13, 0x14];
    for (i, &me) in order.iter().enumerate() {
        for (j, &by) in order.iter().enumerate() {
            assert_eq!(lost_turn(me, by), j > i);
        }
        assert!(!lost_turn(me, 0x22) && !lost_turn(me, 0) && !lost_turn(0, me));
    }
    assert!(lost_turn(0x21, 0x22) && !lost_turn(0x22, 0x21));
}

#[test]
fn a_block_first_bound_by_a_later_piece_is_made_up_for_once() {
    let _one = nothing_in_flight();
    // Block 5: first bound by the third piece, then by the first, which has lost its turn.
    as_piece(0, 2, 4);
    assert_eq!(block_bound(0, 5, false, || 7), 7);
    assert_eq!(BLOCK_BY[5].load(SeqCst), 0x13);
    assert!(!lost_block(5), "its own");
    as_piece(0, 0, 4);
    assert!(watches_blocks() && lost_block(5) && !lost_block(6) && !lost_block(BLOCKS));
    TLS_REPLAYED.set(1 << 5);
    assert!(!lost_block(5), "once for a piece");
    TLS_REPLAYED.set(0);
    as_piece(0, 0, 1);
    assert!(!lost_block(5), "a whole phase has its turn");
    BLOCK_BY[5].store(0, SeqCst);
    steps::forget();
    assert!(!watches_blocks());
}

// The stubs. A title function whose call was replaced by a `jmp` to the stub
// (`SiteHook::Jump`): the stub must make the call itself, with the arguments
// and stack of the call site, and come back to the instruction after it with
// the result.
std::arch::global_asm!(
    "
    .globl leonida_test_site_5120
leonida_test_site_5120:
    push rbx
    sub rsp, 0x20
    mov rbx, rsp
    jmp leonida_light_at_5120
    .globl leonida_test_resume_5120
leonida_test_resume_5120:
    cmp rbx, rsp
    jne 2f
    add rsp, 0x20
    pop rbx
    ret
2:
    ud2

    .globl leonida_test_site_3f
leonida_test_site_3f:
    push rbx
    push rdi
    push rbp
    push r12
    push r15
    sub rsp, 0x30
    mov rbp, rsp
    mov rbx, r8
    mov rdi, r9
    mov r12, r9
    mov [rsp + 0x20], r14
    mov r14, r9
    mov r15, rsi
    jmp leonida_light_at_3f
    .globl leonida_test_resume_3f
leonida_test_resume_3f:
    cmp rbp, rsp
    jne 2f
    cmp rdi, r12
    jne 2f
    cmp r14, r12
    jne 2f
    cmp rsi, r15
    jne 2f
    mov r14, [rsp + 0x20]
    add rsp, 0x30
    pop r15
    pop r12
    pop rbp
    pop rdi
    pop rbx
    ret
2:
    ud2

    .globl leonida_test_site_49
leonida_test_site_49:
    push rbx
    sub rsp, 0x20
    mov rbx, rsp
    jmp leonida_light_at_49
    .globl leonida_test_epilog_49
leonida_test_epilog_49:
    cmp rbx, rsp
    jne 2f
    add rsp, 0x20
    pop rbx
    mov eax, 0x49
    ret
2:
    ud2

    .globl leonida_test_site_vp
leonida_test_site_vp:
    push rbx
    sub rsp, 0xa0
    mov rbx, rdx
    mov [rsp + 0x98], rcx
    call leonida_light_vp
    mov rdx, [rsp + 0x98]
    mov [rbx], rdx
    add rsp, 0xa0
    pop rbx
    ret
    "
);

unsafe extern "C" {
    fn leonida_test_site_5120(a: u64, b: u64) -> u64;
    fn leonida_test_resume_5120();
    fn leonida_test_site_3f(a: u64, b: u64, fake_rbx: u64, fake_rdi: u64) -> u64;
    fn leonida_test_resume_3f();
    fn leonida_test_site_49(a: u64, b: u64) -> u64;
    fn leonida_test_epilog_49();
    fn leonida_test_site_vp(original: usize, saved: *mut usize) -> usize;
}

#[test]
fn each_piece_writes_its_own_viewport_and_the_whole_phase_the_titles() {
    extern "system" fn set(viewport: usize) -> usize {
        viewport
    }
    let _one = nothing_in_flight();
    LIGHT_SET_VP_TARGET.store(set as *const () as usize, Ordering::Release);
    let titles = [0xABu8; VIEWPORT_SIZE];
    let original = titles.as_ptr() as usize;
    let mut kept = 0;
    // SAFETY: the stub called as at its site, the viewport kept at the same
    // place of the stack; a whole viewport to copy.
    let mut site = |piece: Option<u8>| unsafe {
        if let Some(piece) = piece {
            as_piece(0, piece, 5);
        }
        let set = leonida_test_site_vp(original, &raw mut kept);
        steps::forget();
        (set, kept)
    };
    assert_eq!(site(None), (original, original));
    let copies: Vec<usize> = (0..5)
        .map(|piece| {
            let (set, kept) = site(Some(piece));
            assert_eq!(set, kept);
            // SAFETY: the piece's own copy, this test's alone meanwhile.
            let copy = unsafe { std::slice::from_raw_parts_mut(set as *mut u8, VIEWPORT_SIZE) };
            assert_eq!(copy, titles);
            copy.fill(piece);
            set
        })
        .collect();
    for (piece, &copy) in (0u8..).zip(&copies) {
        // SAFETY: as above.
        assert!(unsafe { std::slice::from_raw_parts(copy as *const u8, VIEWPORT_SIZE) }.iter().all(|&b| b == piece));
    }
    assert_eq!(titles, [0xAB; VIEWPORT_SIZE]);
    as_piece(0, 0, 1);
    // SAFETY: as above.
    assert_eq!(unsafe { leonida_test_site_vp(original, &raw mut kept) }, original, "the whole phase has the title's");
    steps::forget();
}

#[test]
fn the_scene_colours_use_is_stated_for_a_live_texture_alone() {
    extern "system" fn note(gctx: usize, write: u8, texture: usize, range: *const u8, state: u16) {
        // SAFETY: the test's context, and eight bytes of a range.
        unsafe { (gctx as *mut [usize; 4]).write([texture, write.into(), state.into(), range.cast::<usize>().read_unaligned()]) };
    }
    let mut context = vec![0usize; 0x1_2200 / 8];
    let gctx = context.as_mut_ptr() as usize;
    let texture = std::cell::UnsafeCell::new([0u16; 12]);
    let at = texture.get() as usize;
    // SAFETY: the test's own memory, as long as what is read there.
    let says = |texture: usize, id: u16| unsafe {
        let view = [0usize, texture, 0x0605_0403_0201_FFFF];
        ((at + 0x12) as *mut u16).write(id);
        (gctx as *mut [usize; 4]).write([0; 4]);
        ((gctx + 0x1_21A4) as *mut u8).write(0);
        track_scene_colour(gctx, view.as_ptr() as usize, 7, note);
        ((gctx as *const [usize; 4]).read(), ((gctx + 0x1_21A4) as *const u8).read())
    };
    for (texture, id) in [(0, 7), (at, 0), (at, 8), (at, u16::MAX)] {
        assert_eq!(says(texture, id), ([0; 4], 0), "{id}");
    }
    assert_eq!(says(at, 7), ([at, 1, 0x105, 0x0605_0403_0201], 1));
    // SAFETY: no view, nothing read.
    unsafe { track_scene_colour(gctx, 0, 7, note) };
}

extern "C" fn callee(a: u64, b: u64) -> u64 {
    a.wrapping_mul(3) ^ b
}

#[test]
fn jumped_split_stub_makes_the_original_call_and_resumes_after_the_site() {
    let _one = nothing_in_flight();
    LIGHT_5120_TARGET.store(callee as *const () as usize, Ordering::Release);
    LIGHT_5120_RESUME.store(leonida_test_resume_5120 as *const () as usize, Ordering::Release);
    for (a, b) in [(1u64, 2u64), (0xDEAD_BEEF, 0x1234_5678_9ABC), (u64::MAX, 7)] {
        // SAFETY: the stub passes through (no split tier on this thread).
        assert_eq!(unsafe { leonida_test_site_5120(a, b) }, a.wrapping_mul(3) ^ b);
    }
}

#[test]
fn light_3f_stub_passthrough_preserves_stack_and_registers() {
    let _one = nothing_in_flight();
    LIGHT_MARKER_TARGET.store(callee as *const () as usize, Ordering::Release);
    LIGHT_3F_RESUME.store(leonida_test_resume_3f as *const () as usize, Ordering::Release);
    for (a, b, rbx, rdi) in [(7u64, 11u64, 0x1000_0100, 0xCAFE_BABE_0000_0001), (0xDEAD_BEEF, 42, 0x2000_0000, 0x0)] {
        // SAFETY: no role on this thread, so the stub takes the passthrough path.
        assert_eq!(unsafe { leonida_test_site_3f(a, b, rbx, rdi) }, a.wrapping_mul(3) ^ b);
    }
}

#[test]
fn a_piece_that_ends_goes_to_the_epilogue_with_the_stack_of_the_site() {
    let _one = nothing_in_flight();
    // The epilogue where the stub looks for it.
    let base = BASE.swap((leonida_test_epilog_49 as *const () as usize).wrapping_sub(LIGHT_EPILOG), Ordering::AcqRel);
    as_piece(0, 0, 2);
    // SAFETY: the stub jumps to the test's epilogue, as the piece says.
    let left = unsafe { leonida_test_site_49(1, 2) };
    BASE.store(base, Ordering::Release);
    assert_eq!(left, 0x49);
    assert_eq!(done(0), steps::before(steps::CUT_B));
}

#[test]
fn a_step_is_said_with_the_calls_arguments_kept_and_its_function_called() {
    type Called = extern "system" fn(u64, f32, u64, f64, u64) -> u64;
    extern "system" fn target(a: u64, b: f32, c: u64, d: f64, e: u64) -> u64 {
        a ^ (u64::from(b.to_bits()) << 8) ^ c.rotate_left(3) ^ d.to_bits().rotate_left(5) ^ e.rotate_left(7)
    }
    let _one = nothing_in_flight();
    // SAFETY: the stub of that number, called as the title calls `target`.
    let stub_of = |number: usize| unsafe { std::mem::transmute::<usize, Called>(leonida_step_stubs as *const () as usize + number * 16) };
    let before = STEP_TARGETS.each_ref().map(|at| at.load(SeqCst));
    let e = u64::MAX / 3;
    for (phase, step) in [(0, 1), (0, 2), (0, 13), (1, 2), (1, 14)] {
        let number = stub(phase, step);
        STEP_TARGETS[number].store(target as *const () as usize, SeqCst);
        let f = stub_of(number);
        let here = as_piece(phase, 0, 2);
        assert_eq!(f(0x1234_5678_9ABC_DEF0, 1.5, 77, -2.25, e), target(0x1234_5678_9ABC_DEF0, 1.5, 77, -2.25, e));
        assert_eq!((done(phase), steps::here().unwrap().step), (steps::before(step), step));
        steps::left(&here);
        steps::forget();
        // Who records nothing that is looked at goes through.
        assert_eq!(f(1, 2.0, 3, 4.0, 5), target(1, 2.0, 3, 4.0, 5));
    }
    // The mirrors' pass: the third piece waits for the second there.
    STEP_TARGETS[STUB_MIRRORS].store(target as *const () as usize, SeqCst);
    let f = stub_of(STUB_MIRRORS);
    names::PHASES[0].frame_started(0, 4);
    steps::frame_started(0);
    std::thread::scope(|s| {
        let waits = s.spawn(move || {
            steps::begin(Here::of(0, 2, 4));
            let result = f(9, 8.0, 7, 6.0, 5);
            steps::forget();
            result
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!waits.is_finished());
        steps::say_done(0, steps::MIRRORS_NEED);
        assert_eq!(waits.join().unwrap(), target(9, 8.0, 7, 6.0, 5));
    });
    for (at, before) in STEP_TARGETS.iter().zip(before) {
        at.store(before, SeqCst);
    }
}
