use super::*;
use crate::testing::{Random, alone, jump_to, title as title_at};
use iced_x86::{ConditionCode, OpAccess, OpKind, Register};
use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic,
};
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::time::Instant;

/// All registers but `rsp`, by number (its place is not used).
type Regs = [u64; 16];

/// Goes to `at`, code that ends in a jump to [`back`], with these registers, and leaves them as
/// they were then.
#[unsafe(naked)]
unsafe extern "win64" fn run(at: usize, regs: *mut Regs) {
    std::arch::naked_asm!(
        "push rbx",
        "push rbp",
        "push rsi",
        "push rdi",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "push rdx",
        "push rcx",
        "mov rax, rdx",
        "mov rcx, [rax + 8]",
        "mov rdx, [rax + 16]",
        "mov rbx, [rax + 24]",
        "mov rbp, [rax + 40]",
        "mov rsi, [rax + 48]",
        "mov rdi, [rax + 56]",
        "mov r8, [rax + 64]",
        "mov r9, [rax + 72]",
        "mov r10, [rax + 80]",
        "mov r11, [rax + 88]",
        "mov r12, [rax + 96]",
        "mov r13, [rax + 104]",
        "mov r14, [rax + 112]",
        "mov r15, [rax + 120]",
        "mov rax, [rax]",
        "jmp qword ptr [rsp]",
    )
}

#[unsafe(naked)]
unsafe extern "win64" fn back() {
    std::arch::naked_asm!(
        "push rax",
        "mov rax, [rsp + 16]",
        "mov [rax + 8], rcx",
        "mov [rax + 16], rdx",
        "mov [rax + 24], rbx",
        "mov [rax + 40], rbp",
        "mov [rax + 48], rsi",
        "mov [rax + 56], rdi",
        "mov [rax + 64], r8",
        "mov [rax + 72], r9",
        "mov [rax + 80], r10",
        "mov [rax + 88], r11",
        "mov [rax + 96], r12",
        "mov [rax + 104], r13",
        "mov [rax + 112], r14",
        "mov [rax + 120], r15",
        "pop rcx",
        "mov [rax], rcx",
        "add rsp, 16",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rdi",
        "pop rsi",
        "pop rbp",
        "pop rbx",
        "ret",
    )
}

/// The title's bytes that a test writes over, put back at its end.
struct Kept(Vec<(usize, Vec<u8>)>);

impl Kept {
    fn put(&mut self, at: usize, code: &[u8]) {
        let len = code.len();
        // SAFETY: the title mapped for tests, which one test at a time has.
        unsafe {
            self.0.push((
                at,
                std::slice::from_raw_parts(at as *const u8, len).to_vec(),
            ));
            (at as *mut u8).copy_from(code.as_ptr(), len);
        }
    }

    /// [`run`] of the code before `end` comes back then.
    fn end(&mut self, end: usize) {
        // SAFETY: as above.
        unsafe {
            let there = std::slice::from_raw_parts(end as *const u8, 14).to_vec();
            self.0.push((end, there));
            jump_to(end, back as *const () as usize);
        }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        for (at, code) in self.0.iter().rev() {
            // SAFETY: as above.
            unsafe { (*at as *mut u8).copy_from(code.as_ptr(), code.len()) };
        }
    }
}

fn ready() -> Option<(usize, i32)> {
    let base = title_at()?;
    crate::TITLE.store(base, Relaxed);
    Some((base, word().unwrap()))
}

fn read_word(at: i32) -> u32 {
    let value: u32;
    // SAFETY: this thread's own word.
    unsafe {
        std::arch::asm!("mov {:e}, gs:[{}]", out(reg) value, in(reg) i64::from(at), options(nostack));
    }
    value
}

/// Fills the title's list with `slots`, the first of them first.
fn fill(list: &List, slots: &[u16]) {
    let at = |n: usize| slots.get(n).copied().unwrap_or(NONE);
    for (n, slot) in slots.iter().enumerate() {
        list.behind(*slot).store(at(n + 1), SeqCst);
    }
    list.behind(NONE).store(NONE, SeqCst);
    let head = 77 | u64::from(at(0)) << 32 | u64::from(at(1)) << 48;
    list.head().store(head, SeqCst);
}

