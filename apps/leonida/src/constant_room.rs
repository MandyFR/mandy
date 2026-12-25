//! The room the title has for its materials' constants (`leonida_game::hooks::ConstantRoom`): how full it gets, more of
//! it, and somewhere to put what still finds none.
//!
//! Each material of what is loaded keeps its numbers and its list of textures in blocks of one heap of the graphics
//! memory, 18 MiB as the title makes it. A view from far away through a narrow lens (a rifle's scope, binoculars, the
//! phone's zoom) loads the finest models of a whole district, and a texture that changes its levels has its material's
//! list cut anew, the old one kept for some frames. The title's allocator has no answer for a full heap: it hands out
//! the 16 bytes before it, which each caller writes past, after it cleared bits up to 512 MiB past its bitmap. Each block
//! asked for in vain takes it 5 to 10 ms (its own code, run on a heap of the tests') and marks free units taken, so that
//! the next one fails too: the picture stands still before the title stops.
//!
//! **The count.** Four times a second a thread of the lowest priority copies the title's bitmap (144 KiB) and counts the
//! free units and the longest run of them; no thread of the title's waits for it or runs a line more. Once a minute,
//! one INFO line: what is taken now, the most of the minute and of the run, the longest run that is free, the blocks
//! that wait to be given back. A short stand between two looks is not seen.
//!
//! **More room** (`LEONIDA_CONSTANT_ROOM`, on). The heap lies in a region the title reserves and commits whole, and is the
//! last thing in it but the draw records; the rest, some 9 MiB, is never used (`crate::draw_records` takes 1 of them).
//! The heap is asked for that much larger as the title makes it, and the title lays the records behind it by itself:
//! 26 MiB for the materials in place of 18, with no memory more, on the card or off it. The bitmap, the search and the
//! giving back are the title's own.
//!
//! **No room at all.** The last MiB is kept out of the title's count of units, but not out of its bitmap. Where the
//! allocator finds nothing, a stub ([`stub`]) hands out a stretch of that MiB, the next one each time, around and
//! around: a material may then show another's numbers, and nothing is written outside the heap. Given back, such a
//! block sets bits of the bitmap that the search never takes ([`Plan::units`]).
//!
//! Nothing is placed unless all the code the table names is there. `LEONIDA_CONSTANT_ROOM=0`: the title's own heap.
//! `look`: the title's own heap too, and each minute whether the rest of its region is still as it was committed, zeros.
//!
//! `LEONIDA_CONSTANT_ROOM_LOG=0` leaves the count out.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use leonida_game::hooks::{ConstantGrowth, ConstantRoom, DrawRecordRoom};

/// What is kept for blocks that find no room: a power of two of units, and as much behind it as the title's largest
/// block, which may begin at its end. The least is for a heap that cannot grow.
const SPARE: usize = 1 << 20;
const LEAST_SPARE: usize = 64 << 10;
const LARGEST: usize = 64 << 10;
/// What the heap grows by is whole pages of the title's.
const PAGE: usize = 64 << 10;

const EVERY: Duration = Duration::from_millis(250);
const LINE_EVERY: Duration = Duration::from_secs(60);
/// More words than a bitmap of the title's has: a count past it is no longer the title's (its end tears the heap down).
const MOST_WORDS: u32 = 1 << 20;

/// What one look at the bitmap finds, in units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Look {
    units: usize,
    free: usize,
    longest: usize,
    /// Blocks on the lists of those to give back later.
    waiting: usize,
}

impl Look {
    fn taken(&self) -> usize {
        (self.units - self.free) * ConstantRoom::UNIT
    }
}

/// The free units of a bitmap (a set bit for each) and the longest run of them, of its first `units`.
fn tally(words: &[u32], units: usize) -> (usize, usize) {
    let (mut free, mut longest, mut run) = (0, 0, 0);
    for (at, &word) in words.iter().enumerate() {
        let within = units.saturating_sub(at * 32).min(32);
        let word = if within == 32 { word } else { word & ((1u32 << within) - 1) };
        free += word.count_ones() as usize;
        if word == u32::MAX {
            run += 32;
            continue;
        }
        let mut left = word;
        run += left.trailing_ones() as usize;
        longest = longest.max(run);
        run = left.leading_ones() as usize;
        // The runs inside the word.
        while left != 0 {
            left >>= left.trailing_zeros();
            let ones = left.trailing_ones();
            longest = longest.max(ones as usize);
            left = left.checked_shr(ones).unwrap_or(0);
        }
    }
    (free, longest.max(run))
}

