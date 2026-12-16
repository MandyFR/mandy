//! `leonida_gpu::titlebar` against the real process: the free-stretch walk,
//! the holds, and steering a plain reservation. No device, no game.
//!
//! Its own test runner (`harness = false`): every step runs in order on the
//! main thread, and no other thread of the runner exists. The steps read
//! and reserve the process's address space and check what the system says
//! of it afterwards, so any other thread that allocates beside them can make
//! them fail; while tight holds stand, an allocation of the steered size by
//! another thread fails outright. The standard runner keeps a thread of its
//! own beside each test's, and runs tests side by side: a lock between tests
//! does not stop it.
//!
//! Arguments as the standard runner's, for what `cargo test` passes: names
//! to filter by (`--exact`, `--skip NAME`), `--list`, `--ignored` (there are
//! none: nothing runs) and `--include-ignored`; the others are accepted and
//! have no effect.

use std::io::Write;
use std::time::Instant;

use leonida_gpu::titlebar::{
    GRAIN, Held, Landing, Mode, NoWalk, PLUG_MOST, Plug, Stretch, WALK_CROSS_MOST, Walk, Want, crossing,
    free_stretches, landing, live_holds, plan, plug_plan, search_start, user_top, walk_down, walk_plan,
};
use windows_sys::Win32::System::Memory::{
    MEM_FREE, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_NOACCESS, VirtualAlloc, VirtualFree,
    VirtualQuery,
};

const MIB: usize = 1 << 20;
const GIB: usize = 1 << 30;
const TOP: usize = 1 << 40;

const STEPS: &[(&str, fn())] = &[
    ("user_top_is_the_end_of_user_addresses", user_top_is_the_end_of_user_addresses),
    ("free_stretches_are_free_sorted_and_on_64k_lines", free_stretches_are_free_sorted_and_on_64k_lines),
    ("held_reserves_then_releases", held_reserves_then_releases),
    ("a_hold_that_cannot_be_taken_releases_what_it_took", a_hold_that_cannot_be_taken_releases_what_it_took),
    ("a_hold_over_a_taken_spot_is_taken_in_few_pieces", a_hold_over_a_taken_spot_is_taken_in_few_pieces),
    ("a_plug_counts_what_it_reserved", a_plug_counts_what_it_reserved),
    ("the_stretch_above_the_window_can_be_held_and_released", the_stretch_above_the_window_can_be_held_and_released),
    ("a_plain_reservation_without_holds_is_recorded", a_plain_reservation_without_holds_is_recorded),
    ("walking_the_start_down_is_quick", walking_the_start_down_is_quick),
    ("loose_steering_brings_a_plain_reservation_into_the_window", loose_steering_brings_a_plain_reservation_into_the_window),
    ("tight_steering_lands_a_plain_reservation_usable", tight_steering_lands_a_plain_reservation_usable),
    ("the_plug_keeps_later_reservations_out_of_the_window", the_plug_keeps_later_reservations_out_of_the_window),
];

/// The standard runner's options that take a value.
const WITH_VALUE: &[&str] = &["--test-threads", "--skip", "--format", "--color", "--logfile", "-Z", "--shuffle-seed"];

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut filters, mut skips) = (Vec::new(), Vec::new());
    let (mut list, mut exact, mut ignored_only) = (false, false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list" => list = true,
            "--exact" => exact = true,
            "--ignored" => ignored_only = true,
            "--skip" => skips.extend(args.next()),
            a if a.starts_with("--skip=") => skips.push(a["--skip=".len()..].to_owned()),
            a if WITH_VALUE.contains(&a) => {
                args.next();
            }
            a if a.starts_with('-') => {}
            _ => filters.push(arg),
        }
    }
    let chosen: Vec<&(&str, fn())> = STEPS
        .iter()
        .filter(|(name, _)| {
            let wanted = |f: &String| if exact { name == f } else { name.contains(f.as_str()) };
            (filters.is_empty() || filters.iter().any(wanted)) && !skips.iter().any(|s| name.contains(s.as_str()))
        })
        .filter(|_| !ignored_only)
        .collect();
    if list {
        for (name, _) in &chosen {
            println!("{name}: test");
        }
        return;
    }
    println!("\nrunning {} tests, one at a time on one thread", chosen.len());
    let mut failed = Vec::new();
    for (name, step) in chosen.iter().copied() {
        print!("test {name} ... ");
        let _ = std::io::stdout().flush();
        let started = Instant::now();
        // A failed step unwinds through its holds, which release on drop.
        match std::panic::catch_unwind(step) {
            Ok(()) => println!("ok ({:.1?})", started.elapsed()),
            Err(_) => {
                println!("FAILED");
                failed.push(*name);
            }
        }
        assert_eq!(live_holds(), 0, "{name} left holds standing");
    }
    println!(
        "\ntest result: {}. {} passed; {} failed",
        if failed.is_empty() { "ok" } else { "FAILED" },
        chosen.len() - failed.len(),
        failed.len()
    );
    if !failed.is_empty() {
        println!("failures: {failed:?}");
        std::process::exit(101);
    }
}

