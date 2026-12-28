//! Room for every recording job.
//!
//! The render thread puts a frame's recording jobs into a ring of 128 places, and behind them a nought for each recording thread ([`super::order`] says
//! more of it). If the ring is full it lets the lock go and goes on without the entry, at all three places where it puts one. A job left out is waited
//! for for ever, a nought left out leaves a thread that never ends its turn, and half a minute later the game ends itself. We have more recording
//! threads than the engine came with ([`super::threads`]), so more noughts.
//!
//! So where it reads how many wait, ours does, under the same lock: while the ring is full the lock is let go, the threads get a moment to take one
//! out, and it is locked again. After ten seconds the engine's own way is taken: it would stand there either way. The entries and their order are the
//! engine's. How full the ring gets is in the log.
//!
//! From an earlier port (origin: NOTICE.md). `LEONIDA_NATIVE_PHASE_QUEUE_WAIT=0`: the engine's own.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The count of the ring, and the functions that lock it and let it go (`fn(lock)`).
const COUNT: usize = 0x9C3_BE50;
const LOCK: usize = 0x4E9_B640;
const UNLOCK: usize = 0x4E9_B630;
const SWITCH: &str = "LEONIDA_NATIVE_PHASE_QUEUE_WAIT";

/// The ring's length (the title's `cmp eax, 80h`).
const SLOTS: u32 = 128;
/// The counts the log says when a push first sees them.
const MARKS: [u32; 3] = [96, 112, 120];
/// The longest a push waits for room.
const WAIT_MOST: Duration = Duration::from_secs(10);

/// A read of the count after the ring's lock was taken: `mov eax,
/// [rip+count]`, then `cmp eax, 80h` and the `je` to the title's "full".
struct Read {
    at: usize,
    bytes: [u8; 6],
    /// The ring's lock is in `rdi` there, else in `rbx`.
    lock_in_rdi: bool,
    /// The call of the lock just before it.
    lock_call: [u8; 5],
    /// Where the lock is put in `rcx` for that call (`mov rcx, rdi|rbx`).
    lock_set: usize,
}

/// `frame_run_render_phases`: a batch's nulls (one a thread) and a phase's
/// job; the recording threads' shutdown (title+0x43C30F0): a null a thread.
const READS: [Read; 3] = [
    Read { at: 0x43C_3B46, bytes: [0x8B, 0x05, 0x04, 0x83, 0x87, 0x05], lock_in_rdi: false, lock_call: [0xE8, 0xFA, 0x7A, 0xAD, 0x00], lock_set: 0x43C_3B3E },
    Read { at: 0x43C_3C7C, bytes: [0x8B, 0x05, 0xCE, 0x81, 0x87, 0x05], lock_in_rdi: false, lock_call: [0xE8, 0xC4, 0x79, 0xAD, 0x00], lock_set: 0x43C_3C74 },
    Read { at: 0x43C_3155, bytes: [0x8B, 0x05, 0xF5, 0x8C, 0x87, 0x05], lock_in_rdi: true, lock_call: [0xE8, 0xEB, 0x84, 0xAD, 0x00], lock_set: 0x43C_3143 },
];
/// What follows each read: `cmp eax, 80h; je`.
const FULL_TEST: [u8; 7] = [0x3D, 0x80, 0x00, 0x00, 0x00, 0x0F, 0x84];

/// The ring's count and the title's lock and unlock.
struct Ring {
    count: usize,
    lock: extern "system" fn(usize) -> usize,
    unlock: extern "system" fn(usize) -> usize,
}

static RING: OnceLock<Ring> = OnceLock::new();
/// The most entries seen at a push, the pushes that found the ring full and
/// waited (and their microseconds in all), and those that did not get room.
static PEAK: AtomicU32 = AtomicU32::new(0);
static FULL: AtomicU64 = AtomicU64::new(0);
static FULL_US: AtomicU64 = AtomicU64::new(0);
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

/// The marks a push that saw `now` after the most seen `was` crossed.
fn crossed(was: u32, now: u32) -> impl Iterator<Item = u32> {
    MARKS.into_iter().filter(move |&m| was < m && now >= m)
}

/// Whether to say the `n`th full ring: the first four, then at powers of two.
fn said(n: u64) -> bool {
    n <= 4 || n.is_power_of_two()
}