/// The heap as it is now; `None` before the title made it, or when what is read is not one.
fn look(table: &ConstantRoom, base: usize, words: &mut Vec<u32>) -> Option<Look> {
    use crate::player::mem::read;
    let word = |at: usize| {
        let mut b = [0u8; 4];
        read(base + at, &mut b).then(|| u32::from_le_bytes(b))
    };
    let mut made = [0u8];
    if !read(base + table.made, &mut made) || made[0] == 0 {
        return None;
    }
    let mut bitmap = [0u8; 8];
    let (count, units) = (word(table.words)?, word(table.units)?);
    if !read(base + table.bitmap, &mut bitmap) || count == 0 || count > MOST_WORDS || units.div_ceil(32) > count {
        return None;
    }
    words.resize(count as usize, 0);
    // SAFETY: the vector's own words, as bytes.
    let bytes = unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), words.len() * 4) };
    if !read(usize::from_le_bytes(bitmap), bytes) {
        return None;
    }
    let (free, longest) = tally(words, units as usize);
    let waiting = table.waiting.iter().filter_map(|&at| word(at)).map(|n| n as usize).sum();
    Some(Look { units: units as usize, free, longest, waiting })
}

/// The run so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Most {
    /// Of the minute and of the run, in bytes.
    minute: usize,
    run: usize,
    waiting: usize,
}

impl Most {
    fn see(&mut self, look: &Look) {
        self.minute = self.minute.max(look.taken());
        self.run = self.run.max(look.taken());
        self.waiting = self.waiting.max(look.waiting);
    }

    fn text(&self, look: &Look) -> String {
        let room = look.units * ConstantRoom::UNIT;
        let of = |bytes: usize| format!("{:.1} MiB ({} %)", mib(bytes), bytes * 100 / room.max(1));
        format!(
            "constants room: {} of {:.1} MiB taken by the materials now; at most {} in the last minute, {} in the run; the \
             longest free run {} KiB; {} blocks wait to be given back, {} at most (LEONIDA_CONSTANT_ROOM_LOG)",
            of(look.taken()),
            mib(room),
            of(self.minute),
            of(self.run),
            look.longest * ConstantRoom::UNIT >> 10,
            look.waiting,
            self.waiting,
        )
    }

    fn next_minute(&mut self) {
        (self.minute, self.waiting) = (0, 0);
    }
}

/// What the stub hands out, read and written by it: the units handed out so far, the first byte they are taken from, the
/// blocks, and the mask of the units there are.
#[repr(C, align(64))]
struct Spare {
    handed: AtomicU64,
    first: AtomicUsize,
    blocks: AtomicU64,
    mask: AtomicU64,
}

static SPARE_OUT: Spare =
    Spare { handed: AtomicU64::new(0), first: AtomicUsize::new(0), blocks: AtomicU64::new(0), mask: AtomicU64::new(0) };

/// Runs where the allocator finds no run, called there: the next units of the spare stretch in rax, then on at the
/// allocator's end, `past` bytes behind the call. rdx is the units asked for; no other register is read again but rcx.
fn stub(spare: usize, past: u8) -> Vec<u8> {
    let mut code = vec![0x48, 0xB8]; // mov rax, spare
    code.extend((spare as u64).to_le_bytes());
    code.extend([0xF0, 0x48, 0xFF, 0x40, 0x10]); // lock inc qword [rax+10h]
    code.extend([0xF0, 0x48, 0x0F, 0xC1, 0x10]); // lock xadd [rax], rdx
    code.extend([0x48, 0x23, 0x50, 0x18]); // and rdx, [rax+18h]
    code.extend([0x48, 0xC1, 0xE2, 0x04]); // shl rdx, 4
    code.extend([0x48, 0x03, 0x50, 0x08]); // add rdx, [rax+8]
    code.extend([0x48, 0x92]); // xchg rax, rdx
    code.extend([0x48, 0x83, 0x04, 0x24, past]); // add qword [rsp], past
    code.push(0xC3); // ret
    code
}

/// How the heap is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    /// The bytes the title is asked to make it of, and lays the records behind.
    bytes: usize,
    /// The units the allocator goes by: what is behind them in the bitmap it never hands out.
    units: usize,
    /// The spare stretch, right behind them.
    spare: usize,
}

/// The heap at `heap` of the title's `bytes`, in the region `region` (first byte, bytes) at whose end `keep` bytes stay
/// for what the title lays behind the heap.
fn plan(region: (usize, usize), heap: usize, bytes: usize, keep: usize) -> Plan {
    let end = region.0.saturating_add(region.1);
    let most = if heap < region.0 || heap.saturating_add(bytes) > end { bytes } else { end.saturating_sub(keep).saturating_sub(heap) };
    let grown = if most > bytes { bytes + (most - bytes) / PAGE * PAGE } else { bytes };
    let spare = if grown - bytes > SPARE + LARGEST { SPARE } else { LEAST_SPARE };
    Plan { bytes: grown, units: grown.saturating_sub(spare + LARGEST) / ConstantRoom::UNIT, spare }
}

/// What [`make`] goes by.
struct Placed {
    base: usize,
    table: ConstantRoom,
    records: DrawRecordRoom,
}

static PLACED: OnceLock<Placed> = OnceLock::new();
/// The heap's bytes as the title asked for them (0: not made yet, or left as it is).
static TITLES: AtomicUsize = AtomicUsize::new(0);