/// The slots in it, in order.
fn listed(list: &List) -> Vec<u16> {
    let head = list.head().load(SeqCst);
    let mut slots = vec![(head >> 32) as u16];
    while let Some(&last) = slots.last()
        && last != NONE
    {
        slots.push(list.behind(last).load(SeqCst));
    }
    assert_eq!(slots.get(1).copied().unwrap_or(NONE), (head >> 48) as u16);
    slots.pop();
    slots
}

fn some_slots(random: &mut Random, least: usize) -> Vec<u16> {
    let mut slots: Vec<u16> = (0..NONE).collect();
    (1..64)
        .rev()
        .for_each(|n| slots.swap(n, random.below(n + 1)));
    slots.truncate(least + random.below(60 - least));
    slots
}

/// Each place, once with the title's code and once with ours: without a seat all is as after the
/// title's, and with one the list stays and the slot is the thread's.
#[test]
fn slots_go_as_by_the_title() {
    let _one = alone();
    let Some((base, word)) = ready() else { return };
    let list = List(base);
    let mut random = Random(41);
    // SAFETY: the title is mapped there.
    let changes = unsafe { changes(base) }.unwrap();
    assert_eq!(changes.len(), TAKES.len() + GIVES.len());
    for (n, (rva, code)) in changes.iter().enumerate() {
        let taken = TAKES.get(n).map(|t| t.1);
        let given = n.checked_sub(TAKES.len()).map(|n| GIVES[n].2 as usize);
        let mut kept = Kept(Vec::new());
        kept.end(base + rva + code.len());
        let go = |kept: &mut Kept, ours: bool, word_is: u32, slots: &[u16], regs: Regs| {
            fill(&list, slots);
            if ours && kept.0.len() == 1 {
                kept.put(base + rva, code);
            }
            let mut regs = regs;
            // SAFETY: code of one place, which ends at `back`; a word of ours.
            unsafe {
                set_word(word, word_is);
                run(base + rva, &mut regs);
            }
            let left = read_word(word);
            // SAFETY: as above.
            unsafe { set_word(word, 0) };
            (regs, left, listed(&list), list.head().load(SeqCst))
        };
        let mut rounds = Vec::new();
        for _ in 0..12 {
            let slots = some_slots(&mut random, 2);
            let mut regs: Regs = std::array::from_fn(|_| random.next());
            if let Some(Some(table)) = taken {
                regs[table as usize] = (base + BEHIND) as u64;
            }
            let free = (0..NONE).find(|s| !slots.contains(s)).unwrap();
            if let Some(slot) = given {
                regs[slot] = u64::from(free);
                if let Some(table) = table_of(base, *rva, code.len()) {
                    regs[table] = (base + BEHIND) as u64;
                }
            }
            let theirs = go(&mut kept, false, 0, &slots, regs);
            rounds.push((slots, regs, free, theirs));
        }
        for (slots, regs, free, theirs) in rounds {
            let ours = go(&mut kept, true, 0, &slots, regs);
            assert_eq!((&theirs.2, theirs.3), (&ours.2, ours.3), "{rva:#x}");
            if taken.is_some() {
                assert_eq!(theirs.0[2] as u8, ours.0[2] as u8, "{rva:#x}");
                assert_eq!(ours.0[2] as u16, slots[0]);
            }
            // With one kept, with none, and with two.
            for word_is in [LIVE | 6, LIVE, LIVE | 6 << 8 | 9] {
                let seated = go(&mut kept, true, word_is, &slots, regs);
                let shared = match (taken, word_is & 0xFFFF) {
                    (Some(_), n) => n == 0,
                    (None, n) => n >> 8 != 0,
                };
                if shared {
                    assert_eq!((&theirs.2, theirs.3), (&seated.2, seated.3), "{rva:#x}");
                    assert_eq!(seated.1, word_is);
                    continue;
                }
                assert_eq!(seated.2, slots, "{rva:#x}");
                if taken.is_some() {
                    assert_eq!(seated.0[2], u64::from((word_is & 0xFF) - 1));
                    assert_eq!(seated.1, LIVE | (word_is & 0xFFFF) >> 8);
                } else {
                    let first = (word_is & 0xFF) << 8;
                    assert_eq!(seated.1, LIVE | first | u32::from(free + 1), "{rva:#x}");
                }
            }
        }
    }
}

