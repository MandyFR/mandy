//! The slots of the title's locks for things.
//!
//! A thing (a vehicle, a person) has no lock of its own: while somebody wants it, it is lent one of
//! 64, from a list all threads take from and give back to by one locked word. Most often the thread
//! that gives one back takes the next. Here a thread that updates things keeps up to two of them
//! for itself, and that word stays where it is.
//!
//! The title has that code in place in 192 functions, so ours is put over it there, no longer than
//! it was ([`sites`]); a thread that has no slots of its own goes the title's way in it, and so do
//! the places left as they were. [`SEATS`] threads keep two each at most: 40 slots are left for all.
//!
//! What a thread keeps is in one of the words Windows has for programs in every thread's block, at
//! a fixed place from `gs`. (Adapted from a GPL-3.0-or-later port.)
mod sites;

use std::cell::Cell;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering::*};
use std::sync::{Mutex, OnceLock, PoisonError};

use sites::{GIVES, TAKES};

/// The list: how often it changed, its first (at bit 32) and the one behind that (at bit 48); and
/// of each slot which is behind it.
const HEAD: usize = 0xA9B_3DA8;
const BEHIND: usize = 0xA9B_3D20;
/// No slot; the title waits for one.
const NONE: u16 = 0x40;
/// The title's update of a thing.
const UPDATE: usize = 0x53_7580;

/// In a thread's word: it may keep slots. Below are up to two, each one more than its number.
const LIVE: u32 = 1 << 31;
const SEATS: u16 = 12;
/// From one thread's slots to the next one's: their locks (24 bytes) then share no line.
const APART: u16 = 5;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Reg {
    Rbx = 3,
    Rbp = 5,
    Rsi = 6,
    Rdi = 7,
    R8 = 8,
    R11 = 11,
    R12 = 12,
    R13 = 13,
    R14 = 14,
    R15 = 15,
}

/// Where a thread's word is from `gs`, once there is one.
static WORD: OnceLock<Option<i32>> = OnceLock::new();
static SEATED: Mutex<u16> = Mutex::new(0);

thread_local! {
    static SAT: Cell<bool> = const { Cell::new(false) };
}

/// One of the 64 words of a thread's block that whoever asks gets, nought in every thread.
fn word() -> Option<i32> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn TlsAlloc() -> u32;
        fn TlsFree(word: u32) -> i32;
    }
    *WORD.get_or_init(|| {
        // SAFETY: gives a number, and takes back one that nobody was told of.
        unsafe {
            match TlsAlloc() {
                n @ 0..64 => Some(0x1480 + 8 * n as i32),
                u32::MAX => None,
                n => {
                    TlsFree(n);
                    None
                }
            }
        }
    })
}

/// # Safety
/// `at` is [`word`]'s.
unsafe fn set_word(at: i32, value: u32) {
    // SAFETY: this thread's own, which is ours.
    unsafe {
        std::arch::asm!("mov gs:[{}], {:e}", in(reg) i64::from(at), in(reg) value, options(nostack));
    }
}

/// The title's list.
struct List(usize);

impl List {
    fn head(&self) -> &AtomicU64 {
        // SAFETY: the title's, for as long as it is mapped.
        unsafe { AtomicU64::from_ptr((self.0 + HEAD) as *mut u64) }
    }

    fn behind(&self, slot: u16) -> &AtomicU16 {
        // SAFETY: as above. (There is one for none too.)
        unsafe { AtomicU16::from_ptr((self.0 + BEHIND + 2 * usize::from(slot)) as *mut u16) }
    }

    /// As the title takes one, but that none is an answer.
    fn take(&self) -> Option<u16> {
        let mut seen = self.head().load(Acquire);
        loop {
            let slot = (seen >> 32) as u16;
            if slot >= NONE {
                return None;
            }
            let next = (seen >> 48) as u16;
            let after = self.behind(next).load(Acquire);
            let new = u64::from((seen as u32).wrapping_add(1))
                | u64::from(next) << 32
                | u64::from(after) << 48;
            match self.head().compare_exchange(seen, new, AcqRel, Acquire) {
                Ok(_) => return Some(slot),
                Err(now) => seen = now,
            }
        }
    }

    fn give(&self, slot: u16) {
        let mut seen = self.head().load(Acquire);
        loop {
            let first = (seen >> 32) as u16;
            self.behind(slot).store(first, Release);
            let new = u64::from(seen as u32) | u64::from(slot) << 32 | u64::from(first) << 48;
            match self.head().compare_exchange(seen, new, AcqRel, Acquire) {
                Ok(_) => return,
                Err(now) => seen = now,
            }
        }
    }