/// In place of the call that makes the heap.
extern "system" fn make(heap: usize, bytes: usize) {
    let Some(Placed { base, table, records }) = PLACED.get() else { return };
    type Make = extern "system" fn(usize, usize);
    // SAFETY: the function the call named, compared before the call was changed, with the call's own arguments.
    let title: Make = unsafe { std::mem::transmute(base + table.growth.make.target) };
    // SAFETY: globals of the image the tables are for; the layout wrote them on this thread just before.
    let global = |at: usize| unsafe { ((base + at) as *const usize).read_volatile() };
    let region = (global(records.region), global(records.region_size));
    let plan = plan(region, heap, bytes, records.most * records.record + PAGE);
    // SAFETY: as above; the layout reads it again right after this call, and lays the records by it.
    unsafe { ((base + table.growth.laid_bytes) as *mut usize).write_volatile(plan.bytes) };
    title(heap, plan.bytes);
    SPARE_OUT.first.store(heap + plan.units * ConstantRoom::UNIT, Ordering::Relaxed);
    SPARE_OUT.mask.store((plan.spare / ConstantRoom::UNIT - 1) as u64, Ordering::Relaxed);
    TITLES.store(bytes, Ordering::Relaxed);
    // SAFETY: the allocator's count of units, which the call above set; no other thread cuts a block of the heap before
    // this call returns.
    unsafe { ((base + table.units) as *mut u32).write_volatile(plan.units as u32) };
    tracing::info!(
        "constants room: {:.1} MiB for the title's materials, {:.1} as the title makes it, in memory it keeps anyway \
         (LEONIDA_CONSTANT_ROOM)",
        mib(plan.units * ConstantRoom::UNIT),
        mib(bytes)
    );
}

/// From the end of a call at `site` to `to`, when a byte says it.
fn past(site: usize, to: usize) -> Option<u8> {
    to.checked_sub(site + 5).and_then(|d| u8::try_from(d).ok()).filter(|&d| d < 0x80)
}

/// Has the allocator go to the stub where it finds no run.
///
/// # Safety
/// The allocator is the table's, at its place from `base`, and no thread runs it.
unsafe fn place_no_room(growth: &ConstantGrowth, base: usize) -> Result<(), String> {
    let (at, code) = &growth.no_run;
    let far = past(*at, growth.given).ok_or("the allocator's end is out of reach")?;
    // SAFETY: whole instructions entered at their first alone (the table), compared; no thread runs them yet. The stub
    // leaves the stack as it found it and goes on at the allocator's end with the block in rax.
    unsafe { leonida_loader::call_stub(base + at, code, &stub(&raw const SPARE_OUT as usize, far)) }.map_err(|e| e.to_string())
}

/// Places the larger heap, then the stub: the heap is made first of all, and with it what the stub hands out.
///
/// # Safety
/// The image is mapped at `base` and none of its code runs yet.
unsafe fn place(table: ConstantRoom, records: DrawRecordRoom, base: usize) -> Result<(), String> {
    let g = &table.growth;
    // SAFETY: mapped code of the image the table is for.
    let known = [g.around, g.maker[0], g.maker[1], g.no_run].iter().all(|(at, code)| unsafe { code.read(base + at) }.is_some());
    if !known {
        return Err("the title's code is not the one the table names".into());
    }
    if PLACED.set(Placed { base, table, records }).is_err() {
        return Err("placed before".into());
    }
    // SAFETY: a call of this exact image to a function of two arguments, for which `make` stands in; no title code runs yet.
    unsafe { leonida_loader::call_site(base + g.make.rva, &g.make.bytes(), make as *const () as usize) }.map_err(|e| e.to_string())?;
    // SAFETY: this function's contract; the code was compared.
    unsafe { place_no_room(g, base) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Grow,
    Look,
}

/// `LEONIDA_CONSTANT_ROOM`.
fn mode() -> Mode {
    const WORDS: [&str; 9] = ["0", "off", "false", "no", "1", "on", "true", "yes", "look"];
    match leonida_core::switch::word("LEONIDA_CONSTANT_ROOM", &WORDS) {
        Some("0" | "off" | "false" | "no") => Mode::Off,
        Some("look") => Mode::Look,
        _ => Mode::Grow,
    }
}

/// The bytes behind the draw records in their region, and the first of them that is not zero; `None` before the title
/// laid them out.
fn rest(records: &DrawRecordRoom, base: usize) -> Option<(usize, Option<usize>)> {
    use crate::player::mem::read;
    let word = |at: usize| {
        let mut b = [0u8; 8];
        read(base + at, &mut b).then(|| usize::from_le_bytes(b))
    };
    let (first, bytes) = (word(records.records)?, word(records.bytes)? & 0xFFFF_FFFF);
    let end = word(records.region)?.checked_add(word(records.region_size)?)?;
    let from = first.checked_add(bytes).filter(|&from| first != 0 && from < end)?;
    let mut page = vec![0u8; PAGE];
    let mut at = from;
    while at < end {
        let len = PAGE.min(end - at);
        if !read(at, &mut page[..len]) {
            return None;
        }
        if let Some(i) = page[..len].iter().position(|&b| b != 0) {
            return Some((end - from, Some(at + i - from)));
        }
        at += len;
    }
    Some((end - from, None))
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1 << 20) as f64
}

