//! Numbers of a script that follow the frame time (`LEONIDA_SCRIPT_TIME`).
//!
//! The title runs every script once a frame, and its scripts were made at 30 frames a second: one that waits for ten of its own updates
//! waits a third of a second there, and a twelfth of one at 120. Here such a number is worked out anew each frame, so that the wait, the
//! step or the reaction takes the time it takes on the console. At 30 frames a second each is the script's own number.
//!
//! The interpreter goes to the code of an instruction by a table of addresses, and two of the instructions it has are in no script. They
//! are ours: each puts one of [`SLOTS`] on the script's stack, as the title's own instruction of the same length does with a number out of
//! the script's code. A row of [`super::rows`] writes that instruction over the title's; [`NUMBERS`] says what the slot stands for. Until
//! a first row is written both do what the title has there.
//!
//! The places and the numbers are from a GPL-3.0-or-later port (README).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

use leonida_core::title_code::Code;
use leonida_game::hooks::CallSite;

/// The title's one call that runs all scripts for a frame: `run(flag)`.
const RUNS: CallSite = CallSite { rva: 0x29E_D097, target: 0x3DE_C110 };
/// The frame's time in seconds (`f32`), and the instruction that reads it.
const STEP: usize = 0xA94_3774;
const STEP_READ: (usize, Code) = (0x14_12F0, Code::new(6, 0xf5c5_5902_e7ca_fee5));
/// The interpreter's table of its instructions' code, and the instruction that takes its address.
const TABLE: usize = 0x655_3900;
const TABLE_READ: (usize, Code) = (0x3DE_25D7, Code::new(7, 0x71ef_1674_7ec2_de27));

/// An instruction of the interpreter's that no script has.
struct Spare {
    /// Its place in the table.
    number: usize,
    /// The title's code for it.
    own: (usize, Code),
    /// Where the interpreter goes on after a number was put on the stack.
    next: (usize, Code),
}

/// Of three bytes, whose number is 64 bits wide, and of six, whose number is 32.
const SPARES: [Spare; 2] = [
    Spare {
        number: 264,
        own: (0x3DE_365D, Code::new(7, 0xa8e1_7581_0ee2_25ac)),
        next: (0x3DE_263C, Code::new(8, 0x6bf6_5a52_01ba_b4c7)),
    },
    Spare {
        number: 411,
        own: (0x3DE_3EC1, Code::new(9, 0xce0a_c417_ee50_23f4)),
        next: (0x3DE_6FB7, Code::new(10, 0x2481_514f_5e6b_5d57)),
    },
];
/// How a script's code begins them; the byte behind names the slot.
const WRITTEN_AS: [(usize, [u8; 2]); 2] = [(3, [0xE8, 0x5E]), (6, [0xEF, 0x4D])];

/// How a number follows the frame time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// What a count of updates is compared with: as many of the last frames as fill the same time. (A slow frame is one long frame of the
    /// wait, not the end of it.)
    Count,
    /// The same where the script looks for the very number: it moves only when it is off by more than an eighth, so that the count does
    /// not step over it.
    Mark,
    /// Added or taken off in each update.
    Step,
    /// The share of the way to a goal that each update goes.
    Share,
    /// What each update multiplies by.
    Power,
    /// A length of time each update divides by: a shorter update divides by a longer one. (Right while that share stays small.)
    Span,
}

use Rule::*;

/// A slot: its number, the byte a script's code has for it (the title scrambles the operand), its rule, and the script's own number.
struct Number(u8, u8, Rule, f32);