    /// The word of a thread that sits down, if there is a seat: with its two slots, or what of
    /// them nobody has just now.
    fn seat(&self) -> Option<u32> {
        let mut seated = SEATED.lock().unwrap_or_else(PoisonError::into_inner);
        if *seated == SEATS {
            return None;
        }
        let first = *seated * APART;
        *seated += 1;
        let mut others = Vec::with_capacity(NONE.into());
        let mut kept = 0;
        while kept >> 8 == 0
            && let Some(slot) = self.take()
        {
            if slot == first || slot == first + 1 {
                kept = kept << 8 | u32::from(slot + 1);
            } else {
                others.push(slot);
            }
        }
        others.into_iter().rev().for_each(|slot| self.give(slot));
        Some(kept | LIVE)
    }
}

/// The title updates a thing (`title+0x537580`): its thread sits down first.
///
/// # Safety
/// As the title calls its own.
pub(crate) unsafe extern "win64" fn updated(thing: *const u8) -> u32 {
    if !SAT.get() {
        SAT.set(true);
        if let Some(&Some(at)) = WORD.get()
            && let Some(kept) = List(crate::title()).seat()
        {
            // SAFETY: a word of ours.
            unsafe { set_word(at, kept) };
        }
    }
    let update = crate::title() + UPDATE;
    // SAFETY: by contract.
    unsafe {
        std::mem::transmute::<usize, unsafe extern "win64" fn(*const u8) -> u32>(update)(thing)
    }
}

/// Code for one place, as long as the title's there.
struct Code {
    bytes: Vec<u8>,
    at: usize,
    word: i32,
    jumps: Vec<(usize, Label)>,
    marks: [usize; 3],
}

#[derive(Clone, Copy)]
enum Label {
    Done,
    Shared,
    Again,
}

impl Code {
    fn new(at: usize, word: i32) -> Self {
        Self {
            bytes: Vec::with_capacity(128),
            at,
            word,
            jumps: Vec::new(),
            marks: [0; 3],
        }
    }

    fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn mark(&mut self, label: Label) {
        self.marks[label as usize] = self.bytes.len();
    }

    fn jump(&mut self, opcode: u8, label: Label) {
        self.bytes.push(opcode);
        self.jumps.push((self.bytes.len(), label));
        self.bytes.push(0);
    }

    /// An instruction that ends in how far `target` is from its end.
    fn reach(&mut self, begins: &[u8], target: usize) {
        self.put(begins);
        let next = self.at + self.bytes.len() + 4;
        self.put(&(target.wrapping_sub(next) as i32).to_le_bytes());
    }

    /// `eax` is the thread's word; without a seat, on to the shared list.
    fn load_word(&mut self) {
        self.put(&[0x65, 0x8B, 0x04, 0x25]); // mov eax, gs:[word]
        self.put(&self.word.to_le_bytes());
        self.put(&[0x85, 0xC0]); // test eax, eax
        self.jump(0x79, Label::Shared); // jns
    }

    /// The thread's word is `eax`, and it is done.
    fn store_word(&mut self) {
        self.put(&[0x0D, 0, 0, 0, 0x80]); // or eax, LIVE
        self.put(&[0x65, 0x89, 0x04, 0x25]); // mov gs:[word], eax
        self.put(&self.word.to_le_bytes());
        self.jump(0xEB, Label::Done);
    }

    fn finish(mut self, len: usize) -> Option<Vec<u8>> {
        if self.bytes.len() < len {
            self.jump(0xEB, Label::Done);
        }
        self.marks[Label::Done as usize] = len;
        for &(place, label) in &self.jumps {
            let to = self.marks[label as usize] as isize - (place as isize + 1);
            self.bytes[place] = i8::try_from(to).ok()? as u8;
        }
        if self.bytes.len() > len {
            return None;
        }
        self.bytes.resize(len, 0xCC);
        Some(self.bytes)
    }
}

/// `dl` is a slot's number then. `table` holds where [`BEHIND`] is; without one `r8` does after.
fn take(base: usize, word: i32, at: usize, len: usize, table: Option<Reg>) -> Option<Vec<u8>> {
    let mut code = Code::new(at, word);
    if table.is_none() {
        code.reach(&[0x4C, 0x8D, 0x05], base + BEHIND); // lea r8, [BEHIND]
    }
    code.load_word();
    code.put(&[0x0F, 0xB6, 0xD0, 0xFF, 0xCA]); // movzx edx, al; dec edx
    code.jump(0x78, Label::Shared); // js
    code.put(&[0xC1, 0xE8, 0x08, 0x0F, 0xB6, 0xC0]); // shr eax, 8; movzx eax, al
    code.store_word();
    code.mark(Label::Shared);
    code.reach(&[0x48, 0x8B, 0x05], base + HEAD); // mov rax, [HEAD]
    code.mark(Label::Again);
    code.put(&[0x48, 0x89, 0xC2, 0x48, 0xC1, 0xEA, 0x20]); // mov rdx, rax; shr rdx, 32
    code.put(&[0x66, 0x83, 0xFA, NONE as u8]); // cmp dx, NONE
    code.jump(0x74, Label::Shared); // je
    code.put(&[0x49, 0x89, 0xC1, 0x44, 0x8D, 0x50, 0x01]); // mov r9, rax; lea r10d, [rax + 1]
    code.put(&[0x49, 0xC1, 0xE9, 0x30]); // shr r9, 48
    let table = table.unwrap_or(Reg::R8);
    let (far, low) = (table as u8 >> 3, table as u8 & 7);
    // What is read is in `r8`, or in `r11` if the table is in `r8`.
    let to = if table == Reg::R8 { 3 } else { 0 };
    // movzx to, word [table + 2 * r9]; shl r9, 32; shl to, 48; or r9, to
    code.put(&[0x46 | far, 0x0F, 0xB7, 0x04 | to << 3, 0x48 | low]);
    code.put(&[0x49, 0xC1, 0xE1, 0x20, 0x49, 0xC1, 0xE0 | to, 0x30]);
    code.put(&[0x4D, 0x09, 0xC1 | to << 3]);
    code.put(&[0x4D, 0x09, 0xCA]); // or r10, r9
    code.reach(&[0xF0, 0x4C, 0x0F, 0xB1, 0x15], base + HEAD); // lock cmpxchg [HEAD], r10
    code.jump(0x75, Label::Again); // jne
    code.finish(len)
}

