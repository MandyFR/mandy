//! `LEONIDA_NATIVE_STEADY_PLACES` (on; `0` leaves the engine as it is): a place the game's scripts name every now and then stays named in between.
//!
//! The engine loads the world around a few viewpoints, the camera's and places its scripts name. A script's place goes into a queue ([`QUEUE`]), which one
//! function empties into the table of viewpoints once a frame ([`TAKE`]), so it counts for that one frame. One script names its place, some 300 m from
//! the player, every 0.4 s: the cars there go to their finest level and back each time, and in that beat a picture comes late. A screen that follows the
//! frames shows that as a flicker in the dark.
//!
//! So a place that comes back within [`HOLD`] is named by us in the frames its script leaves out, until [`HOLD`] after its script did last. One named once,
//! one named in every frame and one that moves are left to the engine, and so are the last [`SPARE`] places of the table, for its own cameras.
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The build these addresses are of.
const KNOWN_BLAKE3: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Empties the queue into the table: no arguments; push r14, rsi, rdi, rbx; sub rsp, 0x38.
const TAKE: usize = 0x275_FFE0;
const TAKE_ENTRY: [u8; 9] = [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x38];
/// Puts one place into the table, if it has room: rcx the place, edx its number; push rsi; sub rsp, 0x7D0.
const NAME: usize = 0x276_0050;
const NAME_ENTRY: [u8; 8] = [0x56, 0x48, 0x81, 0xEC, 0xD0, 0x07, 0x00, 0x00];
/// How many viewpoints the table can have, and has now.
const ROOM: usize = 0xAB5_6FA0;
const HELD: usize = 0xAB5_6FA4;
/// How many places the queue has, and the first of them: four floats, then the number.
const QUEUED: usize = 0xAB5_9DD4;
const QUEUE: usize = 0xAB5_9DE0;
const STEP: usize = 0x7B0;
/// The queue has no more than so many.
const QUEUE_ROOM: u32 = 6;

const SPARE: u32 = 2;
/// Left out for so long at most, it is still the same wish.
const HOLD: Duration = Duration::from_secs(1);
/// Nearer than this along each axis (metres) is the same place.
const SAME: f32 = 0.1;
/// Places remembered: one that moves is a new one in every frame.
const MOST: usize = 256;
/// So many of the places kept are told in the log.
const TOLD: u32 = 8;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PLACES: Mutex<Places> = Mutex::new(Places { known: Vec::new(), told: 0 });

/// A place as the engine has it, which reads it as one value of 16 bytes.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place([f32; 4]);

struct Known {
    place: Place,
    number: u32,
    /// When its script named it last.
    last: Instant,
    /// Not in the last frame.
    left_out: bool,
    /// It was left out and came back: kept from then on.
    returns: bool,
}

impl Known {
    fn is(&self, place: &Place, number: u32) -> bool {
        self.number == number && (0..3).all(|i| (self.place.0[i] - place.0[i]).abs() < SAME)
    }
}

struct Places {
    known: Vec<Known>,
    told: u32,
}

impl Places {
    /// A frame in which the scripts named `named`: what is to be named beside that.
    fn frame(&mut self, named: &[(Place, u32)], now: Instant) -> Vec<(Place, u32)> {
        self.known.retain(|k| now.saturating_duration_since(k.last) <= HOLD);
        for k in &mut self.known {
            let Some(&(place, _)) = named.iter().find(|(place, number)| k.is(place, *number)) else {
                k.left_out = true;
                continue;
            };
            if k.left_out && !k.returns {
                k.returns = true;
                if self.told < TOLD {
                    self.told += 1;
                    let after = now.saturating_duration_since(k.last).as_millis();
                    tracing::info!("the engine: a place a script names now and then ({:.0}, {:.0}; again after {after} ms) stays named in between", place.0[0], place.0[1]);
                }
            }
            (k.place, k.last, k.left_out) = (place, now, false);
        }
        for &(place, number) in named {
            if self.known.iter().any(|k| k.is(&place, number)) {
                continue;
            }
            if self.known.len() >= MOST {
                // (Rather one that never came back.)
                if let Some(oldest) = (0..self.known.len()).min_by_key(|&i| (self.known[i].returns, self.known[i].last)) {
                    self.known.swap_remove(oldest);
                }
            }
            self.known.push(Known { place, number, last: now, left_out: false, returns: false });
        }
        self.known.iter().filter(|k| k.returns && k.left_out).map(|k| (k.place, k.number)).collect()
    }
}

