//! Faults of the title's own scripts, put right in a script's code each time the title loads it (`LEONIDA_SCRIPT_REPAIRS`): orders of
//! a mission that go to the wrong person, lines nobody hears, a minigame half of whose controls do nothing.
//!
//! The title reads and unpacks a script itself. One call then has the script's object put together, before anything can run it; here
//! that call is followed by the repairs. A repair is a few bytes written over as many ([`rows`]), so it takes no memory and the script
//! runs at its own speed. Each names the script, the length of its code and the function it is in, by its hash: where one of them is
//! another, as in a script a mod brings, nothing is written, and the log says which script it was.
//!
//! [`REPAIRS`] names them all. The first six put right what is plainly a mistake and are on; the rest change how the game plays, or may
//! be meant that way, and are off until named.
//!
//! Written the same way, and no mistake of a script: the numbers in it that count its updates, which follow the frame time ([`time`]).
//!
//! The places and the repairs are from a GPL-3.0-or-later port (README).

mod rows;
mod time;

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

use leonida_game::hooks::CallSite;

const VARIABLE: &str = "LEONIDA_SCRIPT_REPAIRS";
const TIME_VARIABLE: &str = "LEONIDA_SCRIPT_TIME";
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The title's one call of what puts a script's object together: `object(object, context)`.
const LINKS: CallSite = CallSite { rva: 0x299_4ACF, target: 0x3E0_91C0 };

/// Offsets in the object: the hash of the script's name (`u32`), its code, and how long that is (`u32`).
const NAME_AT: usize = 0x10;
const CODE_AT: usize = 0xE8;
const LENGTH_AT: usize = 0xF8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Repair {
    StuntJumps,
    LostLines,
    MissionMixups,
    MinigameControls,
    FullPicks,
    StuckMoments,
    SleepScene,
    HideoutRemark,
    MiddleLift,
    ThirdMood,
    WaterLevel,
    MovedFurniture,
    TvCall,
    WantedLimit,
    HideoutTalks,
    SecondGroup,
    OwnDispute,
    /// Numbers that follow the frame time ([`time`]). It has a variable of its own.
    Time,
}

use Repair::*;

/// Each by its name in the variable. (Not [`Time`].)
const REPAIRS: [(Repair, &str); 17] = [
    // Stunt jumps no longer stay off after a mission whose car was left at the wrong moment.
    (StuntJumps, "stunt_jumps"),
    // Lines that never came are heard, and a few no longer repeat without end.
    (LostLines, "lost_lines"),
    // Orders meant for one person, car or lift no longer go to another.
    (MissionMixups, "mission_mixups"),
    // The arcade's twin-stick shooter also aims and fires straight up and down.
    (MinigameControls, "minigame_controls"),
    // A line, a place or a move picked at random can also be the last of its list.
    (FullPicks, "full_picks"),
    // Trains run again after one mission, and a partner who is called comes.
    (StuckMoments, "stuck_moments"),
    // Off, from here on. Going to sleep shows its other scene, with the alarm, half the time.
    (SleepScene, "sleep_scene"),
    // At one more hideout a remark is heard half the time; the usual reminder can follow right after it.
    (HideoutRemark, "hideout_remark"),
    // In one mission the middle lift waits for the companion left in it; it may then stay open for good.
    (MiddleLift, "middle_lift"),
    // In story talks a third mood comes also when the two leads are not on good terms.
    (ThirdMood, "third_mood"),
    // A water level picked at random can also be the normal one.
    (WaterLevel, "water_level"),
    // The safehouse's old furniture goes at once when it is moved; another set may stay.
    (MovedFurniture, "moved_furniture"),
    // The television goes on as a call ends, not as the phone closes.
    (TvCall, "tv_call"),
    // After eight missions the wanted level ends at five stars again, not six.
    (WantedLimit, "wanted_limit"),
    // At six hideouts a talk starts half the time, where it never does.
    (HideoutTalks, "hideout_talks"),
    // In one encounter the player is set against the second group too.
    (SecondGroup, "second_group"),
    // In one encounter with cars each person's dispute ends by itself, not with the first one's.
    (OwnDispute, "own_dispute"),
];
/// How many of them are on by themselves.
const BY_THEMSELVES: usize = 6;

