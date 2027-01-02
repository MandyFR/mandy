//! Places where the title's own code reads through nothing, or stops itself, on a PC and not on the console, and goes
//! on with an answer the title has itself for "there is none" (Series X 1.0.2.1). On unless `LEONIDA_FAULT_GUARD=0`;
//! `LEONIDA_FAULT_GUARD_SKIP` names those to leave alone.
//!
//! Most are a lookup whose result is tested everywhere but at one place, and an object that another thread takes away
//! between the question and the use. On the console the threads keep other times, and freed memory keeps what it held.
//!
//! Nothing of the title is written, and nothing is done before the fault itself: the exception handler finds the
//! place in [`PLACES`], compares the title's code as it stands, the register that holds nothing and the address read,
//! and changes registers alone. Anything else stays a crash and is reported as one, and so is a place that comes back
//! without the title getting on. The handler only counts; [`title_fault_notice`] has another thread say it.
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use leonida_core::title_code::Code;
use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_BREAKPOINT};
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD};

use crate::crash::diagnostic_read;

type Register = fn(&mut CONTEXT) -> &mut u64;

fn rax(ctx: &mut CONTEXT) -> &mut u64 {
    &mut ctx.Rax
}

fn rcx(ctx: &mut CONTEXT) -> &mut u64 {
    &mut ctx.Rcx
}

fn rdx(ctx: &mut CONTEXT) -> &mut u64 {
    &mut ctx.Rdx
}

fn rdi(ctx: &mut CONTEXT) -> &mut u64 {
    &mut ctx.Rdi
}

fn r8(ctx: &mut CONTEXT) -> &mut u64 {
    &mut ctx.R8
}

fn r12(ctx: &mut CONTEXT) -> &mut u64 {
    &mut ctx.R12
}

fn r14(ctx: &mut CONTEXT) -> &mut u64 {
    &mut ctx.R14
}

/// `N` bytes of the title's at `at`, if they can be read.
fn number<const N: usize>(at: u64) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    diagnostic_read(at as usize, &mut bytes).then_some(bytes)
}

/// How far the title's image goes at the least: its tables of functions are in it.
const IMAGE: usize = 0xAC0_0000;

/// What is wrong at a place.
enum Fault {
    /// A read through `register`, which holds `holds` (what the title made of nothing), at `field` behind it.
    Reads { register: Register, holds: u64, field: u64 },
    /// The same where the register may hold either of these.
    ReadsEither { register: Register, holds: [u64; 2], field: u64 },
    /// The same, and only where this is so.
    ReadsWhere { register: Register, holds: u64, field: u64, so: fn(&CONTEXT) -> bool },
    /// A read at `field` of an entry of a list: `list` holds nothing, and `offset` how far into it the entry is, of which the
    /// first is at `first`. (Whoever walks such a list fetches where it is anew for each entry.)
    ReadsEntry { list: Register, offset: Register, first: u64, field: u64 },
    /// A read somewhere behind this register, which holds nothing.
    ReadsFrom(Register),
    /// The call of an object's second function (`[rax + 8]`), where `rax` is no table of the title's.
    NoTable,
    /// A stop of the title's own (`int3`).
    Stop,
    /// The same, where the head of a list of free contexts (`eax`) says there is none. (`rsi` tells the way there from
    /// another to the same stop.)
    NoneFree,
}

/// Bytes read in the place of an object that is not there, on a boundary any of the title's reads can ask for.
#[repr(C, align(64))]
struct Bytes([f32; 0x180 / 4]);

/// Bounds, least and most, that hold nothing.
static NO_ROOM: Bytes = {
    let mut bounds = [0.; 0x180 / 4];
    (bounds[0], bounds[1], bounds[2]) = (1., 1., 1.);
    (bounds[4], bounds[5], bounds[6]) = (-1., -1., -1.);
    Bytes(bounds)
};
static ZEROS: Bytes = Bytes([0.; 0x180 / 4]);

/// The part with a vehicle's items as the title makes it new, before it fills it in from the vehicle's model: memory set to 0,
/// and then what +0x32fc90 writes (the list at 0x320) and, called by it, +0xb9850 and +0xb98f0 (the rest). Of that, what the
/// title reads where it gets this one ([`Answer::AsNew`]), and 0 for the rest.
#[repr(C, align(64))]
struct Items([u32; 0x330 / 4]);
static NEW_ITEMS: Items = {
    let mut items = [0; 0x330 / 4];
    items[0x64 / 4] = u32::MAX; // none of the looks its model has
    items[0x1a4 / 4] = 1000_f32.to_bits();
    Items(items)
};

