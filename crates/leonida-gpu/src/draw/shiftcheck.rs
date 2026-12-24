//! `LEONIDA_PACKED_SHIFTS_CHECK=1` (off): whether the shifts the words of the tables' lists hold
//! (`leonida_shader::emit::PACKED_SHIFT_BITS`) are where a program expects them, counted on the host as
//! the lists are bound. Written for Leonida.
//!
//! A word that names a slot has in bits 29 and 30 the bytes the slot's raw view begins early by. A
//! program that takes the word as a slot has to leave them out: a slot with them is past the heap, so it reads the
//! null view at the heap's end, zeros. And one that takes the shift out of the word has it as it was when the list was
//! written, where the host's own table (`t<SLOT_SHIFTS>`) has it as it is when the card reads it. Counted, of the
//! words with a shift that a stage reads:
//!
//! - those its program reads as constants, and of them those it reads through the raw handle too (at an offset it
//!   computes, or past [`leonida_shader::emit::CONSTANT_WINDOW`]): the translator's `table_constants` leaves the bits
//!   in that handle's slot when constants have views of their own;
//! - those the table's layout names as constants, whatever the program does with them;
//! - those whose record is no buffer's: a slot that shows a texture, a structure or constants has no shift;
//! - those the program takes as a slot alone (a typed or a structured handle, a measure of the view): no fault.
//!
//! And of the slots the lists written name, those whose shift was another when the list was submitted, and when the card
//! was done with it: the word was out of date, and every read through it lay 4 to 12 bytes off.
//!
//! The host does this alike for every card, so one card's counts are every card's, but for where buffers lie.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crate::descriptor::host::{HostHeap, Shifts};
use leonida_shader::ResourceType;

/// Whether the words are looked at.
#[inline]
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_PACKED_SHIFTS_CHECK");
        if on {
            tracing::info!("packed shifts: every word of the tables' lists is looked at (LEONIDA_PACKED_SHIFTS_CHECK), slow");
        }
        on && leonida_shader::emit::packed_shifts()
    })
}

/// What is counted, in the module's order.
const WHAT: [&str; 7] = [
    "read as constants",
    "read as constants through the raw handle",
    "named as constants by the table's layout",
    "of a slot whose record is no buffer's",
    "taken as a slot alone",
    "naming a slot whose shift was another at the submission",
    "naming a slot whose shift was another when the card was done",
];
const SENT: usize = 5;
const DONE: usize = 6;
/// The words looked at, those with a shift, and of these the ones in lists of a stage's own, whose records and layout
/// are not looked at.
static WORDS: AtomicU64 = AtomicU64::new(0);
static SHIFTED: AtomicU64 = AtomicU64::new(0);
static OWN: AtomicU64 = AtomicU64::new(0);
static FOUND: [AtomicU64; WHAT.len()] = [const { AtomicU64::new(0) }; WHAT.len()];

/// The slots the lists written since the title's list began name, with the shift each had then.
#[derive(Default)]
pub(super) struct Written {
    shifts: Option<Arc<Shifts>>,
    slots: HashMap<u32, u8>,
    /// The list was submitted: the card may read it until its state is cleared.
    sent: bool,
}

/// What a stage does with an entry.
pub(super) struct Use {
    /// What the program names it as.
    pub(super) named: Option<ResourceType>,
    /// It reads constants there, and through the raw handle too.
    pub(super) constants: bool,
    pub(super) raw: bool,
    /// It takes the word as a slot alone.
    pub(super) slot_alone: bool,
}

/// The table's side of an entry: whether its layout names constants there, and whether its record is a buffer's view
/// (`None`: no record is known).
pub(super) struct Of {
    pub(super) constants: bool,
    pub(super) buffer: Option<bool>,
}

/// What there is to say of a word with a shift, by [`WHAT`].
fn found(used: &Use, of: Option<&Of>) -> [bool; SENT] {
    [
        used.constants || used.named == Some(ResourceType::Cbv),
        used.raw,
        of.is_some_and(|of| of.constants),
        of.is_some_and(|of| of.buffer == Some(false)),
        used.slot_alone,
    ]
}