const NUMBERS: &[Number] = &[
    Number(0, 0x85, Count, 10.0),
    Number(1, 0xe0, Count, 100.0),
    Number(2, 0x4f, Count, 50.0),
    Number(3, 0xaa, Step, 0.001),
    Number(4, 0x11, Step, 0.002),
    Number(5, 0x7c, Step, 0.0025),
    Number(6, 0xdb, Step, 0.003),
    Number(7, 0x46, Step, 0.0035),
    Number(8, 0xad, Step, 0.004),
    Number(12, 0x39, Mark, 100.0),
    Number(13, 0xa4, Mark, 200.0),
    Number(14, 0x03, Mark, 300.0),
    Number(15, 0x6e, Count, 300.0),
    Number(16, 0xd5, Count, 500.0),
    Number(17, 0x30, Count, 180.0),
    Number(21, 0xcc, Mark, 45.0),
    Number(22, 0x2b, Mark, 15.0),
    Number(23, 0x96, Count, 15.0),
    Number(24, 0xfd, Count, 21.0),
    Number(25, 0x58, Count, 30.0),
    Number(26, 0xc7, Step, 0.03),
    Number(27, 0x22, Power, 0.8),
    Number(28, 0x89, Share, 0.125),
    Number(29, 0xf4, Share, 0.025),
    Number(30, 0x53, Share, 0.0125),
    Number(31, 0xbe, Share, 0.0325),
    Number(32, 0x25, Share, 0.1),
    Number(33, 0x80, Step, 0.3),
    Number(34, 0xef, Step, 0.025),
    Number(35, 0x4a, Share, 0.05),
    Number(36, 0xb1, Share, 0.15),
    Number(37, 0x1c, Share, 0.2),
    Number(38, 0x7b, Share, 0.25),
    Number(39, 0xe6, Step, 0.05),
    Number(40, 0x4d, Power, 1.1),
    Number(44, 0xd9, Step, 0.15),
    Number(45, 0x44, Step, 0.25),
    Number(46, 0xa3, Step, 0.01),
    Number(47, 0x0e, Share, 0.0005),
    Number(48, 0x75, Share, 0.01),
    Number(49, 0xd0, Step, 0.015),
    Number(50, 0x3f, Step, 0.08),
    Number(51, 0x9a, Step, 0.75),
    Number(52, 0x01, Step, 5.0),
    Number(54, 0xcb, Span, 6500.0),
];

/// The time of a frame on the console.
const CONSOLE_STEP: f64 = 1.0 / 30.0;
/// This near to it the script's own number stands.
const SAME: f64 = 0.01;
/// The frames the clock remembers: the longest wait (500 updates, 16.7 s) up to 490 frames a second.
const FRAMES: usize = 8192;

impl Rule {
    /// The 32 bits the script itself has.
    fn own(self, number: f32) -> u32 {
        match self {
            Count | Mark => number as u32,
            Step | Share | Power | Span => number.to_bits(),
        }
    }

    /// The 32 bits for this frame, where the last one had `before`.
    fn now(self, number: f32, before: u32, clock: &Clock) -> u32 {
        let own = f64::from(number);
        let count = || {
            let frames = clock.frames(own * CONSOLE_STEP);
            if (f64::from(frames) - own).abs() <= own * SAME { number as u32 } else { frames }
        };
        let frames = clock.step / CONSOLE_STEP;
        let value = match self {
            Count => return count(),
            Mark => {
                let now = count();
                return if now.abs_diff(before) > before / 8 { now } else { before };
            }
            _ if (frames - 1.0).abs() <= SAME => own,
            Step => own * frames,
            Share => 1.0 - (1.0 - own).powf(frames),
            Power => own.powf(frames),
            // (The title's shortest frame is 1/3000 s, a hundredth of the console's: nothing shorter makes the length infinite.)
            Span => own / frames.max(0.01),
        };
        (value as f32).to_bits()
    }
}

/// The time of the last frames in which the scripts ran.
struct Clock {
    /// When each ended, in seconds: a ring, the newest at `head`.
    ends: Vec<f64>,
    head: usize,
    step: f64,
}

impl Clock {
    /// As if there had been 30 frames a second so far.
    fn new() -> Self {
        let ends = (0..FRAMES).map(|i| (i as f64 - (FRAMES - 1) as f64) * CONSOLE_STEP).collect();
        Clock { ends, head: FRAMES - 1, step: CONSOLE_STEP }
    }