/// How the title goes on.
enum Answer {
    /// At this place, `eax` with this in it where the title reads one there.
    At(usize, Option<u32>),
    /// At the first of these places if `eax` is 0, else at the second.
    ByAnswer(usize, usize),
    /// With the same read, of these bytes: the register then holds their address.
    Instead(&'static Bytes),
    /// With the same read, in [`NEW_ITEMS`]: as far into them as the register is behind nothing.
    AsNew,
    /// At this place behind the call that led to the fault, which is left out: the stack is as it was before it.
    WithoutTheCall(usize),
    /// At this place, once the caller of the search for a name in a full set has been told that the name is not new.
    NameLeftOut(usize),
    /// At this place once this is so, which is asked for [`WAIT`] at the most; if it does not come, not at all.
    Wait { until: fn(&CONTEXT) -> bool, then: usize },
}

struct Place {
    /// Its name in `LEONIDA_FAULT_GUARD_SKIP`; places of one cause share it.
    name: &'static str,
    /// The instruction that faults.
    at: usize,
    fault: Fault,
    answer: Answer,
    /// The code around the fault and where the title goes on.
    code: &'static [(usize, Code)],
    /// What happened, for the log.
    what: &'static str,
}

const fn reads(register: Register, field: u64) -> Fault {
    Fault::Reads { register, holds: 0, field }
}

const fn legs(at: usize, code: &'static [(usize, Code)]) -> Place {
    Place {
        name: "legs",
        at,
        fault: reads(rax, 0x28),
        answer: Answer::Instead(&ZEROS),
        code,
        what: "a character's shape was gone as its legs were set on the ground: height 0",
    }
}

/// A read of the part with a vehicle's items, which the title's lookup gives from 0x10 on: without one it gives 0x10.
const fn items(at: usize, field: u64, code: &'static [(usize, Code)], what: &'static str) -> Place {
    Place { name: "dirt", at, fault: Fault::Reads { register: rax, holds: 0x10, field }, answer: Answer::Instead(&ZEROS), code, what }
}

/// A read of that part as a vehicle's look is made and kept up, through a register that is `holds` behind where it would be.
const fn look(at: usize, register: Register, holds: u64, field: u64, code: &'static [(usize, Code)]) -> Place {
    let what = "a vehicle had not the part with its items as its look was asked for: as with a new one";
    Place { name: "look", at, fault: Fault::Reads { register, holds, field }, answer: Answer::AsNew, code, what }
}

/// Whether the parent in `rsi` has room for the object in `rdi` from its first matrix on: for this one frame its parts
/// then stand in a neighbour's place.
fn parent_has_room(ctx: &CONTEXT) -> bool {
    let room = |field: u64| number(ctx.Rsi + field).map(u32::from_le_bytes);
    if number(ctx.Rdi + 0x30) != Some([0xc_u8]) {
        return room(0x358).is_some_and(|room| room != 0);
    }
    let parts = number(ctx.Rdi + 0x110).map(u64::from_le_bytes).filter(|&parts| parts != 0);
    let count = parts.and_then(|parts| number(parts + 0x98)).map(u16::from_le_bytes);
    count.zip(room(0x364)).is_some_and(|(count, room)| u32::from(count) <= room)
}

/// Whether somebody asks for a kind who can take "none" for an answer. One cannot: who opens a pack registers the pack
/// itself, makes an index of the handle it gets back without a look at it, and writes there, which with "none" is
/// outside of the array. That one is known by where the lookup and its caller return to, both of whose frames the
/// title's code fixes.
fn none_is_an_answer(ctx: &CONTEXT) -> bool {
    /// How far behind the fault each returns to, and where on the stack that stands.
    const THE_PACK_ITSELF: [(u64, u64); 2] = [(0x38, 0x258_e252 - 0x56_edab), (0xc8, 0x1de_eaef - 0x56_edab)];
    !THE_PACK_ITSELF.iter().all(|&(at, on)| {
        number(ctx.Rsp.wrapping_add(at)).map(u64::from_le_bytes) == Some(ctx.Rip.wrapping_add(on))
    })
}

/// Where the two questions of the job return to that makes a new object with the look of an old one: what the old one has of the kind `0x15` among its parts, and
/// what the new one has.
const OF_THE_OLD: usize = 0x389_7466;
const OF_THE_NEW: usize = 0x389_7472;

/// Whether it is that question which is asked. (What the job calls for it is three instructions that leave nothing on the stack.)
fn asked_by_that_job<const BACK: usize>(ctx: &CONTEXT) -> bool {
    let back = ctx.Rip.wrapping_add(BACK.wrapping_sub(0x507_05d0) as u64);
    ctx.Rdx as u32 == 0x15 && number(ctx.Rsp).map(u64::from_le_bytes) == Some(back)
}

/// What is asked, what the job calls for it, and the job from where it asks whether there is a look to copy to behind where it goes on.
const COPY: &[(usize, Code)] = &[
    (0x507_05d0, Code::new(22, 0xb679_0977_b8c3_837f)),
    (0x4f5_6f90, Code::new(14, 0xbebb_7441_4a53_4996)),
    (0x389_7453, Code::new(62, 0x9a0f_a954_7962_aa80)),
];

const fn copy(so: fn(&CONTEXT) -> bool, what: &'static str) -> Place {
    let fault = Fault::ReadsWhere { register: rcx, holds: 0x18, field: 0x10, so };
    Place { name: "copy", at: 0x507_05d0, fault, answer: Answer::WithoutTheCall(0x389_747d), code: COPY, what }
}

const fn no_slot(at: usize, field: u64, code: &'static [(usize, Code)]) -> Place {
    Place {
        name: "slot",
        at,
        fault: Fault::ReadsWhere { register: r12, holds: 0, field, so: parent_has_room },
        answer: Answer::Instead(&ZEROS),
        code,
        what: "an object had no slot in its parent this frame: the first one",
    }
}

const PAIR: &[(usize, Code)] =
    &[(0x51c_350a, Code::new(38, 0xa2fe_3893_e16e_58ca)), (0x51c_3534, Code::new(17, 0x0c72_a106_9512_953b))];

/// What the head of the list of contexts has in its low half when none is free.
const NONE_FREE: u64 = 0x1_fffe;
const WAIT: Duration = Duration::from_secs(5);

/// Whether the list of contexts of the pool in `rcx` has a free one now.
fn context_free(ctx: &CONTEXT) -> bool {
    let mut head = [0; 8];
    diagnostic_read((ctx.Rcx as usize).wrapping_add(0x20), &mut head)
        && u64::from_le_bytes(head) & 0xffff_ffff != NONE_FREE
}

/// A read of the way into a road junction, where the title has not looked whether the lookup found one.
const fn junction(at: usize, then: usize, code: &'static [(usize, Code)], what: &'static str) -> Place {
    Place { name: "junction", at, fault: reads(rax, 0x8c), answer: Answer::At(then, None), code, what }
}

/// A read of what is asked how fast it moves at a point: of an object of zeros the title says that it stands still.
const fn still(at: usize, field: u64, code: &'static [(usize, Code)]) -> Place {
    let what = "what was asked how fast it moves, as the ground under a wheel is, was gone: it stands still";
    Place { name: "still", at, fault: reads(r14, field), answer: Answer::Instead(&ZEROS), code, what }
}

static PLACES: [Place; 48] = [
    // The kind of a streamed object: three tables are asked for its number, and only the first two answers are tested.
    // Met at the end of the loading, on some PCs at every start. The caller asks a table with the kind; 255 is the one
    // number that table answers "none" for, and the caller then leaves by its own way out. (But for one caller.)
    Place {
        name: "kind",
        at: 0x56_edab,
        fault: Fault::ReadsWhere { register: rax, holds: 0, field: 0xe, so: none_is_an_answer },
        answer: Answer::At(0x56_edae, Some(0xff)),
        code: &[
            (0x56_eda1, Code::new(23, 0x6fbc_1b16_733c_4bdc)),
            (0x55a_ec90, Code::new(26, 0xb9f7_aff8_2f48_a7e7)),
        ],
        what: "a streamed object is in none of the three tables that know its kind: it has none",
    },
    // The size of such an object, asked by its name of the same three tables. For one without a size the first two have
    // the function answer 0, as it does here.
    Place {
        name: "kind",
        at: 0x28c_debd,
        fault: reads(rax, 0xf),
        answer: Answer::Instead(&ZEROS),
        code: &[(0x28c_deb8, Code::new(13, 0x10f0_261d_d730_6937))],
        what: "a streamed object is in none of the three tables that know its size: 0",
    },
    // The ground under a character: the list of what the character touches is gone while its count is not yet 0, before the
    // first entry is read or while the list is walked. The three searches in it answer as for a character that touches nothing.
    Place {
        name: "ground",
        at: 0x33a_e9a0,
        fault: Fault::ReadsEntry { list: rcx, offset: rax, first: 0, field: 0x8 },
        answer: Answer::At(0x33a_e9d9, Some(0)),
        code: &[
            (0x33a_e999, Code::new(13, 0x0b10_2c3a_6d1e_63f9)),
            (0x33a_e9d3, Code::new(18, 0xe187_0399_b519_cbe2)),
        ],
        what: "a character's list of contacts was gone while its count was not: no ground",
    },
    Place {
        name: "ground",
        at: 0x33a_e356,
        fault: Fault::ReadsEntry { list: rcx, offset: rax, first: 0, field: 0x8 },
        answer: Answer::At(0x33a_e309, Some(0)),
        code: &[
            (0x33a_e34f, Code::new(13, 0x0b10_2c3a_6d1e_63f9)),
            (0x33a_e304, Code::new(9, 0xe4c8_61e2_cf55_d2f1)),
        ],
        what: "a character's list of contacts was gone while its count was not: no ground",
    },
    Place {
        name: "ground",
        at: 0x33a_db05,
        fault: Fault::ReadsEntry { list: rax, offset: rdi, first: 0x20, field: 0x10 },
        answer: Answer::At(0x33a_dee9, None),
        code: &[
            (0x33a_daf5, Code::new(22, 0xbcf2_3255_4b55_43e0)),
            (0x33a_dee9, Code::new(11, 0x0949_e920_3832_50a2)),
        ],
        what: "a character's list of contacts was gone while its count was not: the first, as in an empty list",
    },
    // A search among the characters for one that is free: one just made has no tasks yet. It is not free.
    Place {
        name: "character",
        at: 0x4be_bb60,
        fault: reads(rax, 0x650),
        answer: Answer::At(0x4be_bbb1, None),
        code: &[
            (0x4be_bb55, Code::new(18, 0x4d38_6bf3_c7dc_3119)),
            (0x4be_bbb1, Code::new(13, 0x874a_5405_1e7e_2b41)),
        ],
        what: "a search for a free character met one that has no tasks yet: it is not free",
    },
    // Two short questions about a part of an entity, which is looked up and may not be there (any more). Without it they get
    // what an entity has that takes no part in either: the part is not active, and the character does not writhe.
    Place {
        name: "part",
        at: 0x69_af23,
        fault: reads(rax, 0x20),
        answer: Answer::At(0x69_af2a, Some(1)),
        code: &[(0x69_af10, Code::new(31, 0xb742_f129_6df3_a855))],
        what: "an entity was asked whether a part of it is inactive that it does not have: it is",
    },
    Place {
        name: "part",
        at: 0x44f_41a4,
        fault: reads(rax, 0xe5d),
        answer: Answer::At(0x44f_41af, Some(0)),
        code: &[(0x44f_4190, Code::new(40, 0x2edc_a7dc_b4d4_3e7f))],
        what: "a character was asked whether it writhes and had not the part that knows: it does not",
    },
    // The hash of the script's name that asks for it, where no script of the title's runs: a mod's host can ask so before the
    // world is there. 0 is what the title has for no name.
    Place {
        name: "nameless",
        at: 0x20f_36d9,
        fault: reads(rax, 0x2b8),
        answer: Answer::At(0x20f_36df, Some(0)),
        code: &[(0x20f_36c0, Code::new(37, 0x8a06_0e3a_bea3_3cbf))],
        what: "a script's name was asked for where no script ran: none",
    },
    // A walk over the rooms loaded, by their bounds: a place in the pool without its room. The bounds read instead are
    // those of nothing, their least past their most, which the title's next test passes over.
    Place {
        name: "interior",
        at: 0x50e_732e,
        fault: Fault::Reads { register: rax, holds: 0x70, field: 0 },
        answer: Answer::Instead(&NO_ROOM),
        code: &[(0x50e_7321, Code::new(41, 0x37a1_9d8a_6abf_e30f)), (0x50e_7610, Code::new(5, 0x8670_1411_c015_e3fc))],
        what: "a place in the pool of rooms had none: passed over",
    },
    // The legs of a character on uneven ground: how high its shape stands is read from the shape, which another thread
    // takes away while a character is put together anew. Six functions read it; without a shape it is 0. None of them
    // uses the register again.
    legs(0x202_1665, &[(0x202_1659, Code::new(17, 0xdfd3_8f8f_ed0c_8300))]),
    legs(0x340_a489, &[(0x340_a482, Code::new(12, 0x0de4_2586_d2b4_f8bc))]),
    legs(0xd_6458, &[(0xd_644c, Code::new(17, 0xd406_106a_73bd_30d8))]),
    legs(0xd_1823, &[(0xd_181c, Code::new(12, 0x0dff_a586_d2cc_99f4))]),
    legs(0xc_aa81, &[(0xc_aa76, Code::new(17, 0xcc0f_fa49_b339_4a33))]),
    legs(0x202_6fde, &[(0x202_6fd2, Code::new(17, 0xcb97_13ca_beac_2226))]),
    // Two fast bodies that may have met: one was taken away by another thread since the pair was noted. A pair that did
    // not meet is ended as it always is (its slot given back); of one that did, nothing is left to do.
    Place {
        name: "pair",
        at: 0x51c_3516,
        fault: reads(rdx, 0x156),
        answer: Answer::ByAnswer(0x51c_3534, 0x51c_3539),
        code: PAIR,
        what: "one of two fast bodies was gone before their meeting was worked out: no meeting",
    },
    Place {
        name: "pair",
        at: 0x51c_351f,
        fault: reads(r8, 0x156),
        answer: Answer::ByAnswer(0x51c_3534, 0x51c_3539),
        code: PAIR,
        what: "one of two fast bodies was gone before their meeting was worked out: no meeting",
    },
    // What was fixed to an object that broke in two goes over to its other half; one of the halves is gone already.
    // The title goes on to the next thing that was fixed to it.
    Place {
        name: "halves",
        at: 0x131_a8c5,
        fault: reads(rcx, 0),
        answer: Answer::At(0x131_ab2a, None),
        code: &[
            (0x131_a8c2, Code::new(12, 0xaa62_1d85_6bdd_61df)),
            (0x131_ab2a, Code::new(15, 0x5453_661f_fa67_a653)),
        ],
        what: "an object that broke was gone before what was fixed to it went over to its other half: left out",
    },
    Place {
        name: "halves",
        at: 0x131_a90e,
        fault: reads(rcx, 0),
        answer: Answer::At(0x131_ab2a, None),
        code: &[
            (0x131_a906, Code::new(11, 0xafdc_fee3_d693_4374)),
            (0x131_ab2a, Code::new(15, 0x5453_661f_fa67_a653)),
        ],
        what: "the other half of an object that broke was gone before what was fixed to it went over: left out",
    },
    // A queued job whose object was destroyed before its turn: its table of functions is no table. The title has a kind
    // of object it does not call there either; this one goes the same way.
    Place {
        name: "job",
        at: 0x27_efbe,
        fault: Fault::NoTable,
        answer: Answer::At(0x27_efc1, None),
        code: &[
            (0x27_efb1, Code::new(16, 0x500a_6b05_a3e9_1f2e)),
            (0x27_efc1, Code::new(11, 0x1f5b_4365_6c8f_5b4c)),
        ],
        what: "a queued job's object was destroyed before its turn: the job is left out",
    },
    // Stops of the title's own (`int3`), after which it goes on by itself where a debugger lets it.
    //
    // The world's paths for walkers are emptied while a piece of them is still loading or in use: the piece stays, as in
    // the two stores beside it, which look before they ask.
    Place {
        name: "paths",
        at: 0x1bb_686b,
        fault: Fault::Stop,
        answer: Answer::At(0x1bb_686c, None),
        code: &[
            (0x1bb_685e, Code::new(14, 0xbdce_55a8_7cff_f5c7)),
            (0x1bb_686c, Code::new(8, 0x6997_7fa9_61b8_61cf)),
        ],
        what: "a piece of the walkers' paths was still in use as they were emptied: it stays",
    },
    // A pool of the scripts' objects is taken down with some left in it. The title has cleared the pool's marks right
    // before it stops, and takes the pool down right after.
    Place {
        name: "scripts",
        at: 0x3dd_e8ad,
        fault: Fault::Stop,
        answer: Answer::At(0x3dd_e8ae, None),
        code: &[(0x3dd_e89c, Code::new(21, 0xc232_114e_57b0_9405))],
        what: "a pool of the scripts' objects still had some as the session ended: taken down all the same",
    },
    // The contexts of the frame's jobs are all taken: the title stops instead of waiting for one. The wait is here, and
    // the title then takes one as if it had just come. (`LEONIDA_JOBPOOL_SCALE` gives it four times as many.)
    Place {
        name: "batch",
        at: 0x8f_67e7,
        fault: Fault::NoneFree,
        answer: Answer::Wait { until: context_free, then: 0x8f_660e },
        code: &[(0x8f_660e, Code::new(15, 0xf888_3876_4eeb_7d64)), (0x8f_67e7, Code::new(1, 0xaf64_814c_8603_04eb))],
        what: "the contexts of the frame's jobs were all taken: waited for one",
    },
    // The table of what a frame draws, looked in before it is made: no table, so nothing is found. (Where the table is
    // there and the entry is not, `LEONIDA_LIST_SEARCH` has the search end.)
    Place {
        name: "table",
        at: 0x50e_b81a,
        fault: Fault::ReadsFrom(rdx),
        answer: Answer::At(0x50e_b910, None),
        code: &[
            (0x50e_b80f, Code::new(27, 0xe6b4_cc97_ae96_7ce1)),
            (0x50e_b910, Code::new(17, 0xa8cb_c5f5_ec1e_4f4e)),
        ],
        what: "the table of what the frame draws was not made yet: nothing found",
    },
    // Each frame one job notes the slot of every object in its parent's matrices, and later jobs look it up. The title
    // reads it unchecked for an object that is not in the list.
    no_slot(0x4f1_3bad, 4, &[(0x4f1_3b91, Code::new(34, 0x1798_756d_67d2_e669))]),
    no_slot(0x4f1_4120, 6, &[(0x4f1_4116, Code::new(16, 0xe873_8a17_9c3b_8d94))]),
    // A small set of names is full (27): the title stops. Its callers go on to their next name if this one is not new.
    Place {
        name: "names",
        at: 0x2b2_258f,
        fault: Fault::Stop,
        answer: Answer::NameLeftOut(0x2b2_26f6),
        code: &[(0x2b2_258f, Code::new(12, 0x6752_85fa_4bcc_cdfc)), (0x2b2_26f6, Code::new(13, 0x26d5_d98e_3dcc_2cd5))],
        what: "a set of names was full: the name is left out",
    },
    // The scripts' collector marks what is still in use. An object whose first word is empty, or has nothing but the mark (2) for which the function
    // leaves by its other way, has no kind to look up: it leaves here too.
    Place {
        name: "collector",
        at: 0x6e_03db,
        fault: Fault::ReadsEither { register: rax, holds: [0, 2], field: 8 },
        answer: Answer::At(0x6e_039a, None),
        code: &[
            (0x6e_03db, Code::new(4, 0xcabe_17da_68a2_95a4)),
            (0x6e_039a, Code::new(17, 0xd3ea_d9d8_62df_e0a1)),
        ],
        what: "the scripts' collector met an object without a kind: passed over",
    },
    // What an object hangs on, and that on another: as one of them moves or goes, the title goes up to the last. It asks
    // that one's object whether it counts without a look whether there still is one. With 0 the way up ends at it, and
    // nothing there is touched; what comes after does look.
    Place {
        name: "chain",
        at: 0x73_6546,
        fault: reads(rax, 0x1a),
        answer: Answer::Instead(&ZEROS),
        code: &[(0x73_6546, Code::new(4, 0x33f9_682b_7065_05d9))],
        what: "the last of the things that hang on each other had lost its object: the way up ends there",
    },
    // A job makes a new object that gets the look of an old one: it has the new one's part made by which it is drawn, and copies. The part may not be made: the
    // model is not loaded yet, or there is no memory. The job does not look whether it was. With no look to copy it does not either, and hands the object on as it
    // is. So this copy alone is left out, and the job goes on there. (The old one may have lost its part since the job was queued. That was not reported, and the
    // log says it apart.)
    copy(asked_by_that_job::<OF_THE_NEW>, "a new object that gets an old one's look had no part to be drawn by yet: it goes on without that look"),
    copy(asked_by_that_job::<OF_THE_OLD>, "an old object had lost the part it was drawn by: the new one that gets its look goes on without"),
    // A thread shares its work on moving bodies with others, and its own part can end the sharing and take away what is shared before one of them has
    // begun. That one leaves as the title has it leave who comes when the work is over, and takes back what it had counted until here.
    Place {
        name: "helper",
        at: 0x4ba_e4fb,
        fault: reads(rdi, 0x170),
        answer: Answer::At(0x4ba_e5ff, None),
        code: &[
            (0x4ba_e4fb, Code::new(6, 0xaca6_f1d6_93cf_154c)),
            (0x4ba_e5ff, Code::new(6, 0x9397_ec04_b950_36fa)),
        ],
        what: "a thread came to help with moving bodies when that work was over and gone: it leaves again",
    },
    // The dirt on a vehicle. How it lies is left to chance, which begins at a number of the part with the vehicle's items,
    // and whether the vehicle gets any is asked of what that part names. The title reads both without a look whether there
    // is such a part. (A caller of it does look, for a use of its own, and goes on to here without one.) With 0 chance
    // begins at 1, which is what the title makes of a 0 there, and the title takes its own way for a vehicle that gets no
    // dirt: once as the dirt is made, and once as it is put on, right after. None of the three uses the register again.
    // (A vehicle that has the part is asked for it a second time. Should it be gone by then, 0 is no answer, for the title
    // reads through what it finds there: that stays a crash.)
    items(
        0x96_79b9,
        0x1c,
        &[(0x96_79b4, Code::new(21, 0x09d5_af8a_5123_2581))],
        "a vehicle had not the part with its items as its dirt was made: chance begins at 0",
    ),
    items(
        0x96_7af3,
        0x10,
        &[(0x96_7aee, Code::new(12, 0xc4ae_8afa_a933_2d19))],
        "a vehicle had not the part with its items as its dirt was made: it gets none",
    ),
    items(
        0x96_7c4e,
        0x10,
        &[(0x96_7c49, Code::new(12, 0x42f9_3310_7095_5756))],
        "a vehicle had not the part with its items as dirt was put on it: it gets none",
    ),
    // The look of such a vehicle. No report names these four. The first two follow for the same vehicle on one of the ways to the three above, where
    // the title makes its look right after its dirt; the last two read the part as the title keeps the look up, and whether it does that for such a
    // vehicle is not known. As the look is made the title takes some numbers of the part over, and leaves that out where it has no vehicle at all: so
    // it does here, and what was there before stays. The others find the part as the title makes it new: nothing named in it, none of its model's
    // looks, an empty list. The third goes on through the register to the function called next, which leaves at once for "none". (0 in the three
    // above is what a new part has there, too.) Other reads of the part stay a crash, as +0x37d850, +0x1f7f95d, +0x967b01 and +0x967c5c.
    Place {
        name: "look",
        at: 0x82_d167,
        fault: Fault::Reads { register: rdx, holds: 0x10, field: 0x54 },
        answer: Answer::At(0x82_d215, None),
        code: &[(0x82_d160, Code::new(10, 0x3c01_2317_8c5c_e6a5)), (0x82_d215, Code::new(12, 0x865e_42be_bd9c_4dcf))],
        what: "a vehicle had not the part with its items as its look was made: as it was before",
    },
    look(0x374_bb68, rdi, 0x10, 0x10, &[(0x374_bb63, Code::new(14, 0x546d_5a6d_b2c1_37e0))]),
    look(0x1d_b5c5, rcx, 0x60, 0x144, &[(0x1d_b5c0, Code::new(19, 0xe7d5_c515_048c_7cd4))]),
    look(0x4e6_80f7, rax, 0, 0x324, &[(0x4e6_80f2, Code::new(18, 0xee10_3957_43aa_17fe))]),
    // A walk over the parts of an object. The title looks whether a part is there for its first question and then reads what the part belongs to all the same.
    // Met right after a teleport out of a fight. It goes on to the next part, as where the part belongs to nothing.
    Place {
        name: "gone",
        at: 0xf4_e711,
        fault: reads(rax, 0x58),
        answer: Answer::At(0xf4_e887, None),
        code: &[
            (0xf4_e6ed, Code::new(39, 0x8082_ea3b_1b2b_cc2f)),
            (0xf4_e887, Code::new(11, 0x807d_ae4b_6e30_63a6)),
        ],
        what: "a part of an object was gone as the title went through them: the next one",
    },
    // How far a vehicle is from the junction it drives to, and when it will be there. The way into the junction is looked up, and is none once the junction
    // is no longer loaded, as after the player was put somewhere else. Others who ask look at the answer; this function reads it at once, at four places. The
    // first is about the time alone, which stays as the title set it at the start, and the distance is right. The next two leave by its "not known". The last
    // goes where the function itself goes for a vehicle that has no way in.
    junction(
        0x4f4_a401,
        0x4f4_a419,
        &[(0x4f4_a3e3, Code::new(54, 0xaf6f_dd43_f9a4_feec)), (0x4f4_a419, Code::new(5, 0xa239_e021_3023_331d))],
        "a vehicle's junction was gone as the time to it was worked out: no time",
    ),
    junction(
        0x4f4_a598,
        0x4f4_a4a3,
        &[(0x4f4_a593, Code::new(56, 0x2d84_589a_31a3_2e09)), (0x4f4_a4a3, Code::new(4, 0x2b8f_63ee_33d5_a5df))],
        "a vehicle's junction was gone as the way to it was worked out: not known",
    ),
    junction(
        0x4f4_a5bb,
        0x4f4_a4a3,
        &[(0x4f4_a593, Code::new(56, 0x2d84_589a_31a3_2e09)), (0x4f4_a4a3, Code::new(4, 0x2b8f_63ee_33d5_a5df))],
        "a vehicle's junction was gone as the time to it was worked out: not known",
    ),
    junction(
        0x4f4_a603,
        0x4f4_a742,
        &[(0x4f4_a5ee, Code::new(55, 0xacb3_67ff_494c_009a)), (0x4f4_a742, Code::new(7, 0x5236_6b1c_4c91_b3f1))],
        "a vehicle's junction was gone as the vehicle set out for it: as one without a way in",
    ),
    // What an object has of its own in one of the title's tables. The title asks by way of the object and has an answer for one that has nothing there, which
    // nearly all who ask look at; who asks for an object found by its number may come with none. Met once, on a player's PC. One that does not look at the
    // answer stops there, as it did here.
    Place {
        name: "absent",
        at: 0x501_ee55,
        fault: reads(rcx, 0x58c),
        answer: Answer::At(0x501_ef2c, None),
        code: &[
            (0x501_ee50, Code::new(34, 0xbe29_c39d_6e0f_a50f)),
            (0x501_ef2c, Code::new(7, 0x820e_18a3_67db_85cf)),
            (0x501_eeae, Code::new(6, 0xad76_53aa_e1c4_d663)),
        ],
        what: "an object that was not there was asked for what it has in a table: nothing",
    },
    // How fast something moves at a point, which a vehicle asks of the ground under each wheel. It looks the ground up several times and tests all but the
    // last look, before which another thread may let the ground go. An object of zeros is fixed to nothing, is no part of another and has no body: the title
    // then answers 0 by its own way, which is what a wheel on ground that does not move has, and gives back the lock it took right before the first of the two
    // reads. The second is the first one's for a thread that had the lock already.
    still(
        0x26_ea7a,
        0x38,
        &[
            (0x26_ea77, Code::new(16, 0x61b5_f8c4_0dd4_8f6a)),
            (0x26_e903, Code::new(21, 0xcef6_a12f_bbe9_7a73)),
            (0x26_e9f8, Code::new(20, 0x3ad2_e482_bec7_8bb8)),
            (0x26_ebd2, Code::new(18, 0xb7e6_50ec_7503_9344)),
        ],
    ),
    still(
        0x26_e903,
        0x156,
        &[
            (0x26_e903, Code::new(21, 0xcef6_a12f_bbe9_7a73)),
            (0x26_e9f8, Code::new(20, 0x3ad2_e482_bec7_8bb8)),
            (0x26_ebd2, Code::new(18, 0xb7e6_50ec_7503_9344)),
        ],
    ),
];

/// Where the known image is, 0 without it or with the guard off.
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The places left alone, a bit each.
static SKIPPED: AtomicU64 = AtomicU64::new(0);
/// Answers so far at each place, and the places given up.
static COUNTS: [AtomicU64; PLACES.len()] = [const { AtomicU64::new(0) }; PLACES.len()];
static GIVEN_UP: AtomicU64 = AtomicU64::new(0);

/// The places whose names `skip` has (with commas between them), and the names it has that are none's.
fn skipped(skip: &str) -> (u64, Vec<&str>) {
    let names = || skip.split(',').map(str::trim).filter(|name| !name.is_empty());
    let named = |place: &Place| names().any(|name| name.eq_ignore_ascii_case(place.name));
    let bits = PLACES.iter().enumerate().filter(|(_, place)| named(place)).fold(0, |bits, (i, _)| bits | 1 << i);
    (bits, names().filter(|name| !PLACES.iter().any(|place| name.eq_ignore_ascii_case(place.name))).collect())
}

/// Turns the guard on for the image at `base` whose BLAKE3 is `hash`, if it is the one known; whether it did, and what
/// of `skip` names nothing. Before the title runs.
pub fn enable_title_faults<'a>(hash: &str, base: usize, skip: &'a str) -> (bool, Vec<&'a str>) {
    let on = hash.starts_with(crate::hooks::BUILD_1_0_2_1) && base != 0;
    let (bits, unknown) = skipped(skip);
    SKIPPED.store(bits, Relaxed);
    BASE.store(if on { base } else { 0 }, Relaxed);
    (on, unknown)
}

