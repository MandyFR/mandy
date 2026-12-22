use super::*;

#[test]
fn the_switch_is_off_unless_asked() {
    assert_eq!([pieces(None), pieces(Some("")), pieces(Some(" 0 ")), pieces(Some("off")), pieces(Some("lots")), pieces(Some("5"))], [0; 6]);
    assert_eq!([pieces(Some("1")), pieces(Some(" On ")), pieces(Some("2"))], [2; 3]);
    assert_eq!([pieces(Some("3")), pieces(Some("4"))], [3, 4]);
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
fn the_calls_replaced_name_the_functions_the_hooks_call() {
    let named = |s: CallSitePatch| s.target;
    for site in [SITE_LIGHT_3F, SITE_LIGHT_47, SITE_LIGHT_49, SITE_LIGHT_4E, SITE_P11_58, SITE_P11_6D] {
        assert_eq!(named(site), 0x36_9A50, "{}", site.name);
    }
    assert_eq!(named(SITE_LIGHT_VP), 0x500_3EE0);
    assert_eq!(named(SITE_LIGHT_5120), 0x50C_CB70);
    assert_eq!(named(SITE_LIGHT_5A86), 0x200_CB00);
    assert_eq!(named(SITE_LIGHT_49B), 0x329_8510);
    assert_eq!(named(SITE_LIGHT_63B4), 0x52D_22E0);
    assert_eq!(named(SITE_LIGHT_6C53), 0x512_97D0);
    // A piece is entered at or ahead of the site that ends the one before it.
    assert!(SITE_LIGHT_5120.rva == LIGHT_A2 && P11_B < SITE_P11_6D.rva);
    assert!(LIGHT_B < SITE_LIGHT_49.rva && LIGHT_C < SITE_LIGHT_63B4.rva);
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
    for check in [&CALLED_CHECKS[..], &FREE_PHASE_CHECKS, &LIGHT_2WAY_TARGET_CHECKS, &LIGHT_3WAY_TARGET_CHECKS, &LIGHT_4WAY_TARGET_CHECKS, &P11_TARGET_CHECKS]
        .concat()
    {
        is(check.name, check.rva, check.expected);
    }
    for site in [
        SITE_LIGHT_VP, SITE_LIGHT_3F, SITE_LIGHT_5120, SITE_LIGHT_47, SITE_LIGHT_5A86, SITE_LIGHT_49, SITE_LIGHT_49B, SITE_LIGHT_63B4,
        SITE_LIGHT_4E, SITE_LIGHT_6C53, SITE_P11_58, SITE_P11_6D,
    ] {
        is(site.name, site.rva, Code::of(&site.expected()));
    }
    is(LIGHT_49_TARGET_CHECK.name, LIGHT_49_TARGET_CHECK.rva, LIGHT_49_TARGET_CHECK.prefix);
    is("its load", LIGHT_49_TARGET_CHECK.rva + LIGHT_49_TARGET_CHECK.prefix.length(), Code::of(&TLS_RCX_LOAD));
    assert_eq!(looked, 50);
}

// The title's list.

#[test]
fn split_set_reuse_is_skipped_while_any_part_is_in_flight() {
    let in_flight = AtomicU32::new(0);
    assert!(claim_split_set(&in_flight, LIGHT_PART_A | LIGHT_PART_B | LIGHT_PART_C));
    assert!(!claim_split_set(&in_flight, LIGHT_PART_A | LIGHT_PART_B));
    release_split_part(&in_flight, LIGHT_PART_A);
    release_split_part(&in_flight, LIGHT_PART_A);
    release_split_part(&in_flight, LIGHT_PART_B);
    assert!(!claim_split_set(&in_flight, LIGHT_PART_A | LIGHT_PART_B), "Part C still running");
    assert_eq!(in_flight.load(Ordering::Relaxed), LIGHT_PART_C);
    release_split_part(&in_flight, LIGHT_PART_C);
    assert!(claim_split_set(&in_flight, LIGHT_PART_A | LIGHT_PART_B));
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

/// No piece in flight, whatever a test before left, until this is dropped.
fn nothing_in_flight() -> std::sync::MutexGuard<'static, ()> {
    let one = one_at_a_time();
    for word in [&LIGHT_IN_FLIGHT, &P11_IN_FLIGHT, &LIGHT_BEGUN, &P11_BEGUN] {
        word.store(0, Ordering::Release);
    }
    LIGHT_SRC_PHASE.store(0, Ordering::Release);
    P11_SRC_PHASE.store(0, Ordering::Release);
    LIGHT_SYNC.reset(Turns::ALL);
    P11_SYNC.reset(Turns::ALL);
    as_role(0, 0);
    TLS_P11_ROLE.set(0);
    TLS_REPLAYED.set(0);
    TLS_BLOCKED_US.set(0);
    one
}

/// This thread is `role` of `tier` pieces of the frame under way.
fn as_role(role: u8, tier: u8) {
    TLS_LIGHT_ROLE.set(role);
    TLS_LIGHT_TIER.set(tier);
    TLS_EPOCH.set(LIGHT_SYNC.epoch.load(Ordering::Acquire));
}

const IMAGE: usize = 0x10_0000_0000;

#[test]
fn lighting_split_tracks_exact_source_instance_and_waits_for_drain() {
    let _one = nothing_in_flight();
    let others = fake_others(IMAGE, 3);
    let first = fake_phase(0, IMAGE + LIGHT_FN, 1);
    let dup = fake_phase(0, IMAGE + LIGHT_FN, 1);
    let ring = [at(&others[0]), at(&first), at(&others[1]), at(&dup), at(&others[2])];

    let list = FakeList::new(&ring);
    assert!(inject_lighting_split(list.addr(), IMAGE, 2));
    assert_eq!(list.ring(), [ring[0], ring[1], PART_B_PHASE.addr(), ring[2], ring[3], ring[4]]);
    assert_eq!(LIGHT_SRC_PHASE.load(Ordering::Acquire), at(&first));
    assert_eq!(LIGHT_IN_FLIGHT.load(Ordering::Acquire), LIGHT_PART_A | LIGHT_PART_B);

    // The duplicate instance is not Part A: it runs unsplit.
    let kind = classify_exec_phase(at(&dup), LIGHT_FN);
    assert_eq!(kind, ExecKind { light: 4, p11: 0 });
    assert_eq!(split_part_bits(kind), (0, 0));
    // The injected instance is Part A exactly once.
    let kind = classify_exec_phase(at(&first), LIGHT_FN);
    assert_eq!(kind.light, 1);
    assert_eq!(split_part_bits(kind), (LIGHT_PART_A, 0));
    assert_eq!(classify_exec_phase(at(&first), LIGHT_FN).light, 4);
    assert_eq!(classify_exec_phase(PART_B_PHASE.addr(), 0).light, 2);

    // Part A finished, Part B still in flight: the next frame stays unsplit
    // and its ring is left alone.
    release_split_part(&LIGHT_IN_FLIGHT, LIGHT_PART_A);
    let next = FakeList::new(&ring);
    assert!(!inject_lighting_split(next.addr(), IMAGE, 2));
    assert_eq!(next.ring(), ring);
    assert_eq!(LIGHT_SRC_PHASE.load(Ordering::Acquire), 0);

    // Drained: the next frame splits again.
    release_split_part(&LIGHT_IN_FLIGHT, LIGHT_PART_B);
    assert!(inject_lighting_split(next.addr(), IMAGE, 2));
    assert_eq!(LIGHT_SRC_PHASE.load(Ordering::Acquire), at(&first));
    assert!(take_split_source(&LIGHT_SRC_PHASE, at(&first)));
}

#[test]
fn p11_split_tracks_exact_source_instance_and_waits_for_drain() {
    let _one = nothing_in_flight();
    let others = fake_others(IMAGE, 3);
    let first = fake_phase(0, IMAGE + P11_FN, 0x0B);
    let dup = fake_phase(0, IMAGE + P11_FN, 0x0B);
    let ring = [at(&others[0]), at(&first), at(&others[1]), at(&dup), at(&others[2])];

    let list = FakeList::new(&ring);
    assert!(inject_p11_split(list.addr(), IMAGE));
    assert_eq!(list.ring(), [ring[0], ring[1], P11_B_PHASE.addr(), ring[2], ring[3], ring[4]]);
    assert_eq!(P11_SRC_PHASE.load(Ordering::Acquire), at(&first));
    assert_eq!(P11_IN_FLIGHT.load(Ordering::Acquire), P11_PART_A | P11_PART_B);

    assert_eq!(classify_exec_phase(at(&dup), P11_FN).p11, 3);
    assert_eq!(classify_exec_phase(at(&first), P11_FN).p11, 1);
    assert_eq!(classify_exec_phase(at(&first), P11_FN).p11, 3);
    assert_eq!(classify_exec_phase(P11_B_PHASE.addr(), 0).p11, 2);

    // P11 Part B still in flight: no reuse of `P11_B_PHASE` this frame.
    release_split_part(&P11_IN_FLIGHT, P11_PART_A);
    let next = FakeList::new(&ring);
    assert!(!inject_p11_split(next.addr(), IMAGE));
    assert_eq!(next.ring(), ring);

    release_split_part(&P11_IN_FLIGHT, P11_PART_B);
    assert!(inject_p11_split(next.addr(), IMAGE));
    assert!(take_split_source(&P11_SRC_PHASE, at(&first)));
}

#[test]
fn p11s_second_piece_waits_for_what_the_phase_waits_for() {
    let _one = nothing_in_flight();
    let sem = AtomicI32::new(0);
    let p11 = fake_phase(sem.as_ptr() as usize, IMAGE + P11_FN, 0x0B);
    let others = fake_others(IMAGE, 4);
    let mut ring: Vec<usize> = others.iter().map(|p| at(p)).collect();
    ring.insert(1, at(&p11));
    let there = || P11_SYNC.flags.load(Ordering::Acquire) & Turns::PASSED != 0;
    for (count, ready) in [(0, false), (1, false), (-1, true)] {
        sem.store(count, Ordering::Release);
        P11_IN_FLIGHT.store(0, Ordering::Release);
        assert!(inject_p11_split(FakeList::new(&ring).addr(), IMAGE));
        assert_eq!(there(), ready, "{count}");
    }
}

/// The passes of the phase that the piece at `phase` records.
fn passes(phase: usize, light: usize, tier: u8) -> Vec<String> {
    let of = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect();
    if phase == light {
        of(if tier == 4 { &["A1"] } else { &["A1", "A2"] })
    } else if phase == PART_A2_PHASE.addr() {
        of(&["A2"])
    } else if phase == PART_B_PHASE.addr() {
        of(if tier == 2 { &["B", "C"] } else { &["B"] })
    } else if phase == PART_C_PHASE.addr() {
        of(&["C"])
    } else {
        vec![format!("{phase:#x}")]
    }
}

#[test]
fn the_passes_are_submitted_in_the_whole_phases_order_wherever_the_ring_wraps() {
    let _one = nothing_in_flight();
    let light = fake_phase(0, IMAGE + LIGHT_FN, 1);
    let others = fake_others(IMAGE, 60);
    for tier in 2..=4u8 {
        for read in [0, 60, 100, 125, 126, 127] {
            for place in [0, 1, 30, 59, 60] {
                let mut ring: Vec<usize> = others.iter().map(|p| at(p)).collect();
                ring.insert(place, at(&light));
                // The title's list ends with a null.
                ring.push(0);
                let whole: Vec<String> = ring
                    .iter()
                    .flat_map(|&p| if p == at(&light) { ["A1", "A2", "B", "C"].map(String::from).to_vec() } else { vec![format!("{p:#x}")] })
                    .collect();
                let list = FakeList::from(&ring, read);
                LIGHT_IN_FLIGHT.store(0, Ordering::Release);
                assert!(inject_lighting_split(list.addr(), IMAGE, tier));
                // The render thread makes the tasks, waits for them and submits them in this order.
                let submitted: Vec<String> = list.ring().into_iter().flat_map(|p| passes(p, at(&light), tier)).collect();
                assert_eq!(submitted, whole, "{tier} pieces, read {read}, at {place}");
            }
        }
        // Each piece is the same phase on the same object, and waits for nothing the title knows.
        // SAFETY: no thread records in a test.
        let piece = unsafe { &*PART_B_PHASE.0.get() };
        assert_eq!((piece.dep_sem, piece.this_ptr, piece.arg_u32, piece.phase_id), (0, 0x7700, 3, 1));
    }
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
        assert!(!inject_lighting_split(list.addr(), IMAGE, 3), "{why}");
        assert_eq!(list.ring(), before, "{why}");
        assert_eq!(LIGHT_IN_FLIGHT.load(Ordering::Acquire), 0, "{why}");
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
    assert!(!inject_lighting_split(other.addr(), IMAGE, 3), "places that do not add up");
    assert!(!inject_lighting_split(0, IMAGE, 3));
    // And as it is expected:
    assert!(inject_lighting_split(with(Some(&light), 8).addr(), IMAGE, 3));
}

#[test]
fn the_nested_scene_is_seen_in_the_record_the_title_looks_at() {
    // The title's two records and their index, with the image around them left out.
    const FROM: usize = 0x84D_0000;
    let mut data = vec![0u64; 0x6_0000 / 8];
    let at = data.as_mut_ptr() as usize;
    let base = at.wrapping_sub(FROM);
    let set = |index: i32, record: usize, byte: u8| {
        // SAFETY: inside `data`.
        unsafe {
            ((at + 0x852_7A90 - FROM) as *mut i32).write(index);
            ((at + 0x84D_C9C0 + 0x61B0 + record * 0x3360 - FROM) as *mut u8).write(byte);
        }
    };
    // SAFETY: as above.
    let nested = || unsafe { nested_scene(base) };
    assert!(!nested());
    // The other record than the index names, and its lowest bit.
    set(0, 1, 1);
    assert!(nested());
    set(1, 1, 1);
    assert!(!nested());
    set(0, 1, 0xFE);
    assert!(!nested());
    set(1, 0, 3);
    assert!(nested());
    // An index that is none of the two: as if it had it.
    set(7, 0, 0);
    assert!(nested());
}

#[test]
fn a_piece_is_behind_until_the_ones_it_waits_for_have_begun() {
    let _one = nothing_in_flight();
    let of = |entry: extern "system" fn(usize, u32) -> u64| entry as *const () as usize;
    let begun = |parts: u32| LIGHT_BEGUN.store(parts, Ordering::Release);
    for tier in 2..=4 {
        LIGHT_TIER.store(tier, Ordering::Relaxed);
        for later in [of(lighting_part_b_entry), of(lighting_part_c_entry)] {
            begun(0);
            assert!(behind(later));
            begun(LIGHT_PART_A);
            assert_eq!(behind(later), tier == 4, "of four they wait for A2");
            begun(LIGHT_PART_A | LIGHT_PART_A2);
            assert!(!behind(later));
        }
    }
    begun(0);
    assert!(behind(of(lighting_part_a2_entry)));
    begun(LIGHT_PART_A);
    assert!(!behind(of(lighting_part_a2_entry)));
    assert!(behind(of(p11_part_b_entry)));
    P11_BEGUN.store(P11_PART_A, Ordering::Release);
    assert!(!behind(of(p11_part_b_entry)));
    assert!(!behind(0x1234), "another phase");
}

// The waits.

thread_local! {
    /// What A had said when this thread bound the mirrors' constants.
    static MIRRORS_AT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// In place of the title's functions, which a test has not.
pub(super) fn mirrors_here() {
    MIRRORS_AT.set(LIGHT_SYNC.flags.load(Ordering::Acquire));
}

#[test]
fn part_c_begins_when_a_is_past_what_they_share_and_not_at_mark_47() {
    let _one = nothing_in_flight();
    for tier in [3, 4] {
        LIGHT_SYNC.reset(0);
        LIGHT_SYNC.signal(Turns::PASSED_46);
        std::thread::scope(|s| {
            let c = s.spawn(|| {
                as_role(3, tier);
                assert_eq!(on_light_at_63b4(), 0);
                let there = Turns::PASSED_46 | Turns::PASSED;
                assert_eq!(MIRRORS_AT.get() & there, there, "the mirrors' constants are A's when they are bound");
                TLS_BLOCKED_US.get()
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(!c.is_finished(), "past mark 46 alone is too early");
            LIGHT_SYNC.passed();
            if tier == 4 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                assert!(!c.is_finished(), "A1 has the render targets' lock");
                LIGHT_SYNC.signal(Turns::A1_DONE);
            }
            assert!(c.join().unwrap() > 10_000, "the wait is counted as none of the piece's work");
        });
        // Not waited for once it stands.
        as_role(3, tier);
        assert_eq!(on_light_at_63b4(), 0);
    }
    as_role(0, 0);
}

#[test]
fn a_waiter_of_an_older_frame_goes() {
    let _one = nothing_in_flight();
    LIGHT_SYNC.reset(0);
    let epoch = LIGHT_SYNC.epoch.load(Ordering::Acquire);
    std::thread::scope(|s| {
        let waits = s.spawn(|| LIGHT_SYNC.wait(epoch, Turns::A_DONE));
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!waits.is_finished());
        LIGHT_SYNC.reset(0);
        waits.join().unwrap();
    });
}

#[test]
fn each_piece_ends_at_its_cut_and_says_so() {
    let _one = nothing_in_flight();
    let base = BASE.swap(0x7000_0000, Ordering::AcqRel);
    let epilog = 0x7000_0000 + LIGHT_EPILOG;
    let a_done = Turns::PASSED_46 | Turns::PASSED | Turns::A_DONE;
    // (role, pieces) -> where it goes at 5120, 49 and 63B4, and what was said.
    for (role, tier, ends, said) in [
        (0, 0, [0, 0, 0], 0),
        (1, 2, [0, epilog, 0], a_done),
        (1, 3, [0, epilog, 0], a_done),
        // Of four, A1 ends at the first cut and says nothing: A2 does.
        (1, 4, [epilog, 0, 0], 0),
        (4, 4, [0, epilog, 0], a_done),
        (2, 2, [0, 0, 0], 0),
        (2, 3, [0, 0, epilog], Turns::B_DONE),
        (2, 4, [0, 0, epilog], Turns::B_DONE),
    ] {
        LIGHT_SYNC.reset(0);
        as_role(role, tier);
        assert_eq!([on_light_at_5120(), on_light_at_49(), on_light_at_63b4()], ends, "role {role} of {tier}");
        assert_eq!(LIGHT_SYNC.flags.load(Ordering::Acquire), said, "role {role} of {tier}");
    }
    TLS_P11_ROLE.set(2);
    assert_eq!(on_p11_at_6d(), 0, "phase 11's second piece goes on");
    BASE.store(base, Ordering::Release);
    TLS_P11_ROLE.set(0);
    as_role(0, 0);
}

#[test]
fn a_piece_that_ends_by_any_path_lets_the_others_go() {
    let _one = nothing_in_flight();
    SPLIT_INSTALLED.store(true, Ordering::Release);
    let light = fake_phase(0, IMAGE + LIGHT_FN, 1);
    let others = fake_others(IMAGE, 4);
    let ring: Vec<usize> = others.iter().map(|p| at(p)).chain([at(&light)]).collect();
    assert!(inject_lighting_split(FakeList::new(&ring).addr(), IMAGE, 3));
    let first = at(&light);
    let unwound = std::panic::catch_unwind(|| {
        let part = begin(first, LIGHT_FN);
        assert!(part.is_some() && TLS_LIGHT_ROLE.get() == 1);
        panic!("a piece that unwinds ahead of its cut");
    });
    assert!(unwound.is_err());
    assert_eq!(TLS_LIGHT_ROLE.get(), 0);
    assert_ne!(LIGHT_SYNC.flags.load(Ordering::Acquire) & Turns::A_DONE, 0, "who waits for it goes on");
    assert_eq!(LIGHT_IN_FLIGHT.load(Ordering::Acquire), LIGHT_PART_B | LIGHT_PART_C);
    drop(begin(PART_B_PHASE.addr(), 0));
    drop(begin(PART_C_PHASE.addr(), 0));
    assert_eq!(LIGHT_IN_FLIGHT.load(Ordering::Acquire), 0);
    // The first of four says it has left, and not that A is done.
    LIGHT_SYNC.reset(0);
    LIGHT_TIER.store(4, Ordering::Relaxed);
    LIGHT_SRC_PHASE.store(first, Ordering::Release);
    drop(begin(first, LIGHT_FN));
    assert_eq!(LIGHT_SYNC.flags.load(Ordering::Acquire), Turns::A1_DONE);
    // Another phase is none of it, and a second lighting is whole.
    assert!(begin(at(&others[0]), 0x100).is_none());
    assert!(begin(first, LIGHT_FN).is_some_and(|p| p.kind.light == 4));
    SPLIT_INSTALLED.store(false, Ordering::Release);
    assert!(begin(first, LIGHT_FN).is_none());
}

// What the pieces share, in every order their steps can come in.

/// Something a piece does to the title's own memory or to another piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Read(usize),
    Write(usize),
    Signal(u32),
    Wait(u32),
}

/// What the lighting phase does to the words its pieces share, by where in the
/// phase: the writes and reads found in the code its passes call. 0: the slots
/// `0x8769d2c`, `0x8769dc4`; 1: `0x8d422a0`, `0x8d422b0`; 2: the batch
/// renderer's, which the mirrors' pass uses too; 3: the lock on the render
/// targets.
const SHARED: [(usize, Step); 10] = [
    (0x15B_511B, Step::Write(3)),
    (0x15B_57E3, Step::Write(0)),
    (0x15B_57F2, Step::Read(1)),
    (0x15B_5A10, Step::Read(1)),
    (0x15B_621B, Step::Write(2)),
    (0x15B_63B5, Step::Read(3)),
    (0x15B_64FF, Step::Read(0)),
    (0x15B_64FF, Step::Write(1)),
    (0x15B_6C63, Step::Read(2)),
    (0x15B_6C75, Step::Write(2)),
];

type Steps = Vec<(usize, Step)>;

/// What the hooks add for `role` of `tier` pieces (the functions above;
/// `each_piece_ends_at_its_cut_and_says_so` holds those at a cut to it).
fn hooks(role: u8, tier: u8) -> Steps {
    let mut out = Vec::new();
    if role == 1 && tier == 4 {
        out.push((LIGHT_EPILOG, Step::Signal(Turns::A1_DONE)));
    }
    if role == 4 || role == 1 && tier != 4 {
        out.push((SITE_LIGHT_47.rva, Step::Signal(Turns::PASSED_46)));
        if tier >= 3 {
            out.push((SITE_LIGHT_5A86.rva, Step::Signal(Turns::PASSED_46 | Turns::PASSED)));
        }
        out.push((SITE_LIGHT_49.rva, Step::Signal(Turns::PASSED_46 | Turns::PASSED | Turns::A_DONE)));
    }
    if role == 2 {
        out.push((SITE_LIGHT_49B.rva, Step::Wait(Turns::PASSED_46)));
        out.push(match tier {
            2 => (SITE_LIGHT_4E.rva, Step::Wait(Turns::A_DONE)),
            _ => (SITE_LIGHT_63B4.rva, Step::Signal(Turns::B_DONE)),
        });
    }
    if role == 3 {
        out.push((SITE_LIGHT_63B4.rva, Step::Wait(Turns::PASSED | if tier == 4 { Turns::A1_DONE } else { 0 })));
        out.push((SITE_LIGHT_6C53.rva, Step::Wait(Turns::A_DONE | Turns::B_DONE)));
    }
    out
}

/// The pieces of `tier`: the role, and the stretch of the phase it records.
fn stretches(tier: u8) -> &'static [(u8, usize, usize)] {
    match tier {
        2 => &[(1, 0, LIGHT_B), (2, LIGHT_B, LIGHT_EPILOG)],
        3 => &[(1, 0, LIGHT_B), (2, LIGHT_B, LIGHT_C), (3, LIGHT_C, LIGHT_EPILOG)],
        _ => &[(1, 0, LIGHT_A2), (4, LIGHT_A2, LIGHT_B), (2, LIGHT_B, LIGHT_C), (3, LIGHT_C, LIGHT_EPILOG)],
    }
}

