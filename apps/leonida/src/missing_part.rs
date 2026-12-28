//! A deadly hit on somebody who lacks the part that remembers it is left out (`leonida_game::hooks::MissingPart`,
//! `LEONIDA_MISSING_PART`).
//!
//! What the title knows of an object is in parts, each looked up by the object's number. The function that deals a hit
//! nobody survives needs the part that keeps who hit last. It looks for it, asks for it to be made where it is not
//! there, and looks again; the second answer is used without a look. The request can be turned down: the answer is none
//! then, and the title died with `0xc0000005`, reading 0x520, at title+0x2b83478. One of the callers, work that was put
//! off, does the same for itself just before and writes to the part (at 0x14).
//!
//! Both now begin with the title's own question: the part is looked up, asked for the same way where it is missing, and
//! looked up again. Without one the function is left out: the object is not hurt this time. Neither returns anything, and
//! what the callers hand over they have made themselves and take apart themselves.
//!
//! On by default: it only acts where the title would end. `LEONIDA_MISSING_PART=0` (or `off`) leaves the title's code.
//! Nothing is placed unless the code the table names is there.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::MissingPart;

/// The two functions as they were.
static HIT: AtomicUsize = AtomicUsize::new(0);
static PUT_OFF: AtomicUsize = AtomicUsize::new(0);
/// The title's look-up and its request, and where it keeps what the request is made to.
static PART: AtomicUsize = AtomicUsize::new(0);
static ASK: AtomicUsize = AtomicUsize::new(0);
static MAKER: AtomicUsize = AtomicUsize::new(0);
/// Calls left out.
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

/// `(object, flag, hit)`, no result.
type Hit = unsafe extern "system" fn(*const u8, u8, *mut u8);
/// `(what was kept for it)`, no result: the object comes first in it.
type PutOff = unsafe extern "system" fn(*const *const u8);
/// `(number) -> the part`, or null.
type Part = unsafe extern "system" fn(u32) -> *const u8;
/// `(maker, object, kind, part, 1, 1, 1, 1, 5)`, no result.
type Ask = unsafe extern "system" fn(*const u8, *const u8, u32, u32, u8, u8, u8, u8, i32);

/// Offsets in an object: its number, its kind (16 bits).
const NUMBER_AT: usize = 0x9C;
const KIND_AT: usize = 0xC0;
/// The part's own number in a request.
const THE_PART: u32 = 0x15;

/// Whether `object` has the part, which is asked for once if it is not there.
///
/// # Safety
/// `object` is one of the title's, and [`place`] has set what is called here.
unsafe fn has_part(object: *const u8) -> bool {
    // SAFETY: the title's functions with their signatures, called as the title calls them at this very point; the number is
    // read again after the request, as there.
    unsafe {
        let part = std::mem::transmute::<usize, Part>(PART.load(Ordering::Relaxed));
        let there = || !part(object.add(NUMBER_AT).cast::<u32>().read()).is_null();
        if there() {
            return true;
        }
        let ask = std::mem::transmute::<usize, Ask>(ASK.load(Ordering::Relaxed));
        let maker = (MAKER.load(Ordering::Relaxed) as *const *const u8).read_volatile();
        ask(
            maker,
            object,
            u32::from(object.add(KIND_AT).cast::<u16>().read()),
            THE_PART,
            1,
            1,
            1,
            1,
            5,
        );
        there()
    }
}

fn left_out() {
    let n = LEFT_OUT.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!(
            "missing part: a deadly hit was left out, on an object without the part that remembers it, which the title dies \
             of; {n} so far (LEONIDA_MISSING_PART)"
        );
    }
}

/// In place of the hit.
///
/// # Safety
/// Called by the title only, with the arguments of the function it stands for.
unsafe extern "system" fn hit(object: *const u8, flag: u8, what: *mut u8) {
    // SAFETY: by the contract.
    if !unsafe { has_part(object) } {
        return left_out();
    }
    // SAFETY: the function as it was, stored before the hook could be reached; its arguments as the title gave them.
    unsafe { std::mem::transmute::<usize, Hit>(HIT.load(Ordering::Acquire))(object, flag, what) }
}