    /// A frame of `step` seconds. The title keeps it between 1/3000 and 1/15; what cannot be one is left out.
    fn add(&mut self, step: f32) {
        if !(step > 0.0 && step < 1.0) {
            return;
        }
        self.step = f64::from(step);
        let end = self.ends[self.head] + self.step;
        self.head = (self.head + 1) % FRAMES;
        self.ends[self.head] = end;
    }

    /// What the last `count` frames took.
    fn time(&self, count: usize) -> f64 {
        self.ends[self.head] - self.ends[(self.head + FRAMES - count) % FRAMES]
    }

    /// How many of the last frames come nearest to `seconds`; one at least.
    fn frames(&self, seconds: f64) -> u32 {
        let enough = seconds - self.step / 2.0;
        let (mut low, mut high) = (1, FRAMES - 1);
        while low < high {
            let middle = (low + high) / 2;
            if self.time(middle) >= enough { high = middle } else { low = middle + 1 }
        }
        low as u32
    }
}

/// Each slot's number for this frame. (A script names one by a byte: a read is always inside.)
static SLOTS: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];
/// The slots the scripts loaded so far read, a bit each.
static READ: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Whether any script has one of the two instructions.
static ANY: AtomicU32 = AtomicU32::new(0);
/// The title's code for each of the two, and where it goes on after ours.
static OWN_OF_3: AtomicUsize = AtomicUsize::new(0);
static OWN_OF_6: AtomicUsize = AtomicUsize::new(0);
static NEXT_OF_3: AtomicUsize = AtomicUsize::new(0);
static NEXT_OF_6: AtomicUsize = AtomicUsize::new(0);
/// The function [`RUNS`] calls, and where the frame's time is.
static RUN: AtomicUsize = AtomicUsize::new(0);
static STEP_AT: AtomicUsize = AtomicUsize::new(0);
static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);

/// The instruction of three bytes. The interpreter jumps here with the slot at `[rsp+30h]` and, in `r13`, where the end of the script's
/// stack is kept. `rax`, `rcx` and the flags are free; the rest is the interpreter's.
#[unsafe(naked)]
extern "system" fn number_of_3() {
    core::arch::naked_asm!(
        "cmp dword ptr [rip + {any}], 0",
        "je 2f",
        "movzx eax, byte ptr [rsp + 0x30]",
        "lea rcx, [rip + {slots}]",
        "mov eax, dword ptr [rcx + rax*4]",
        "mov rcx, qword ptr [r13]",
        "mov qword ptr [rcx], rax",
        "add qword ptr [r13], 8",
        "jmp qword ptr [rip + {next}]",
        "2:",
        "jmp qword ptr [rip + {own}]",
        any = sym ANY,
        slots = sym SLOTS,
        next = sym NEXT_OF_3,
        own = sym OWN_OF_3,
    )
}

/// The instruction of six bytes: the same, 32 bits wide. (The title's code it goes on with moves the stack's end.)
#[unsafe(naked)]
extern "system" fn number_of_6() {
    core::arch::naked_asm!(
        "cmp dword ptr [rip + {any}], 0",
        "je 2f",
        "movzx eax, byte ptr [rsp + 0x30]",
        "lea rcx, [rip + {slots}]",
        "mov eax, dword ptr [rcx + rax*4]",
        "mov rcx, qword ptr [r13]",
        "mov dword ptr [rcx], eax",
        "jmp qword ptr [rip + {next}]",
        "2:",
        "jmp qword ptr [rip + {own}]",
        any = sym ANY,
        slots = sym SLOTS,
        next = sym NEXT_OF_6,
        own = sym OWN_OF_6,
    )
}

type Run = unsafe extern "system" fn(u64) -> u64;