/// The register that code which gives a slot back finds the title's table in, if it has not put it
/// there itself.
fn table_of(base: usize, rva: usize, len: usize) -> Option<usize> {
    // SAFETY: the title is mapped there.
    let code = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) };
    let all = || Decoder::with_ip(64, code, rva as u64, DecoderOptions::NONE).into_iter();
    let store =
        all().find(|one| one.memory_index() != Register::None && one.mnemonic() == Mnemonic::Mov);
    let table = store?.memory_base();
    let own = all().any(|one| one.mnemonic() == Mnemonic::Lea && one.op0_register() == table);
    (!own).then(|| number(table).unwrap())
}

fn number(register: Register) -> Option<usize> {
    let full = register.full_register();
    full.is_gpr64().then(|| full.number())
}

/// What the title's code does after a place with the registers that ours leaves otherwise: nothing.
/// (And nothing goes into the middle of a place.)
#[test]
fn nobody_reads_what_ours_leaves_otherwise() {
    let _one = alone();
    let Some((base, _)) = ready() else { return };
    // SAFETY: the title is mapped there.
    let read = |at: usize| unsafe { ((base + at) as *const u32).read_unaligned() } as usize;
    // Its functions' beginnings and ends.
    let (table, size) = (0xABC_F000, 0x36_CBAC);
    let functions: Vec<(usize, usize)> = (0..size / 12)
        .map(|n| (read(table + n * 12), read(table + n * 12 + 4)))
        .collect();
    let decode = |at: usize| -> Instruction {
        // SAFETY: as above.
        let code = unsafe { std::slice::from_raw_parts((base + at) as *const u8, 15) };
        Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE).decode()
    };
    // SAFETY: the title is mapped there.
    let changes = unsafe { changes(base) }.unwrap();
    let mut factory = InstructionInfoFactory::new();
    let mut found = Vec::new();
    for (n, (rva, code)) in changes.iter().enumerate() {
        let taken = n < TAKES.len();
        // What ours writes there, what the title's does, and what is known in that afterwards: all
        // else is of the list as it happened to be, which nobody can count on.
        // SAFETY: as above.
        let there = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, code.len()) };
        let [mut ours, mut theirs, mut known] = [0u32; 3];
        for (bytes, title) in [(&code[..], false), (there, true)] {
            let mut decoder = Decoder::with_ip(64, bytes, *rva as u64, DecoderOptions::NONE);
            while decoder.can_decode() {
                let one = decoder.decode();
                if one.flow_control() == FlowControl::Interrupt {
                    break;
                }
                let number_in = one.op_count() == 2
                    && (OpKind::Immediate8..=OpKind::Immediate32to64).contains(&one.op1_kind());
                let fixed = one.condition_code() != ConditionCode::None
                    && one.op_count() == 1
                    && one.op0_kind() == OpKind::Register
                    || one.mnemonic() == Mnemonic::Lea && one.is_ip_rel_memory_operand()
                    || one.mnemonic() == Mnemonic::Mov && number_in;
                for used in factory.info(&one).used_registers() {
                    if !matches!(used.access(), OpAccess::Read | OpAccess::CondRead)
                        && let Some(n) = number(used.register())
                    {
                        *if title { &mut theirs } else { &mut ours } |= 1 << n;
                        known |= u32::from(fixed && title) << n;
                    }
                }
            }
        }
        // (Where one is taken and the table found, both leave that in `r8`.)
        let first = decode(*rva);
        let table =
            taken && first.mnemonic() == Mnemonic::Lea && first.op0_register() == Register::R8;
        let known = known & !(u32::from(table) << 8);
        let other = ours & !theirs | known;
        if let Some(Some(table)) = TAKES.get(n).map(|t| t.1) {
            assert_eq!(ours >> table as usize & 1, 0, "{rva:#x} loses its table");
        }
        // Every way on from its end, until each of those is written anew.
        // (By the lowest byte, and by all of it; and whether in a function called there.)
        let mut open = vec![(rva + code.len(), [other; 2], true, false)];
        let mut been = std::collections::HashSet::new();
        while let Some((mut at, mut other, mut flags, called)) = open.pop() {
            while (other != [0; 2] || flags) && been.insert((at, other, flags, called)) {
                let one = decode(at);
                assert!(!one.is_invalid(), "{at:#x}");
                let mut written = [0u32; 2];
                for used in factory.info(&one).used_registers() {
                    let Some(n) = number(used.register()) else {
                        continue;
                    };
                    let bytes = used.register().size();
                    // (One called may put a byte in it and take all, for that byte.)
                    let all = bytes > 1 && !called;
                    let reads = !matches!(used.access(), OpAccess::Write | OpAccess::CondWrite);
                    if reads && other[usize::from(all)] >> n & 1 != 0 {
                        found.push(format!(
                            "{rva:#x}: {:?} is read at {at:#x}",
                            used.register()
                        ));
                    }
                    if matches!(used.access(), OpAccess::Write) {
                        written[0] |= 1 << n;
                        written[1] |= u32::from(bytes >= 4) << n;
                    }
                }
                if flags && one.rflags_read() != 0 {
                    found.push(format!("{rva:#x}: flags are read at {at:#x}"));
                }
                flags &= one.rflags_modified() == 0;
                other = [other[0] & !written[0], other[1] & !written[1]];
                let to = one.near_branch_target() as usize;
                match one.flow_control() {
                    FlowControl::Next => at += one.len(),
                    FlowControl::ConditionalBranch => {
                        open.push((to, other, flags, called));
                        at += one.len();
                    }
                    FlowControl::UnconditionalBranch => at = to,
                    FlowControl::Return => {
                        if other[0] & 1 != 0 {
                            found.push(format!("{rva:#x}: rax goes back at {at:#x}"));
                        }
                        break;
                    }
                    // What it is called with it may read; the rest nobody has after.
                    FlowControl::Call => {
                        let given = other.map(|o| o & (1 << 1 | 1 << 2 | 1 << 8 | 1 << 9));
                        open.push((to, given, false, true));
                        break;
                    }
                    // One called has not used it up to here, and what it calls gets what it gives.
                    FlowControl::IndirectCall
                    | FlowControl::IndirectBranch
                    | FlowControl::Interrupt
                        if called =>
                    {
                        break;
                    }
                    FlowControl::IndirectCall => {
                        let given = other[0] & (1 << 1 | 1 << 2 | 1 << 8 | 1 << 9);
                        if given != 0 {
                            found.push(format!("{rva:#x}: called with {given:#x} at {at:#x}"));
                        }
                        break;
                    }
                    flow => {
                        found.push(format!("{rva:#x}: {flow:?} at {at:#x}"));
                        break;
                    }
                }
            }
        }
        // (One without an entry reaches from the one before to the one after.)
        let next = functions.partition_point(|f| f.0 <= *rva);
        let (from, to) = match functions[next - 1] {
            (from, to) if *rva < to => (from, to),
            (_, before) => (before, functions[next].0),
        };
        let mut at = from;
        while at < to {
            let one = decode(at);
            let target = one.near_branch_target() as usize;
            // (Those that find the table begin again behind that, and so does ours.)
            let again = taken && TAKES[n].1.is_none() && target == rva + 7;
            let inside = |at: usize| at > *rva && at < rva + code.len() && !again;
            if inside(target) && !(at >= *rva && at < rva + code.len()) {
                found.push(format!("{rva:#x}: {at:#x} goes to {target:#x}"));
            }
            at += one.len();
        }
    }
    found.sort();
    found.dedup();
    assert!(found.is_empty(), "{} : {found:#?}", found.len());
}

