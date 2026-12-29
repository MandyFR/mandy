//! The road's speed limit on the right trigger of a DualSense, as the title's PS5 build has it: up to the notch the car keeps to the limit, and pulled
//! further, or with the brake, it is driven as ever. The notch itself is another routine's (`leonida_native_loader::vehicle_notch`).
//!
//! The title has all of it but the way there: its driving routine notes at every frame that the limiter was not wanted, and mixes the limiter's pedals
//! into the player's only for its own drivers. The call after that note comes here instead ([`stub`]).

use super::{Call, at};
use crate::options::{self, ControllerOption};
use crate::{haptics, playstation};

engine! {
    /// Asked by the routine before the note, its answer unused there.
    ASKED() -> u8 = 0x4FA_7490;
    VEHICLES_SLOT(u32) -> usize = 0x505_72A0;
    SET_FLAG(usize, u32, u8) = 0x1A7_B4D0;
    /// Works out the limiter's pedals.
    UPDATE(usize) = 0x2E1_6180;
    HAS_DRIVER(usize, u8) -> u8 = 0x4FE_3840;
    IS_PLAYERS(u32, u8) -> u8 = 0x4EB_36C0;
}

/// The call of [`ASKED`], and its bytes.
const SITE: usize = 0x381_FEE6;
const CALL: [u8; 5] = [0xE8, 0xA5, 0x75, 0x78, 0x01];
/// The note between it and the call of [`UPDATE`]: `mov rcx, rdi; mov [rsi+114h], ebp`.
const NOTE: [u8; 9] = [0x48, 0x89, 0xF9, 0x89, 0xAE, 0x14, 0x01, 0x00, 0x00];
const UPDATE_SITE: usize = SITE + CALL.len() + NOTE.len();
/// Behind the mixing of the pedals: `vmovss xmm6, [r15]`.
const AFTER_PEDALS: usize = 0x381_FF77;
const AFTER_PEDALS_ENTRY: [u8; 5] = [0xC4, 0xC1, 0x7A, 0x10, 0x37];

/// Pulled as far as this, the trigger is past the notch.
const PAST_THE_NOTCH: f32 = 0.88;

fn fits(size: usize) -> bool {
    let called = [ASKED.rva, VEHICLES_SLOT.rva, SET_FLAG.rva, UPDATE.rva, HAS_DRIVER.rva, IS_PLAYERS.rva];
    called.iter().chain(&[UPDATE_SITE + CALL.len(), AFTER_PEDALS + AFTER_PEDALS_ENTRY.len()]).all(|&rva| rva < size)
}

/// Compares the routine's code, then takes the call.
///
/// # Safety
/// The program is mapped at `base`, `size` bytes of it, and none of it runs yet.
pub(crate) unsafe fn install(base: usize, size: usize) -> Result<(), String> {
    if base == 0 || at(0) != base || !fits(size) {
        return Err("another program".into());
    }
    // SAFETY: both places are in the program, as `fits` says.
    let (after, code) = unsafe {
        (
            std::slice::from_raw_parts(at(AFTER_PEDALS) as *const u8, AFTER_PEDALS_ENTRY.len()),
            std::slice::from_raw_parts(at(SITE + CALL.len()) as *const u8, NOTE.len() + CALL.len()),
        )
    };
    let update = leonida_native_loader::callhook::is_call_to(&code[NOTE.len()..], at(UPDATE_SITE), at(UPDATE.rva));
    if !code.starts_with(&NOTE) || after != AFTER_PEDALS_ENTRY || !update {
        return Err("the driving routine is not the one known".into());
    }
    // SAFETY: the caller's promise; the call's own bytes are compared before they are replaced.
    unsafe { leonida_native_loader::call_site(at(SITE), &CALL, stub as *const () as usize) }.map_err(|e| e.to_string())
}

/// The routine's pedals, as [`stub`] lays them down: where the gas and the brake are kept (R15, R14, RBX), and what the player presses (XMM7, XMM6).
#[repr(C)]
struct Pedals {
    gas: *mut f32,
    brake: *const f32,
    brake_out: *mut f32,
    throttle: f32,
    braking: f32,
}