/// The slot whose number is in `slot` is free then.
fn give(base: usize, word: i32, at: usize, len: usize, slot: Reg) -> Option<Vec<u8>> {
    let (far, low) = (slot as u8 >> 3, slot as u8 & 7);
    let mut code = Code::new(at, word);
    code.load_word();
    code.put(&[0xA9, 0, 0xFF, 0, 0]); // test eax, 0xff00
    code.jump(0x75, Label::Shared); // jne: it has two
    code.put(&[0xC1, 0xE0, 0x08, 0x40 | far, 0x8D]); // shl eax, 8; lea ecx, [slot + 1]
    match low {
        4 => code.put(&[0x4C, 0x24, 0x01]),
        _ => code.put(&[0x48 | low, 0x01]),
    }
    code.put(&[0x09, 0xC8]); // or eax, ecx
    code.store_word();
    code.mark(Label::Shared);
    code.reach(&[0x4C, 0x8D, 0x05], base + BEHIND); // lea r8, [BEHIND]
    code.reach(&[0x48, 0x8B, 0x05], base + HEAD); // mov rax, [HEAD]
    code.mark(Label::Again);
    code.put(&[0x48, 0x89, 0xC1, 0x48, 0xC1, 0xE9, 0x20]); // mov rcx, rax; shr rcx, 32
    code.put(&[0x66, 0x41 | far << 1, 0x89, 0x0C, 0x40 | low << 3]); // mov [r8 + 2 * slot], cx
    code.put(&[0x0F, 0xB7, 0xC9, 0xC1, 0xE1, 0x10]); // movzx ecx, cx; shl ecx, 16
    code.put(&[0x40 | far, 0x0B, 0xC8 | low]); // or ecx, slot
    code.put(&[0x48, 0xC1, 0xE1, 0x20, 0x89, 0xC2, 0x48, 0x09, 0xD1]); // shl rcx, 32; mov edx, eax; or rcx, rdx
    code.reach(&[0xF0, 0x48, 0x0F, 0xB1, 0x0D], base + HEAD); // lock cmpxchg [HEAD], rcx
    code.jump(0x75, Label::Again); // jne
    code.finish(len)
}

/// Where the title takes slots and gives them back, with how long its code there is.
pub(crate) fn places() -> impl Iterator<Item = (usize, usize)> {
    let takes = TAKES.iter().map(|&(rva, table)| (rva, take_len(table)));
    takes.chain(GIVES.iter().map(|&(rva, len, _)| (rva, len)))
}

/// (It finds the table, if nobody has.)
fn take_len(table: Option<Reg>) -> usize {
    if table.is_none() { 122 } else { 115 }
}

/// What is to be written over the title's code, place by place, if all of it is the one known.
///
/// # Safety
/// The title is mapped at `base`.
pub(crate) unsafe fn changes(base: usize) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let mut all = 0xCBF2_9CE4_8422_2325u64;
    for (rva, len) in places() {
        // SAFETY: by contract.
        for &byte in unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) } {
            all = (all ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
        }
    }
    if all != sites::ALL {
        return Err(format!("the code around the slots is another ({all:#x})"));
    }
    let word = word().ok_or("no word in a thread's block is free")?;
    let takes = TAKES.iter().map(|&(rva, table)| {
        let len = take_len(table);
        (rva, take(base, word, base + rva, len, table))
    });
    let gives = GIVES
        .iter()
        .map(|&(rva, len, slot)| (rva, give(base, word, base + rva, len, slot)));
    takes
        .chain(gives)
        .map(|(rva, code)| Ok((rva, code.ok_or(format!("+{rva:#x}: ours is longer"))?)))
        .collect()
}

#[cfg(test)]
mod tests;
