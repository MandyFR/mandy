//! How many people and cars there are: five functions of the engine's say how full its streets are to be, and each answers with its number times the
//! player's now.
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Release};
use std::sync::{Mutex, PoisonError};

use leonida_native_game::hooks::Hooks;

/// So much more than the engine would have at the most.
const MOST: f32 = 1.5;
const AS_IT_IS: u32 = 1f32.to_bits();

/// Floats: people; the most of them at once, which never becomes more (it has room for just as many); cars.
static PEOPLE: AtomicU32 = AtomicU32::new(AS_IT_IS);
static ROOM: AtomicU32 = AtomicU32::new(AS_IT_IS);
static CARS: AtomicU32 = AtomicU32::new(AS_IT_IS);
/// What the player asked for last, people and cars, and whether the streets are another player's: these are theirs then, as many as they want.
static ASKED: Mutex<([Option<f32>; 2], bool)> = Mutex::new(([None; 2], false));

fn share(asked: Option<f32>) -> f32 {
    asked.filter(|s| s.is_finite()).map_or(1.0, |s| s.clamp(0.0, MOST))
}

/// People, as a share of what the engine would have.
pub fn set_people(asked: Option<f32>) {
    settle(|now| now.0[0] = asked);
}

/// Cars, on the road and parked.
pub fn set_cars(asked: Option<f32>) {
    settle(|now| now.0[1] = asked);
}

/// Whether the streets are another player's, in a session: what this player asks for counts again when they are theirs.
pub fn are_anothers(yes: bool) {
    settle(|now| now.1 = yes);
}

fn settle(change: impl FnOnce(&mut ([Option<f32>; 2], bool))) {
    let mut now = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    change(&mut now);
    let [people, cars] = now.0.map(|asked| share(asked.filter(|_| !now.1)));
    PEOPLE.store(people.to_bits(), Release);
    ROOM.store(people.min(1.0).to_bits(), Release);
    CARS.store(cars.to_bits(), Release);
}

/// `$ours`: the engine's function (what it is given goes through untouched), and its number times `$by`.
macro_rules! times {
    ($($ours:ident, $engines:ident, $by:ident;)*) => {$(
        static $engines: AtomicUsize = AtomicUsize::new(0);
        #[unsafe(naked)]
        extern "C" fn $ours() {
            core::arch::naked_asm!(
                "pushfq",
                "sub rsp, 0x20",
                "call qword ptr [rip + {engines}]",
                "vmulss xmm0, xmm0, dword ptr [rip + {by}]",
                "add rsp, 0x20",
                "popfq",
                "ret",
                engines = sym $engines,
                by = sym $by,
            )
        }
    )*};
}
pub(super) use times;
times! {
    people_at_once, PEOPLE_AT_ONCE, ROOM;
    people, PEOPLE_THERE, PEOPLE;
    people_busy, PEOPLE_BUSY, PEOPLE;
    cars, CARS_THERE, CARS;
    cars_parked, CARS_PARKED, CARS;
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize, hooks: &'static Hooks) -> Result<(), String> {
    const WHAT: &str = "how full the streets are";
    let p = super::known(hooks.population.as_ref(), WHAT)?;
    for (f, ours, engines) in [
        (&p.ped_desired_scale, people_at_once as *const () as usize, &PEOPLE_AT_ONCE),
        (&p.ped_density, people as *const () as usize, &PEOPLE_THERE),
        (&p.ped_scenario_density, people_busy as *const () as usize, &PEOPLE_BUSY),
        (&p.vehicle_density, cars as *const () as usize, &CARS_THERE),
        (&p.vehicle_parked_density, cars_parked as *const () as usize, &CARS_PARKED),
    ] {
        // SAFETY: by contract.
        unsafe { super::before(base, f, ours, engines, WHAT) }?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_numbers_are_multiplied() {
        extern "C" fn engines(a: f32, b: u32) -> f32 {
            a * b as f32
        }
        for slot in [&PEOPLE_AT_ONCE, &PEOPLE_THERE, &PEOPLE_BUSY, &CARS_THERE, &CARS_PARKED] {
            slot.store(engines as *const () as usize, Release);
        }
        let all = || {
            [people_at_once, people, people_busy, cars, cars_parked].map(|f: extern "C" fn()| {
                // SAFETY: each passes everything on to the function above.
                unsafe { std::mem::transmute::<extern "C" fn(), extern "C" fn(f32, u32) -> f32>(f)(0.5, 4) }
            })
        };
        assert_eq!(all(), [2.0; 5]);
        set_people(Some(1.25));
        set_cars(Some(0.5));
        assert_eq!(all(), [2.0, 2.5, 2.5, 1.0, 1.0]);
        set_people(Some(9.0));
        set_cars(Some(f32::NAN));
        assert_eq!(all(), [2.0, 3.0, 3.0, 2.0, 2.0]);
        set_people(Some(-1.0));
        set_cars(None);
        assert_eq!(all(), [0.0, 0.0, 0.0, 2.0, 2.0]);
        set_people(None);
        assert_eq!(all(), [2.0; 5]);
        // The host's streets have as many as the host wants, whatever is asked for meanwhile.
        set_people(Some(0.5));
        are_anothers(true);
        set_cars(Some(0.5));
        assert_eq!(all(), [2.0; 5]);
        are_anothers(false);
        assert_eq!(all(), [1.0; 5]);
        set_people(None);
        set_cars(None);
    }
}