/// Goes back behind the call, or on where [`drive`] says, with the controls in RCX as [`UPDATE`] wants them.
#[unsafe(naked)]
extern "system" fn stub() {
    core::arch::naked_asm!(
        // (Room for the callee's four, the pedals, and eight bytes that keep the stack in line.)
        "sub rsp, 0x48",
        "mov [rsp + 0x20], r15",
        "mov [rsp + 0x28], r14",
        "mov [rsp + 0x30], rbx",
        "movss [rsp + 0x38], xmm7",
        "movss [rsp + 0x3c], xmm6",
        "mov rcx, rsi",
        "mov rdx, rdi",
        "lea r8, [rsp + 0x20]",
        "call {drive}",
        "add rsp, 0x48",
        "test rax, rax",
        "jnz 2f",
        "ret",
        "2:",
        "add rsp, 8",
        "mov rcx, rdi",
        "jmp rax",
        drive = sym drive,
    )
}

/// No further than the notch, and no brake. (What is no number is neither.)
fn within_the_notch(throttle: f32, braking: f32) -> bool {
    throttle < PAST_THE_NOTCH && braking <= 0.0
}

/// Off until it is chosen: a light pull would otherwise hold every car to the limit.
fn wanted(throttle: f32, braking: f32) -> bool {
    within_the_notch(throttle, braking) && options::chosen(ControllerOption::SpeedLimiter) == Some(1.0) && haptics::dualsense_in_use() && playstation::enabled()
}

/// Where the routine goes on in this frame. 0: behind the call, as ever. [`UPDATE_SITE`]: past the note, for the title takes the last one back 1.75 s
/// after it, and a new one at each frame would make it wait for ever. [`AFTER_PEDALS`]: the pedals are done here.
unsafe extern "system" fn drive(state: usize, controls: usize, pedals: &Pedals) -> usize {
    // SAFETY: the routine's own objects, which it reads at these places itself, and the title's functions on its thread.
    unsafe {
        ASKED.get()();
        if !wanted(pedals.throttle, pedals.braking) || *((state + 0x28) as *const u8) != 0 {
            return 0;
        }
        let driving = *((state + 8) as *const usize);
        if driving == 0 || *((driving + 0x14D) as *const u8) != 1 {
            return 0;
        }
        let vehicle = vehicle_of(driving);
        if vehicle == 0 {
            return 0;
        }
        let slot = VEHICLES_SLOT.get()(*((vehicle + 0x9C) as *const u32));
        if slot != 0 && *((slot + 0x12) as *const u8) & 0x10 != 0 {
            return 0;
        }
        let then = goes_on(*((state + 0x114) as *const u32));
        if then == AFTER_PEDALS {
            SET_FLAG.get()(controls, 0x20, 1);
            UPDATE.get()(controls);
            press(driving, controls, pedals);
        }
        at(then)
    }
}

/// By the note of when the limiter was last not wanted; 0: the title took it back.
fn goes_on(note: u32) -> usize {
    if note == 0 { AFTER_PEDALS } else { UPDATE_SITE }
}

/// # Safety
/// `driving` is the title's own.
unsafe fn vehicle_of(driving: usize) -> usize {
    // SAFETY: the caller's promise. (The title keeps four bits of its own in the pointer.)
    unsafe { *((driving + 8) as *const usize) & !0xF }
}