/// In place of the work that was put off.
///
/// # Safety
/// As [`hit`].
unsafe extern "system" fn put_off(kept: *const *const u8) {
    // SAFETY: by the contract.
    if !unsafe { has_part(kept.read()) } {
        return left_out();
    }
    // SAFETY: as in [`hit`].
    unsafe { std::mem::transmute::<usize, PutOff>(PUT_OFF.load(Ordering::Acquire))(kept) }
}

/// Guards both, or says what kept it from it.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &MissingPart, base: usize) -> Result<(), String> {
    let (at, distance) = table.maker.distance();
    // SAFETY: mapped code of this image, read before anything is written.
    let stands = unsafe {
        [table.hit, table.put_off, table.part, table.ask]
            .iter()
            .all(|f| f.stands(base))
            && ((base + at) as *const [u8; 4]).read_unaligned() == distance
    };
    if !stands {
        return Err("the title's code is not the one the table names".into());
    }
    PART.store(base + table.part.rva, Ordering::Relaxed);
    ASK.store(base + table.ask.rva, Ordering::Relaxed);
    MAKER.store(base + table.maker.at, Ordering::Relaxed);
    for (f, hook, original) in [
        (table.hit, hit as *const () as usize, &HIT),
        (table.put_off, put_off as *const () as usize, &PUT_OFF),
    ] {
        // SAFETY: a function of this exact image, compared first, with the hook's signature; no title code runs yet. (Each is
        // good without the other.)
        unsafe { leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, hook, original) }
            .map_err(|e| format!("title+{:#x} left as it is: {e}", f.rva))?;
    }
    Ok(())
}