fn want() -> Want {
    Want { size: 64 * MIB, align: 2 * MIB, lowest: 4 * GIB, end: TOP, most: 64 * MIB, slack: 64 * MIB, hold_low: true, down_most: usize::MAX }
}

fn query(at: usize) -> MEMORY_BASIC_INFORMATION {
    // SAFETY: a plain query that fills our structure.
    unsafe {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        assert_ne!(VirtualQuery(at as *const _, &mut info, size_of_val(&info)), 0, "VirtualQuery({at:#x})");
        info
    }
}

fn user_top_is_the_end_of_user_addresses() {
    let top = user_top();
    assert!(top > TOP && top <= 1 << 47 && top.is_multiple_of(GRAIN), "{top:#x}");
}

fn free_stretches_are_free_sorted_and_on_64k_lines() {
    let free = free_stretches(user_top());
    assert!(free.len() > 1, "{} stretches", free.len());
    for pair in free.windows(2) {
        assert!(pair[0].end() <= pair[1].base, "{pair:x?}");
    }
    for f in &free {
        assert!(f.len > 0 && f.base.is_multiple_of(GRAIN) && f.len.is_multiple_of(GRAIN), "{f:x?}");
        let info = query(f.base);
        assert_eq!(info.State, MEM_FREE, "{f:x?}");
        assert!(info.BaseAddress as usize + info.RegionSize >= f.end(), "{f:x?}");
    }
    assert!(free.iter().any(|f| f.base >= TOP && f.len >= 1 << 44), "the stretch above the window");
}

fn held_reserves_then_releases() {
    let free = free_stretches(user_top());
    let target = free.iter().find(|f| f.len >= 64 * MIB && f.base >= 4 * GIB).expect("a free stretch");
    let hold = Stretch { base: target.base, len: 64 * MIB };
    let held = Held::take(&[hold]).expect("the hold");
    assert_eq!(held.pieces(), 1);
    assert_eq!(live_holds(), 1);
    let info = query(hold.base);
    assert_eq!((info.State, info.RegionSize), (MEM_RESERVE, hold.len));
    drop(held);
    assert_eq!(live_holds(), 0);
    assert_eq!(query(hold.base).State, MEM_FREE);
}

fn a_hold_that_cannot_be_taken_releases_what_it_took() {
    let free = free_stretches(user_top());
    let target = free.iter().find(|f| f.len >= 64 * MIB && f.base >= 4 * GIB).expect("a free stretch");
    // The second hold is off the 64 KiB lines: it cannot be reserved as asked.
    let good = Stretch { base: target.base, len: 16 * MIB };
    let bad = Stretch { base: target.base + 32 * MIB + 4096, len: GRAIN };
    assert!(Held::take(&[good, bad]).is_none());
    assert_eq!(live_holds(), 0);
    assert_eq!(query(good.base).State, MEM_FREE);
}