/// In place of [`TAKE`].
extern "system" fn take() {
    let base = BASE.load(Relaxed);
    // SAFETY: the engine's own numbers, on the thread and at the moment it reads them itself.
    let number = |at: usize| unsafe { ((base + at) as *const u32).read_volatile() };
    let named: Vec<(Place, u32)> = (0..number(QUEUED).min(QUEUE_ROOM) as usize)
        .map(|i| base + QUEUE + i * STEP)
        // SAFETY: as above; the queue has so many.
        .map(|at| unsafe { ((at as *const Place).read_unaligned(), ((at + 16) as *const u32).read_unaligned()) })
        .collect();
    // SAFETY: the function whose place this took; it has no arguments.
    unsafe { std::mem::transmute::<usize, extern "system" fn()>(ORIGINAL.load(Relaxed))() };
    let kept = PLACES.lock().unwrap_or_else(|e| e.into_inner()).frame(&named, Instant::now());
    for (place, of) in kept {
        if number(HELD) + SPARE >= number(ROOM) {
            break;
        }
        // SAFETY: the engine's function with what it takes, called where the engine calls it.
        unsafe { std::mem::transmute::<usize, extern "system" fn(*const Place, u32)>(base + NAME)(&place, of) };
    }
}

/// Nothing rests on it: where it does not fit, the engine stays as it is.
///
/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(blake3: &str, base: usize) {
    if !super::enabled("LEONIDA_NATIVE_STEADY_PLACES") {
        tracing::info!("the engine: places the scripts name now and then are left as they are (LEONIDA_NATIVE_STEADY_PLACES)");
        return;
    }
    // SAFETY: by contract; read only in the build the address is of.
    if blake3 != KNOWN_BLAKE3 || unsafe { ((base + NAME) as *const [u8; NAME_ENTRY.len()]).read_unaligned() } != NAME_ENTRY {
        tracing::warn!("the engine: the places the scripts name are not where they were expected; left as they are");
        return;
    }
    BASE.store(base, Relaxed);
    // SAFETY: by contract; the bytes are compared, and are whole instructions without a branch.
    if let Err(why) = unsafe { leonida_native_loader::detour(base + TAKE, &TAKE_ENTRY, &[], take as *const () as usize, &ORIGINAL) } {
        tracing::warn!("the engine: the places the scripts name at +{TAKE:#x}: {why}; left as they are");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: (Place, u32) = (Place([100.0, 200.0, 3.0, 0.0]), 0);
    const FRAME: Duration = Duration::from_millis(25);

    fn none() -> Places {
        Places { known: Vec::new(), told: TOLD }
    }

    /// The frames in which something was named by us, of `frames` with `named` by the scripts.
    fn kept(places: &mut Places, frames: u32, mut named: impl FnMut(u32) -> Vec<(Place, u32)>) -> Vec<u32> {
        let start = Instant::now();
        (0..frames).filter(|&i| !places.frame(&named(i), start + FRAME * i).is_empty()).collect()
    }

    #[test]
    fn a_place_named_every_sixteenth_frame_is_there_in_every_one_from_its_return_on() {
        let ours = kept(&mut none(), 100, |i| Vec::from_iter((i % 16 == 0).then_some(FAR)));
        assert_eq!(ours, Vec::from_iter((17..100).filter(|i| i % 16 != 0)));
    }

    #[test]
    fn it_is_let_go_a_second_after_its_script_named_it_last() {
        let mut places = none();
        assert_eq!(kept(&mut places, 200, |i| Vec::from_iter((i == 0 || i == 16).then_some(FAR))), Vec::from_iter(17..=56));
        assert!(places.known.is_empty());
    }

    #[test]
    fn a_place_named_once_or_always_or_seldom_is_the_engines_alone() {
        assert!(kept(&mut none(), 100, |i| Vec::from_iter((i == 3).then_some(FAR))).is_empty());
        assert!(kept(&mut none(), 100, |_| vec![FAR]).is_empty());
        assert!(kept(&mut none(), 400, |i| Vec::from_iter((i % 50 == 0).then_some(FAR))).is_empty());
    }

    #[test]
    fn one_that_moves_is_never_kept_and_the_memory_of_it_has_an_end() {
        let (mut places, start) = (none(), Instant::now());
        for i in 0..2000 {
            let moving = (Place([i as f32, 0.0, 0.0, 0.0]), 0);
            assert!(places.frame(&[moving], start + Duration::from_millis(1) * i).is_empty());
            assert!(places.known.len() <= MOST);
        }
    }

    #[test]
    fn two_numbers_at_one_place_are_two_places() {
        assert!(kept(&mut none(), 60, |i| if i % 16 == 0 { vec![(FAR.0, i / 16)] } else { vec![] }).is_empty());
    }
}