/// One place that takes and one that gives back.
fn pair(changes: &[(usize, Vec<u8>)]) -> [(usize, Vec<u8>); 2] {
    let of = |rva: usize| changes.iter().find(|c| c.0 == rva).unwrap().clone();
    [of(0x53_797B), of(0x53_7E1E)]
}

/// A seat for this thread, as [`updated`] finds it one.
fn sit(base: usize, word: i32) {
    if let Some(kept) = List(base).seat() {
        // SAFETY: a word of ours.
        unsafe { set_word(word, kept) };
    }
}

unsafe fn take_one(at: usize) -> usize {
    let mut regs = [0; 16];
    // SAFETY: the caller's.
    unsafe { run(at, &mut regs) };
    usize::from(regs[2] as u8)
}

unsafe fn give_one(at: usize, slot: usize) {
    let mut regs = [0; 16];
    regs[Reg::R13 as usize] = slot as u64;
    // SAFETY: the caller's.
    unsafe { run(at, &mut regs) };
}

#[test]
fn no_slot_is_lost_or_lent_twice() {
    let _one = alone();
    let Some((base, word)) = ready() else { return };
    // SAFETY: the title is mapped there.
    let [take, give] = pair(&unsafe { changes(base) }.unwrap());
    let mut kept = Kept(Vec::new());
    for (rva, code) in [&take, &give] {
        kept.end(base + rva + code.len());
        kept.put(base + rva, code);
    }
    fill(&List(base), &(0..NONE).collect::<Vec<_>>());
    *SEATED.lock().unwrap() = 0;
    let lent: Vec<AtomicU8> = (0..NONE).map(|_| AtomicU8::new(0)).collect();
    std::thread::scope(|scope| {
        // More than there are seats.
        for seed in 0..16 {
            let (lent, take, give) = (&lent, base + take.0, base + give.0);
            scope.spawn(move || {
                let mut random = Random(seed);
                sit(base, word);
                for _ in 0..30_000 {
                    // SAFETY: code of the two places, which ends at `back`.
                    unsafe {
                        let mine: Vec<_> = (0..random.below(3)).map(|_| take_one(take)).collect();
                        for &slot in &mine {
                            assert_eq!(lent[slot].fetch_add(1, SeqCst), 0, "{slot} twice");
                        }
                        for &slot in &mine {
                            lent[slot].fetch_sub(1, SeqCst);
                            give_one(give, slot);
                        }
                    }
                }
                // Back with what it has kept.
                let word = read_word(word);
                for slot in [word & 0xFF, word >> 8 & 0xFF] {
                    if slot != 0 {
                        List(base).give(slot as u16 - 1);
                    }
                }
            });
        }
    });
    let mut all = listed(&List(base));
    all.sort_unstable();
    assert!(all.into_iter().eq(0..NONE));
    *SEATED.lock().unwrap() = 0;
}