/// A free stretch of 40 MiB with one grain taken a grain above its base
/// (released when the guard is dropped).
fn spotted() -> (Stretch, Spot) {
    let free = free_stretches(user_top());
    let target = free.iter().find(|f| f.len >= 64 * MIB && f.base >= 4 * GIB).expect("a free stretch");
    // SAFETY: reserves one grain at a free address.
    let spot = unsafe { VirtualAlloc((target.base + GRAIN) as *const _, GRAIN, MEM_RESERVE, PAGE_NOACCESS) } as usize;
    assert_eq!(spot, target.base + GRAIN);
    (Stretch { base: target.base, len: 40 * MIB }, Spot(spot))
}

struct Spot(usize);

impl Drop for Spot {
    fn drop(&mut self) {
        // SAFETY: releases the reservation `spotted` made.
        unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
    }
}

/// A hold that meets a short free region goes on in pieces as long as what
/// is left, not in pieces that short: 40 MiB in grains would be 640 pieces,
/// more than a hold tries.
fn a_hold_over_a_taken_spot_is_taken_in_few_pieces() {
    let (hold, _spot) = spotted();
    let held = Held::take(&[hold]).expect("the hold");
    assert_eq!(held.pieces(), 2, "the grain under the spot, and all that is over it");
    assert_eq!(query(hold.end() - GRAIN).State, MEM_RESERVE);
    drop(held);
    assert_eq!(live_holds(), 0);
}

/// A plug's bytes are what it reserved: a part another owner holds is not
/// counted.
fn a_plug_counts_what_it_reserved() {
    let (part, _spot) = spotted();
    let plug = Plug::take(&[part]).expect("the plug");
    assert_eq!(plug.bytes(), part.len - GRAIN);
    assert_eq!(live_holds(), 0);
}

/// The whole stretch above the window (some 127 TiB) can be held: in one
/// reservation, or in pieces when one is refused.
fn the_stretch_above_the_window_can_be_held_and_released() {
    let free = free_stretches(user_top());
    let above: Vec<Stretch> = free.iter().copied().filter(|f| f.base >= TOP && f.len >= 64 * MIB).collect();
    let largest = *above.iter().max_by_key(|f| f.len).expect("a stretch above the window");
    assert!(largest.len >= 1 << 44, "{largest:x?}");
    let started = Instant::now();
    let held = Held::take(&above).expect("the holds above the window");
    let taken = started.elapsed();
    let pieces = held.pieces();
    for at in [largest.base, largest.base + largest.len / 2, largest.end() - GRAIN] {
        assert_eq!(query(at).State, MEM_RESERVE, "{at:#x}");
    }
    let started = Instant::now();
    drop(held);
    let released = started.elapsed();
    assert_eq!(live_holds(), 0);
    for at in [largest.base, largest.base + largest.len / 2, largest.end() - GRAIN] {
        assert_eq!(query(at).State, MEM_FREE, "{at:#x}");
    }
    print!(
        "[held {} stretches above 2^40 ({} GiB in the largest) in {pieces} reservations, taken in {taken:.3?}, \
         released in {released:.3?}] ",
        above.len(),
        largest.len >> 30
    );
}

/// The most a steering step lets the system's search cross downward: past
/// it (a start far above the window, on some machine) the step is passed
/// over, said so, as the search would stand for minutes (several seconds a
/// TiB on the PC it was measured on).
const DOWN_MOST: usize = 4 << 40;

/// Whether a steering step may run with this plan: no, and said so, when
/// the search would cross more than [`DOWN_MOST`] downward.
fn affordable(steer: &leonida_gpu::titlebar::Steer) -> bool {
    let start = search_start();
    let down = crossing(start, steer, &want());
    let ok = down <= DOWN_MOST;
    if !ok {
        print!("[passed over: searches start at {start:#x}, {} GiB above the landing] ", down >> 30);
    }
    ok
}