/// Whether `code` is at `at` now. No use of the heap.
fn stands(at: usize, code: &Code) -> bool {
    let mut found = [0u8; 64];
    found.get_mut(..code.length()).is_some_and(|found| diagnostic_read(at, found) && code.is(found))
}

/// For the exception handler: whether `ctx` now goes on past the fault. If not, nothing was changed.
pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = BASE.load(Relaxed);
    if base == 0 || !matches!(fault.ExceptionCode, EXCEPTION_ACCESS_VIOLATION | EXCEPTION_BREAKPOINT) {
        return false;
    }
    let at = (fault.ExceptionAddress as usize).wrapping_sub(base);
    // (More than one may be for the same instruction: then it goes by who asks.)
    let here = |(i, place): &(usize, &Place)| place.at == at && SKIPPED.load(Relaxed) >> i & 1 == 0;
    let mut places = PLACES.iter().enumerate().filter(here).peekable();
    // (Reads that fail elsewhere come here as well, and there are many.)
    if places.peek().is_none() {
        return false;
    }
    let before = *ctx;
    let Some((i, _)) = places.find(|(_, place)| answer(place, base, fault, ctx, stands)) else {
        return false;
    };
    if !gets_on(i, Instant::now()) {
        GIVEN_UP.fetch_add(1, Relaxed);
        *ctx = before;
        return false;
    }
    COUNTS[i].fetch_add(1, Relaxed);
    true
}

