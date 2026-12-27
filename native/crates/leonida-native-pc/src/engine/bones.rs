//! A race of the engine's over its animated objects. Its workers bring each object up to date for a frame, and now and then two of them have the same
//! one in hand. The function is not made for that: it empties the object's list of bones and then reads the place of the new one back from the object
//! for each bone it copies (one that read the emptied list wrote to 0xE0, at +0x523c7a5, after minutes of driving), does the same with two lists more,
//! and gives back memory the other may give back too.
//!
//! Here an object is in the hands of one thread at a time. `LEONIDA_NATIVE_ONE_HAND=0`: the engine's own.
//!
//! From an earlier port (origin: NOTICE.md).
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::time::{Duration, Instant};

use leonida_native_game::hooks::Function;
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

/// `(what is drawn of it, the object, the frame, bits)`.
type Update = unsafe extern "system" fn(usize, usize, u32, u64);
/// `(list, bones)`: lists the bones.
type Fill = unsafe extern "system" fn(*mut List, usize);
/// The four kinds of bones, each a place and two numbers.
type List = [u64; 8];

/// The function of the two kinds of objects that have such lists.
static UPDATES: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static FILL: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);

/// (Objects share these. There are far more than workers.)
static HANDS: [Hand; 256] = [const { Hand { holds: AtomicUsize::new(0), frame: AtomicU32::new(0), wanted: AtomicUsize::new(0) } }; 256];

/// An object in the hands of a thread.
struct Hand {
    /// Which (nought: none).
    holds: AtomicUsize,
    frame: AtomicU32,
    /// The object another thread came for meanwhile.
    wanted: AtomicUsize,
}

thread_local! {
    /// This thread has one in hand already.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// Two came for one object; one waited so long that it went ahead; a list had changed while it was made, all the same.
static MET: AtomicU64 = AtomicU64::new(0);
static WENT: AtomicU64 = AtomicU64::new(0);
static CHANGED: AtomicU64 = AtomicU64::new(0);
/// So many are told with where the two came from.
const TOLD: u64 = 8;
/// It takes some microseconds. Whoever has it for this long waits for something itself, maybe for us.
const LONG: Duration = Duration::from_millis(100);

fn hand(object: usize) -> &'static Hand {
    &HANDS[(object >> 4 ^ object >> 12) % HANDS.len()]
}

/// The places in the engine's code that led here.
fn callers() -> String {
    let mut up = [std::ptr::null_mut(); 24];
    // SAFETY: walks this thread's own stack into the array it is given.
    let n = unsafe { RtlCaptureStackBackTrace(1, up.len() as u32, up.as_mut_ptr(), std::ptr::null_mut()) };
    let base = BASE.load(Relaxed);
    let places = up[..usize::from(n)].iter().map(|f| (*f as usize).wrapping_sub(base)).filter(|at| *at < 0x5F4_1000);
    places.map(|at| format!("+{at:#x}")).collect::<Vec<_>>().join(" < ")
}

impl Hand {
    /// Runs `update` for `object` once nobody else has it. (Who has one in hand already takes the next only if it is free, and goes ahead
    /// either way: so nobody waits in a circle.)
    fn alone(&self, object: usize, frame: u32, long: Duration, update: impl FnOnce()) {
        if BUSY.get() {
            let ours = self.holds.compare_exchange(0, object, AcqRel, Acquire).is_ok();
            if ours {
                self.frame.store(frame, Relaxed);
            }
            update();
            if ours {
                self.wanted.store(0, Release);
                self.holds.store(0, Release);
            }
            return;
        }
        let ours = self.take(object, frame, long);
        BUSY.set(true);
        update();
        BUSY.set(false);
        if !ours {
            return;
        }
        let wanted = self.wanted.swap(0, AcqRel) == object;
        self.holds.store(0, Release);
        if wanted && MET.load(Relaxed) <= TOLD {
            tracing::warn!("the engine: the first that had the object at {object:#x} in hand did so for frame {frame} and came by {}", callers());
        }
    }

    fn take(&self, object: usize, frame: u32, long: Duration) -> bool {
        let free = || self.holds.compare_exchange(0, object, AcqRel, Acquire);
        let mut met = false;
        let mut since = None;
        for n in 0_u32.. {
            match free() {
                Ok(_) => break,
                Err(holds) if holds == object && !met => {
                    met = true;
                    self.wanted.store(object, Release);
                    let theirs = self.frame.load(Relaxed);
                    if MET.fetch_add(1, Relaxed) < TOLD {
                        tracing::warn!("the engine: two threads have the object at {object:#x} in hand, for the frames {theirs} and {frame}; the second came by {}", callers());
                    }
                }
                Err(_) => {}
            }
            if n < 64 {
                std::hint::spin_loop();
            } else if since.get_or_insert_with(Instant::now).elapsed() < long {
                std::thread::yield_now();
            } else {
                WENT.fetch_add(1, Relaxed);
                return false;
            }
        }
        self.frame.store(frame, Relaxed);
        true
    }
}

unsafe extern "system" fn update<const N: usize>(drawn: usize, object: usize, frame: u32, bits: u64) {
    // SAFETY: the function whose place this took, and its caller's arguments.
    hand(drawn).alone(drawn, frame, LONG, || unsafe { std::mem::transmute::<usize, Update>(UPDATES[N].load(Acquire))(drawn, object, frame, bits) });
}