fn reserve_under(steer: &leonida_gpu::titlebar::Steer) -> usize {
    let started = Instant::now();
    let held = Held::take(&steer.holds).expect("the holds");
    let taken = started.elapsed();
    // SAFETY: reserves addresses only; the base is the system's choice.
    let at = unsafe { VirtualAlloc(std::ptr::null(), want().size, MEM_RESERVE, PAGE_NOACCESS) } as usize;
    let searched = started.elapsed() - taken;
    let pieces = held.pieces();
    drop(held);
    let stood = started.elapsed();
    // How long the system's own search for a free stretch takes under the
    // holds is the time the holds must stand: recorded, not judged.
    print!(
        "[{pieces} reservations taken in {taken:.3?}; the system's search under them took {searched:.3?}; \
         released in {:.3?}; stood {stood:.3?} in all] ",
        stood - searched - taken
    );
    assert_eq!(live_holds(), 0);
    if at != 0 {
        // SAFETY: releases the reservation made above.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
    at
}

/// The same reservation with nothing held: where the system puts it by
/// itself, and how long its search takes. Recorded for comparison.
fn a_plain_reservation_without_holds_is_recorded() {
    let w = want();
    let started = Instant::now();
    // SAFETY: reserves addresses only; the base is the system's choice.
    let at = unsafe { VirtualAlloc(std::ptr::null(), w.size, MEM_RESERVE, PAGE_NOACCESS) } as usize;
    let searched = started.elapsed();
    assert_ne!(at, 0);
    // SAFETY: releases the reservation made above.
    unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    print!("[not steered: landed {at:#x}: {:x?}; the system's search took {searched:.3?}] ", landing(at, w.size, &w));
}

/// Whether every address of `range` is free.
fn all_free(range: Stretch) -> bool {
    let mut at = range.base;
    while at < range.end() {
        let info = query(at);
        if info.State != MEM_FREE {
            return false;
        }
        at = info.BaseAddress as usize + info.RegionSize;
    }
    true
}

/// The walk: each step's reservation has its stretch as the only fit, and
/// the start is judged by where the next search starts. Where the system
/// places the reservation without moving its start the walk gives up, and
/// the steering after it searches slowly: which of the two happens is
/// recorded, not judged (on the PC this was written on it is always the
/// second). Judged either way: nothing the walk reserved is left, a walk
/// that was planned is tried, and one that says it moved the start did.
fn walking_the_start_down_is_quick() {
    let before = search_start();
    // The plan the walk makes of the same address space, for the record.
    let free = free_stretches(user_top());
    let planned = walk_plan(&free, before, TOP, WALK_CROSS_MOST);
    let walked = walk_down(TOP, user_top(), WALK_CROSS_MOST);
    let after = search_start();
    print!("[searches started at {before:#x}, {walked:x?}, start at {after:#x} now] ");
    if let Some((targets, holds)) = &planned {
        print!("[planned {} steps under {} holds: {targets:x?}] ", targets.len(), holds.len());
        for t in targets {
            assert!(all_free(*t), "the walk left a reservation in {t:x?}");
        }
    }
    assert_eq!(live_holds(), 0);
    match walked {
        Walk::NotNeeded(_) => assert!(before <= TOP, "{before:#x}"),
        Walk::Moved { from, to, ms, .. } => {
            assert_eq!(from, before);
            assert!(to < from && after <= to, "the start did not move down to the last step: {after:#x}");
            assert!(ms < 1000.0, "the walk took {ms} ms");
        }
        Walk::Not { from, why } => {
            assert_eq!(from, before);
            print!("[passed over: {why:x?}] ");
            if before > TOP {
                assert_eq!(planned.is_none(), why == NoWalk::NoPlan, "the walk and its plan disagree");
            }
            match why {
                NoWalk::Elsewhere(at) => {
                    // The free stretch the reservation was put in, and that it is free again.
                    let holder = free.iter().find(|f| f.base <= at && at < f.end());
                    print!("[it landed in the free stretch {holder:x?}] ");
                    assert_eq!(query(at).State, MEM_FREE, "the walk left its reservation at {at:#x}");
                    assert_eq!(after, before, "a step that landed elsewhere moved the start");
                }
                NoWalk::Stayed(now) => {
                    assert_eq!(now, before, "the walk says the start stayed, at another address");
                    assert_eq!(after, before);
                }
                _ => {}
            }
        }
    }
}

/// Loose: only what lies outside the window is held, and the system's own
/// search then lands inside it. (The 2 MiB line is not forced.)
///
/// This and the next step prove the mechanism against the kernel's search
/// for `VirtualAlloc` only. A driver's mapping may be placed by another
/// path: they do not stand in for the device probe.
fn loose_steering_brings_a_plain_reservation_into_the_window() {
    let w = want();
    let free = free_stretches(user_top());
    let steer = plan(&free, w, Mode::Loose).expect("a loose plan");
    if !affordable(&steer) {
        return;
    }
    let at = reserve_under(&steer);
    let verdict = landing(at, w.size, &w);
    print!("[loose: {} holds, landed {at:#x}: {verdict:x?}] ", steer.holds.len());
    assert!(matches!(verdict, Landing::Usable(_) | Landing::Misaligned(_)), "{verdict:x?}");
}

/// Tight: the one free stretch left that can take the size starts on a
/// 2 MiB line in the window, with slack after it. With no other thread,
/// the first try lands there.
fn tight_steering_lands_a_plain_reservation_usable() {
    let w = want();
    let free = free_stretches(user_top());
    let steer = plan(&free, w, Mode::Tight).expect("a tight plan");
    if !affordable(&steer) {
        return;
    }
    let at = reserve_under(&steer);
    let verdict = landing(at, w.size, &w);
    print!("[tight: {} holds, wanted {:#x}, landed {at:#x}: {verdict:x?}] ", steer.holds.len(), steer.at);
    let open = steer.open[0];
    assert!(matches!(verdict, Landing::Usable(a) if a >= open.base && a + w.size <= open.end()), "{verdict:x?}");
}

/// A steered landing leaves the start in the window; with what is free from
/// the landing to the window's end reserved, a later reservation with no
/// base lands at or above the window's end. Once the steered mapping itself
/// is released its addresses draw the searches back into the window, and
/// with them reserved too, a reservation lands at or above the window's end
/// again. (The plug moves the start to the window's end, not back to where
/// it was before the steering.)
fn the_plug_keeps_later_reservations_out_of_the_window() {
    let w = want();
    let steer = plan(&free_stretches(user_top()), w, Mode::Loose).expect("a loose plan");
    if !affordable(&steer) {
        return;
    }
    let held = Held::take(&steer.holds).expect("the holds");
    // SAFETY: reserves addresses only; the base is the system's choice.
    let at = unsafe { VirtualAlloc(std::ptr::null(), w.size, MEM_RESERVE, PAGE_NOACCESS) } as usize;
    drop(held);
    assert!(matches!(landing(at, w.size, &w), Landing::Usable(_) | Landing::Misaligned(_)), "{at:#x}");
    let moved = search_start();
    // What the plug is for: without it, searches start in the window now.
    assert!(moved >= w.lowest && moved < w.end, "the landing did not leave the start in the window: {moved:#x}");
    let plug = |from| {
        Plug::take(&plug_plan(&free_stretches(user_top()), from, w.end, PLUG_MOST).expect("a plug plan"))
            .expect("the plug")
    };
    let with_mapping = plug(at / GRAIN * GRAIN);
    let after = search_start();
    // SAFETY: releases the reservation made above.
    unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    let hole = search_start();
    let over_hole = plug(at / GRAIN * GRAIN);
    let released = search_start();
    print!(
        "[landed {at:#x}; searches then started at {moved:#x}; with {} MiB plugged at {after:#x}; mapping released, \
         at {hole:#x}; with {} MiB more plugged at {released:#x}] ",
        with_mapping.bytes() >> 20,
        over_hole.bytes() >> 20
    );
    let second = over_hole.bytes();
    drop((with_mapping, over_hole));
    assert!(after >= w.end, "a reservation landed in the window with the plug: {after:#x}");
    assert!(hole >= at && hole < at + w.size, "the released mapping's addresses did not draw the searches back: {hole:#x}");
    assert_eq!(second, w.size, "the second plug is the released mapping's own addresses");
    assert!(released >= w.end, "a reservation landed in the window once the mapping was released: {released:#x}");
}