/// For an engine with an exception handler of its own: whether `ctx` now goes on past the fault, in a script
/// ([`crate::enable_script_guard`], [`crate::enable_script_reads`]), at one of the places here or at the title's own stop
/// after slow frames (both with [`enable_title_faults`]), in the order of this engine's own handler. If not, nothing was
/// changed.
pub fn answer_known_fault(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = BASE.load(Relaxed);
    crate::script_guard::recover(fault, ctx)
        || crate::script_reads::recover(fault, ctx)
        || base != 0 && (recover(fault, ctx) || crate::crash::step_over_frame_stall_at(base, fault, ctx))
}

/// What such an engine's report of a crash can say besides: what the guards of the scripts and the places here did, and
/// an address that is right but for one bit.
pub fn known_faults_in_a_report(ctx: &CONTEXT) -> Vec<String> {
    [
        crate::script_guard::acted(),
        crate::script_reads::for_the_report(),
        for_the_report(),
        crate::one_bit::for_the_report(ctx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether a read, at `address` where that is known, is what failed.
fn read_failed(fault: &EXCEPTION_RECORD, address: Option<usize>) -> bool {
    fault.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && fault.NumberParameters == 2
        && fault.ExceptionInformation[0] == 0
        && address.is_none_or(|address| fault.ExceptionInformation[1] == address)
}

/// Whether one of a list of contacts begins so far into it, the first at `first`: 64 bytes each, and the title counts them in 16 bits.
fn is_an_entry(at: u64, first: u64) -> bool {
    at.checked_sub(first).is_some_and(|behind| behind % 0x40 == 0 && behind / 0x40 <= 0xffff)
}

/// Whether `fault` is what is wrong at a place of the image at `base`.
fn is_the_fault(kind: &Fault, base: usize, fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    match *kind {
        Fault::Reads { register, holds, field } => {
            read_failed(fault, Some((holds + field) as usize)) && *register(ctx) == holds
        }
        Fault::ReadsEither { register, holds, field } => {
            let holds_now = *register(ctx);
            holds.contains(&holds_now) && read_failed(fault, Some((holds_now + field) as usize))
        }
        Fault::ReadsWhere { register, holds, field, so } => {
            read_failed(fault, Some((holds + field) as usize)) && *register(ctx) == holds && so(ctx)
        }
        Fault::ReadsEntry { list, offset, first, field } => {
            let at = *offset(ctx);
            *list(ctx) == 0 && is_an_entry(at, first) && read_failed(fault, Some((at + field) as usize))
        }
        Fault::ReadsFrom(register) => read_failed(fault, None) && *register(ctx) == 0,
        // (An address no pointer can have is told as the last one.)
        Fault::NoTable => {
            let slot = ctx.Rax.wrapping_add(8) as usize;
            (read_failed(fault, Some(slot)) || read_failed(fault, Some(usize::MAX)))
                && (ctx.Rax as usize).wrapping_sub(base) >= IMAGE
        }
        Fault::Stop => fault.ExceptionCode == EXCEPTION_BREAKPOINT,
        Fault::NoneFree => {
            fault.ExceptionCode == EXCEPTION_BREAKPOINT
                && ctx.Rax & 0xffff_ffff == NONE_FREE
                && ctx.Rsi == 0xffff_ffff_0000_0000
        }
    }
}

/// Has `ctx` go on with `place`'s answer, if the fault is the one it is for.
fn answer(
    place: &Place,
    base: usize,
    fault: &EXCEPTION_RECORD,
    ctx: &mut CONTEXT,
    stands: impl Fn(usize, &Code) -> bool,
) -> bool {
    // (After a stop the system may say either end of it for where the thread is.)
    let there = fault.ExceptionFlags == 0
        && (fault.ExceptionCode == EXCEPTION_BREAKPOINT || fault.ExceptionAddress as usize == ctx.Rip as usize);
    if !there
        || !is_the_fault(&place.fault, base, fault, ctx)
        || !place.code.iter().all(|(at, code)| stands(base + at, code))
    {
        return false;
    }
    match place.answer {
        Answer::At(at, value) => {
            if let Some(value) = value {
                ctx.Rax = value.into();
            }
            ctx.Rip = (base + at) as u64;
        }
        Answer::ByAnswer(none, some) => ctx.Rip = (base + if ctx.Rax as u32 == 0 { none } else { some }) as u64,
        // (The fault is at the first instruction behind the call: of it there is the return address alone.)
        Answer::WithoutTheCall(then) => (ctx.Rip, ctx.Rsp) = ((base + then) as u64, ctx.Rsp.wrapping_add(8)),
        Answer::Instead(bytes) => {
            let (Fault::Reads { register, .. } | Fault::ReadsWhere { register, .. }) = place.fault else { return false };
            *register(ctx) = bytes.0.as_ptr() as u64;
        }
        Answer::AsNew => {
            let Fault::Reads { register, holds, .. } = place.fault else { return false };
            *register(ctx) = &raw const NEW_ITEMS as u64 + holds;
        }
        // `rax` is where the answer goes, `rdx` the set's count of groups of 16 and `r9` the first of them.
        Answer::NameLeftOut(then) => {
            const SAID: usize = 17;
            if number::<SAID>(ctx.Rax).is_none() {
                return false;
            }
            let end = (ctx.Rdx as u32).wrapping_mul(16).to_le_bytes();
            let mut said = [0u8; SAID];
            said[..8].copy_from_slice(&ctx.R9.to_le_bytes());
            said[8..12].copy_from_slice(&end);
            said[12..16].copy_from_slice(&end);
            // SAFETY: the title's own place for it on this thread's stack, there a moment ago, which its next instructions fill in.
            unsafe { std::ptr::copy_nonoverlapping(said.as_ptr(), ctx.Rax as *mut u8, SAID) };
            ctx.Rip = (base + then) as u64;
        }
        Answer::Wait { until, then } => {
            let since = Instant::now();
            while !until(ctx) {
                if since.elapsed() >= WAIT {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            ctx.Rip = (base + then) as u64;
        }
    }
    true
}

/// More answers for one place of one thread within [`TIGHT`] are a loop that does not get on. A walk over the objects
/// around the player asks some hundreds of times in a frame.
const MOST: u32 = 4096;
const TIGHT: Duration = Duration::from_millis(100);

thread_local! {
    // (Plain data: nothing is run for it as a thread ends.) The place, since when, and how often.
    static REPEAT: Cell<(usize, Option<Instant>, u32)> = const { Cell::new((0, None, 0)) };
}

/// Counts an answer for `place` on this thread: false once it repeats without the title getting on.
pub(crate) fn gets_on(place: usize, now: Instant) -> bool {
    REPEAT
        .try_with(|repeat| {
            let (last, since, times) = repeat.get();
            let again = last == place && since.is_some_and(|since| now.saturating_duration_since(since) < TIGHT);
            let (since, times) = if again { (since, times + 1) } else { (Some(now), 1) };
            repeat.set((place, since, times));
            times <= MOST
        })
        .unwrap_or(false)
}

/// The counts in words, `None` while there are none.
fn counts() -> Option<String> {
    let mut said: Vec<String> = Vec::new();
    for (place, count) in PLACES.iter().zip(&COUNTS) {
        let n = count.load(Relaxed);
        if n != 0 {
            said.push(format!("{} ({}, title+{:#x}, {n} times)", place.what, place.name, place.at));
        }
    }
    let given_up = GIVEN_UP.load(Relaxed);
    if given_up != 0 {
        said.push(format!("gave up {given_up} times"));
    }
    (!said.is_empty()).then(|| format!("fault guard: the title went on: {}", said.join("; ")))
}

/// What the crash report says of the guard.
pub(crate) fn for_the_report() -> Option<String> {
    counts().map(|text| format!("  {text}"))
}

/// What there is to say since the last time: the first eight of a place, then each doubling. For the one thread that
/// asks now and then.
pub fn title_fault_notice() -> Option<String> {
    static SAID: [AtomicU64; PLACES.len()] = [const { AtomicU64::new(0) }; PLACES.len()];
    let news = SAID.iter().zip(&COUNTS).any(|(said, n)| {
        let (said, n) = (said.load(Relaxed), n.load(Relaxed));
        n > said && (said < 8 || n >= 2 * said)
    });
    if !news {
        return None;
    }
    for (said, n) in SAID.iter().zip(&COUNTS) {
        said.store(n.load(Relaxed), Relaxed);
    }
    let text = counts()?;
    crate::last_steps::said(format_args!("{text}"));
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_core::title_code::{in_file, player_copy};

    const BASE_AT: usize = 0x1_8000_0000;
    /// A pool of contexts whose first is free.
    static A_FREE_ONE: [u64; 5] = [0; 5];

    fn place(at: usize) -> &'static Place {
        PLACES.iter().find(|place| place.at == at).expect("a place of the table")
    }

    /// The fault `place` is for, with every other register at a value of its own.
    fn faulting(place: &Place) -> (EXCEPTION_RECORD, CONTEXT) {
        // SAFETY: numbers, pointers and arrays of bytes.
        let (mut fault, mut ctx): (EXCEPTION_RECORD, CONTEXT) = unsafe { std::mem::zeroed() };
        (ctx.Rax, ctx.Rcx, ctx.Rdx, ctx.R8) = (0x7777, 0x7777, 0x7777, 0x7777);
        ctx.Rip = (BASE_AT + place.at) as u64;
        fault.ExceptionAddress = ctx.Rip as *mut _;
        (fault.ExceptionCode, fault.NumberParameters) = (EXCEPTION_ACCESS_VIOLATION, 2);
        match place.fault {
            Fault::Reads { register, holds, field } => {
                *register(&mut ctx) = holds;
                fault.ExceptionInformation[1] = (holds + field) as usize;
            }
            Fault::ReadsEither { register, holds, field } => {
                *register(&mut ctx) = holds[0];
                fault.ExceptionInformation[1] = (holds[0] + field) as usize;
            }
            Fault::ReadsWhere { register, holds, field, .. } => {
                *register(&mut ctx) = holds;
                fault.ExceptionInformation[1] = (holds + field) as usize;
            }
            Fault::ReadsEntry { list, offset, first, field } => {
                (*list(&mut ctx), *offset(&mut ctx)) = (0, first);
                fault.ExceptionInformation[1] = (first + field) as usize;
            }
            Fault::ReadsFrom(register) => *register(&mut ctx) = 0,
            Fault::NoTable => (ctx.Rax, fault.ExceptionInformation[1]) = (0, 8),
            Fault::Stop => (fault.ExceptionCode, fault.NumberParameters) = (EXCEPTION_BREAKPOINT, 1),
            Fault::NoneFree => {
                (fault.ExceptionCode, fault.NumberParameters) = (EXCEPTION_BREAKPOINT, 1);
                (ctx.Rax, ctx.Rsi) = (7 << 32 | NONE_FREE, 0xffff_ffff_0000_0000);
                ctx.Rcx = A_FREE_ONE.as_ptr() as u64;
            }
        }
        (fault, ctx)
    }

    fn there(_: usize, _: &Code) -> bool {
        true
    }

    /// Where the title goes on after the fault of the place at `at`, and what `rax` then is.
    fn goes_on(at: usize) -> (usize, u64) {
        let (fault, mut ctx) = faulting(place(at));
        assert!(answer(place(at), BASE_AT, &fault, &mut ctx, there), "{at:#x}");
        (ctx.Rip as usize - BASE_AT, ctx.Rax)
    }

    #[test]
    fn an_object_of_no_known_kind_has_the_title_s_kind_for_none() {
        assert_eq!(goes_on(0x56_edab), (0x56_edae, 0xff));
    }

    /// Whoever registers a pack itself would write outside of an array with "none": that stays the crash it was.
    #[test]
    fn a_pack_itself_without_a_kind_stays_a_crash() {
        let place = place(0x56_edab);
        let asked = |lookup: usize, caller: usize| {
            let mut stack = [0u64; 0x1a];
            (stack[0x38 / 8], stack[0xc8 / 8]) = ((BASE_AT + lookup) as u64, (BASE_AT + caller) as u64);
            let (fault, mut ctx) = faulting(place);
            ctx.Rsp = stack.as_ptr() as u64;
            answer(place, BASE_AT, &fault, &mut ctx, there)
        };
        assert!(!asked(0x258_e252, 0x1de_eaef));
        // The two calls for what is inside the pack, and other ways to the lookup.
        assert!(asked(0x258_e252, 0x1de_f358) && asked(0x258_e252, 0x1de_f3d3) && asked(0x56_ed00, 0x1de_eaef));
    }

    /// Those two returns are right behind the title's calls, in the player's copy.
    #[test]
    fn a_pack_itself_is_known_by_the_titles_calls() {
        let Some(file) = player_copy() else { return };
        for (from, len, to) in [(0x258_e220, 0x32, 0x258_e252), (0x1de_eaea, 5, 0x1de_eaef)] {
            let code = in_file(&file, from, len).unwrap();
            let last = iced_x86::Decoder::with_ip(64, code, from as u64, iced_x86::DecoderOptions::NONE).into_iter().last().unwrap();
            assert!(last.next_ip() == to && matches!(last.mnemonic(), iced_x86::Mnemonic::Call), "{to:#x}");
        }
    }

    #[test]
    fn an_object_in_no_table_has_no_size() {
        let (at, record) = goes_on(0x28c_debd);
        assert_eq!(at, 0x28c_debd, "the same read again");
        // SAFETY: the bytes the register now holds the address of.
        assert_eq!(unsafe { *((record + 0xf) as *const u8) }, 0);
    }

    /// The end of what hangs on each other without its object: the bit the title asks for is not set.
    #[test]
    fn the_last_of_a_chain_without_its_object_ends_it() {
        let (at, record) = goes_on(0x73_6546);
        assert_eq!(at, 0x73_6546, "the same read again");
        // SAFETY: the bytes the register now holds the address of.
        assert_eq!(unsafe { *((record + 0x1a) as *const u8) } & 0x20, 0);
    }

    /// A vehicle without the part with its items: the reads are 0x10 behind nothing, and find 0. Behind 0 itself, or in other
    /// code, they are another fault.
    #[test]
    fn a_vehicle_without_its_items_has_no_seed_and_gets_no_dirt() {
        for (at, field) in [(0x96_79b9, 0x1c), (0x96_7af3, 0x10), (0x96_7c4e, 0x10)] {
            let place = place(at);
            let asked = |holds: u64, address: u64, stands: fn(usize, &Code) -> bool| {
                let (mut fault, mut ctx) = faulting(place);
                (ctx.Rax, fault.ExceptionInformation[1]) = (holds, address as usize);
                let goes = answer(place, BASE_AT, &fault, &mut ctx, stands);
                assert_eq!(ctx.Rip, (BASE_AT + at) as u64, "the same read again, or none");
                assert_eq!(ctx.Rax, if goes { ZEROS.0.as_ptr() as u64 } else { holds });
                goes
            };
            assert!(asked(0x10, 0x10 + field, there), "{at:#x}");
            assert!(field as usize + 8 <= size_of::<Bytes>(), "{at:#x}: as far as there are zeros");
            assert!(!asked(0, field, there) && !asked(0, 0x10 + field, there), "{at:#x}: nothing itself");
            assert!(!asked(0x10, 0x10 + field, |_, _| false), "{at:#x}: other code");
        }
    }

    /// A vehicle without the part with its items, as its look is made and kept up: once the title leaves by the end it has, and
    /// then it reads the part as it would be new. Behind another number, or in other code, it is another fault.
    #[test]
    fn a_vehicle_without_its_items_looks_as_with_new_ones() {
        let new = &raw const NEW_ITEMS as u64;
        for (at, register, holds, field, goes) in [
            (0x82_d167, rdx as Register, 0x10, 0x54, None),
            (0x374_bb68, rdi, 0x10, 0x10, Some(new + 0x10)),
            (0x1d_b5c5, rcx, 0x60, 0x144, Some(new + 0x60)),
            (0x4e6_80f7, rax, 0, 0x324, Some(new)),
        ] {
            let place = place(at);
            let asked = |held: u64, address: u64, stands: fn(usize, &Code) -> bool| {
                let (mut fault, mut ctx) = faulting(place);
                *register(&mut ctx) = held;
                fault.ExceptionInformation[1] = address as usize;
                let answered = answer(place, BASE_AT, &fault, &mut ctx, stands);
                let on = if answered && goes.is_none() { 0x82_d215 } else { at };
                assert_eq!(ctx.Rip, (BASE_AT + on) as u64, "{at:#x}");
                assert_eq!(*register(&mut ctx), goes.filter(|_| answered).unwrap_or(held), "{at:#x}");
                answered
            };
            assert!(asked(holds, holds + field, there), "{at:#x}");
            for other in [holds + 0x10, holds ^ 0x40, 0x7777] {
                assert!(!asked(other, other + field, there) && !asked(other, holds + field, there), "{at:#x}: {other:#x}");
            }
            assert!(!asked(holds, holds + field, |_, _| false), "{at:#x}: other code");
        }
    }

    /// What those reads find, each at the field the title reads.
    #[test]
    fn new_items_are_none() {
        let word = |at: usize| NEW_ITEMS.0[at / 4];
        assert_eq!((word(0x10 + 0x10), word(0x10 + 0x14)), (0, 0), "+0x374bb68: nothing is named");
        assert_eq!(f32::from_bits(word(0x60 + 0x144)), 1000., "+0x1db5c5: how far away it changes");
        assert_eq!((word(0x60 + 0x130), word(0x60 + 0x4)), (0, u32::MAX), "+0x1db5cd, +0x3775906: no marks, and none of the looks");
        assert_eq!((word(0x324), word(0x328), word(0x32c)), (0, 0, 0), "+0x4e680f7, +0x4e680fd: a list with nothing in it");
        assert_eq!(size_of_val(&NEW_ITEMS.0), 0x330, "as far as is read");
    }

    /// A part that is gone, and the way into a junction that is: each goes on where the title does without one, and nowhere else.
    #[test]
    fn a_part_and_a_junction_that_are_gone_are_gone_without() {
        for (at, field, on) in [
            (0xf4_e711, 0x58, 0xf4_e887),
            (0x4f4_a401, 0x8c, 0x4f4_a419),
            (0x4f4_a598, 0x8c, 0x4f4_a4a3),
            (0x4f4_a5bb, 0x8c, 0x4f4_a4a3),
            (0x4f4_a603, 0x8c, 0x4f4_a742),
        ] {
            assert_eq!(goes_on(at), (on, 0));
            let place = place(at);
            for (holds, address) in [(0u64, field + 8), (0x7777, 0x7777 + field)] {
                let (mut fault, mut ctx) = faulting(place);
                (ctx.Rax, fault.ExceptionInformation[1]) = (holds, address as usize);
                assert!(!answer(place, BASE_AT, &fault, &mut ctx, there), "{at:#x}: {holds:#x} {address:#x}");
                assert_eq!(ctx.Rip, (BASE_AT + at) as u64);
            }
            let (fault, mut ctx) = faulting(place);
            assert!(!answer(place, BASE_AT, &fault, &mut ctx, |_, _| false), "{at:#x}: other code");
        }
    }

    /// An object that is not there has nothing in the table, which is the title's own answer; one that is there is no business of ours.
    #[test]
    fn an_object_that_is_not_there_has_nothing_in_the_table() {
        let place = place(0x501_ee55);
        assert_eq!(goes_on(place.at).0, 0x501_ef2c);
        for (holds, address) in [(0u64, 0x588), (0x7777, 0x7777 + 0x58c)] {
            let (mut fault, mut ctx) = faulting(place);
            (ctx.Rcx, fault.ExceptionInformation[1]) = (holds, address as usize);
            assert!(!answer(place, BASE_AT, &fault, &mut ctx, there), "{holds:#x} {address:#x}");
            assert_eq!(ctx.Rip, (BASE_AT + place.at) as u64);
        }
        let (fault, mut ctx) = faulting(place);
        assert!(!answer(place, BASE_AT, &fault, &mut ctx, |_, _| false), "other code");
    }

    /// What is gone stands still, by the same read of an object that has no more than zeros as far as the title reads one.
    #[test]
    fn what_is_gone_stands_still() {
        for (at, field) in [(0x26_ea7a, 0x38), (0x26_e903, 0x156)] {
            let place = place(at);
            let asked = |holds: u64, address: u64, stands: fn(usize, &Code) -> bool| {
                let (mut fault, mut ctx) = faulting(place);
                (ctx.R14, fault.ExceptionInformation[1]) = (holds, address as usize);
                let goes = answer(place, BASE_AT, &fault, &mut ctx, stands);
                assert_eq!(ctx.Rip, (BASE_AT + at) as u64, "the same read again, or none");
                assert_eq!(ctx.R14, if goes { ZEROS.0.as_ptr() as u64 } else { holds });
                goes
            };
            assert!(asked(0, field, there), "{at:#x}");
            assert!(!asked(0, field + 8, there) && !asked(0x7777, 0x7777 + field, there), "{at:#x}: another read");
            assert!(!asked(0, field, |_, _| false), "{at:#x}: other code");
        }
        assert!(size_of::<Bytes>() > 0x156 && ZEROS.0.iter().all(|&number| number.to_bits() == 0));
    }

    /// The list of contacts is gone: the two that ask for the ground answer no, the search its first place.
    #[test]
    fn a_character_without_contacts_stands_on_nothing() {
        for (at, on) in [(0x33a_e9a0, 0x33a_e9d9), (0x33a_e356, 0x33a_e309), (0x33a_db05, 0x33a_dee9)] {
            assert_eq!(goes_on(at), (on, 0));
        }
    }

    /// A new object or an old one without its part, for the one job that does not ask: the copy is left out, with the stack as it was before the call, and each
    /// has its own line. For everybody else, and where a part was there once, it stays a crash.
    #[test]
    fn an_object_without_its_part_gets_or_gives_no_copy() {
        let asked = |holds: u64, address: u64, kind: u64, back: usize| {
            let stack = [(BASE_AT + back) as u64, 0];
            let copies: Vec<_> = PLACES.iter().filter(|place| place.name == "copy").collect();
            let goes = [0, 1].map(|n: usize| {
                let (mut fault, mut ctx) = faulting(copies[n]);
                (ctx.Rcx, ctx.Rdx, ctx.Rsp) = (holds, kind, stack.as_ptr() as u64);
                fault.ExceptionInformation[1] = address as usize;
                let goes = answer(copies[n], BASE_AT, &fault, &mut ctx, there);
                let (at, up) = if goes { (0x389_747d, 8) } else { (0x507_05d0, 0) };
                assert_eq!((ctx.Rip, ctx.Rsp), ((BASE_AT + at) as u64, stack.as_ptr() as u64 + up));
                goes
            });
            assert!(copies[0].what.starts_with("a new object ") && copies[1].what.starts_with("an old object ") && copies.len() == 2);
            goes
        };
        assert_eq!((asked(0x18, 0x28, 0x15, 0x389_7472), asked(0x18, 0x28, 0x15, 0x389_7466)), ([true, false], [false, true]));
        for (holds, address, kind, back) in [
            (0x18, 0x28, 0x14, 0x389_7472), // another kind
            (0x18, 0x28, 0x15, 0x390_e03a), // another caller
            (0, 0x10, 0x15, 0x389_7472),
            (0x1018, 0x1028, 0x15, 0x389_7472), // a part that was there once
        ] {
            assert_eq!(asked(holds, address, kind, back), [false; 2], "{holds:#x} {kind:#x} {back:#x}");
        }
    }

    /// And it may go while it is walked: then the read is as far behind nothing as the walk has come.
    #[test]
    fn contacts_that_go_while_they_are_walked_are_none() {
        for (at, on, offset, first, field) in [
            (0x33a_e9a0, 0x33a_e9d9, rax as Register, 0, 8),
            (0x33a_e356, 0x33a_e309, rax, 0, 8),
            (0x33a_db05, 0x33a_dee9, rdi, 0x20, 0x10),
        ] {
            let asked = |behind: u64| {
                let (mut fault, mut ctx) = faulting(place(at));
                *offset(&mut ctx) = first + behind;
                fault.ExceptionInformation[1] = (first + behind + field) as usize;
                let goes = answer(place(at), BASE_AT, &fault, &mut ctx, there);
                assert_eq!(ctx.Rip, (BASE_AT + if goes { on } else { at }) as u64, "{at:#x}");
                goes
            };
            assert!([0, 1, 7, 0xffff].iter().all(|n| asked(n * 0x40)), "{at:#x}");
            assert!(!asked(0x10) && !asked(0x1_0000 * 0x40), "{at:#x}: no entry of a list");
        }
    }

    #[test]
    fn a_character_without_tasks_is_not_free() {
        assert_eq!(goes_on(0x4be_bb60).0, 0x4be_bbb1, "the way out of the other tests, which clears the answer");
    }

    #[test]
    fn no_script_has_no_name() {
        assert_eq!(goes_on(0x20f_36d9), (0x20f_36df, 0));
    }

    #[test]
    fn a_part_that_is_not_there_is_inactive_and_does_not_writhe() {
        assert_eq!(goes_on(0x69_af23), (0x69_af2a, 1));
        assert_eq!(goes_on(0x44f_41a4), (0x44f_41af, 0));
    }

    /// The bounds of nothing are what the title's own test (least at most most, on each axis) passes over.
    #[test]
    fn a_missing_room_has_the_bounds_of_nothing() {
        let (at, bounds) = goes_on(0x50e_732e);
        assert_eq!((at, bounds % 16), (0x50e_732e, 0), "the same read again, on a boundary it can ask for");
        // SAFETY: the bytes the register now holds the address of.
        let bounds = unsafe { *(bounds as *const [[f32; 4]; 2]) };
        assert!((0..3).all(|axis| bounds[0][axis] > bounds[1][axis]));
    }

    #[test]
    fn a_shape_that_is_gone_stands_at_height_0() {
        let legs: Vec<_> = PLACES.iter().filter(|place| place.name == "legs").collect();
        assert_eq!(legs.len(), 6);
        for place in legs {
            let (at, shape) = goes_on(place.at);
            assert_eq!(at, place.at, "the same read again");
            // SAFETY: the bytes the register now holds the address of.
            assert_eq!(unsafe { *((shape + 0x28) as *const f32) }, 0.0);
        }
    }

    /// A pair that did not meet gives its slot back; one that did ends there.
    #[test]
    fn a_pair_without_one_of_its_bodies_ends_by_what_was_found() {
        for at in [0x51c_3516, 0x51c_351f] {
            for (found, on) in [(0, 0x51c_3534), (1, 0x51c_3539), (2, 0x51c_3539)] {
                let (fault, mut ctx) = faulting(place(at));
                ctx.Rax = 0xffff_ffff_0000_0000 | found;
                assert!(answer(place(at), BASE_AT, &fault, &mut ctx, there));
                assert_eq!(ctx.Rip, (BASE_AT + on) as u64);
            }
        }
    }

    #[test]
    fn a_half_that_is_gone_gets_nothing() {
        for at in [0x131_a8c5, 0x131_a90e] {
            assert_eq!(goes_on(at).0, 0x131_ab2a);
        }
    }

    /// Only where the table is no part of the title: a read that fails in one of its tables is something else.
    #[test]
    fn a_job_of_a_destroyed_object_is_left_out() {
        let place = place(0x27_efbe);
        let asked = |table: usize, address: usize| {
            let (mut fault, mut ctx) = faulting(place);
            (ctx.Rax, fault.ExceptionInformation[1]) = (table as u64, address);
            answer(place, BASE_AT, &fault, &mut ctx, there).then_some(ctx.Rip as usize - BASE_AT)
        };
        for (table, address) in [(0, 8), (0x1000_0170_0e05_e7a0, usize::MAX), (0x2_0000_0000, 0x2_0000_0008)] {
            assert_eq!(asked(table, address), Some(0x27_efc1), "{table:#x}");
        }
        assert_eq!(asked(BASE_AT + 0x600_0000, BASE_AT + 0x600_0008), None);
    }

    /// An object of the scripts with an empty first word, or the mark alone, and no other.
    #[test]
    fn an_object_without_a_kind_is_passed_over_by_the_collector() {
        let place = place(0x6e_03db);
        for (holds, goes) in [(0u64, true), (2, true), (1, false), (0x1_0000, false)] {
            let (mut fault, mut ctx) = faulting(place);
            (ctx.Rax, fault.ExceptionInformation[1]) = (holds, holds as usize + 8);
            assert_eq!(answer(place, BASE_AT, &fault, &mut ctx, there), goes, "{holds:#x}");
            assert_eq!(ctx.Rip as usize - BASE_AT, if goes { 0x6e_039a } else { place.at });
        }
        // A read of another field is another fault.
        let (mut fault, mut ctx) = faulting(place);
        fault.ExceptionInformation[1] = 0x10;
        assert!(!answer(place, BASE_AT, &fault, &mut ctx, there));
    }

    #[test]
    fn a_helper_that_comes_too_late_leaves_again() {
        assert_eq!(goes_on(0x4ba_e4fb).0, 0x4ba_e5ff);
    }

    #[test]
    fn a_stop_of_the_title_s_own_is_stepped_over() {
        for at in [0x1bb_686b, 0x3dd_e8ad] {
            assert_eq!(goes_on(at).0, at + 1);
        }
    }

    /// A pool of contexts whose head says none is free; another thread gives one back.
    #[test]
    fn a_context_is_waited_for() {
        let place = place(0x8f_67e7);
        let pool: [AtomicU64; 5] = std::array::from_fn(|_| AtomicU64::new(0));
        pool[4].store(7 << 32 | NONE_FREE, Relaxed);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                pool[4].store(8 << 32 | 3, Relaxed);
            });
            let (fault, mut ctx) = faulting(place);
            ctx.Rcx = pool.as_ptr() as u64;
            assert!(answer(place, BASE_AT, &fault, &mut ctx, there));
            assert_eq!(ctx.Rip, (BASE_AT + 0x8f_660e) as u64);
        });
        assert_eq!(pool[4].load(Relaxed), 8 << 32 | 3, "the title takes it itself");
        // The other way to the same stop, with a context taken, is none of this.
        let (fault, mut ctx) = faulting(place);
        ctx.Rsi = 0;
        assert!(!answer(place, BASE_AT, &fault, &mut ctx, there));
    }

    #[test]
    fn a_table_that_is_not_there_has_nothing() {
        let place = place(0x50e_b81a);
        let (mut fault, mut ctx) = faulting(place);
        fault.ExceptionInformation[1] = 0x12_3450; // the place of a group, from nothing
        assert!(answer(place, BASE_AT, &fault, &mut ctx, there));
        assert_eq!(ctx.Rip, (BASE_AT + 0x50e_b910) as u64);
    }

    /// An object that is in none of its parent's slots stands in the first where its parts fit, and is a crash where not.
    #[test]
    fn an_object_without_a_slot_gets_the_first_where_it_fits() {
        let mut parts = [0u16; 0x50];
        parts[0x98 / 2] = 3;
        let (mut object, mut parent) = ([0u64; 0x24], [0u64; 0x6e]);
        object[0x110 / 8] = parts.as_ptr() as u64;
        for (kind, at, room, fits) in
            [(0xc, 0x4f1_4120, 3, true), (0xc, 0x4f1_4120, 2, false), (2, 0x4f1_3bad, 1, true), (2, 0x4f1_3bad, 0, false)]
        {
            object[0x30 / 8] = kind;
            (parent[0x358 / 8], parent[0x360 / 8]) = (room, room << 32);
            let (fault, mut ctx) = faulting(place(at));
            (ctx.Rdi, ctx.Rsi) = (object.as_ptr() as u64, parent.as_ptr() as u64);
            assert_eq!(answer(place(at), BASE_AT, &fault, &mut ctx, there), fits, "{kind:#x} {room}");
            assert_eq!(ctx.R12, if fits { ZEROS.0.as_ptr() as u64 } else { 0 });
        }
    }

    /// The caller hears that the name is there already, at the end of the set; a place for that which is not there is a crash.
    #[test]
    fn a_name_too_many_is_left_out() {
        let place = place(0x2b2_258f);
        let mut said = [0xffu8; 24];
        let (fault, mut ctx) = faulting(place);
        (ctx.Rax, ctx.Rdx, ctx.R9) = (said.as_mut_ptr() as u64, 2, 0x1234_5678);
        assert!(answer(place, BASE_AT, &fault, &mut ctx, there));
        assert_eq!(ctx.Rip, (BASE_AT + 0x2b2_26f6) as u64);
        assert_eq!(said[..8], 0x1234_5678_u64.to_le_bytes());
        assert_eq!((&said[8..12], &said[12..16], said[16]), (&[32, 0, 0, 0][..], &[32, 0, 0, 0][..], 0));
        assert_eq!(said[17..], [0xff; 7]);
        let (fault, mut ctx) = faulting(place);
        ctx.Rax = 0;
        assert!(!answer(place, BASE_AT, &fault, &mut ctx, there));
    }

    /// Every place: its own fault is answered, and no other.
    #[test]
    fn any_other_fault_stays_a_crash() {
        // (Those that look at more of the title than registers have tests of their own.)
        let alone = |place: &&Place| !["slot", "names", "copy"].contains(&place.name);
        for place in PLACES.iter().filter(alone) {
            let (fault, ctx) = faulting(place);
            assert!(answer(place, BASE_AT, &fault, &mut { ctx }, there), "{:#x}", place.at);
            assert!(!answer(place, BASE_AT, &fault, &mut { ctx }, |_, _| false), "other code there");
            let refused = |change: &dyn Fn(&mut EXCEPTION_RECORD, &mut CONTEXT)| {
                let (mut fault, mut ctx) = faulting(place);
                change(&mut fault, &mut ctx);
                let before = (ctx.Rip, ctx.Rax, ctx.Rcx, ctx.Rdx, ctx.R8);
                assert!(!answer(place, BASE_AT, &fault, &mut ctx, there), "{:#x}", place.at);
                assert_eq!(before, (ctx.Rip, ctx.Rax, ctx.Rcx, ctx.Rdx, ctx.R8), "nothing changed");
            };
            refused(&|fault, _| fault.ExceptionFlags = 1);
            refused(&|fault, _| {
                let other = [EXCEPTION_ACCESS_VIOLATION, EXCEPTION_BREAKPOINT];
                fault.ExceptionCode = other[usize::from(fault.ExceptionCode == other[0])];
                fault.NumberParameters = 0;
            });
            if fault.ExceptionCode == EXCEPTION_ACCESS_VIOLATION {
                refused(&|_, ctx| ctx.Rip += 1);
                refused(&|fault, _| fault.ExceptionInformation[0] = 1); // a write
            }
            match place.fault {
                Fault::Reads { register, .. } | Fault::ReadsEither { register, .. } | Fault::ReadsWhere { register, .. } => {
                    refused(&|fault, _| fault.ExceptionInformation[1] += 8);
                    refused(&|_, ctx| *register(ctx) += 0x1000);
                }
                Fault::ReadsEntry { list, offset, .. } => {
                    refused(&|fault, _| fault.ExceptionInformation[1] += 8);
                    refused(&|_, ctx| *list(ctx) += 0x1000);
                    refused(&|_, ctx| *offset(ctx) += 0x40);
                }
                Fault::ReadsFrom(register) => refused(&|_, ctx| *register(ctx) += 0x1000),
                Fault::NoTable => refused(&|fault, _| fault.ExceptionInformation[1] += 8),
                Fault::Stop => {}
                Fault::NoneFree => refused(&|_, ctx| ctx.Rax += 1),
            }
        }
    }

    #[test]
    fn a_place_that_comes_back_without_end_is_given_up() {
        let start = Instant::now();
        assert!((0..MOST).all(|_| gets_on(usize::MAX, start)));
        assert!(!gets_on(usize::MAX, start));
        assert!(gets_on(usize::MAX, start + TIGHT), "one in a while is none");
    }

    #[test]
    fn the_places_to_leave_alone_go_by_their_names() {
        assert_eq!(skipped(""), (0, vec![]));
        assert_eq!(skipped(" Kind, ,nothing"), (0b11, vec!["nothing"]), "both places of that name");
        assert!(PLACES.len() <= 64, "a bit each");
        for (i, place) in PLACES.iter().enumerate() {
            assert!(PLACES[..i].iter().all(|other| other.at != place.at || (place.name, other.name) == ("copy", "copy")), "{:#x} twice", place.at);
        }
    }

    /// The title's own code, in the player's copy (`LEONIDA_GAME_DIR`): each place is in the code compared for it, as is
    /// where the title goes on, and both begin an instruction.
    #[test]
    fn the_places_are_the_titles() {
        let Some(file) = player_copy() else { return };
        for place in &PLACES {
            let mut on: Vec<usize> = match &place.answer {
                Answer::At(at, _) => vec![*at],
                Answer::ByAnswer(none, some) => vec![*none, *some],
                Answer::Instead(_) | Answer::AsNew => vec![],
                Answer::NameLeftOut(then) | Answer::Wait { then, .. } | Answer::WithoutTheCall(then) => vec![*then],
            };
            on.push(place.at);
            for (at, code) in place.code {
                let found = in_file(&file, *at, code.length()).unwrap();
                assert!(code.is(found), "{at:#x}");
                let decoder = iced_x86::Decoder::with_ip(64, found, *at as u64, iced_x86::DecoderOptions::NONE);
                let begins: Vec<usize> = decoder.into_iter().map(|i| i.ip() as usize).collect();
                on.retain(|on| !begins.contains(on));
            }
            // (A stop stands at the end of what is compared: the place after it is the next instruction's.)
            on.retain(|on| *on != place.at + 1);
            // (The stack is put back by one address: then somebody has to have seen that it is there, and whose.)
            assert!(!matches!(place.answer, Answer::WithoutTheCall(_)) || matches!(place.fault, Fault::ReadsWhere { .. }), "{:#x}", place.at);
            assert!(on.is_empty(), "{on:#x?}");
        }
    }

    /// Runs the test that asks once more in a process of its own, as the handler stays, and is true there.
    fn alone() -> bool {
        const CHILD: &str = "LEONIDA_TEST_FAULT_GUARD";
        if std::env::var_os(CHILD).is_some() {
            return true;
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&child.stdout).into_owned();
        assert!(child.status.success() && said.contains("went on"), "{said}{}", String::from_utf8_lossy(&child.stderr));
        false
    }

    /// Room for an image of which the pages with `parts` (where, how many bytes) alone are there, the title's own in them, and
    /// those at `empty`, with 0 in them.
    fn image_of(file: &[u8], parts: &[(usize, usize)], empty: &[usize]) -> usize {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc,
        };
        // SAFETY: the pages are committed right before they are written, and are nobody else's.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), 0xac0_0000, MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(base, 0);
            for at in empty {
                assert!(!VirtualAlloc((base + at) as *const _, 0x1000, MEM_COMMIT, PAGE_READWRITE).is_null());
            }
            for &(at, length) in parts {
                let page = (base + at) & !0xfff;
                assert!(!VirtualAlloc(page as *const _, 0x2000, MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
                let there = in_file(file, at, length).unwrap();
                std::ptr::copy_nonoverlapping(there.as_ptr(), (base + at) as *mut u8, length);
            }
            base
        }
    }

    /// Goes to `at` with nothing in `rax`, as the lookup does after its last question; its own end takes the stack back
    /// and returns.
    #[unsafe(naked)]
    extern "system" fn kind_from(_at: usize) -> u32 {
        core::arch::naked_asm!("push rsi", "push rdi", "sub rsp, 0x28", "xor eax, eax", "jmp rcx")
    }

    /// The title's own lookup of a kind, from the player's copy, really reads through nothing and really goes on,
    /// through the handler the game runs with.
    #[test]
    fn the_title_s_own_lookup_goes_on_through_the_handler() {
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        let parts: Vec<_> = place(0x56_edab).code.iter().map(|(at, code)| (*at, code.length())).collect();
        let base = image_of(&file, &parts, &[]);
        crate::crash::report_crashes();
        assert!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, "").0);
        assert_eq!((kind_from(base + 0x56_edab), kind_from(base + 0x56_edab)), (0xff, 0xff), "none");
        assert!(title_fault_notice().is_some_and(|said| said.contains("(kind, title+0x56edab, 2 times)")));
        assert!(title_fault_notice().is_none(), "nothing new");
        println!("went on");
    }

    /// So does the title's own question what an object has in a table, whole, for an object that is not there.
    #[test]
    fn the_title_s_own_table_has_nothing_for_no_object() {
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        let base = image_of(&file, &[(0x501_ee50, 0xea)], &[]);
        crate::crash::report_crashes();
        assert!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, "").0);
        // SAFETY: the title's own function, whole. Without an object it calls nothing.
        let ask = unsafe { std::mem::transmute::<usize, extern "system" fn(u64) -> u64>(base + 0x501_ee50) };
        assert_eq!((ask(0), ask(0)), (0, 0), "nothing");
        assert!(title_fault_notice().is_some_and(|said| said.contains("(absent, title+0x501ee55, 2 times)")));
        println!("went on");
    }

    /// `LEONIDA_FAULT_GUARD_SKIP` with the name of two places for one instruction leaves both to end the game, and with another name both are answered: asked as
    /// the handler asks, with the title's own code.
    #[test]
    fn a_name_left_out_leaves_both_of_its_places_alone() {
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        let base = image_of(&file, &[(0x389_7453, 0x4e), (0x4f5_6f90, 0xe), (0x507_05d0, 0x3c)], &[]);
        let asked = |back: usize| {
            let stack = [(base + back) as u64, 0];
            let (mut fault, mut ctx) = faulting(place(0x507_05d0));
            (ctx.Rip, ctx.Rcx, ctx.Rdx, ctx.Rsp) = ((base + 0x507_05d0) as u64, 0x18, 0x15, stack.as_ptr() as u64);
            fault.ExceptionAddress = ctx.Rip as *mut _;
            let goes = recover(&fault, &mut ctx);
            (goes, ctx.Rip as usize - base, ctx.Rsp - stack.as_ptr() as u64)
        };
        let (on, stays) = ((true, 0x389_747d, 8), (false, 0x507_05d0, 0));
        for (left_out, each) in [("", on), ("copy", stays), ("still, copy", stays), ("still", on)] {
            assert_eq!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, left_out), (true, vec![]));
            assert_eq!([OF_THE_NEW, OF_THE_OLD].map(asked), [each; 2], "{left_out:?}");
            assert_eq!(asked(0x390_e03a), stays, "another caller");
        }
        println!("went on");
    }

    /// Goes to `at` in the title's own job that makes a new object with the look of an old one: `rsi` the job, `rdi` the new one, and the stack as it is there.
    #[unsafe(naked)]
    extern "system" fn job_from(_at: usize, _job: *const u64, _new: *const u64) {
        core::arch::naked_asm!(
            "push r15", "push r14", "push rsi", "push rdi", "push rbx", "sub rsp, 0xd0",
            "mov rsi, rdx", "mov rdi, r8",
            "jmp rcx",
        )
    }

    static COPIED: AtomicUsize = AtomicUsize::new(0);
    static SHOWN: AtomicUsize = AtomicUsize::new(0);

    /// In place of what the job calls: the copy of the old one's look, and what it does with the new one behind that.
    extern "system" fn copies_the_look(new: usize, _old: usize) {
        COPIED.store(new, Relaxed);
    }
    extern "system" fn goes_on_with(new: usize) {
        SHOWN.store(new, Relaxed);
    }

    /// The end of that job, whole, and the title's own lookup it makes: with a part on both the look is copied, and where either has none the job goes on with
    /// the new one without.
    #[test]
    fn the_title_s_own_job_goes_on_with_an_object_without_its_part() {
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        let base = image_of(&file, &[(0x389_7453, 0x4e), (0x4f5_6f90, 0xe), (0x507_05d0, 0x3c), (0xf7_f7d0, 16), (0x509_c0b0, 16)], &[0xab4_5000]);
        for (at, ours) in [(0xf7_f7d0, copies_the_look as *const () as u64), (0x509_c0b0, goes_on_with as *const () as u64)] {
            let mut jump = [0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xe0]; // mov rax, ours; jmp rax
            jump[2..10].copy_from_slice(&ours.to_le_bytes());
            // SAFETY: in a page made above, which is nobody else's and can be written.
            unsafe { std::ptr::copy_nonoverlapping(jump.as_ptr(), (base + at) as *mut u8, jump.len()) };
        }
        crate::crash::report_crashes();
        assert!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, "").0);
        // A part: behind 0x18 how many things are in it (+4), where they are (+8) and of which kinds (+0x10, from bit 0x1f on). One, of the kind asked for.
        let thing = [0, 0, 0x15u64];
        let list = [thing.as_ptr() as u64];
        let mut part = [0u64; 8];
        (part[3], part[4], part[5]) = (1 << 32, list.as_ptr() as u64, 1 << (0x1f + 0x15));
        let with = |part: *const u64| {
            let mut object = [0u64; 8];
            object[5] = part as u64;
            object
        };
        let (whole, other, without) = (with(part.as_ptr()), with(part.as_ptr()), with(std::ptr::null()));
        let copy = list[0] as usize;
        for (old, new, copied, said) in [
            (&whole, &other, copy, None),
            (&whole, &without, 0, Some("a new object that gets an old one's look")),
            (&without, &other, 0, Some("an old object had lost")),
            (&whole, &other, copy, None),
        ] {
            let mut job = [0u64; 16];
            (job[2], job[12]) = (1, old.as_ptr() as u64);
            (COPIED.store(0, Relaxed), SHOWN.store(0, Relaxed));
            job_from(base + 0x389_7453, job.as_ptr(), new.as_ptr());
            assert_eq!((COPIED.load(Relaxed), SHOWN.load(Relaxed)), (copied, new.as_ptr() as usize), "{said:?}");
            let notice = title_fault_notice();
            assert!(said.is_none_or(|said| notice.as_ref().is_some_and(|text| text.contains(said) && text.contains("(copy, title+0x50705d0, 1 times)"))), "{notice:?}");
            assert_eq!(said.is_some(), notice.is_some());
        }
        println!("went on");
    }

    /// What a character touches, for the title's own search in it: where the list is, and how many it has.
    #[repr(C)]
    struct Contacts {
        list: AtomicUsize,
        other: [u8; 0x1e - 8],
        count: u16,
    }
    static CONTACTS: Contacts = Contacts { list: AtomicUsize::new(0), other: [0; 0x1e - 8], count: 3 };

    /// In place of the title's question whose contact it is, which the search asks while it is at one of them: the list goes.
    extern "system" fn whose_and_they_go(_handle: u32) -> u64 {
        CONTACTS.list.store(0, Relaxed);
        0
    }

    /// The title's own search in what a character touches, whole: the list goes while it is at the first of three.
    #[test]
    fn the_title_s_own_search_of_contacts_goes_on_as_they_go() {
        #[repr(C, align(64))]
        struct Three([[f32; 16]; 3]);
        #[repr(C, align(16))]
        struct Way([f32; 4]);
        type Search = extern "system" fn(&Contacts, f32, &Way, u8, u64, u8, u8, u8, *mut u8) -> u32;
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        // (The search, the numbers it reads, and where it asks whose a contact is.)
        let parts = [(0x33a_d9b0, 0x5b2), (0x5fc_6ec0, 0x180), (0x615_b49c, 4), (0x615_dda4, 4), (0x540_d1f0, 16)];
        let base = image_of(&file, &parts, &[]);
        let mut ours = [0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xe0]; // mov rax, ours; jmp rax
        ours[2..10].copy_from_slice(&(whose_and_they_go as *const () as u64).to_le_bytes());
        // SAFETY: in a page made above, which is nobody else's and can be written.
        unsafe { std::ptr::copy_nonoverlapping(ours.as_ptr(), (base + 0x540_d1f0) as *mut u8, ours.len()) };
        crate::crash::report_crashes();
        assert!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, "").0);
        // Each lies 1 deep (+8) and looks up (+0x30), as what is asked for does.
        let mut one = [0.; 16];
        (one[2], one[14]) = (1., 1.);
        let (three, up) = (Three([one; 3]), Way([0., 0., 1., 0.]));
        CONTACTS.list.store(three.0.as_ptr() as usize, Relaxed);
        // SAFETY: the title's own function, whole, with what it reads.
        let search = unsafe { std::mem::transmute::<usize, Search>(base + 0x33a_d9b0) };
        assert_eq!(search(&CONTACTS, 0., &up, 1, 0, 0, 0, 0, std::ptr::null_mut()), 0, "the first, as in an empty list");
        assert_eq!(CONTACTS.list.load(Relaxed), 0, "it asked whose one was");
        let said = title_fault_notice().unwrap();
        assert!(said.contains("(ground, title+0x33adb05, 1 times)"), "{said}");
        println!("went on");
    }

    /// Goes to `at` in the title's own question how fast something moves at a point, past where it takes its lock, with nothing in `r14`. What it has of the
    /// stack is as there; `r13` is where its answer goes.
    #[unsafe(naked)]
    extern "system" fn moves_from(_at: usize, _answer: *mut [f32; 4]) {
        core::arch::naked_asm!(
            "push r15", "push r14", "push r13", "push r12", "push rsi", "push rdi", "push rbp", "push rbx",
            "sub rsp, 0x128",
            "vmovaps [rsp + 0x110], xmm8", "vmovaps [rsp + 0x100], xmm7", "vmovaps [rsp + 0xf0], xmm6",
            "mov r13, rdx", "xor r14d, r14d", "xor ebp, ebp", "lea rsi, [rsp + 0x60]", "mov ebx, 0xffffffff",
            "jmp rcx",
        )
    }

    /// And that question itself, by both of its reads, from there to where it has written its answer. (The rest gives the lock back, by a thread's own
    /// place in the title, which is not here: this goes back instead.)
    #[test]
    fn the_title_s_own_question_how_fast_nothing_moves_goes_on_through_the_handler() {
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        let base = image_of(&file, &[(0x26_e850, 0x75b), (0x2c_4ea0, 0x45c)], &[]);
        // vmovaps xmm6, [rsp+0xf0]; xmm7, [rsp+0x100]; xmm8, [rsp+0x110]; add rsp, 0x128; pop rbx, rbp, rdi, rsi, r12 to r15; ret
        let back = [
            0xc5, 0xf8, 0x28, 0xb4, 0x24, 0xf0, 0, 0, 0, 0xc5, 0xf8, 0x28, 0xbc, 0x24, 0, 1, 0, 0, 0xc5, 0x78, 0x28, 0x84, 0x24, 0x10, 1, 0, 0,
            0x48, 0x81, 0xc4, 0x28, 1, 0, 0, 0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5c, 0x41, 0x5d, 0x41, 0x5e, 0x41, 0x5f, 0xc3_u8,
        ];
        // SAFETY: in the pages made above, which are nobody else's and can be written.
        unsafe { std::ptr::copy_nonoverlapping(back.as_ptr(), (base + 0x26_ed7d) as *mut u8, back.len()) };
        crate::crash::report_crashes();
        assert!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, "").0);
        #[repr(C, align(16))]
        struct Speed([f32; 4]);
        for at in [0x26_ea7a, 0x26_e903] {
            let mut speed = Speed([7.; 4]);
            moves_from(base + at, &mut speed.0);
            assert_eq!(speed.0, [0.; 4], "{at:#x}: it stands still");
        }
        let said = title_fault_notice().unwrap();
        for at in ["0x26ea7a", "0x26e903"] {
            assert!(said.contains(&format!("(still, title+{at}, 1 times)")), "{said}");
        }
        println!("went on");
    }

    /// So do the title's own functions that make a vehicle's dirt and put it on, for something that has no items: its
    /// number is none of a vehicle's, for which the title's lookups find nothing.
    #[test]
    fn the_title_s_own_dirt_goes_on_through_the_handler() {
        #[repr(C, align(16))]
        struct Part([u32; 0x100]);
        type Make = extern "system" fn(*mut Part, *const Part, u8, *mut Part);
        type PutOn = extern "system" fn(*mut Part, f32, u32, u8, u8, *mut Part);
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        // What makes the dirt and puts it on, chance, the lookups, the note that something changed, and three numbers.
        let base = image_of(
            &file,
            &[
                (0x96_7980, 0x930),
                (0x4e5_23e0, 0x3f),
                (0x542_fc00, 0x12),
                (0x4e6_8150, 0x4b),
                (0x205_fcf0, 0x9a),
                (0x4e4_f2e0, 0x4b),
                (0x50b_6bd0, 0x20),
                (0x5fc_6ed8, 4),
                (0x615_af0c, 0x4c),
            ],
            &[],
        );
        crate::crash::report_crashes();
        assert!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, "").0);
        // Each is answered in this code, and stays a crash with another byte in it.
        for at in [0x96_79b9, 0x96_7af3, 0x96_7c4e] {
            let place = place(at);
            let answered = || {
                let (mut fault, mut ctx) = faulting(place);
                ctx.Rip = (base + at) as u64;
                fault.ExceptionAddress = ctx.Rip as *mut _;
                answer(place, base, &fault, &mut ctx, stands)
            };
            let first = (base + place.code[0].0) as *mut u8;
            assert!(answered(), "{at:#x}");
            // SAFETY: a byte of the image made above, whose pages can be written.
            unsafe { *first ^= 1 };
            assert!(!answered(), "{at:#x}");
            // SAFETY: as above.
            unsafe { *first ^= 1 };
        }
        // SAFETY: the title's own functions, whole, with what they take.
        let (make, put_on) = unsafe {
            (std::mem::transmute::<usize, Make>(base + 0x96_7980), std::mem::transmute::<usize, PutOn>(base + 0x96_7b90))
        };
        let vehicle = Part([0; 0x100]);
        let (mut dirt, mut look, mut drawn) = (Part([0; 0x100]), Part([0; 0x100]), Part([0; 0x100]));
        let of = &raw const vehicle as u64;
        (dirt.0[2], dirt.0[3]) = (of as u32, (of >> 32) as u32);
        // From where to where chance may go, for three numbers.
        look.0[..6].copy_from_slice(&[1_f32, 2., 3., 5., 4., 6.].map(f32::to_bits));
        drawn.0[0x140 / 4] = 7;
        make(&mut dirt, &look, 0, &mut drawn);
        for (at, least, most) in [(0x68, 1., 2.), (0x60, 4., 6.), (0x64, 3., 5.)] {
            let number = f32::from_bits(dirt.0[at / 4]);
            assert!((least..=most).contains(&number), "{at:#x}: {number}");
        }
        assert_eq!(drawn.0[0x140 / 4], 0, "no dirt");
        drawn.0[0x140 / 4] = 7;
        put_on(&mut dirt, 0.5, 0, 0, 1, &mut drawn);
        assert_eq!((f32::from_bits(dirt.0[0xa4 / 4]), drawn.0[0x140 / 4]), (0.5, 0), "it is noted, and not drawn");
        let said = title_fault_notice().unwrap();
        for at in ["0x9679b9", "0x967af3", "0x967c4e"] {
            assert!(said.contains(&format!("(dirt, title+{at}, 1 times)")), "{said}");
        }
        println!("went on");
    }

    /// And those that make a vehicle's look and keep it up. The title's own making of the part says what a new one has, but for
    /// its list, and what comes of the third read is what comes of that part.
    #[test]
    fn the_title_s_own_look_goes_on_through_the_handler() {
        #[repr(C, align(16))]
        struct Words<const N: usize>([u32; N]);
        type New = extern "system" fn(*mut u32);
        type Look = extern "system" fn(*mut Words<0x240>, *const Words<0x40>);
        type Program = extern "system" fn(usize, f32, *mut u32, u32, u8) -> u32;
        type Shows = extern "system" fn(*const Words<0x40>) -> u8;
        let Some(file) = player_copy() else { return };
        if !alone() {
            return;
        }
        let code = [
            (0x374_bb10, 0x8f),
            (0x82_d160, 0xc1),
            (0x50b_6bd0, 0x20),
            (0x509_94c0, 9),
            (0x1d_b5c0, 0x91),
            (0x377_58f0, 0x1c6),
            (0x4e6_8080, 0xca),
            (0x4_9790, 0x2e),
        ];
        let lookups = [(0x542_fc00, 0x12), (0x4e6_8150, 0x4b), (0x4ec_8c40, 0x4b), (0x4db_6340, 0x4b), (0x4e6_81a0, 0x2a), (0x4e6_81d0, 0x65), (0x4e6_8410, 0x35)];
        let making = [(0xb_9850, 0x96), (0xb_98f0, 0x8b), (0x5fc_6ed8, 4), (0x615_a2ac, 4), (0x615_b35c, 4), (0x617_35c0, 0x20), (0x6df_5b88, 8)];
        let base = image_of(&file, &[&code[..], &lookups, &making].concat(), &[0xabb_f000]);
        crate::crash::report_crashes();
        assert!(enable_title_faults(crate::hooks::BUILD_1_0_2_1, base, "").0);
        // SAFETY: the title's own functions, whole, with what they take.
        let (new, look, program, shows) = unsafe {
            (
                std::mem::transmute::<usize, New>(base + 0xb_9850),
                std::mem::transmute::<usize, Look>(base + 0x374_bb10),
                std::mem::transmute::<usize, Program>(base + 0x509_94c0),
                std::mem::transmute::<usize, Shows>(base + 0x4e6_8080),
            )
        };
        // (In memory set to 0, as the title sets it before.)
        let mut items = Words([0; 0x14c]);
        new(&raw mut items.0[0x10 / 4]);
        // (The list, 0x324 to 0x32c, is written by the caller of this one, which needs more of the title than is here: that was read.)
        for at in [0x20, 0x24, 0x2c, 0x64, 0x190, 0x1a4] {
            assert_eq!(NEW_ITEMS.0[at / 4], items.0[at / 4], "{at:#x}");
        }
        // Its number is none of a vehicle's, for which the lookups find nothing.
        let vehicle = Words([0; 0x40]);
        let mut drawn = Words([7; 0x240]);
        (drawn.0[2], drawn.0[3], drawn.0[6]) = (0, 0, 0);
        look(&mut drawn, &vehicle);
        let kept = |at: usize| ![0x8, 0xc, 0x18, 0x98].contains(&at);
        assert!((0..0x900).step_by(4).filter(|&at| kept(at)).all(|at| drawn.0[at / 4] == 7), "as it was made");
        assert_eq!((drawn.0[0x98 / 4], drawn.0[6]), (0, 2), "no dirt, and noted as changed");
        for far in [0., 500., 1000., 1000.5, 5000.] {
            for (near, other) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let mut marks = [7, 7];
                let of_new = program(&raw const items.0[0x10 / 4] as usize, far, &mut marks[0], near, other);
                assert_eq!(program(0x10, far, &mut marks[1], near, other), of_new, "{far} {near} {other}");
                assert_eq!(marks, [7, 7]);
            }
        }
        assert_eq!(shows(&vehicle), 1, "what it says of an empty list");
        let said = title_fault_notice().unwrap();
        for (at, times) in [("0x82d167", 1), ("0x374bb68", 1), ("0x1db5c5", 20), ("0x4e680f7", 1)] {
            assert!(said.contains(&format!("(look, title+{at}, {times} times)")), "{said}");
        }
        println!("went on");
    }
}