/// Entry `k` of the table at root parameter `table`, word `word` as the lists are kept (without a shift), read by the
/// program `hash` as `used` says. `of`, asked only of a word with a shift: the table's side, but for a stage's own list.
pub(super) fn word(host: &HostHeap, word: u32, of: impl FnOnce() -> Option<Of>, used: &Use, place: (&str, u8, u32)) {
    WORDS.fetch_add(1, Relaxed);
    if word & leonida_shader::emit::BYTES_IN_HEAP != 0 {
        return;
    }
    let shift = host.shift_of(word) & 12;
    if shift == 0 {
        return;
    }
    SHIFTED.fetch_add(1, Relaxed);
    let of = of();
    if of.is_none() {
        OWN.fetch_add(1, Relaxed);
    }
    for (what, is) in found(used, of.as_ref()).into_iter().enumerate() {
        if is {
            FOUND[what].fetch_add(1, Relaxed);
            said(what, place, shift);
        }
    }
}

/// The first of each kind by program, table and entry, 16 of a kind.
fn said(what: usize, (hash, table, entry): (&str, u8, u32), shift: u32) {
    static SAID: Mutex<Vec<(usize, String, u8, u32)>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let known = |s: &(usize, String, u8, u32)| s.0 == what && s.1 == hash && (s.2, s.3) == (table, entry);
    if said.iter().filter(|s| s.0 == what).count() < 16 && !said.iter().any(known) {
        said.push((what, hash.to_owned(), table, entry));
        tracing::warn!(program = hash, table, entry, shift, "packed shifts: a word with a shift {} (the first of each are said)", WHAT[what]);
    }
}

impl Written {
    /// A list of `words` was written for the card with their shifts.
    pub(super) fn wrote(&mut self, host: &HostHeap, words: &[u32]) {
        if self.shifts.is_none() {
            self.shifts = host.shifts();
        }
        for &word in words {
            if word & leonida_shader::emit::BYTES_IN_HEAP == 0 {
                self.slots.entry(word).or_insert_with(|| host.shift_of(word) as u8);
            }
        }
    }

    /// The list goes to the card.
    pub(super) fn sent(&mut self) {
        self.compared(SENT);
        self.sent = true;
        line();
    }

    /// The list's slots are about to be given back: the card is done with it if it was submitted.
    pub(super) fn done(&mut self) {
        if std::mem::take(&mut self.sent) {
            self.compared(DONE);
        }
        self.shifts = None;
        self.slots.clear();
    }

    fn compared(&self, what: usize) {
        let Some(shifts) = &self.shifts else { return };
        for (slot, was, is) in moved(&self.slots, |slot| shifts.of(slot)) {
            FOUND[what].fetch_add(1, Relaxed);
            static SAID: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
            if SAID[what - SENT].fetch_add(1, Relaxed) < 16 {
                tracing::warn!(slot, was, is, "packed shifts: a word {} (the first of each are said)", WHAT[what]);
            }
        }
    }
}

/// Of `slots`, those whose shift `now` is not the one noted: the slot, the shift then and now.
fn moved(slots: &HashMap<u32, u8>, now: impl Fn(u32) -> u32) -> Vec<(u32, u32, u32)> {
    slots.iter().map(|(&slot, &was)| (slot, u32::from(was), now(slot))).filter(|(_, was, is)| (was ^ is) & 12 != 0).collect()
}