impl Repair {
    const fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// What a repair changes in one function of one script.
struct Row {
    repair: Repair,
    script: u32,
    /// Of the script's whole code.
    length: usize,
    /// Where the function is in it, and how long.
    function: (usize, usize),
    /// The function's BLAKE3.
    hash: &'static str,
    /// Instructions of the function's own that go elsewhere in it: to, from, how many bytes. They are read in the script as it is loaded.
    moves: &'static [(usize, usize, usize)],
    /// Ours.
    writes: &'static [(usize, &'static [u8])],
}

impl Row {
    /// Whether `code` is what it was written for.
    fn fits(&self, code: &[u8]) -> bool {
        let (at, length) = self.function;
        code.len() == self.length
            && code.get(at..at + length).is_some_and(|function| blake3::hash(function).to_hex().as_str() == self.hash)
    }

    /// What goes where in `code`, which is still as it came; none if it is not what this was written for.
    fn pieces(&self, code: &[u8]) -> Option<Vec<(usize, Vec<u8>)>> {
        if !self.fits(code) {
            return None;
        }
        let moved = self.moves.iter().map(|&(to, from, length)| Some((to, code.get(from..from + length)?.to_vec())));
        moved.chain(self.writes.iter().map(|&(at, ours)| Some((at, ours.to_vec())))).collect()
    }
}

/// What became of a row: its script did not come yet, it was written, or the script is another.
const WAITS: u8 = 0;
const WRITTEN: u8 = 1;
const OTHER: u8 = 2;

static ROWS_MET: [AtomicU8; rows::ROWS.len()] = [const { AtomicU8::new(WAITS) }; rows::ROWS.len()];
/// The repairs that are on, by [`Repair::bit`].
static ON: AtomicU32 = AtomicU32::new(0);
/// The function [`LINKS`] calls.
static LINK: AtomicUsize = AtomicUsize::new(0);

type Link = unsafe extern "system" fn(*mut u8, usize) -> *mut u8;

/// Writes what `rows` have for `script` into its `code`, those that are `on`. All are compared with the code as it came, and what they
/// move is read in it, before the first is written, so that two in one function do not get in each other's way.
fn repair(rows: &[Row], met: &[AtomicU8], on: u32, script: u32, code: &mut [u8]) {
    let its: Vec<_> = rows
        .iter()
        .zip(met)
        .filter(|(row, _)| row.script == script && row.repair.bit() & on != 0)
        .map(|(row, met)| (row, met, row.pieces(code)))
        .collect();
    for (row, met, pieces) in its {
        let Some(pieces) = pieces else {
            // (One that was written once stays so: a script may be put together again over its own code.)
            let _ = met.compare_exchange(WAITS, OTHER, Relaxed, Relaxed);
            continue;
        };
        if row.repair == Time {
            time::read_by(row.writes);
        }
        for (at, bytes) in pieces {
            if let Some(place) = code.get_mut(at..at + bytes.len()) {
                place.copy_from_slice(&bytes);
            }
        }
        met.store(WRITTEN, Relaxed);
    }
}

/// [`repair`] for the script whose object is at `object`.
///
/// # Safety
/// `object` is a script's object as the title has just put it together, which nothing else uses yet.
unsafe fn repair_object(rows: &[Row], met: &[AtomicU8], on: u32, object: *mut u8) {
    // SAFETY: the object's own fields, by contract.
    let (script, code, length) = unsafe {
        (
            object.add(NAME_AT).cast::<u32>().read(),
            object.add(CODE_AT).cast::<*mut u8>().read(),
            object.add(LENGTH_AT).cast::<u32>().read() as usize,
        )
    };
    if code.is_null() || !rows.iter().any(|row| row.script == script) {
        return;
    }
    // SAFETY: the code is one run of so many bytes, which the title's interpreter goes through by adding to its address.
    repair(rows, met, on, script, unsafe { std::slice::from_raw_parts_mut(code, length) });
}

/// In place of the title's call of the function at [`LINK`].
///
/// # Safety
/// Called by the title only, with what that function takes.
unsafe extern "system" fn linked(object: *mut u8, context: usize) -> *mut u8 {
    // SAFETY: the function the call went to, compared as this was placed, with its own arguments.
    let made = unsafe { std::mem::transmute::<usize, Link>(LINK.load(Relaxed))(object, context) };
    // SAFETY: the object that function just put together; the title hands it out after this call.
    unsafe { repair_object(rows::ROWS, &ROWS_MET, ON.load(Relaxed), object) };
    made
}

