use super::super::mapped;
use super::*;

const MIB: i64 = 1 << 20;

#[test]
fn levels_stay_only_while_they_fit_and_little_is_left() {
    for (ended, room, since, stay) in [
        (1, 0, 0, true),
        (3, SPARE - 1, AGAIN - 1, true),
        // Too much, or much to give, or a second later, or nothing was short.
        (1, -1, 0, false),
        (1, SPARE, 0, false),
        (1, 0, AGAIN, false),
        (PLENTY, 0, 0, false),
    ] {
        assert_eq!(stays(ended, since, || room), stay, "{ended}, {room}, {since}");
    }
}

/// The engine is pressed until it is 64 MiB under its room, and then it is left alone for a minute. It stays 32 under, and that must not end it here.
#[test]
fn what_stays_does_not_end_the_press() {
    assert!(SPARE <= (64 - 32 - 8) * MIB);
}

fn shared() -> Shared {
    Shared { began: Instant::now(), last: 0.into(), all: 0.into(), stayed: 0.into(), said: 0.into() }
}

#[test]
fn what_stays_does_not_put_off_the_next_time() {
    let shared = shared();
    let at = |now: u64, room: i64| shared.stay(2, || room, now);
    assert!(!at(5_000, 0), "nothing was shared out yet");
    for now in (5_016..6_000).step_by(16) {
        assert!(at(now, 10 * MIB), "{now}");
    }
    assert!(!at(6_000, 10 * MIB), "a second after the last time, however often the levels stayed since");
    assert!(at(6_016, 10 * MIB));
    assert!(!at(6_032, -MIB));
    assert!(at(7_031, 0), "from the last time that was shared out");
    assert!(!at(7_032, 0));
}

#[test]
fn nothing_is_reckoned_where_all_textures_fit() {
    let shared = shared();
    assert!(!shared.stay(PLENTY, || panic!("asked for the room"), 10));
    assert!(!shared.stay(0, || panic!("asked for the room"), AGAIN + 10));
}

#[test]
fn what_is_on_its_way_is_all_of_the_lists() {
    // Seven textures: 2 and 5 wait for more, 3, 7 and 1 for less, 4 in the last list; 6 is in none. 5 and 7 are of other kinds.
    let texture = |next: u16, to: u32, has: u32, kind: u32| {
        [0xBEEF | u32::from(next) << 16, 0x12_3456 | to << 23 | has << 26 | 1 << 29, 9, !(15 << 19) | kind << 19]
    };
    let textures = [
        texture(0, 1, 2, 0),
        texture(5, 3, 1, 0),
        texture(7, 0, 3, 0),
        texture(0, 2, 4, 0),
        texture(0, 2, 0, 8),
        texture(0, 3, 0, 0),
        texture(1, 1, 3, 1),
    ];
    let lists: [u16; 10] = [0, 99, 2, 99, 3, 99, 0, 99, 4, 99];
    // With level 4 a texture has nothing; else each level is another power of ten.
    let large = |word: u32, level: u8| {
        assert_eq!(word & 0x7F_FFFF, 0x12_3456);
        if level == 4 { 0 } else { 10i64.pow(level.into()) }
    };
    // SAFETY: lists of the test's own, made as the engine's are.
    let more = unsafe { on_their_way(lists.as_ptr(), textures.as_ptr(), large) };
    let of_kind_0 = (1000 - 10) + (1 - 1000) + (10 - 100) + 100;
    assert_eq!(more, [of_kind_0 + (100 - 1) + (10 - 1000), of_kind_0]);
    // SAFETY: as above; no textures yet.
    assert_eq!(unsafe { on_their_way(lists.as_ptr(), std::ptr::null(), large) }, [0, 0]);
}

#[test]
fn a_chain_without_an_end_is_left() {
    let textures = [[1 << 16, 1 << 23, 0, 0]];
    // SAFETY: as above.
    let more = unsafe { on_their_way([1u16, 0, 0, 0, 0, 0, 0, 0, 0, 0].as_ptr(), textures.as_ptr(), |_, level| level.into()) };
    assert_eq!(more, [u16::MAX.into(); 2]);
}

/// Each place is where the engine's own code has it.
#[test]
fn these_are_the_words_the_engine_goes_by() {
    let Some(file) = mapped::program() else { return };
    let is = |rva: usize, len: usize| mapped::code(&file, rva, len).expect("in the file").to_vec();
    // (The instruction's first bytes, and what the four behind them are added to: the next instruction.)
    for (at, code, place) in [
        (0x3E4_48AD, &[0x48, 0x03, 0x05][..], MARGIN), // add rax, [..]: behind the call below, in what shares out
        (0x67_E520, &[0x48, 0x8B, 0x05], USED),
        (0x3E4_49DE, &[0x8A, 0x0D], ENDED),
        (0x4F9_A3EF, &[0x4C, 0x8D, 0x05], LISTS), // what serves a list: lea r8, [..]; movzx r13d, word ptr [r8 + 4 * list]
        (0x4F9_A410, &[0x48, 0x8B, 0x15], TEXTURES),
    ] {
        let found = is(at, code.len() + 4);
        assert_eq!(&found[..code.len()], code, "+{at:#x}");
        let by = i32::from_le_bytes(found[code.len()..].try_into().unwrap());
        assert_eq!((at + found.len()).wrapping_add_signed(by as isize), place, "+{at:#x}");
    }
    // What shares out asks for its room, and then for what is in use.
    for (at, what) in [(ASKS, 0x67_E510), (0x3E4_48A8, 0x67_E520)] {
        let call = is(at, 5);
        // SAFETY: five bytes of the test's own.
        let goes = unsafe { goes_to(call.as_ptr() as usize) };
        assert_eq!((call[0], goes.wrapping_sub(call.as_ptr() as usize).wrapping_add(at)), (0xE8, what));
    }
    // The pass calls what shares out, and the function for a texture's size begins with the level that has nothing.
    assert_eq!(is(SHARES.rva, SHARES.entry.len()), SHARES.entry);
    assert_eq!(is(LARGE, 8), [0x80, 0xFA, 0x04, 0x75, 0x03, 0x31, 0xC0, 0xC3]);
    // What adds up what is on its way for each kind has the kind in bits 51 to 54 of a texture's second half: shr rax, 51.
    assert_eq!(is(0x3E4_3AA9, 4), [0x48, 0xC1, 0xE8, 0x33]);
}