/// The steps of each piece of `tier`, in the phase's order.
fn program(tier: u8, hooks: impl Fn(u8, u8) -> Steps) -> Vec<Vec<Step>> {
    let steps = |&(role, from, to): &(u8, usize, usize)| {
        let mut steps: Steps = SHARED.into_iter().filter(|s| (from..to).contains(&s.0)).chain(hooks(role, tier)).collect();
        steps.sort_by_key(|s| s.0);
        steps.into_iter().map(|s| s.1).collect()
    };
    stretches(tier).iter().map(steps).collect()
}

/// Runs the pieces in every order their steps can come in. `Ok` if each read
/// finds the write it finds in the whole phase; what went wrong if one does
/// not, or if no piece can go on.
fn every_order(pieces: &[Vec<Step>]) -> Result<usize, String> {
    // The write each step makes or finds in the whole phase: the pieces one after the other.
    let (mut last, mut made) = ([0u32; 4], 0);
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
    let mut left = vec![(vec![0usize; pieces.len()], [0u32; 4], 0u32)];
    while let Some(state) = left.pop() {
        if !seen.insert(state.clone()) {
            continue;
        }
        let (at, words, flags) = state;
        let mut went = false;
        for (p, steps) in pieces.iter().enumerate() {
            let Some(&step) = steps.get(at[p]) else { continue };
            let (mut words, mut flags) = (words, flags);
            let write = whole[p][at[p]];
            match step {
                Step::Read(word) if words[word] != write => {
                    return Err(format!("piece {p} finds word {word} as write {} left it, not {write}", words[word]));
                }
                Step::Wait(f) if flags & f != f => continue,
                Step::Write(word) => words[word] = write,
                Step::Signal(f) => flags |= f,
                _ => {}
            }
            let mut at = at.clone();
            at[p] += 1;
            left.push((at, words, flags));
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
    for tier in 2..=4 {
        let orders = every_order(&program(tier, hooks)).unwrap_or_else(|e| panic!("{tier} pieces: {e}"));
        assert!(orders > 10, "{tier} pieces: {orders} states");
    }
}

#[test]
fn without_a_wait_or_a_signal_some_order_goes_wrong() {
    // Part C begins at mark 47 of A, as it would by what C itself reads.
    let early = |role: u8, tier: u8| {
        let mut steps = hooks(role, tier);
        for (_, step) in &mut steps {
            if let Step::Wait(flags) = step
                && *flags & Turns::PASSED != 0
            {
                *flags = *flags & !Turns::PASSED | Turns::PASSED_46;
            }
        }
        steps
    };
    for tier in [3, 4] {
        assert!(every_order(&program(tier, early)).unwrap_err().contains("word 1"), "{tier} pieces");
    }
    // One of them left out. The wait at 49B is for what is bound by name,
    // which is not in this model (of two pieces it is for the lock on the
    // render targets too); the signals ahead of the cut say early what the one
    // at the cut says again.
    let spare = |tier: u8, site: usize| {
        site == SITE_LIGHT_47.rva || site == SITE_LIGHT_5A86.rva || site == SITE_LIGHT_49B.rva && tier != 2
    };
    let mut needed = 0;
    for tier in 2..=4u8 {
        for &(role, _, _) in stretches(tier) {
            for (n, (site, step)) in hooks(role, tier).into_iter().enumerate() {
                let without = |r: u8, t: u8| {
                    let mut steps = hooks(r, t);
                    if r == role {
                        steps.remove(n);
                    }
                    steps
                };
                let ran = every_order(&program(tier, without));
                assert_eq!(ran.is_ok(), spare(tier, site), "{step:?} of role {role} of {tier} at {site:#x}: {ran:?}");
                needed += usize::from(ran.is_err());
            }
        }
    }
    // Two: A's end, B's two waits. Three: A's end, B's end, C's two waits.
    // Four: A1's end too.
    assert_eq!(needed, 3 + 4 + 5);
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
fn one_missing_barrier_is_visible_even_when_the_average_rounds_to_zero() {
    let _one = nothing_in_flight();
    ENDS[1].store(900, Ordering::Relaxed);
    NO_LIST.store(1, Ordering::Relaxed);
    let line = report_line();
    assert!(
        line.contains("0.00 pieces begun without their barrier"),
        "{line}"
    );
    assert!(
        line.contains("missing barriers: total=1 (lighting: no_context=0 list_failures=1;"),
        "{line}"
    );
    let next = report_line();
    assert!(next.contains("missing barriers: total=0 ("), "{next}");
}

#[test]
fn a_missing_context_counts_as_a_missing_barrier() {
    let _one = nothing_in_flight();
    ENDS[1].store(1, Ordering::Relaxed);
    as_role(4, 4);
    // SAFETY: with no context and an early cut, no title address is used.
    unsafe { bind_common(0, 0, true) };
    as_role(0, 0);
    let line = report_line();
    assert!(
        line.contains("1.00 pieces begun without their barrier"),
        "{line}"
    );
    assert!(
        line.contains("missing barriers: total=1 (lighting: no_context=1 list_failures=0;"),
        "{line}"
    );
}

#[test]
fn phase_11_missing_barriers_are_counted_without_lighting_frames() {
    let _one = nothing_in_flight();
    SPLIT_11.store(3, Ordering::Relaxed);
    TLS_P11_ROLE.set(2);
    note_missing_barrier(&NO_CONTEXT, &P11_NO_CONTEXT);
    note_missing_barrier(&NO_LIST, &P11_NO_LIST);
    note_missing_barrier(&NO_LIST, &P11_NO_LIST);
    TLS_P11_ROLE.set(0);
    let line = report_line();
    assert!(
        line.contains("1.00 pieces begun without their barrier"),
        "{line}"
    );
    assert!(
        line.contains("missing barriers: total=3 (lighting: no_context=0 list_failures=0;"),
        "{line}"
    );
    assert!(
        line.contains("phase 11: no_context=1 list_failures=2)"),
        "{line}"
    );
    let next = report_line();
    assert!(next.contains("missing barriers: total=0 ("), "{next}");
}

#[test]
fn missing_barrier_rate_counts_both_split_phases() {
    let _one = nothing_in_flight();
    ENDS[1].store(2, Ordering::Relaxed);
    SPLIT_11.store(3, Ordering::Relaxed);
    NO_LIST.store(1, Ordering::Relaxed);
    P11_NO_CONTEXT.store(1, Ordering::Relaxed);
    REPLAYED.store(5, Ordering::Relaxed);
    let line = report_line();
    assert!(
        line.contains("per split phase 1.00 shared tables"),
        "{line}"
    );
    assert!(
        line.contains("0.40 pieces begun without their barrier"),
        "{line}"
    );
    assert!(line.contains("missing barriers: total=2 ("), "{line}");
}

#[test]
fn the_mirrors_constants_lie_as_the_title_lays_them() {
    let flags = mirror_flags(0x1234_5678);
    assert_eq!((flags.0, size_of_val(&flags), align_of_val(&flags)), ([0x1234_5678, 0, 0, 0], 16, 16));
    let mut taus = [2.0f32, 4.0].into_iter();
    let blend = mirror_blend([1.0, 2.0, 3.0, 4.0, 5.0], 1.0, || taus.next().unwrap(), f32::exp);
    assert_eq!((size_of_val(&blend), align_of_val(&blend)), (48, 16));
    assert_eq!(blend.0, [1.0, 2.0, 3.0, 4.0, 5.0, 0.0, 0.0, 0.0, (-0.5f32).exp(), (-0.5f32).exp(), 0.0, 0.0]);
}

#[test]
fn a_changed_draw_state_is_seen_by_its_field() {
    let mut gctx = vec![0u8; 0x1_2400];
    let mut tls = vec![0u8; 0x12C0];
    let of = |gctx: &mut Vec<u8>, tls: &mut Vec<u8>| {
        // SAFETY: the test's own memory, past every field.
        unsafe { state_of(gctx.as_mut_ptr() as usize, tls.as_mut_ptr() as usize) }
    };
    let start = of(&mut gctx, &mut tls);
    for (i, (at, size)) in STATE.into_iter().enumerate() {
        // Its last byte is in it, the one behind is not.
        gctx[at + size - 1] = 1;
        assert_eq!(differ(start, of(&mut gctx, &mut tls)), 1 << i, "+{at:#x}");
        gctx[at + size - 1] = 0;
    }
    gctx[0x1_237A] = 1;
    assert_eq!(differ(start, of(&mut gctx, &mut tls)), 0);
    tls[VIEWPORT_AT] = 1;
    assert_eq!(differ(start, of(&mut gctx, &mut tls)), 1 << STATE.len());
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
    // Block 5: first bound by B, then by A, which has lost its turn.
    as_role(2, 2);
    let base = BASE.swap(1, Ordering::AcqRel);
    assert_eq!(block_bound(0, 5, false, || 7), 7);
    BASE.store(base, Ordering::Release);
    assert_eq!(BLOCK_BY[5].load(Ordering::Relaxed), 0x13);
    assert!(!lost_block(5), "its own");
    as_role(1, 2);
    assert!(lost_block(5) && !lost_block(6) && !lost_block(BLOCKS));
    TLS_REPLAYED.set(1 << 5);
    assert!(!lost_block(5), "once for a piece");
    BLOCK_BY[5].store(0, Ordering::Relaxed);
    TLS_REPLAYED.set(0);
    as_role(0, 0);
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
    sub rsp, 0x28
    mov rbp, rsp
    mov rbx, r8
    mov rdi, r9
    mov r12, r9
    jmp leonida_light_at_3f
    .globl leonida_test_resume_3f
leonida_test_resume_3f:
    cmp rbp, rsp
    jne 2f
    cmp rdi, r12
    jne 2f
    add rsp, 0x28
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
    let mut site = |role| unsafe {
        as_role(role, 4);
        let set = leonida_test_site_vp(original, &raw mut kept);
        as_role(0, 0);
        (set, kept)
    };
    assert_eq!(site(0), (original, original));
    let copies: Vec<usize> = (1..=4)
        .map(|role| {
            let (set, kept) = site(role);
            assert_eq!(set, kept);
            // SAFETY: the piece's own copy, this test's alone meanwhile.
            let copy = unsafe { std::slice::from_raw_parts_mut(set as *mut u8, VIEWPORT_SIZE) };
            assert_eq!(copy, titles);
            copy.fill(role);
            set
        })
        .collect();
    for (role, &copy) in (1u8..).zip(&copies) {
        // SAFETY: as above.
        assert!(unsafe { std::slice::from_raw_parts(copy as *const u8, VIEWPORT_SIZE) }.iter().all(|&b| b == role));
    }
    assert_eq!(titles, [0xAB; VIEWPORT_SIZE]);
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
    let mut says = |texture: usize, id: u16| unsafe {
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
fn light_3f_stub_passthrough_preserves_stack_and_rdi() {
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
    LIGHT_SYNC.reset(0);
    as_role(1, 2);
    // SAFETY: the stub jumps to the test's epilogue, as the role says.
    let left = unsafe { leonida_test_site_49(1, 2) };
    BASE.store(base, Ordering::Release);
    as_role(0, 0);
    assert_eq!(left, 0x49);
    assert_ne!(LIGHT_SYNC.flags.load(Ordering::Acquire) & Turns::A_DONE, 0);
}