/// The repairs the variable asks for, and the words of it that name none.
fn chosen(said: &str) -> (u32, Vec<String>) {
    let ours = REPAIRS[..BY_THEMSELVES].iter().fold(0, |on, (repair, _)| on | repair.bit());
    let said = said.trim().to_ascii_lowercase();
    match said.as_str() {
        "" | "1" | "on" | "true" | "yes" => return (ours, Vec::new()),
        "0" | "off" | "false" | "no" => return (0, Vec::new()),
        _ => {}
    }
    let (mut on, mut unknown) = (ours, Vec::new());
    for word in said.split(',').map(str::trim).filter(|word| !word.is_empty()) {
        let (name, out) = word.strip_prefix('-').map_or((word, false), |name| (name, true));
        match REPAIRS.iter().find(|(_, its)| *its == name) {
            Some((repair, _)) if out => on &= !repair.bit(),
            Some((repair, _)) => on |= repair.bit(),
            None => unknown.push(name.to_owned()),
        }
    }
    (on, unknown)
}

/// How many of `rows` are on, were written, and met another script; and the scripts of the last.
fn count(rows: &[Row], met: &[AtomicU8], on: u32) -> (usize, usize, Vec<u32>) {
    let (mut all, mut written, mut others) = (0, 0, Vec::new());
    for (row, met) in rows.iter().zip(met).filter(|(row, _)| row.repair.bit() & on != 0) {
        all += 1;
        match met.load(Relaxed) {
            WRITTEN => written += 1,
            OTHER => others.push(row.script),
            _ => {}
        }
    }
    (all, written, others)
}

fn line(what: &str, variable: &str, rows: &[Row], met: &[AtomicU8], on: u32) -> String {
    let (all, written, others) = count(rows, met, on);
    let waiting = all - written - others.len();
    let refused = others.len();
    let mut scripts: Vec<String> = others.iter().map(|script| format!("{script:#010x}")).collect();
    scripts.dedup();
    let scripts = if scripts.is_empty() { "none".to_owned() } else { scripts.join(", ") };
    format!(
        "{what}: {written} of {all} applied, {refused} not, {waiting} whose script has not been loaded yet; scripts that are not \
         the ones expected: {scripts} ({variable})"
    )
}

/// Says how many repairs were made, and how many places follow the frame time, each once no more came since the last time it was asked.
/// For the one thread that asks now and then.
pub(crate) fn say() {
    static REPAIRS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    static TIME: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let on = ON.load(Relaxed);
    for (what, variable, [before, said], on) in
        [("script repairs", VARIABLE, &REPAIRS, on & !Time.bit()), ("script time", TIME_VARIABLE, &TIME, on & Time.bit())]
    {
        let (_, written, others) = count(rows::ROWS, &ROWS_MET, on);
        let now = (written as u64) << 32 | others.len() as u64;
        if before.swap(now, Relaxed) != now || said.swap(now, Relaxed) == now {
            continue;
        }
        let line = line(what, variable, rows::ROWS, &ROWS_MET, on);
        if others.is_empty() { tracing::info!("{line}") } else { tracing::warn!("{line}") }
    }
}