/// Whether the heap can no longer give the title's largest block, of 64 KiB.
fn full(look: &Look) -> bool {
    look.longest * ConstantRoom::UNIT < 64 << 10
}

fn watch(table: ConstantRoom, records: Option<DrawRecordRoom>, base: usize) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
    // SAFETY: this thread's own priority.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
    let (mut words, mut most, mut said, mut line) = (Vec::new(), Most::default(), false, Instant::now());
    let (mut over, mut handed) = (false, 0);
    loop {
        std::thread::sleep(EVERY);
        let Some(now) = look(&table, base, &mut words) else { continue };
        most.see(&now);
        let titles = TITLES.load(Ordering::Relaxed);
        if titles != 0 && now.taken() > titles && !over {
            over = true;
            tracing::warn!(
                "constants room: past the {:.1} MiB the title gives itself, where it would have written outside them; {}",
                mib(titles),
                most.text(&now)
            );
        }
        if titles == 0 && full(&now) && !said {
            said = true;
            tracing::warn!("{}: full, the title writes outside it from here on", most.text(&now));
        }
        let blocks = SPARE_OUT.blocks.load(Ordering::Relaxed);
        if blocks > handed && (handed == 0 || blocks >= 2 * handed) {
            handed = blocks;
            tracing::warn!(
                "constants room: full; {blocks} blocks so far come from a stretch used around and around, their materials \
                 may show another's colours; {}",
                most.text(&now)
            );
        }
        if line.elapsed() >= LINE_EVERY {
            tracing::info!("{}", most.text(&now));
            most.next_minute();
            line = Instant::now();
            match records.as_ref().and_then(|records| rest(records, base)) {
                Some((bytes, None)) => tracing::info!("constants room: the {:.1} MiB behind the draw records are zeros, as committed (look)", mib(bytes)),
                Some((bytes, Some(at))) => {
                    tracing::warn!("constants room: the {:.1} MiB behind the draw records are used, from byte {at:#x} of them (look)", mib(bytes));
                }
                None => {}
            }
        }
    }
}