/// The engine's own code, with no group of anything to share out: then it says that it ended at level 0. Where ours keeps it from that, what it said stays.
#[test]
fn the_engine_shares_out_only_what_does_not_fit_or_is_much() {
    if !mapped::alone() {
        return;
    }
    let Some(file) = mapped::program() else { return };
    let base = mapped::laid_out(&file);
    // SAFETY (all): a program laid out for the test, of which nothing else runs, and words of it that the code run here reads.
    unsafe { install(base) };
    let word = |at: usize, bytes: i64| unsafe { ((base + at) as *mut i64).write_volatile(bytes) };
    // What an instruction reads whose last four bytes say how far it is from the next one.
    let beside = |next: usize| next.wrapping_add_signed(unsafe { ((base + next - 4) as *const i32).read_unaligned() } as isize);
    let (pool, groups) = (beside(0x67_E517), [4u32, 0, 0, 0, 0, 0]);
    let ends_at = |used: i64, margin: i64, ended: u8| unsafe {
        word(USED, used);
        word(MARGIN, margin);
        ((base + ENDED) as *mut u8).write_volatile(ended);
        let shares: unsafe extern "system" fn(*const u32) = std::mem::transmute(base + SHARES.rva);
        shares(groups.as_ptr());
        ((base + ENDED) as *const u8).read_volatile()
    };
    word(pool, 1000 * MIB);
    SHARED.last.store(u64::MAX, Relaxed); // (no time has gone by since)
    assert_eq!(ends_at(990 * MIB, 0, 1), 1, "10 MiB are left");
    assert_eq!(ends_at(960 * MIB, 32 * MIB, 2), 2, "8 more than it stays under");
    assert_eq!(ends_at(1001 * MIB, 0, 1), 0, "one too much");
    SHARED.last.store(u64::MAX, Relaxed);
    assert_eq!(ends_at(900 * MIB, 0, 1), 0, "100 are left");
    SHARED.last.store(u64::MAX, Relaxed);
    assert_eq!(ends_at(990 * MIB, 32 * MIB, 1), 0, "22 too much with what it stays under");

    // One texture waits for more: of a kind with three levels, of 336, 1344 and 5376 pages of 4 KiB, it has the second and is to have the third.
    let (kinds, mut textures) = ([0u64], [[0u32, 2 << 23 | 1 << 26 | 1 << 29, 0, 0]]);
    word(beside(0x3E4_2FD4), kinds.as_ptr() as i64);
    let kind = beside(0x54F_0DED);
    word(kind, (3 | 7 << 24) << 32);
    word(kind + 0x20, 5376 | 1344 << 16 | 336 << 32);
    word(TEXTURES, textures.as_mut_ptr() as i64);
    SHARED.last.store(u64::MAX, Relaxed);
    assert_eq!(ends_at(980 * MIB, 0, 1), 1, "20 are left, and nothing is on its way");
    unsafe { ((base + LISTS + 4) as *mut u16).write_volatile(1) }; // (the second list)
    assert_eq!(ends_at(984 * MIB, 0, 1), 1, "16 are left, and 15.75 on their way");
    assert_eq!(ends_at(985 * MIB, 0, 1), 0, "15 are left, and 15.75 on their way");
    // One of another kind takes room as it comes, and makes none as it goes: that is not the room of plain textures.
    let mut other = |to: u32, has: u32| unsafe { textures.as_mut_ptr().write_volatile([0, to << 23 | has << 26 | 1 << 29, 0, 3 << 19]) };
    SHARED.last.store(u64::MAX, Relaxed);
    other(2, 1);
    assert_eq!(ends_at(984 * MIB, 0, 1), 1, "16 are left, and 15.75 of another kind come");
    assert_eq!(ends_at(990 * MIB, 0, 1), 0, "10 are left, and 15.75 of another kind come");
    SHARED.last.store(u64::MAX, Relaxed);
    other(1, 2);
    assert_eq!(ends_at(990 * MIB, 0, 1), 1, "10 are left, and 15.75 of another kind go");
    assert_eq!(ends_at(1001 * MIB, 0, 1), 0, "one too much, and 15.75 of another kind go");
}