/// Every ten seconds, what was found since the last line and since the start.
fn line() {
    static LAST: Mutex<Option<(Instant, [u64; WHAT.len()])>> = Mutex::new(None);
    let Ok(mut last) = LAST.try_lock() else { return };
    let (at, all) = last.get_or_insert_with(|| (Instant::now(), [0; WHAT.len()]));
    if at.elapsed().as_secs() < 10 {
        return;
    }
    let now: [u64; WHAT.len()] = std::array::from_fn(|i| FOUND[i].swap(0, Relaxed));
    all.iter_mut().zip(now).for_each(|(all, n)| *all += n);
    let told: Vec<String> = WHAT.iter().zip(now).zip(*all).map(|((what, n), all)| format!("{n} {what} ({all} since the start)")).collect();
    tracing::info!(
        "packed shifts over {:.0} s: {} words of the tables' lists looked at, {} with a shift ({} in lists of a stage's own); of these {}",
        at.elapsed().as_secs_f64(),
        WORDS.swap(0, Relaxed),
        SHIFTED.swap(0, Relaxed),
        OWN.swap(0, Relaxed),
        told.join(", "),
    );
    *at = Instant::now();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_with_a_shift_is_told_by_what_reads_it_and_what_it_shows() {
        let used = |named, constants, raw, slot_alone| Use { named, constants, raw, slot_alone };
        let of = |constants, buffer| Of { constants, buffer };
        let raw = used(Some(ResourceType::Srv), false, false, false);
        assert_eq!(found(&raw, Some(&of(false, Some(true)))), [false; 5]);
        assert_eq!(found(&raw, None), [false; 5], "a list of the stage's own");
        assert_eq!(found(&raw, Some(&of(false, None))), [false; 5], "a record that is gone says nothing");
        assert_eq!(found(&raw, Some(&of(false, Some(false)))), [false, false, false, true, false]);
        assert_eq!(found(&raw, Some(&of(true, Some(true)))), [false, false, true, false, false]);
        assert_eq!(found(&used(Some(ResourceType::Cbv), false, false, false), None), [true, false, false, false, false]);
        assert_eq!(found(&used(Some(ResourceType::Srv), true, true, false), None), [true, true, false, false, false]);
        assert_eq!(found(&used(Some(ResourceType::Uav), false, false, true), None), [false, false, false, false, true]);
    }

    #[test]
    fn a_slot_whose_shift_changed_before_the_list_was_done_is_found() {
        let slots: HashMap<u32, u8> = [(3, 4), (5, 0), (7, 12), (9, 0)].into_iter().collect();
        assert!(moved(&slots, |slot| u32::from(slots[&slot])).is_empty(), "as they were");
        // (A structure's mark in a slot that showed none is no shift.)
        let now = |slot| [(3, 8), (5, 12), (7, 12), (9, leonida_shader::emit::SHIFT_STRUCTURE)].into_iter().find(|s| s.0 == slot).unwrap().1;
        let mut found = moved(&slots, now);
        found.sort_unstable();
        assert_eq!(found, [(3, 4, 8), (5, 0, 12)]);
    }

    /// Over a heap of the host's: the words of its slots, and shifts that change before the list goes and after.
    #[test]
    #[ignore = "requires D3D12; run alone"]
    fn a_heaps_shifts_are_followed_from_the_word_to_the_end_of_the_list() {
        let desc = [0u32, 1024, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut heap: crate::object::This = std::ptr::null();
        assert_eq!(crate::descriptor::create_heap(std::ptr::null(), desc.as_ptr().cast(), &crate::descriptor::HEAP_IIDS[0], &mut heap), 0);
        let host = crate::descriptor::heap(heap).host().unwrap();
        let counts = || FOUND.each_ref().map(|n| n.swap(0, Relaxed));
        [(10, 4), (11, 0), (12, 12)].into_iter().for_each(|(slot, shift)| host.set_shift(slot, shift));
        counts();
        let used = Use { named: Some(ResourceType::Cbv), constants: true, raw: true, slot_alone: false };
        let of = || Some(Of { constants: true, buffer: Some(true) });
        for slot in [10, 11, 12, leonida_shader::emit::BYTES_IN_HEAP | 10] {
            word(host, slot, of, &used, ("0123456789abcdef", 1, slot & 0xff));
        }
        assert_eq!((WORDS.swap(0, Relaxed), SHIFTED.swap(0, Relaxed), OWN.swap(0, Relaxed)), (4, 2, 0));
        assert_eq!(counts(), [2, 2, 2, 0, 0, 0, 0]);
        let mut written = Written::default();
        written.wrote(host, &[10, 11, 12, leonida_shader::emit::BYTES_IN_HEAP | 13]);
        assert_eq!(written.slots.len(), 3);
        host.set_shift(11, 8);
        written.sent();
        assert_eq!(counts(), [0, 0, 0, 0, 0, 1, 0]);
        host.set_shift(12, 0);
        written.done();
        assert_eq!(counts(), [0, 0, 0, 0, 0, 0, 2]);
        // (A list that never went to the card: what its slots show is nobody's.)
        written.wrote(host, &[10]);
        host.set_shift(10, 8);
        written.done();
        assert!(counts() == [0; WHAT.len()] && written.slots.is_empty());
    }
}