/// The limiter's gas, no more than the player's where the title says so. The brake stays the player's: the title's own mixing would brake as soon as a
/// slower road begins.
///
/// # Safety
/// As [`drive`], after [`UPDATE`].
unsafe fn press(driving: usize, controls: usize, pedals: &Pedals) {
    // SAFETY: the caller's promise.
    unsafe {
        if *((controls + 0x44) as *const u8) != 1 {
            return;
        }
        let gas = *((controls + 0x38) as *const f32);
        let at_most_the_players = *((controls + 0x204) as *const u32) & 0x2_0004 == 0 && {
            let vehicle = vehicle_of(driving);
            HAS_DRIVER.get()(vehicle, 0) == 0 || IS_PLAYERS.get()(*((vehicle + 0x9C) as *const u32), 0) != 0
        };
        *pedals.gas = if at_most_the_players && pedals.throttle < gas { pedals.throttle } else { gas };
        *pedals.brake_out = *pedals.brake;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pad::{LastInput, note_input};

    #[test]
    fn a_program_too_short_is_another_one() {
        assert!(!fits(VEHICLES_SLOT.rva) && fits(VEHICLES_SLOT.rva + 1));
    }

    #[test]
    fn the_whole_trigger_or_the_brake_goes_before_it() {
        assert!([0.0, 0.7, 0.879].iter().all(|&throttle| within_the_notch(throttle, 0.0)));
        assert!([(0.88, 0.0), (0.7, 0.01), (f32::NAN, 0.0), (0.7, f32::NAN)].iter().all(|&(throttle, braking)| !within_the_notch(throttle, braking)));
        // While the title has not taken its note back, no new one is made.
        assert_eq!((goes_on(4200), goes_on(0)), (UPDATE_SITE, AFTER_PEDALS));
    }

    #[test]
    fn a_slower_road_takes_gas_away_and_does_not_brake() {
        let mut controls = [0u32; 0x208 / 4];
        // (The pedals as they are: no vehicle is asked for.)
        controls[0x204 / 4] = 4;
        let (mut gas, mut out) = (0.7, -1.0);
        // (Its gas, its brake and the player's brake; then what is pressed.)
        for (ready, limiters, its_brake, brake, then) in
            [(1, 0.6f32, 0.0f32, 0.0, (0.6, 0.0)), (1, 0.0, 0.8, 0.0, (0.0, 0.0)), (1, 0.0, 0.8, 0.2, (0.0, 0.2)), (0, 0.5, 0.0, 0.0, (0.0, 0.2))]
        {
            let pedals = Pedals { gas: &raw mut gas, brake: &raw const brake, brake_out: &raw mut out, throttle: 0.7, braking: 0.0 };
            controls[0x44 / 4] = ready;
            controls[0x38 / 4] = limiters.to_bits();
            controls[0x3C / 4] = its_brake.to_bits();
            // SAFETY: the list has all that is read, and nothing else is with that flag.
            unsafe { press(0, controls.as_ptr() as usize, &pedals) };
            assert_eq!((gas, out), then);
        }
    }

    #[test]
    fn without_the_triggers_there_is_no_limiter() {
        let this = concat!(module_path!(), "::without_the_triggers_there_is_no_limiter");
        if !crate::alone(this, &[("LEONIDA_NATIVE_DS_TRIGGERS", &"0")]) {
            return;
        }
        haptics::dualsense_open(true);
        note_input(LastInput::PlayStationPad);
        assert!(crate::dualsense::say("ds_speed_limiter", "1"));
        assert!(!wanted(0.2, 0.0));
    }

    #[test]
    fn it_is_for_the_dualsense_in_use_once_turned_on() {
        let this = concat!(module_path!(), "::it_is_for_the_dualsense_in_use_once_turned_on");
        if !crate::alone(this, &[("LEONIDA_NATIVE_DS_TRIGGERS", &"1")]) {
            return;
        }
        note_input(LastInput::PlayStationPad);
        haptics::dualsense_open(true);
        assert!(!wanted(0.2, 0.0), "nobody chose it");
        assert!(crate::dualsense::say("ds_speed_limiter", "1"));
        haptics::dualsense_open(false);
        assert!(!wanted(0.2, 0.0), "none is open");
        haptics::dualsense_open(true);
        assert!(wanted(0.2, 0.0));
        // (A light pull may be too little to be seen as the pad's.)
        note_input(LastInput::KeyboardMouse);
        assert!(wanted(0.2, 0.0));
        note_input(LastInput::Pad);
        assert!(!wanted(0.2, 0.0), "another pad is played with");
        note_input(LastInput::PlayStationPad);
        assert!(crate::dualsense::say("ds_speed_limiter", "0"));
        assert!(!wanted(0.2, 0.0));
        assert!(crate::dualsense::say("ds_speed_limiter", "1"));
        assert!(wanted(0.2, 0.0));
        haptics::dualsense_open(false);
        assert!(!wanted(0.2, 0.0));
    }
}