/// Has the scripts repaired in the image at `base`, and their numbers follow the frame time, if it is the build this is for and the two
/// variables do not say otherwise. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let said = std::env::var(VARIABLE).unwrap_or_default();
    let (on, unknown) = chosen(&said);
    if !unknown.is_empty() {
        tracing::warn!("script repairs: {VARIABLE} names none called {}", unknown.join(", "));
    }
    if on == 0 {
        tracing::info!("script repairs: off ({VARIABLE})");
    }
    let timed = leonida_core::switch::on_by_default(TIME_VARIABLE);
    if !timed {
        tracing::info!("script time: off ({TIME_VARIABLE})");
    }
    if on == 0 && !timed {
        return;
    }
    if blake3_hex != BUILD || base == 0 {
        tracing::info!("script repairs: none for this build");
        return;
    }
    LINK.store(base + LINKS.target, Relaxed);
    ON.store(on, Relaxed);
    // SAFETY: a direct call of this exact image (its hash), compared by the call; ours takes and gives back what the function it named
    // does; no title code runs yet.
    match unsafe { leonida_loader::call_site(base + LINKS.rva, &LINKS.bytes(), linked as *const () as usize) } {
        Ok(()) if on != 0 => {
            let all = count(rows::ROWS, &ROWS_MET, on).0;
            tracing::info!("hook: {all} repairs of the title's scripts, each made as its script is loaded ({VARIABLE})");
        }
        Ok(()) => {}
        Err(e) => return tracing::warn!("script repairs and script time: none, the scripts stay as they are: {e}"),
    }
    if !timed {
        return;
    }
    // SAFETY: the build it is for (its hash), mapped at `base`; no title code runs yet.
    match unsafe { time::install(base) } {
        Ok(()) => {
            ON.store(on | Time.bit(), Relaxed);
            let all = count(rows::ROWS, &ROWS_MET, Time.bit()).0;
            tracing::info!("hook: {all} places of the title's scripts that count updates follow the frame time ({TIME_VARIABLE})");
        }
        Err(e) => tracing::warn!("script time: the scripts count updates, as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    const SCRIPT: u32 = 0x1234_5678;
    /// Of [`code`]`(0x2000)`: its bytes from 0x1000 on, 64 of them.
    const FUNCTION: (usize, usize) = (0x1000, 64);

    /// Made up: no script of the title's.
    fn code(length: usize) -> Vec<u8> {
        (0..length).map(|i| (i * 7 + i / 256) as u8).collect()
    }

    fn row(repair: Repair, writes: &'static [(usize, &'static [u8])]) -> Row {
        let hash = blake3::hash(&code(0x2000)[FUNCTION.0..FUNCTION.0 + FUNCTION.1]).to_hex().to_string();
        Row { repair, script: SCRIPT, length: 0x2000, function: FUNCTION, hash: hash.leak(), moves: &[], writes }
    }

    fn met(rows: &[Row]) -> Vec<AtomicU8> {
        rows.iter().map(|_| AtomicU8::new(WAITS)).collect()
    }

    fn line(rows: &[Row], met: &[AtomicU8]) -> String {
        super::line("script repairs", VARIABLE, rows, met, u32::MAX)
    }

    fn state(met: &[AtomicU8]) -> Vec<u8> {
        met.iter().map(|m| m.load(Relaxed)).collect()
    }

    #[test]
    fn a_script_that_is_the_one_expected_gets_its_bytes_and_no_others() {
        let rows = [row(LostLines, &[(0x1004, &[0xA1, 0xA2]), (0x103F, &[0xA3])])];
        let met = met(&rows);
        let mut its = code(0x2000);
        repair(&rows, &met, u32::MAX, SCRIPT, &mut its);
        let mut wanted = code(0x2000);
        wanted[0x1004..0x1006].copy_from_slice(&[0xA1, 0xA2]);
        wanted[0x103F] = 0xA3;
        assert!(its == wanted);
        assert_eq!(state(&met), [WRITTEN]);
    }

    #[test]
    fn another_function_another_length_and_another_script_are_left_alone() {
        let rows = [row(LostLines, &[(0x1004, &[0xA1])])];
        let mut changed = code(0x2000);
        changed[0x1030] ^= 1;
        for other in [changed, code(0x2001), code(0x1FFF), code(0x10), Vec::new()] {
            let met = met(&rows);
            let mut its = other.clone();
            repair(&rows, &met, u32::MAX, SCRIPT, &mut its);
            assert!(its == other, "{} bytes", other.len());
            assert_eq!(state(&met), [OTHER]);
            assert!(line(&rows, &met).contains("0 of 1 applied, 1 not, 0 whose script"));
            assert!(line(&rows, &met).contains("expected: 0x12345678 ("));
        }
        // Not its script: nothing to say of it.
        let met = met(&rows);
        let mut its = code(0x2000);
        repair(&rows, &met, u32::MAX, SCRIPT + 1, &mut its);
        assert!(its == code(0x2000));
        assert_eq!(state(&met), [WAITS]);
        assert!(line(&rows, &met).contains("0 of 1 applied, 0 not, 1 whose script"));
    }

    #[test]
    fn a_script_loaded_again_is_repaired_again_and_counted_once() {
        let rows = [row(LostLines, &[(0x1004, &[0xA1])])];
        let met = met(&rows);
        let (mut first, mut second) = (code(0x2000), code(0x2000));
        repair(&rows, &met, u32::MAX, SCRIPT, &mut first);
        repair(&rows, &met, u32::MAX, SCRIPT, &mut second);
        assert!(first == second && first[0x1004] == 0xA1);
        // Put together again over the code that was repaired: as it is, and still counted as made.
        let once = first.clone();
        repair(&rows, &met, u32::MAX, SCRIPT, &mut first);
        assert!(first == once);
        assert_eq!(count(&rows, &met, u32::MAX), (1, 1, Vec::new()));
    }

    #[test]
    fn two_repairs_of_one_function_are_both_made_and_one_that_is_off_is_not() {
        let rows = [row(LostLines, &[(0x1004, &[0xA1])]), row(FullPicks, &[(0x1005, &[0xB1])]), row(WantedLimit, &[(0x1006, &[0xC1])])];
        let met = met(&rows);
        let mut its = code(0x2000);
        repair(&rows, &met, LostLines.bit() | FullPicks.bit(), SCRIPT, &mut its);
        assert_eq!(its[0x1004..0x1007], [0xA1, 0xB1, code(0x2000)[0x1006]]);
        assert_eq!(state(&met), [WRITTEN, WRITTEN, WAITS]);
    }

    /// What a repair moves is what the loaded function has there, whatever that is: the row has its place alone.
    #[test]
    fn what_is_moved_is_read_in_the_function_as_it_was_loaded() {
        for seed in [0u8, 0x5A] {
            let loaded: Vec<u8> = code(0x2000).iter().map(|byte| byte ^ seed).collect();
            let hash = blake3::hash(&loaded[FUNCTION.0..FUNCTION.0 + FUNCTION.1]).to_hex().to_string();
            // Two pieces change places, and another repair writes over one of the two first.
            let moving = Row { hash: hash.clone().leak(), moves: &[(0x1002, 0x1020, 6), (0x1020, 0x1002, 6)], ..row(MissionMixups, &[(0x1010, &[0xA1])]) };
            let first = Row { hash: hash.leak(), ..row(LostLines, &[(0x1030, &[0xB1])]) };
            let from_it = Row { moves: &[(0x1038, 0x1030, 2)], hash: first.hash, ..row(FullPicks, &[]) };
            let rows = [first, moving, from_it];
            let met = met(&rows);
            let mut its = loaded.clone();
            repair(&rows, &met, u32::MAX, SCRIPT, &mut its);
            let mut wanted = loaded.clone();
            wanted[0x1002..0x1008].copy_from_slice(&loaded[0x1020..0x1026]);
            wanted[0x1020..0x1026].copy_from_slice(&loaded[0x1002..0x1008]);
            wanted[0x1038..0x103A].copy_from_slice(&loaded[0x1030..0x1032]);
            (wanted[0x1010], wanted[0x1030]) = (0xA1, 0xB1);
            assert!(its == wanted, "{seed:#x}");
            assert_eq!(state(&met), [WRITTEN; 3]);
        }
    }

    #[test]
    fn the_variable_turns_all_off_or_names_what_it_adds_and_leaves_out() {
        let ours = 0b11_1111;
        for on in ["", " ", "1", "on", "TRUE", "yes "] {
            assert_eq!(chosen(on), (ours, Vec::new()), "{on:?}");
        }
        for off in ["0", "off", "False", " no"] {
            assert_eq!(chosen(off), (0, Vec::new()), "{off:?}");
        }
        assert_eq!(chosen("wanted_limit, -full_picks,"), (ours & !FullPicks.bit() | WantedLimit.bit(), Vec::new()));
        assert_eq!(chosen("wanted,tv_call"), (ours | TvCall.bit(), vec!["wanted".to_owned()]));
    }

    #[test]
    fn the_table_is_whole() {
        for (n, (repair, _)) in REPAIRS.iter().enumerate() {
            assert_eq!(*repair as usize, n);
        }
        let of = |repair: Repair| rows::ROWS.iter().filter(|row| row.repair == repair).count();
        assert_eq!(REPAIRS.map(|(repair, _)| of(repair)), [1, 18, 17, 2, 31, 2, 1, 1, 1, 1, 1, 1, 1, 16, 6, 1, 2]);
        assert_eq!(count(rows::ROWS, &ROWS_MET, chosen("").0).0, 71);
        assert_eq!((of(Time), chosen("1").0 & Time.bit()), (70, 0));
        let mut places: Vec<(u32, usize, usize)> = Vec::new();
        for row in rows::ROWS {
            let (at, length) = row.function;
            assert!(at + length <= row.length && !(row.writes.is_empty() && row.moves.is_empty()), "{:#x}", row.script);
            assert!(row.hash.len() == 64 && row.hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{:#x}", row.script);
            for (from, bytes) in row.writes {
                assert!(!bytes.is_empty() && *from >= at && from + bytes.len() <= at + length, "{:#x} at {from:#x}", row.script);
                places.push((row.script, *from, from + bytes.len()));
            }
            for (to, from, bytes) in row.moves {
                let inside = |start: usize| start >= at && start + bytes <= at + length;
                assert!(*bytes != 0 && to != from && inside(*to) && inside(*from), "{:#x} to {to:#x}", row.script);
                places.push((row.script, *to, to + bytes));
            }
        }
        places.sort_unstable();
        assert!(places.windows(2).all(|two| two[0].0 != two[1].0 || two[0].2 <= two[1].1), "two write the same place");
    }

    /// The title's call and the function it names, with a stand-in for that function: the call reaches both it and the repairs.
    #[test]
    fn the_titles_call_goes_through_and_another_code_there_stays() {
        extern "system" fn put_together(object: *mut u8, context: usize) -> *mut u8 {
            // SAFETY: the test's object.
            unsafe { object.add(NAME_AT + 8).cast::<usize>().write(context) };
            object.wrapping_add(1)
        }
        let size = LINKS.target + 0x1000;
        // SAFETY: a fresh allocation of the test's.
        let base = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(base, 0);
        // SAFETY: inside the allocation.
        let put = |rva: usize, bytes: &[u8]| unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + rva) as *mut u8, bytes.len()) };
        // SAFETY: as above.
        let there = || unsafe { ((base + LINKS.rva) as *const [u8; 5]).read() };
        install("another build", base);
        assert_eq!(there(), [0; 5]);
        install(BUILD, base);
        assert_eq!(there(), [0; 5], "not the title's call");
        // sub rsp, 28h; the call; add rsp, 28h; ret.
        put(LINKS.rva - 4, &[0x48, 0x83, 0xEC, 0x28]);
        put(LINKS.rva, &LINKS.bytes());
        put(LINKS.rva + 5, &[0x48, 0x83, 0xC4, 0x28, 0xC3]);
        put(LINKS.target, &[0xFF, 0x25, 0, 0, 0, 0]);
        put(LINKS.target + 6, &(put_together as *const () as usize).to_le_bytes());
        install(BUILD, base);
        assert_ne!(there(), LINKS.bytes());
        // A script with the name and the length of one that is repaired, and other code.
        let row = &rows::ROWS[0];
        let mut its = vec![0u8; row.length];
        let mut object = [0u64; 0x20];
        object[NAME_AT / 8] = u64::from(row.script);
        object[CODE_AT / 8] = its.as_mut_ptr() as u64;
        object[LENGTH_AT / 8] = 0xFFFF_FFFF_0000_0000 | row.length as u64;
        let at = object.as_mut_ptr().cast::<u8>();
        // SAFETY: the code just written, which calls with its own two arguments and returns.
        let made = unsafe { std::mem::transmute::<usize, Link>(base + LINKS.rva - 4)(at, 0x77) };
        assert_eq!((made, object[NAME_AT / 8 + 1]), (at.wrapping_add(1), 0x77));
        assert!(its.iter().all(|byte| *byte == 0));
        assert_eq!(ROWS_MET[0].load(Relaxed), OTHER);
        ROWS_MET[0].store(WAITS, Relaxed);
        // SAFETY: the allocation made above; nothing runs in it any more.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_call_is_in_the_titles_program() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        assert_eq!(leonida_core::title_code::in_file(&file, LINKS.rva, 5), Some(&LINKS.bytes()[..]));
    }
}