/// In place of the title's call of the function at [`RUN`].
///
/// # Safety
/// Called by the title only, with what that function takes.
unsafe extern "system" fn run(flag: u64) -> u64 {
    // SAFETY: a number in the title's data, by the compared instruction that reads it; written before the frame's work begins.
    let step = unsafe { (STEP_AT.load(Relaxed) as *const f32).read_volatile() };
    {
        let mut clock = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
        let clock = clock.get_or_insert_with(Clock::new);
        clock.add(step);
        fill(NUMBERS, clock);
    }
    // SAFETY: the function the call went to, compared as this was placed, with its own argument.
    unsafe { std::mem::transmute::<usize, Run>(RUN.load(Relaxed))(flag) }
}

/// This frame's number in each slot that is read.
fn fill(numbers: &[Number], clock: &Clock) {
    for Number(slot, _, rule, number) in numbers {
        if READ[usize::from(slot / 64)].load(Relaxed) >> (slot % 64) & 1 == 1 {
            let place = &SLOTS[usize::from(*slot)];
            place.store(rule.now(*number, place.load(Relaxed), clock), Relaxed);
        }
    }
}

/// The slot an instruction as [`super::rows`] has it reads.
fn slot(instruction: &[u8]) -> Option<&'static Number> {
    let ours = WRITTEN_AS.iter().any(|(length, code)| instruction.len() == *length && instruction.starts_with(code));
    NUMBERS.iter().find(|number| ours && number.1 == instruction[2])
}

/// A script is about to have these instructions written. (Until the next frame it reads its own numbers.)
pub(super) fn read_by(writes: &[(usize, &[u8])]) {
    for Number(slot, ..) in writes.iter().filter_map(|(_, instruction)| slot(instruction)) {
        READ[usize::from(slot / 64)].fetch_or(1 << (slot % 64), Relaxed);
    }
    ANY.store(1, Relaxed);
}

/// Compares every place with the image at `base`. Nothing is written.
///
/// # Safety
/// The build all this is for is mapped at `base`.
unsafe fn check(base: usize) -> Result<(), &'static str> {
    // SAFETY: mapped code of this image, by contract. (Of all places the first of these is the lowest.)
    let stands = |(rva, code): &(usize, Code)| unsafe { code.read(base + rva) }.is_some();
    let code = stands(&STEP_READ) && stands(&TABLE_READ) && SPARES.iter().all(|spare| stands(&spare.own) && stands(&spare.next));
    // SAFETY: as above.
    if !code || !unsafe { RUNS.stands(base) } {
        return Err("the title's code is not the one expected");
    }
    // SAFETY: the table, which the compared instruction names.
    let leads_to = |spare: &Spare| unsafe { ((base + TABLE) as *const usize).add(spare.number).read() };
    if SPARES.iter().any(|spare| leads_to(spare) != base + spare.own.0) {
        return Err("the interpreter's table is not the one expected");
    }
    Ok(())
}