/// Places the larger heap and starts the count, if there is a table for the build and the title's allocator is the one it
/// names. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(hooks) = leonida_game::hooks::hooks(blake3_hex) else { return };
    let (Some(table), Some(records)) = (hooks.constant_room, hooks.draw_record_room) else { return };
    // SAFETY: mapped code of the image the table is for; no title code runs yet.
    let known = [table.allocator, table.free].iter().all(|(at, code)| unsafe { code.read(base + at) }.is_some());
    if !known {
        tracing::warn!("constants room: the title's code is not the one the table names; left alone");
        return;
    }
    let mode = mode();
    if mode == Mode::Grow {
        // SAFETY: the image the tables are for; no title code runs yet.
        if let Err(e) = unsafe { place(table, records, base) } {
            tracing::warn!("constants room: the title's own heap ({e})");
        }
    }
    if leonida_core::switch::on_by_default("LEONIDA_CONSTANT_ROOM_LOG") {
        let rest = (mode == Mode::Look).then_some(records);
        let made = std::thread::Builder::new().name("constants room".into()).spawn(move || watch(table, rest, base));
        if let Err(e) = made {
            tracing::warn!("constants room: not counted ({e})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bitmap of `units` with the runs `free` (first unit, how many) free, as the title keeps it.
    fn bitmap(units: usize, free: &[(usize, usize)]) -> Vec<u32> {
        let mut words = vec![0u32; units.div_ceil(32)];
        for &(first, many) in free {
            for unit in first..first + many {
                words[unit / 32] |= 1 << (unit % 32);
            }
        }
        words
    }

    #[test]
    fn free_units_and_their_longest_run_are_counted_across_words() {
        assert_eq!(tally(&bitmap(128, &[]), 128), (0, 0));
        assert_eq!(tally(&bitmap(128, &[(0, 128)]), 128), (128, 128));
        assert_eq!(tally(&bitmap(128, &[(30, 40), (100, 3)]), 128), (43, 40));
        assert_eq!(tally(&bitmap(128, &[(3, 5), (10, 9), (31, 1)]), 128), (15, 9));
        assert_eq!(tally(&bitmap(128, &[(31, 1), (32, 1)]), 128), (2, 2));
        assert_eq!(tally(&bitmap(96, &[(64, 32)]), 96), (32, 32));
        // Bits past the last unit are no units.
        assert_eq!(tally(&[u32::MAX, u32::MAX], 40), (40, 40));
    }

    #[test]
    fn the_tally_is_that_of_a_plain_walk() {
        let mut seed = 0x9E37_79B9u32;
        for round in 0..200 {
            let words: Vec<u32> = (0..64)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    match (seed >> 8) % 4 {
                        0 => u32::MAX,
                        1 => 0,
                        _ => seed,
                    }
                })
                .collect();
            let units = 64 * 32 - round;
            let (mut free, mut longest, mut run) = (0, 0, 0);
            for unit in 0..units {
                run = if words[unit / 32] >> (unit % 32) & 1 != 0 { run + 1 } else { 0 };
                free += usize::from(run > 0);
                longest = longest.max(run);
            }
            assert_eq!(tally(&words, units), (free, longest), "{units}");
        }
    }

    #[test]
    fn the_line_says_the_most_of_the_minute_and_of_the_run() {
        let look = |taken: usize, waiting| Look { units: 1 << 20, free: (1 << 20) - (taken << 16), longest: 8192, waiting };
        let mut most = Most::default();
        for (taken, waiting) in [(9, 40), (14, 900), (8, 10)] {
            most.see(&look(taken, waiting));
        }
        assert_eq!(
            most.text(&look(8, 10)),
            "constants room: 8.0 MiB (50 %) of 16.0 MiB taken by the materials now; at most 14.0 MiB (87 %) in the last \
             minute, 14.0 MiB (87 %) in the run; the longest free run 128 KiB; 10 blocks wait to be given back, 900 at \
             most (LEONIDA_CONSTANT_ROOM_LOG)"
        );
        most.next_minute();
        most.see(&look(3, 1));
        assert_eq!(most, Most { minute: 3 << 20, run: 14 << 20, waiting: 1 });
    }

    #[test]
    fn a_heap_is_full_once_it_has_no_run_for_the_largest_block() {
        assert!(full(&Look { units: 1 << 20, free: 9000, longest: 4095, waiting: 0 }));
        assert!(!full(&Look { units: 1 << 20, free: 9000, longest: 4096, waiting: 0 }));
    }

    fn hooks() -> (ConstantRoom, DrawRecordRoom) {
        let h = leonida_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93").expect("the build's entry");
        (h.constant_room.expect("its heap"), h.draw_record_room.expect("its records"))
    }

    /// The region as a Series X's title lays it out, and the heap in it.
    const REGION: (usize, usize) = (0x4EBD_0000, 49_283_072);
    const HEAP: usize = 0x50FD_0000 - TITLES_BYTES;
    const TITLES_BYTES: usize = 18 << 20;
    const KEEP: usize = 40_000 * 48 + PAGE;

    #[test]
    fn the_heap_grows_into_the_rest_of_its_region_and_leaves_the_records_theirs() {
        let grown = plan(REGION, HEAP, TITLES_BYTES, KEEP);
        assert_eq!(grown, Plan { bytes: 0x1B1_0000, units: (0x1B1_0000 - SPARE - LARGEST) / 16, spare: SPARE });
        assert!(grown.units * 16 == 26 << 20 && HEAP + grown.bytes + KEEP <= REGION.0 + REGION.1);
        // No room for more, or a heap that is not in the region: the title's bytes, the least of them kept.
        let least = Plan { bytes: TITLES_BYTES, units: (TITLES_BYTES - LEAST_SPARE - LARGEST) / 16, spare: LEAST_SPARE };
        assert_eq!(plan((REGION.0, HEAP + TITLES_BYTES + KEEP - REGION.0), HEAP, TITLES_BYTES, KEEP), least);
        assert_eq!(plan((REGION.0, HEAP + TITLES_BYTES + 4096 - REGION.0), HEAP, TITLES_BYTES, KEEP), least);
        assert_eq!(plan(REGION, REGION.0 - 16, TITLES_BYTES, KEEP), least);
        assert_eq!(plan((0, 0), HEAP, TITLES_BYTES, KEEP), least);
        // A little more: all of it for the materials.
        let little = plan((REGION.0, HEAP + TITLES_BYTES + KEEP + 5 * PAGE + 100 - REGION.0), HEAP, TITLES_BYTES, KEEP);
        assert_eq!((little.bytes, little.spare), (TITLES_BYTES + 5 * PAGE, LEAST_SPARE));
    }

    #[test]
    fn the_stub_fits_its_place_and_reads_what_it_is_given() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        let (table, _) = hooks();
        let far = past(table.growth.no_run.0, table.growth.given).expect("in reach");
        let code = stub(0x1234, far);
        assert!(code.len() <= 48);
        let names: Vec<_> = Decoder::with_ip(64, &code, 0, DecoderOptions::NONE).into_iter().map(|i| i.mnemonic()).collect();
        use Mnemonic::*;
        assert_eq!(names, [Mov, Inc, Xadd, And, Shl, Add, Xchg, Add, Ret]);
        assert_eq!([std::mem::offset_of!(Spare, handed), std::mem::offset_of!(Spare, first)], [0, 8]);
        assert_eq!([std::mem::offset_of!(Spare, blocks), std::mem::offset_of!(Spare, mask)], [0x10, 0x18]);
        assert_eq!(past(0x100, 0x100 + 5 + 0x80), None, "the byte is signed");
        assert_eq!(past(0x100, 0x100), None);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said.
    #[test]
    fn every_place_is_the_builds() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let (t, _) = hooks();
        let there = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for (at, code) in [t.allocator, t.free, t.growth.around, t.growth.maker[0], t.growth.maker[1], t.growth.no_run] {
            assert!(code.is(there(at, code.length())), "title+{at:#x}");
        }
        assert_eq!(there(t.growth.make.rva, 5), t.growth.make.bytes());
        let within = |(at, code): (usize, leonida_core::title_code::Code), of: (usize, leonida_core::title_code::Code)| {
            at >= of.0 && at + code.length() <= of.0 + of.1.length()
        };
        assert!(within(t.growth.no_run, t.allocator));
        // The global the records are laid by is the one stored before the call and read after it.
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        let (at, code) = t.growth.around;
        let says: Vec<_> = Decoder::with_ip(64, there(at, code.length()), at as u64, DecoderOptions::NONE)
            .into_iter()
            .filter(|i| i.is_ip_rel_memory_operand() && i.memory_displacement64() == t.growth.laid_bytes as u64)
            .map(|i| (i.mnemonic(), i.ip() > t.growth.make.rva as u64))
            .collect();
        assert_eq!(says, [(Mnemonic::Mov, false), (Mnemonic::Add, true)]);
    }

    /// The title's own allocator, out of the player's copy, run on a heap of ours.
    #[cfg(windows)]
    mod run {
        use super::*;
        use std::sync::Mutex;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };

        /// How far past its bitmap the title's allocator reads and writes when it found nothing: unit -1's word.
        const WILD: usize = 0x1FFF_FFFC;
        /// The stub's state is one for the process.
        static ONE: Mutex<()> = Mutex::new(());

        struct Rig {
            base: usize,
            table: ConstantRoom,
            bitmap: usize,
            words: usize,
            heap: usize,
        }

        impl Drop for Rig {
            fn drop(&mut self) {
                // SAFETY: the two reservations of `new`.
                unsafe {
                    VirtualFree(self.base as *mut _, 0, MEM_RELEASE);
                    VirtualFree(self.bitmap as *mut _, 0, MEM_RELEASE);
                }
            }
        }

        impl Rig {
            /// The allocator and the free at their places in a reservation as wide as the image, their globals in it, and
            /// a heap of `units` that is never touched, only counted.
            fn new(units: usize) -> Option<Self> {
                let file = leonida_core::title_code::player_copy()?;
                let (table, _) = hooks();
                let words = units.div_ceil(32);
                // SAFETY: new memory of our own; the code is copied to where it stands in the image, and what it
                // addresses is committed.
                unsafe {
                    let base = VirtualAlloc(std::ptr::null(), 0x770_0000, MEM_RESERVE, PAGE_READWRITE) as usize;
                    let bitmap = VirtualAlloc(std::ptr::null(), WILD + 8192, MEM_RESERVE, PAGE_READWRITE) as usize;
                    assert!(base != 0 && bitmap != 0);
                    for (at, code) in [table.allocator, table.free] {
                        let there = leonida_core::title_code::in_file(&file, at, code.length()).expect("in the file");
                        assert!(code.is(there));
                        let page = VirtualAlloc((base + at) as *const _, there.len(), MEM_COMMIT, PAGE_EXECUTE_READWRITE);
                        assert!(!page.is_null());
                        std::ptr::copy_nonoverlapping(there.as_ptr(), (base + at) as *mut u8, there.len());
                    }
                    assert!(!VirtualAlloc((base + table.heap) as *const _, 0x100, MEM_COMMIT, PAGE_READWRITE).is_null());
                    assert!(!VirtualAlloc(bitmap as *const _, words * 4, MEM_COMMIT, PAGE_READWRITE).is_null());
                    assert!(!VirtualAlloc((bitmap + WILD) as *const _, 4, MEM_COMMIT, PAGE_READWRITE).is_null());
                    let rig = Rig { base, table, bitmap, words, heap: 0x5000_0000 };
                    ((base + table.heap) as *mut usize).write(rig.heap);
                    ((base + table.bytes) as *mut usize).write(units * 16);
                    ((base + table.bitmap) as *mut usize).write(bitmap);
                    ((base + table.words) as *mut u32).write(words as u32);
                    ((base + table.units) as *mut u32).write(units as u32);
                    rig.bits().fill(u32::MAX);
                    Some(rig)
                }
            }

            #[allow(clippy::mut_from_ref)]
            fn bits(&self) -> &mut [u32] {
                // SAFETY: the bitmap, committed in `new`; the tests look at it while nothing cuts a block.
                unsafe { std::slice::from_raw_parts_mut(self.bitmap as *mut u32, self.words) }
            }

            fn cut(&self, bytes: usize) -> usize {
                type Cut = extern "system" fn(*mut [usize; 2], usize);
                // SAFETY: the title's function, at its place, with the arguments its callers give.
                let cut: Cut = unsafe { std::mem::transmute(self.base + self.table.allocator.0) };
                let mut out = [usize::MAX; 2];
                cut(&mut out, bytes);
                assert_eq!(out[1], 0);
                out[0]
            }

            fn give_back(&self, block: usize, bytes: usize) {
                type Free = extern "system" fn(usize, usize, usize);
                // SAFETY: as above.
                let free: Free = unsafe { std::mem::transmute(self.base + self.table.free.0) };
                free(block, bytes, 16);
            }

            /// Lays the spare stretch behind `units` as `make` does, and the stub.
            fn spare(&self, units: usize, spare: usize) {
                SPARE_OUT.handed.store(0, Ordering::Relaxed);
                SPARE_OUT.blocks.store(0, Ordering::Relaxed);
                SPARE_OUT.first.store(self.heap + units * 16, Ordering::Relaxed);
                SPARE_OUT.mask.store((spare / 16 - 1) as u64, Ordering::Relaxed);
                // SAFETY: the allocator of this rig, which nothing runs now.
                unsafe {
                    ((self.base + self.table.units) as *mut u32).write(units as u32);
                    place_no_room(&self.table.growth, self.base).expect("placed");
                }
            }

            /// Every other unit of the heap taken: half of it free, and no two units of that side by side.
            fn in_shreds(&self) {
                self.bits().fill(0x5555_5555);
            }
        }

        #[test]
        fn the_titles_allocator_gives_what_lies_before_the_heap_when_it_finds_no_run() {
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rig) = Rig::new(4096) else { return };
            assert_eq!(rig.cut(1), rig.heap, "the first unit");
            assert_eq!(rig.cut(100), rig.heap + 16, "seven units behind it");
            rig.give_back(rig.heap + 16, 100);
            assert_eq!(tally(rig.bits(), 4096), (4095, 4095));
            // Half the heap is free, in single units: a block of two is the 16 bytes before the heap.
            rig.in_shreds();
            // SAFETY: the word far past the bitmap, committed for this.
            let far = unsafe { &mut *((rig.bitmap + WILD) as *mut u32) };
            *far = u32::MAX;
            assert_eq!(rig.cut(32), rig.heap - 16);
            assert_eq!(*far, u32::MAX >> 1, "half a gigabyte past the bitmap, a bit is cleared");
            assert!(tally(rig.bits(), 4096).0 < 2048, "and free units are marked taken for good");
        }

        #[test]
        fn with_no_run_left_blocks_come_from_the_spare_stretch_around_and_around() {
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rig) = Rig::new(4096 + 8192) else { return };
            rig.spare(4096, LEAST_SPARE);
            let first = rig.heap + 4096 * 16;
            // With room, the title's own search, and never past its units.
            let blocks: Vec<usize> = (0..255).map(|_| rig.cut(256)).collect();
            assert!(blocks.iter().enumerate().all(|(n, &at)| at == rig.heap + n * 256));
            assert_eq!(SPARE_OUT.blocks.load(Ordering::Relaxed), 0);
            // The last units, if they are just as many as are asked for, are never found (below).
            rig.bits()[4096 / 32 - 1] = 0;
            // Every unit taken, then none side by side.
            assert_eq!(rig.cut(256), first);
            rig.in_shreds();
            let before = rig.bits().to_vec();
            assert_eq!(rig.cut(100), first + 256);
            assert_eq!(rig.cut(65_535), first + 256 + 112);
            assert_eq!(rig.cut(32), first + (256 + 112 + 65_536) % LEAST_SPARE, "around");
            assert_eq!(rig.bits(), &before[..], "the bitmap is as it was");
            assert_eq!(SPARE_OUT.blocks.load(Ordering::Relaxed), 4);
            // Given back, a spare block frees nothing the search takes.
            rig.bits()[4096 / 32..].fill(0);
            rig.give_back(first + 256, 100);
            assert_eq!(tally(rig.bits(), 4096), (2048, 1));
            assert_eq!(rig.cut(32), first + (256 + 112 + 65_536 + 32) % LEAST_SPARE);
            // A block of the heap given back is found again.
            rig.give_back(rig.heap + 512, 256);
            assert_eq!(rig.cut(256), rig.heap + 512);
        }

        /// The free runs of at least `least` units among the first `units`.
        fn runs(words: &[u32], units: usize, least: usize) -> Vec<(usize, usize)> {
            let (mut found, mut first) = (Vec::new(), None);
            for unit in 0..=units {
                let free = unit < units && words[unit / 32] >> (unit % 32) & 1 != 0;
                match (free, first) {
                    (true, None) => first = Some(unit),
                    (false, Some(from)) => {
                        if unit - from >= least {
                            found.push((from, unit));
                        }
                        first = None;
                    }
                    _ => {}
                }
            }
            found
        }

        /// But for one: the heap's very last units, when they are just as many as are asked for. The title's search goes
        /// by "less than" there, in its own heap as in the larger one.
        #[test]
        fn a_run_there_is_is_found_wherever_the_search_begins() {
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            const UNITS: usize = 1024;
            let mut seed = 0x2545_F491_4F6C_DD1Du64;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 11) as usize
            };
            for spared in [false, true] {
                let Some(rig) = Rig::new(if spared { UNITS + 8192 } else { UNITS }) else { return };
                if spared {
                    rig.spare(UNITS, LEAST_SPARE);
                }
                let (mut cuts, mut missed) = (0, Vec::new());
                for _ in 0..20_000 {
                    // A few free runs of one to forty units, and what is behind the heap's units as it may be.
                    rig.bits()[..UNITS / 32].fill(0);
                    for _ in 0..1 + next() % 6 {
                        let first = next() % UNITS;
                        for unit in first..(first + 1 + next() % 40).min(UNITS) {
                            rig.bits()[unit / 32] |= 1 << (unit % 32);
                        }
                    }
                    let units = 1 + next() % 40;
                    let there = runs(rig.bits(), UNITS, units);
                    if there.is_empty() {
                        continue;
                    }
                    cuts += 1;
                    let at = rig.cut(units * 16);
                    let from = at.wrapping_sub(rig.heap) / 16;
                    if there.iter().any(|&(first, end)| from >= first && from + units <= end) {
                        assert!(runs(rig.bits(), UNITS, 1).iter().all(|&(first, end)| end <= from || first >= from + units));
                    } else {
                        assert!(at < rig.heap || at >= rig.heap + UNITS * 16, "a block that is taken");
                        missed.push((units, there));
                    }
                }
                assert!(cuts > 10_000, "{cuts}");
                for (units, there) in missed {
                    assert_eq!(there, [(UNITS - units, UNITS)], "{units} units, spared {spared}");
                }
            }
        }

        #[test]
        fn eight_threads_that_find_no_room_never_get_the_same_stretch() {
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rig) = Rig::new(4096 + (SPARE + LARGEST) / 16) else { return };
            rig.spare(4096, SPARE);
            rig.in_shreds();
            let blocks = Mutex::new(Vec::new());
            std::thread::scope(|s| {
                for thread in 0..8 {
                    let (rig, blocks) = (&rig, &blocks);
                    s.spawn(move || {
                        let sizes = (0..1000).map(|n| 32 + (n * 7 + thread) % 8 * 16);
                        let mine: Vec<_> = sizes.map(|bytes| (rig.cut(bytes), bytes)).collect();
                        blocks.lock().unwrap().extend(mine);
                    });
                }
            });
            let mut blocks = blocks.into_inner().unwrap();
            blocks.sort_unstable();
            let mut at = rig.heap + 4096 * 16;
            for (block, bytes) in blocks {
                assert_eq!(block, at, "one behind the other, none twice, none lost");
                at += bytes;
            }
            assert!(at < rig.heap + 4096 * 16 + SPARE, "not around yet");
            assert_eq!(SPARE_OUT.blocks.load(Ordering::Relaxed), 8000);
        }

        /// How long the title's allocator looks for a block, by how full the heap is: run by hand, in release.
        #[test]
        #[ignore = "a measure"]
        fn bench_a_block_by_how_full_the_heap_is() {
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let units = TITLES_BYTES / 16;
            for (what, taken) in [("half full", 50), ("90 % full", 90), ("97 % full", 97), ("99 % full", 99), ("99.7 % full", 997)] {
                let Some(rig) = Rig::new(units + 8192) else { return };
                rig.spare(units, LEAST_SPARE);
                // Holes of one to eight units spread over the heap until so much of it is free.
                let free = units * if taken > 100 { 1000 - taken } else { (100 - taken) * 10 } / 1000;
                rig.bits().fill(0);
                let (mut seed, mut left) = (0x2545_F491_4F6C_DD1Du64, free);
                while left > 0 {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let (at, many) = ((seed >> 20) as usize % (units - 8), (1 + (seed >> 50) as usize % 8).min(left));
                    for u in at..at + many {
                        rig.bits()[u / 32] |= 1 << (u % 32);
                    }
                    left -= many;
                }
                let start = Instant::now();
                let times = 200;
                for _ in 0..times {
                    let at = rig.cut(256);
                    if at < rig.heap + units * 16 {
                        rig.give_back(at, 256);
                    }
                }
                println!(
                    "{what}: {:.1} us a block of 256 bytes, {} of {times} found no room",
                    start.elapsed().as_secs_f64() * 1e6 / f64::from(times),
                    SPARE_OUT.blocks.load(Ordering::Relaxed)
                );
            }
        }
    }
}