/// The count of the ring once there is room for a push, or [`SLOTS`] when
/// `most` went by without: `count` reads it (under the lock), `unlock` and
/// `lock` give the lock back and take it again, `pause` waits a turn (the
/// turn's number given).
fn room_within(
    mut count: impl FnMut() -> u32,
    mut unlock: impl FnMut(),
    mut lock: impl FnMut(),
    mut pause: impl FnMut(u32),
    most: Duration,
) -> u32 {
    let began = Instant::now();
    let mut turn = 0;
    loop {
        let now = count();
        if now < SLOTS || began.elapsed() >= most {
            return now;
        }
        unlock();
        pause(turn);
        lock();
        turn += 1;
    }
}

/// Called at a read of the count, with the ring's lock (held): the count the
/// title compares. See the module's notes.
extern "system" fn room(lock: usize) -> u32 {
    RING.get().map_or(0, |r| room_in(r, lock, WAIT_MOST))
}

fn room_in(r: &Ring, lock: usize, most: Duration) -> u32 {
    // SAFETY: the title's count, a u32 under the lock the caller holds.
    let count = || unsafe { (r.count as *const u32).read_volatile() };
    let now = count();
    let was = PEAK.fetch_max(now, Ordering::Relaxed);
    for _ in crossed(was, now) {
        tracing::info!("the engine: {now} recording jobs waited at once, of the {SLOTS} there is room for");
    }
    if now < SLOTS {
        return now;
    }
    let began = Instant::now();
    let after = room_within(
        count,
        || {
            (r.unlock)(lock);
        },
        || {
            (r.lock)(lock);
        },
        |turn| {
            if turn < 64 {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        },
        most,
    );
    let us = began.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
    if after >= SLOTS {
        LEFT_OUT.fetch_add(1, Ordering::Relaxed);
        tracing::error!(
            "the engine: there was no room for a recording job for {:.1} s; it is left out, as the engine does",
            us as f64 / 1e6
        );
        return after;
    }
    let n = FULL.fetch_add(1, Ordering::Relaxed) + 1;
    let all = FULL_US.fetch_add(us, Ordering::Relaxed) + us;
    if said(n) {
        tracing::warn!(
            "the engine: {SLOTS} recording jobs waited already; the next one waited {:.2} ms for room (the {n}. time, {:.1} ms in all)",
            us as f64 / 1000.0,
            all as f64 / 1000.0
        );
    }
    after
}

/// The code called at a read: [`room`] with the lock, its answer in `eax`.
/// Every register the title still needs there is kept: the read follows a
/// call of the lock, after which the title's code holds nothing in a
/// register a call may change.
fn stub(lock_in_rdi: bool) -> Vec<u8> {
    // sub rsp, 28h (the call to the stub left rsp 8 off 16)
    let mut s = vec![0x48, 0x83, 0xEC, 0x28];
    // mov rcx, rdi | mov rcx, rbx
    s.extend_from_slice(if lock_in_rdi { &[0x48, 0x89, 0xF9] } else { &[0x48, 0x89, 0xD9] });
    // mov rax, room; call rax
    s.extend_from_slice(&[0x48, 0xB8]);
    s.extend_from_slice(&(room as *const () as u64).to_le_bytes());
    s.extend_from_slice(&[0xFF, 0xD0]);
    // add rsp, 28h; ret
    s.extend_from_slice(&[0x48, 0x83, 0xC4, 0x28, 0xC3]);
    s
}

/// Whether the code at a read is the build's. The call of the lock before
/// it may already go to a hook of ours (the render phase order moves the one
/// at a batch's end): any `call rel32` there is taken.
fn is_the_builds(r: &Read, found: &[u8], set: &[u8]) -> bool {
    let set_ok = set == if r.lock_in_rdi { [0x48, 0x89, 0xF9] } else { [0x48, 0x89, 0xD9] };
    let call_ok = found[..5] == r.lock_call || found[0] == 0xE8;
    set_ok && call_ok && found[5..11] == r.bytes && found[11..] == FULL_TEST
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    if std::env::var(SWITCH).is_ok_and(|v| v.trim() == "0") {
        tracing::info!("the engine: a recording job there is no room for is left out, as it was ({SWITCH}=0)");
        return Ok(());
    }
    for r in &READS {
        // SAFETY: code of the program mapped at `base`, only read: the read with what is around it, and the lock put in `rcx`.
        let (found, set) = unsafe {
            (std::slice::from_raw_parts((base + r.at - 5) as *const u8, 5 + 6 + FULL_TEST.len()), std::slice::from_raw_parts((base + r.lock_set) as *const u8, 3))
        };
        if !is_the_builds(r, found, set) {
            return Err(format!("the engine: the room for recording jobs at +{:#x} is {found:02x?}", r.at));
        }
    }
    // SAFETY: the engine's lock and unlock, `fn(lock)`.
    let (lock, unlock) = unsafe { (std::mem::transmute::<usize, _>(base + LOCK), std::mem::transmute::<usize, _>(base + UNLOCK)) };
    RING.set(Ring { count: base + COUNT, lock, unlock }).map_err(|_| "the engine: the room for recording jobs is changed already")?;
    for r in &READS {
        // SAFETY: by contract; one whole instruction, compared. (One left as it was is the engine's own: each of the three stands alone.)
        unsafe { leonida_native_loader::call_stub(base + r.at, &r.bytes, &stub(r.lock_in_rdi)) }.map_err(|e| format!("the engine: the room for recording jobs at +{:#x}: {e}", r.at))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reads_are_of_the_rings_count_behind_its_lock() {
        // The ring as the table of the jobs' order has it.
        let ring = &super::super::places().unwrap().render_phases.as_ref().unwrap().ring;
        let to = |at: usize, rel: &[u8]| (at + 4).wrapping_add_signed(i32::from_le_bytes(rel.try_into().unwrap()) as isize);
        assert_eq!(to(ring.take.rva + 1, &ring.take.bytes[1..]), LOCK);
        assert_eq!(ring.len, SLOTS as usize);
        for r in &READS {
            assert_eq!(to(r.at + 2, &r.bytes[2..]), COUNT, "{:#x}", r.at);
            assert_eq!(to(r.at - 4, &r.lock_call[1..]), LOCK, "{:#x}", r.at);
        }
    }

    #[test]
    fn the_stub_passes_the_lock_and_returns_the_count() {
        let s = stub(false);
        assert!(s.len() <= 48, "{}", s.len());
        assert_eq!(&s[..7], &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xD9]);
        assert_eq!(u64::from_le_bytes(s[9..17].try_into().unwrap()), room as *const () as u64);
        assert_eq!(&s[17..], &[0xFF, 0xD0, 0x48, 0x83, 0xC4, 0x28, 0xC3]);
        assert_eq!(&stub(true)[4..7], &[0x48, 0x89, 0xF9]);
    }

    #[test]
    fn the_marks_are_said_once_each() {
        assert_eq!(crossed(0, 90).count(), 0);
        assert_eq!(crossed(90, 113).collect::<Vec<_>>(), vec![96, 112]);
        assert_eq!(crossed(113, 128).collect::<Vec<_>>(), vec![120]);
        assert_eq!(crossed(128, 128).count(), 0);
        assert!((1..=4).all(said) && said(8) && !said(5) && !said(9));
    }

    #[test]
    fn a_full_ring_is_let_go_until_a_thread_takes_an_entry() {
        use std::cell::Cell;
        let queued = Cell::new(SLOTS);
        let held = Cell::new(true);
        let pauses = Cell::new(Vec::new());
        let after = room_within(
            || {
                assert!(held.get(), "the count is read under the lock");
                queued.get()
            },
            || held.set(false),
            || held.set(true),
            |turn| {
                assert!(!held.get(), "a pause is without the lock");
                let mut p = pauses.take();
                p.push(turn);
                pauses.set(p);
                // A recording thread takes one on the third turn.
                if turn == 2 {
                    queued.set(SLOTS - 1);
                }
            },
            Duration::from_secs(60),
        );
        assert_eq!(after, SLOTS - 1);
        assert!(held.get());
        assert_eq!(pauses.take(), vec![0, 1, 2]);
        // Room at once: no pause, the lock never let go.
        assert_eq!(room_within(|| 5, || panic!("let go"), || panic!("taken"), |_| panic!("paused"), Duration::ZERO), 5);
    }

    #[test]
    fn a_ring_that_stays_full_is_left_to_the_title_in_time() {
        let mut turns = 0;
        let after = room_within(
            || SLOTS,
            || {},
            || {},
            |_| {
                turns += 1;
                std::thread::sleep(Duration::from_millis(2));
            },
            Duration::from_millis(20),
        );
        assert_eq!(after, SLOTS);
        assert!((5..=11).contains(&turns), "{turns}");
    }

    #[test]
    #[ignore = "needs the game's executable (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn the_bytes_are_the_builds() {
        let base = super::super::mapped::mapped();
        // SAFETY: bytes of the copy.
        let at = |rva: usize, len: usize| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) };
        for r in &READS {
            assert_eq!(at(r.at - 5, 5), r.lock_call, "{:#x}", r.at);
            assert_eq!(at(r.at, 6), r.bytes, "{:#x}", r.at);
            assert_eq!(at(r.at + 6, FULL_TEST.len()), FULL_TEST, "{:#x}", r.at);
            // The lock is set in the register named before the lock's call.
            let set = at(r.lock_set, 3);
            assert_eq!(set, if r.lock_in_rdi { [0x48, 0x89, 0xF9] } else { [0x48, 0x89, 0xD9] }, "{:#x}", r.at);
        }
    }

    #[test]
    fn a_lock_call_another_hook_moved_is_taken_and_other_code_is_not() {
        let r = &READS[0];
        let mut found = [r.lock_call.to_vec(), r.bytes.to_vec(), FULL_TEST.to_vec()].concat();
        let set = [0x48, 0x89, 0xD9];
        assert!(is_the_builds(r, &found, &set));
        // The order's hook in place of the lock: another `call rel32`.
        found[1..5].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        assert!(is_the_builds(r, &found, &set));
        // Anything else is refused: not a call, the read, the test, the lock's register.
        found[0] = 0xE9;
        assert!(!is_the_builds(r, &found, &set));
        found[0] = 0xE8;
        found[7] ^= 1;
        assert!(!is_the_builds(r, &found, &set));
        found[7] ^= 1;
        found[12] ^= 1;
        assert!(!is_the_builds(r, &found, &set));
        found[12] ^= 1;
        assert!(!is_the_builds(r, &found, &[0x48, 0x89, 0xF9]));
    }

    #[test]
    fn a_push_waits_with_the_ring_let_go() {
        static COUNTED: AtomicU32 = AtomicU32::new(SLOTS);
        static HELD: AtomicU32 = AtomicU32::new(1);
        extern "system" fn lock(ring: usize) -> usize {
            assert_eq!((ring, HELD.swap(1, Ordering::SeqCst)), (7, 0));
            0
        }
        /// The third time it is free a recording thread takes a job.
        extern "system" fn unlock(ring: usize) -> usize {
            static FREE: AtomicU32 = AtomicU32::new(0);
            assert_eq!((ring, HELD.swap(0, Ordering::SeqCst)), (7, 1));
            if FREE.fetch_add(1, Ordering::SeqCst) == 2 {
                COUNTED.store(SLOTS - 1, Ordering::SeqCst);
            }
            0
        }
        let ring = Ring { count: COUNTED.as_ptr() as usize, lock, unlock };
        assert_eq!(room_in(&ring, 7, WAIT_MOST), SLOTS - 1);
        assert_eq!(HELD.load(Ordering::SeqCst), 1, "the engine goes on with the ring locked");
        // None comes: the engine's own way, locked as well.
        COUNTED.store(SLOTS, Ordering::SeqCst);
        assert_eq!(room_in(&ring, 7, Duration::from_millis(5)), SLOTS);
        assert_eq!(HELD.load(Ordering::SeqCst), 1);
    }

    #[test]
    #[ignore = "needs the game's program (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn all_three_reads_take_the_change() {
        let base = super::super::mapped::mapped();
        // SAFETY: the copy; no code of it runs.
        unsafe { install(base) }.unwrap();
        for r in &READS {
            // SAFETY: bytes of the copy, and of the page of ours its call goes to.
            unsafe {
                let now = std::slice::from_raw_parts((base + r.at) as *const u8, 6);
                assert_eq!((now[0], now[5]), (0xE8, 0x90), "{:#x}", r.at);
                let to = (base + r.at + 5).wrapping_add_signed(i32::from_le_bytes(now[1..5].try_into().unwrap()) as isize);
                assert_eq!(std::slice::from_raw_parts(to as *const u8, stub(r.lock_in_rdi).len()), stub(r.lock_in_rdi));
            }
        }
        let ring = RING.get().unwrap();
        assert_eq!((ring.count, ring.lock as usize, ring.unlock as usize), (base + COUNT, base + LOCK, base + UNLOCK));
    }
}