unsafe extern "system" fn fill(list: *mut List, bones: usize) {
    // SAFETY: the function whose place this took, with its caller's bones, and a list as the object has.
    unsafe { aside(std::mem::transmute::<usize, Fill>(FILL.load(Acquire)), list, bones) }
}

/// Makes the list aside and puts it in the object after: whoever else is at it, the copying writes to memory that is there.
///
/// # Safety
/// `fill` is the engine's function or one like it, `list` a list in an object.
unsafe fn aside(fill: Fill, list: *mut List, bones: usize) {
    let mut new = List::default();
    // SAFETY: by contract.
    unsafe {
        fill(&mut new, bones);
        // (Its only caller has just emptied it.)
        if list.read_volatile() != List::default() {
            CHANGED.fetch_add(1, Relaxed);
        }
        list.write_volatile(new);
    }
}

/// For the log, once there is something to tell.
pub(crate) fn line() -> Option<String> {
    let [met, went, changed] = [&MET, &WENT, &CHANGED].map(|n| n.load(Relaxed));
    (met + went + changed > 0).then(|| {
        format!("the engine: {met} times two threads came for one animated object ({went} waited in vain, {changed} lists of bones changed all the same)")
    })
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    const WHAT: &str = "the animated objects";
    if !super::enabled("LEONIDA_NATIVE_ONE_HAND") {
        tracing::info!("the engine: two threads may have one animated object in hand, as it was (LEONIDA_NATIVE_ONE_HAND=0)");
        return Ok(());
    }
    let at = |rva, entry| Function { rva, entry, rip_relative: &[] };
    BASE.store(base, Relaxed);
    // (Both begin by saving the same eight registers.)
    const SAVES: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];
    const FILLS: &[u8] = &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x45, 0x31, 0xC0, 0x48, 0x89, 0xD6, 0x48, 0x89, 0xCF];
    // SAFETY: by contract; the signatures are read in the engine's code.
    unsafe {
        super::before(base, &at(0x35B_3B30, SAVES), update::<0> as *const () as usize, &UPDATES[0], WHAT)?;
        super::before(base, &at(0x3A_DF90, SAVES), update::<1> as *const () as usize, &UPDATES[1], WHAT)?;
        super::before(base, &at(0x523_C690, FILLS), fill as *const () as usize, &FILL, WHAT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAND: Hand = Hand { holds: AtomicUsize::new(0), frame: AtomicU32::new(0), wanted: AtomicUsize::new(0) };

    #[test]
    fn an_object_is_in_one_hand_at_a_time() {
        let (one, inside, most) = (HAND, AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for frame in 0..200 {
                        one.alone(0x7E8_FF410, frame, Duration::from_secs(60), || {
                            most.fetch_max(inside.fetch_add(1, SeqCst) + 1, SeqCst);
                            std::thread::yield_now();
                            inside.fetch_sub(1, SeqCst);
                        });
                    }
                });
            }
        });
        assert_eq!((most.into_inner(), one.holds.into_inner()), (1, 0));
    }

    /// An object that brings another up to date, or itself, does not wait for its own hand.
    #[test]
    fn who_has_one_in_hand_waits_for_nobody() {
        let (one, mut done, began) = (HAND, false, Instant::now());
        one.alone(16, 1, Duration::from_secs(60), || one.alone(16, 1, Duration::from_secs(60), || done = true));
        assert!(done && !BUSY.get() && one.holds.into_inner() == 0);
        assert!(began.elapsed() < Duration::from_secs(20), "it waited for itself");
    }

    /// The second one is in hand too while it is brought up to date, and free after; one that another has is left to it.
    #[test]
    fn an_object_within_another_is_taken_where_it_is_free() {
        let (one, two, three, mut done) = (HAND, HAND, HAND, false);
        three.holds.store(48, SeqCst);
        let long = Duration::from_secs(60);
        one.alone(16, 1, long, || {
            two.alone(32, 1, long, || assert_eq!((one.holds.load(SeqCst), two.holds.load(SeqCst)), (16, 32)));
            assert_eq!(two.holds.load(SeqCst), 0);
            three.alone(48, 1, long, || done = true);
        });
        assert!(done, "it is brought up to date all the same");
        assert_eq!((one.holds.into_inner(), three.holds.into_inner()), (0, 48));
    }

    #[test]
    fn a_hand_that_is_never_free_is_not_waited_for_for_ever() {
        let (one, mut done) = (HAND, false);
        one.holds.store(16, SeqCst);
        one.alone(16, 1, Duration::from_millis(2), || done = true);
        assert!(done && !BUSY.get());
        assert_eq!(one.holds.into_inner(), 16, "it is still the other's");
    }

    /// What the engine's function met: its list is emptied while it copies.
    #[test]
    fn a_list_emptied_meanwhile_is_put_in_whole() {
        static OBJECT: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn fill(list: *mut List, bones: usize) {
            // SAFETY: the test's list and object.
            unsafe {
                (*list)[0] = 0x1000;
                (OBJECT.load(SeqCst) as *mut List).write_volatile([0; 8]);
                assert_eq!(list.read_volatile()[0], 0x1000, "the list it reads back is its own");
                (*list)[1] = bones as u64;
            }
        }
        let mut object = [0; 8];
        OBJECT.store(&raw mut object as usize, SeqCst);
        // SAFETY: the function above and the test's list.
        unsafe { aside(fill, &raw mut object, 7) };
        assert_eq!(object, [0x1000, 7, 0, 0, 0, 0, 0, 0]);
    }
}