/// Threads that take a slot, have it for a while and give it back, with the title's code there
/// and with ours; with much else to do in between, and with little.
#[test]
#[ignore = "a measurement"]
fn ns_of_slots() {
    let _one = alone();
    let Some((base, word)) = ready() else { return };
    // SAFETY: the title is mapped there.
    let [take, give] = pair(&unsafe { changes(base) }.unwrap());
    let mut kept = Kept(Vec::new());
    for (rva, code) in [&take, &give] {
        kept.end(base + rva + code.len());
    }
    let mut results = Vec::new();
    for ours in [false, true] {
        if ours {
            for (rva, code) in [&take, &give] {
                kept.put(base + rva, code);
            }
        }
        for between in [0u32, 200, 1000] {
            for threads in [1, 4, 8, 12] {
                let mut best = f64::MAX;
                for _ in 0..7 {
                    fill(&List(base), &(0..NONE).collect::<Vec<_>>());
                    *SEATED.lock().unwrap() = 0;
                    let go = AtomicBool::new(false);
                    let ready = std::sync::Barrier::new(threads + 1);
                    let (take, give) = (base + take.0, base + give.0);
                    const TIMES: u32 = 20_000;
                    let took: f64 = std::thread::scope(|scope| {
                        let all: Vec<_> = (0..threads)
                            .map(|_| {
                                scope.spawn(|| {
                                    if ours {
                                        sit(base, word);
                                    }
                                    ready.wait();
                                    while !go.load(Acquire) {
                                        std::hint::spin_loop();
                                    }
                                    let from = Instant::now();
                                    let mut x = 1u64;
                                    for _ in 0..TIMES {
                                        // SAFETY: as in the test above.
                                        unsafe { give_one(give, take_one(take)) };
                                        for _ in 0..between {
                                            x = std::hint::black_box(x.wrapping_mul(3));
                                        }
                                    }
                                    from.elapsed().as_secs_f64() * 1e9 / f64::from(TIMES)
                                })
                            })
                            .collect();
                        ready.wait();
                        go.store(true, Release);
                        all.into_iter().map(|t| t.join().unwrap()).sum::<f64>()
                    });
                    best = best.min(took / threads as f64);
                }
                results.push((ours, between, threads, best));
            }
        }
    }
    let (theirs, ours) = results.split_at(results.len() / 2);
    for (a, b) in theirs.iter().zip(ours) {
        let less = (b.3 / a.3 - 1.0) * 100.0;
        println!(
            "{} threads, {} steps between: {:.0} ns the title's, {:.0} ns ours, {less:+.0} %",
            a.2, a.1, a.3, b.3
        );
    }
    *SEATED.lock().unwrap() = 0;
}