/// Puts the clock and the two instructions into the image at `base`. On an error no script may be given one of them, and the title does
/// what it did.
///
/// # Safety
/// The build all this is for is mapped at `base` for good, and no title code runs yet.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    // SAFETY: by contract.
    unsafe { check(base) }?;
    for Number(slot, _, rule, number) in NUMBERS {
        SLOTS[usize::from(*slot)].store(rule.own(*number), Relaxed);
    }
    RUN.store(base + RUNS.target, Relaxed);
    STEP_AT.store(base + STEP, Relaxed);
    let ways = [(&OWN_OF_3, &NEXT_OF_3, number_of_3 as *const () as usize), (&OWN_OF_6, &NEXT_OF_6, number_of_6 as *const () as usize)];
    for (spare, (own, next, _)) in SPARES.iter().zip(&ways) {
        own.store(base + spare.own.0, Relaxed);
        next.store(base + spare.next.0, Relaxed);
    }
    // SAFETY: a direct call of this exact image, whose stand-in takes and gives back what the function it named does.
    unsafe { leonida_loader::call_site(base + RUNS.rva, &RUNS.bytes(), run as *const () as usize) }.map_err(|e| e.to_string())?;
    for (spare, (_, _, ours)) in SPARES.iter().zip(&ways) {
        let was = (base + spare.own.0).to_le_bytes();
        // SAFETY: an address in the title's table, just compared; ours goes on in the interpreter as the title's does.
        unsafe { leonida_loader::patch(base + TABLE + spare.number * 8, &was, &ours.to_le_bytes()) }.map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    /// The slots and the ways on are the process's: one test at a time.
    static ONE: Mutex<()> = Mutex::new(());

    fn after(rate: f64, frames: usize) -> Clock {
        let mut clock = Clock::new();
        (0..frames).for_each(|_| clock.add((1.0 / rate) as f32));
        clock
    }

    #[test]
    fn at_30_frames_a_second_each_is_the_scripts_own_number() {
        // (The title's limit keeps a frame a little longer than the exact time.)
        for rate in [30.0, 29.95] {
            for frames in [0, 1, 7, 600, 20_000] {
                let clock = after(rate, frames);
                for Number(slot, _, rule, number) in NUMBERS {
                    let own = rule.own(*number);
                    assert_eq!(rule.now(*number, own, &clock), own, "slot {slot} at {rate} after {frames}");
                }
            }
        }
    }

    #[test]
    fn a_wait_is_as_long_at_every_rate() {
        for (rate, ten, hundred) in [(15.0, 5, 50), (30.0, 10, 100), (60.0, 20, 200), (120.0, 40, 400), (240.0, 80, 800)] {
            let clock = after(rate, 9000);
            assert_eq!([Count.now(10.0, 0, &clock), Count.now(100.0, 0, &clock)], [ten, hundred], "{rate}");
        }
        // One slow frame at 120 a second is one long frame of the wait.
        let mut clock = after(120.0, 1000);
        clock.add(1.0 / 15.0);
        (0..10).for_each(|_| clock.add(1.0 / 120.0));
        assert_eq!(Count.now(10.0, 0, &clock), 33);
        // What is no frame's time changes nothing.
        let mut clock = after(120.0, 1000);
        [0.0, -1.0, f32::NAN, f32::INFINITY, 1.0].into_iter().for_each(|step| clock.add(step));
        assert_eq!(Count.now(10.0, 0, &clock), 40);
    }

    #[test]
    fn a_number_looked_for_stands_still_while_the_rate_wavers() {
        let clock = after(120.0, 1000);
        assert_eq!([20, 76, 72, 71].map(|before| Mark.now(20.0, before, &clock)), [80, 76, 72, 80]);
    }

    #[test]
    fn steps_shares_and_factors_come_to_the_same_in_a_second() {
        for rate in [20.0f64, 60.0, 120.0, 240.0] {
            let clock = after(rate, 10);
            let now = |rule: Rule, number| f64::from(f32::from_bits(rule.now(number, 0, &clock)));
            let (mut sum, mut left, mut speed) = (0.0f64, 1.0f64, 1.0f64);
            for _ in 0..rate as usize {
                sum += now(Step, 0.03);
                left *= 1.0 - now(Share, 0.125);
                speed *= now(Power, 0.8);
            }
            assert!((sum - 0.9).abs() < 1e-4, "{rate}: {sum}");
            assert!((left / 0.875f64.powi(30) - 1.0).abs() < 1e-3, "{rate}: {left}");
            assert!((speed / 0.8f64.powi(30) - 1.0).abs() < 1e-3, "{rate}: {speed}");
        }
    }

    #[test]
    fn a_step_of_the_later_slots_is_halved_at_twice_the_rate() {
        let clock = after(60.0, 10);
        for (slot, own) in [(44, 0.15f32), (45, 0.25), (46, 0.01), (49, 0.015), (50, 0.08), (51, 0.75), (52, 5.0)] {
            let Number(_, _, rule, number) = NUMBERS.iter().find(|number| number.0 == slot).expect("a slot");
            assert_eq!((*rule, *number), (Step, own), "slot {slot}");
            let now = f32::from_bits(rule.now(*number, 0, &clock));
            assert!((now / (own / 2.0) - 1.0).abs() < 1e-4, "slot {slot}: {now}");
        }
    }

    #[test]
    fn a_span_grows_as_the_frames_get_shorter() {
        let Number(_, _, rule, number) = NUMBERS.iter().find(|number| number.0 == 54).expect("a slot");
        for (rate, span) in [(15.0, 3250.0), (30.0, 6500.0), (60.0, 13_000.0), (120.0, 26_000.0), (1e9, 650_000.0)] {
            let now = f32::from_bits(rule.now(*number, 0, &after(rate, 10)));
            assert!((now / span - 1.0).abs() < 1e-4, "{rate}: {now}");
        }
    }

    #[test]
    fn every_instruction_of_the_rows_has_its_slot_and_every_slot_its_instruction() {
        let mut read: Vec<u8> = Vec::new();
        for row in super::super::rows::ROWS.iter().filter(|row| row.repair == super::super::Repair::Time) {
            for (at, instruction) in row.writes {
                read.push(slot(instruction).unwrap_or_else(|| panic!("{:#x} at {at:#x}", row.script)).0);
            }
        }
        read.sort_unstable();
        read.dedup();
        assert_eq!(read, NUMBERS.iter().map(|number| number.0).collect::<Vec<_>>());
        let mut bytes: Vec<u8> = NUMBERS.iter().map(|number| number.1).collect();
        bytes.sort_unstable();
        bytes.dedup();
        assert_eq!(bytes.len(), NUMBERS.len(), "one byte for two slots");
        for Number(slot, _, rule, number) in NUMBERS {
            let sound = match rule {
                Count | Mark => (1.0..=500.0).contains(number) && number.fract() == 0.0,
                Step => *number != 0.0,
                Share => *number > 0.0 && *number < 1.0,
                Power | Span => *number > 0.0,
            };
            assert!(sound && number.is_finite(), "slot {slot}");
        }
        assert!(slot(&[0xE8, 0x5E]).is_none() && slot(&[0, 0, NUMBERS[0].1]).is_none());
    }

    #[test]
    fn only_what_a_loaded_script_reads_is_worked_out() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let numbers = [Number(200, 0, Count, 10.0), Number(201, 0, Count, 10.0)];
        [200, 201].iter().for_each(|slot: &usize| SLOTS[*slot].store(10, Relaxed));
        READ[201 / 64].fetch_or(1 << (201 % 64), Relaxed);
        fill(&numbers, &after(120.0, 1000));
        assert_eq!([200, 201].map(|slot: usize| SLOTS[slot].load(Relaxed)), [10, 40]);
    }

    /// Runs one of ours as the interpreter does: a jump, the operand at `[rsp+30h]`, `r13` where the stack's end is kept. The way on comes
    /// back with 1, the title's own code with 2.
    #[unsafe(naked)]
    extern "system" fn interpret(_code: usize, _operand: u64, _end: *mut *mut u64) -> u32 {
        core::arch::naked_asm!(
            "push r13",
            "sub rsp, 0x40",
            "mov qword ptr [rsp + 0x30], rdx",
            "mov r13, r8",
            "lea rax, [rip + 2f]",
            "mov qword ptr [rip + {next_3}], rax",
            "mov qword ptr [rip + {next_6}], rax",
            "lea rax, [rip + 3f]",
            "mov qword ptr [rip + {own_3}], rax",
            "mov qword ptr [rip + {own_6}], rax",
            "jmp rcx",
            "2:",
            "mov eax, 1",
            "jmp 4f",
            "3:",
            "mov eax, 2",
            "4:",
            "add rsp, 0x40",
            "pop r13",
            "ret",
            next_3 = sym NEXT_OF_3,
            next_6 = sym NEXT_OF_6,
            own_3 = sym OWN_OF_3,
            own_6 = sym OWN_OF_6,
        )
    }

    #[test]
    fn the_two_instructions_put_their_slot_on_the_stack_once_a_script_has_them() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        const FULL: u64 = 0xAAAA_AAAA_AAAA_AAAA;
        SLOTS[250].store(0x8123_4567, Relaxed);
        let run = |code: extern "system" fn()| {
            let mut stack = [FULL; 4];
            let start = &raw mut stack[1];
            let mut end = start;
            // (Behind the operand are the next instruction's bytes.)
            let way = interpret(code as *const () as usize, 0xFFFF_FFFF_FFFF_FF00 | 250, &mut end);
            // SAFETY: both point into `stack`.
            (way, stack, unsafe { end.offset_from(start) })
        };
        let any = ANY.swap(0, Relaxed);
        for code in [number_of_3, number_of_6] {
            assert_eq!(run(code), (2, [FULL; 4], 0), "no script has it: the title's own");
        }
        ANY.store(1, Relaxed);
        assert_eq!(run(number_of_3), (1, [FULL, 0x8123_4567, FULL, FULL], 1), "64 bits, and the stack's end moves");
        assert_eq!(run(number_of_6), (1, [FULL, 0xAAAA_AAAA_8123_4567, FULL, FULL], 0), "32 bits, the title moves the end");
        ANY.store(any, Relaxed);
    }

    /// Over the code of the player's own copy, at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn it_goes_in_whole_or_not_at_all() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        const SIZE: usize = STEP + 0x1000;
        // SAFETY: a fresh allocation of the test's, all zero.
        let base = unsafe { VirtualAlloc(std::ptr::null(), SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        // SAFETY: inside the allocation.
        let put = |rva: usize, bytes: &[u8]| unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + rva) as *mut u8, bytes.len()) };
        // SAFETY: as above.
        let word = |rva: usize| unsafe { ((base + rva) as *const usize).read_unaligned() };
        let entry = |spare: &Spare| TABLE + spare.number * 8;
        // SAFETY: the allocation, which holds every place.
        let place = || unsafe { install(base) };
        assert!(place().is_err(), "no code at all");
        let codes = [&STEP_READ, &TABLE_READ].into_iter().chain(SPARES.iter().flat_map(|spare| [&spare.own, &spare.next]));
        for (rva, code) in codes {
            put(*rva, leonida_core::title_code::in_file(&file, *rva, code.length()).expect("in the file"));
        }
        put(RUNS.rva, leonida_core::title_code::in_file(&file, RUNS.rva, 5).expect("in the file"));
        assert!(place().unwrap_err().contains("table"));
        assert_eq!(word(RUNS.rva) as u32, u32::from_le_bytes(RUNS.bytes()[..4].try_into().unwrap()), "nothing was written");
        for spare in &SPARES {
            // (As the file has it: for the address the title asks to be mapped at.)
            let there = leonida_core::title_code::in_file(&file, entry(spare), 8).expect("in the file");
            assert_eq!(u64::from_le_bytes(there.try_into().unwrap()), 0x1_4000_0000 + spare.own.0 as u64);
            put(entry(spare), &(base + spare.own.0).to_le_bytes());
        }
        place().expect("installed");
        assert_eq!(word(entry(&SPARES[0])), number_of_3 as *const () as usize);
        assert_eq!(word(entry(&SPARES[1])), number_of_6 as *const () as usize);
        assert_ne!(word(RUNS.rva) as u32, u32::from_le_bytes(RUNS.bytes()[..4].try_into().unwrap()));
        assert_eq!(OWN_OF_3.load(Relaxed), base + 0x3DE_365D);
        assert_eq!(NEXT_OF_6.load(Relaxed), base + 0x3DE_6FB7);
        for Number(slot, _, rule, number) in NUMBERS {
            assert_eq!(SLOTS[usize::from(*slot)].load(Relaxed), rule.own(*number), "slot {slot}");
        }
        // SAFETY: the allocation made above; nothing runs in it.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }
}