/// Guards both in the image at `base` if there is a table for its build and the switch has not turned it off. Call before
/// the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_MISSING_PART") {
        tracing::info!("missing part: off (LEONIDA_MISSING_PART)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.missing_part) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!(
            "hook: a deadly hit is left out where the part that remembers it is missing (LEONIDA_MISSING_PART)"
        ),
        Err(e) => tracing::warn!("missing part: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    /// The made-up title: the number that has the part, whether a request makes it, and what was called.
    struct Title {
        has: Option<u32>,
        makes: bool,
        called: Vec<String>,
    }
    static TITLE: Mutex<Title> = Mutex::new(Title {
        has: None,
        makes: false,
        called: Vec::new(),
    });
    static MADE_BY: u64 = 7;

    unsafe extern "system" fn part_s(number: u32) -> *const u8 {
        let mut title = TITLE.lock().unwrap();
        title.called.push(format!("look {number}"));
        if title.has == Some(number) {
            (&raw const MADE_BY).cast()
        } else {
            std::ptr::null()
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe extern "system" fn ask_s(
        maker: *const u8,
        object: *const u8,
        kind: u32,
        part: u32,
        a: u8,
        b: u8,
        c: u8,
        d: u8,
        e: i32,
    ) {
        let mut title = TITLE.lock().unwrap();
        assert_eq!(maker, (&raw const MADE_BY).cast());
        title
            .called
            .push(format!("ask {kind:#x} {part:#x} {a}{b}{c}{d}{e}"));
        if title.makes {
            // SAFETY: the test's object.
            title.has = Some(unsafe { object.add(NUMBER_AT).cast::<u32>().read() });
        }
    }

    unsafe extern "system" fn hit_s(_: *const u8, flag: u8, what: *mut u8) {
        TITLE
            .lock()
            .unwrap()
            .called
            .push(format!("hit {flag} {}", what as usize));
    }

    unsafe extern "system" fn put_off_s(_: *const *const u8) {
        TITLE.lock().unwrap().called.push("put off".into());
    }

    /// Both functions: with the part, with one that is made when asked for, and without one for good.
    #[test]
    fn without_the_part_the_function_is_left_out() {
        let mut object = [0u32; 0x40];
        object[NUMBER_AT / 4] = 42;
        object[KIND_AT / 4] = 0xFFFF_0123; // (only 16 bits of it are the kind)
        let object = object.as_ptr().cast::<u8>();
        let maker = &raw const MADE_BY;
        PART.store(part_s as *const () as usize, Ordering::Relaxed);
        ASK.store(ask_s as *const () as usize, Ordering::Relaxed);
        MAKER.store(&raw const maker as usize, Ordering::Relaxed);
        HIT.store(hit_s as *const () as usize, Ordering::Release);
        PUT_OFF.store(put_off_s as *const () as usize, Ordering::Release);
        let asked = ["look 42", "ask 0x123 0x15 11115", "look 42"];
        for (has, makes, before, goes_on) in [
            (Some(42), false, &asked[..1], true),
            (None, true, &asked[..], true),
            (Some(41), false, &asked[..], false),
        ] {
            for (put_off_too, own) in [(false, "hit 1 99"), (true, "put off")] {
                *TITLE.lock().unwrap() = Title {
                    has,
                    makes,
                    called: Vec::new(),
                };
                let out = LEFT_OUT.load(Ordering::Relaxed);
                // SAFETY: the object above and the functions of this test.
                unsafe {
                    if put_off_too {
                        put_off(&object)
                    } else {
                        hit(object, 1, 99 as *mut u8)
                    }
                }
                let expected: Vec<&str> = before
                    .iter()
                    .copied()
                    .chain(goes_on.then_some(own))
                    .collect();
                assert_eq!(TITLE.lock().unwrap().called, expected);
                assert_eq!(LEFT_OUT.load(Ordering::Relaxed) - out, u64::from(!goes_on));
            }
        }
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: both functions ask what is asked
    /// here, look twice, and read the object where the offsets say.
    #[test]
    fn the_question_is_the_titles() {
        use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic};
        let t = leonida_game::hooks::hooks(BUILD)
            .and_then(|h| h.missing_part)
            .expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let decode = |rva: usize, len: usize| -> Vec<Instruction> {
            let there = leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
            Decoder::with_ip(64, there, rva as u64, DecoderOptions::NONE)
                .iter()
                .collect()
        };
        for (f, len) in [(t.hit, 1286), (t.put_off, 1047)] {
            let code = decode(f.rva, len);
            let end = (f.rva + f.entry.length()) as u64;
            assert!(code.iter().any(|i| i.ip() == end), "whole instructions");
            assert!(
                code.iter()
                    .take_while(|i| i.ip() < end)
                    .all(|i| i.mnemonic() == Mnemonic::Push)
            );
            assert!(
                code.iter()
                    .all(|i| !(f.rva as u64..end).contains(&i.near_branch64())),
                "nobody jumps into them"
            );
            let calls = |to: usize| {
                code.iter()
                    .filter(|i| i.mnemonic() == Mnemonic::Call && i.near_branch64() == to as u64)
                    .count()
            };
            assert_eq!((calls(t.part.rva), calls(t.ask.rva)), (2, 1));
            // The request: from the kind's load to its call.
            let ask = code
                .iter()
                .position(|i| i.near_branch64() == t.ask.rva as u64)
                .unwrap();
            let from = code[..ask]
                .iter()
                .rposition(|i| i.mnemonic() == Mnemonic::Movzx)
                .unwrap();
            assert_eq!(code[from].memory_displacement64(), KIND_AT as u64);
            assert!(
                code[from..ask].iter().any(|i| i.is_ip_rel_memory_operand()
                    && i.ip_rel_memory_address() == t.maker.at as u64)
            );
            assert!(
                code[from..ask]
                    .iter()
                    .any(|i| i.mnemonic() == Mnemonic::Mov && i.immediate32() == THE_PART)
            );
            assert!(
                code[ask + 1..ask + 3]
                    .iter()
                    .any(|i| i.memory_displacement64() == NUMBER_AT as u64),
                "the number again"
            );
        }
        let load = &decode(t.maker.by, 7)[0];
        assert_eq!(
            (load.mnemonic(), load.len(), load.ip_rel_memory_address()),
            (Mnemonic::Mov, 7, t.maker.at as u64)
        );
    }
}
