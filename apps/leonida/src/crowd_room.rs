//! More places for the people and vehicles a session makes (`LEONIDA_CROWD_ROOM`).
//!
//! The title keeps the parts of people and vehicles in tables, and makes nobody it is asked for while one of some twenty has fewer than ten places left. The
//! smallest have 100 to 190: its own streets hardly take any, for only what is near the player has such parts. All that a session makes has them. So a
//! guest saw at most some 145 of a host's vehicles and 142 of its people, and fewer of those that stand farther off: in a session of players over half
//! of who was 50 to 150 metres away was missing, while everybody nearer was there (`leonida_places.rs` shares out what there is).
//!
//! The title asks one small function how many places a table has, by a number for each, and asks it again for whatever goes with a table. That function
//! is ours here, with the same answers but for these tables: they have 300 places at the least. More the title cannot take: it shares the vehicles out to
//! six lists of fifty each frame, and with 400 places it wrote past them ([`LISTS`]).
//!
//! What has a place in one of these tables takes more in other pools as it is made, and with none left there the title stops itself: so these have to grow
//! with the tables ([`WITH`]). Seven reports of 2.2.6, six of the Native engine and one of this, end at `+0xB03E31`, where a pool of 550 entries has one for
//! each vehicle and each of the people that is there in full. Two more were found by reading what the title does with such a part, as it makes it and in play;
//! no report ends at those. A fourth holds what people are asked to do: report 501 ends at `+0xF20D57`, where it had no place left. Two more were seen to fill
//! with the people around, and would be about full with as many as a session has; no report is known to end there. The log says how many places each of them
//! has, how many the title gives it, and the most that were seen taken, at one look a second. It says the same of two more that people take places of and that
//! stay as they are ([`Grows::Stays`]): those were seen to be far from full. And of the six pools of the title's models, with the table in which each model has
//! a place as well ([`SHARE`]); the one of weapons has more places here too, and the table as many more. It says it all once more when the title crashes, in
//! the usual engine in the crash report: whoever sends one may send no log.
//!
//! Two pools have nothing to do with the tables and are here because the title asks for them in the same way: its lists of files that something wants. Report
//! 621 of 2.2.7 ends where the first had no place left, after almost an hour. It has more places here ([`PIECES`]), and the log says how full both were,
//! the most and at the last look: if that one climbs from line to line and never falls, lists are not let go, and more places only put the end off.
//!
//! Nor have the two pools of the title's jobs ([`JOBS`]). One has a place for each job that is not done yet; where it is empty, jobs of ours stand in
//! (`spare_jobs.rs`). The other has one for each thing that somebody waits for, and nothing stands in there: eighteen of the title's functions take a place,
//! and the title stops itself at once where there is none. The more jobs there are at a time, the more of those. Both have four times as many places;
//! `LEONIDA_JOB_ROOM=0` leaves these two alone.
//!
//! The tables, and lists the title makes as long as they are, come out of one heap of its own, which its start leaves nearly full: with the tables larger
//! and the heap as it was, the title stopped while it loaded. So the heap is made larger by more than they take, 108 MiB of the PC's memory, none of the
//! card's. Its size is a number in the title's data for each console. Where one of them is not what it should be, the tables stay the title's too.
//!
//! `LEONIDA_CROWD_ROOM=0`: the title's numbers; another number: so many places, 300 at the most. The pool of 550 has 1,100 places all the same: the title's own
//! tables do not keep it from getting full, for it has room for 700 vehicles, each of them can have an entry, and people come on top. (No report ends there
//! with the title's tables.) Only with `LEONIDA_NATIVE_OBJECT_ROOM=0` as well is it the title's: the name is the Native engine's, whose `object_room.rs`
//! sees to it there.
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(table, buckets, which, otherwise) -> how many`, whole, and its first instructions.
const ASKED: (usize, Code) = (0x50c_ef40, Code::new(50, 0x5ed7_7d0d_35e2_ea5f));
const BEGINS: [u8; 7] = [0x85, 0xd2, 0x74, 0x2a, 0x41, 0x89, 0xd2];

/// So many places, and the most that may be asked for.
const PLACES: u32 = 300;
const MOST: u32 = 300;

/// The lists the title shares the vehicles out to each frame, two kinds and six of each: the bytes of one, where its entries begin, and those of an entry.
/// Each vehicle that has a place takes one entry at the most. Nothing looks whether there is one left: what is over goes into the next list.
const LISTS: [(usize, usize, usize); 2] = [(0x4d0, 0x18, 0x18), (0x338, 0x18, 0x10)];
/// So many vehicles all six of a kind have an entry for.
const fn hold((bytes, begin, entry): (usize, usize, usize)) -> usize {
    6 * ((bytes - begin) / entry)
}
// (Whoever wants more places has to give the title other lists first: past their end nothing stops it, and what is there is no longer what it was.)
const _: () = assert!(PLACES <= MOST && MOST as usize <= hold(LISTS[0]) && MOST as usize <= hold(LISTS[1]));

/// The tables, each by its number: the ten of vehicles, the two of people and the eleven of their parts that `leonida_places.rs` looks after, in its order.
const TABLES: [u32; 23] = [
    0x69c9_b4cf, 0xe806_f218, 0xb82e_df62, 0xb6ca_0c94, 0xc21b_9b87, 0xa449_ac7d, 0x2d38_9282, 0x21b2_178e, 0x436b_79ba, 0xd541_2988,
    0x3924_fd3a, 0x82b1_295c,
    0xf3b2_27dc, 0x561a_0866, 0x3b8a_bd91, 0xe83e_1908, 0x931d_9bba, 0xed67_fe5f, 0xbc3c_af19, 0x7cfe_3eb8, 0xb820_4649, 0xa0be_bb44, 0x9c2b_a349,
];

/// A pool that something in those tables takes places of.
struct With {
    /// Its number, where the title has its address, and the bytes of an entry.
    which: u32,
    pool: usize,
    bytes: u32,
    grows: Grows,
    /// For the log.
    what: &'static str,
}

/// By how many places.
#[derive(Clone, Copy)]
enum Grows {
    /// To this many: more are never wanted.
    To(u32),
    /// By this many for each place more that this table has.
    Each(u32, u32),
    /// By what is missing to `most`, and by none with `LEONIDA_CROWD_ROOM=0`. `had`: what the title gives it at the least, for which its heap has room.
    Over { had: u32, most: u32 },
    /// As that, but only where the title still holds what it loads under its own number of models ([`limit`]).
    Held { had: u32, most: u32 },
    /// To four times as many, by no more than `by` and to no more than `most`; by none with `LEONIDA_CROWD_ROOM=0` or `LEONIDA_JOB_ROOM=0`.
    Fourfold { by: u32, most: u32 },
    /// By none: it is only looked at, for the log.
    Stays,
}

const WITH: [With; 19] = [
    // The title has room for 700 vehicles, and each of the people with an entry has a place in one of the tables above: 1,000 can be wanted. (The Native
    // engine gives this pool as many itself, whatever is said here: `object_room.rs`.)
    With { which: 0x37e6_2f4d, pool: 0x0800_a290, bytes: 3_984, grows: Grows::To(1_100), what: "one for each vehicle and person" },
    // Two are taken as the vehicle's part is made (`0xcf0db0`). While the title drives it up to two more are in the helper that `0x2f52a0` makes (a method of
    // it takes them, `0x4dc06e0`), and one in each task that wants one (`0x180b1d0`, `0x12c8750`, `0x586d550`). That is five with one such task and six with
    // two. The other two are room and not a finding: four functions make a copy of an entry (`0x311fd60` and its like), and when and how often was not seen.
    // And `0x2e4c1e0` keeps one in a large object that is made only when it is wanted; whether each vehicle can have such an object is not known.
    With { which: 0x8d97_a242, pool: 0x0a1e_8950, bytes: 7_712, grows: Grows::Each(0xb82e_df62, 8), what: "two and more for each vehicle" },
    // One for each name a person's list is asked for: 24 as the part is made (`0x4dd90`), and 48 others that the title's code asks for in play. In twelve places
    // it works the name out, so 72 is not proven to be the most.
    With { which: 0x3cf9_c7e1, pool: 0x0801_2788, bytes: 112, grows: Grows::Each(0xb820_4649, 72), what: "24 and more for each person" },
    // What people are asked to do. A person's part has three rows for it (`0xf205a0` and `0x11e4e50` choose one, `0xf206e0` fills it), each with room for one
    // such thing and four that go with it, and one place for each: 15. Some of what people do keeps a copy of its own: one more here, which is room and not a
    // count. Of 116 functions that take a place 97 do not look whether there is one, and each has a stop of its own: so it is the pool that has to be larger.
    // (It grows with one of the smallest tables of people's parts, which has 150 places in the title: `leonida_places.rs`. The one above has 180.)
    With { which: 0xc1c1_ee50, pool: 0x0a9e_8ad0, bytes: 1_536, grows: Grows::Each(0x3b8a_bd91, 16), what: "what people are asked to do" },
    // What people do. None of the functions that take a place looks whether there is one. How many a person takes was seen and not counted in the code: in the
    // streets, one player, at most 1,007 of the title's 2,500 with 110 people at the most, so nine each at the least. A session stops at 275 people: worked out
    // from that one game, not seen, they would take them all. With 16 more for each place there are 17 for each of those. (What asks how long this pool is,
    // `0x540fe90` and `0x5d54c70`, goes by its own count.)
    With { which: 0xdffc_5283, pool: 0x0ab5_6668, bytes: 3_040, grows: Grows::Each(0x3b8a_bd91, 16), what: "what people do" },
    // The same: 103 of the title's 250 were taken there, about one each.
    With { which: 0x859a_b12d, pool: 0x0ab6_cae0, bytes: 2_064, grows: Grows::Each(0x3b8a_bd91, 2), what: "0x859ab12d" },
    // These two people take places of as well, mostly in functions that do not look whether there is one (54 of the 269 of the last ask first). There, 17 of
    // 390 and 68 of 320 were taken.
    With { which: 0x2870_a6d4, pool: 0x0a95_1410, bytes: 8_256, grows: Grows::Stays, what: "ways people walk" },
    With { which: 0xd5cb_b7e8, pool: 0x0a9b_3f48, bytes: 3_872, grows: Grows::Stays, what: "0xd5cbb7e8" },
    // Not of people or vehicles: the six pools the title's models are in, by what they are. One function takes a place of the first and of the last two
    // (`0x5248d70`), and with none left in the one it wants the title stops itself, for all three at +0x5248f91. Another port tells of a player's game that
    // ended there, and of the first pool. In 70 minutes alone in 25 places at most 45,044 of its 55,000 were taken, for a
    // second or two at an arrival, and no more in the last of four rounds than in the first; of the last two at most 35 of 110 and 2 of 5. (In 13 players'
    // games of 2.2.7 at most 51,409, and 55,336 of the 60,000 of the table below; 51,365 in one of 85 minutes, 51,242 in one of twelve.) Of the three
    // between, 2,714 of 3,500, 327 of 350 and 863 of 900 were, all the time, without a mod: each of them has a stop of its own (+0x183130c, +0x32e4e04,
    // +0x377ce77), and with more models than are left the title would end there. Those of weapons have 1,500 now, for 37 were left. Only four of
    // the title's functions touch that pool: they make it, give a place, take one back and end it. So nothing goes through it into a list of its own. A model
    // says its kind itself as well: of 14 loops that ask whether it is a weapon's one collects them, in a list that grows (`0x254fef0`). So no list of fixed
    // length was found, by reading. A place's number has 17 bits. Vehicles stay, with 23 left: a function (`0x1db89e0`) goes through theirs, sorts them into
    // lists of 256 and 512 on its stack and does not look whether one is full. (origin: NOTICE.md)
    // The first ends a game now: in version 2.2.7, after three hours, 55,000 of 55,000 were taken in a cutscene, some 4,500 of them within four seconds (50,538
    // at the line before, 51,558 at the most until then). So it is a crowd, not a leak, and it has 80,000. No function goes through it, by reading: the five
    // that touch its counts take a place or give one back.
    With { which: 0x1efc_75e3, pool: 0x098f_14d0, bytes: 192, grows: Grows::Held { had: 55_000, most: 80_000 }, what: "models of 192 bytes" },
    With { which: 0x7459_9d94, pool: 0x0a9e_90e0, bytes: 672, grows: Grows::Stays, what: "models of people" },
    With { which: 0xcc6d_84e1, pool: 0x0a4b_9c40, bytes: 1_072, grows: Grows::Stays, what: "models of vehicles" },
    With { which: 0xe593_fecb, pool: 0x092e_0458, bytes: 208, grows: Grows::Over { had: 900, most: 1_500 }, what: "models of weapons" },
    With { which: 0xda79_3f18, pool: 0x098f_14d8, bytes: 544, grows: Grows::Stays, what: "models of 544 bytes" },
    With { which: 0x89fd_a7d2, pool: 0x098f_14e0, bytes: 224, grows: Grows::Stays, what: "models of 224 bytes" },
    // What some of those models have beside them. Three functions take a place without a look whether there is one, each with a stop of its own (`0x524a5b0`:
    // +0x524a749, `0x1774a80`: +0x1774c41, `0x21be110`). With 76,000 models it ran empty twice, after five minutes each; with the title's 51,000 some 17,000 of
    // its 24,000 would be taken by the same measure. So it has more places for as long as the models have.
    With { which: 0x19b7_5682, pool: 0x0999_e9a8, bytes: 64, grows: Grows::Held { had: 24_000, most: 40_000 }, what: "what some models have beside them" },
    // The title's lists of files that something wants: who asks for some files at once gets one list, kept in pieces of up to four names (`0x3e42c80` makes a
    // piece and those under it), and it goes when nobody wants it any more (`0x4daba20`, once each of its four counts of who does is nought: `0x4dab720`).
    // With no piece left the title stops itself (+0x3e42d40), as in report 621: the register with the next free place says that there was none. It played
    // with the Series S's settings, for which the title gives 70,000 places and not the 104,000 of the Series X. Its player's mods bring no files of their
    // own. Here at most 36,379 were taken with those settings, in 14 places one after another (10 minutes), and 36,715 with the others, in 31 (22 minutes),
    // and no more in the last 13 of them. What filled the pool there is not known. A piece is named by its number and one, in 18 bits, wherever that was
    // read (`0x3e42b70` writes it). Nothing goes through the pool: what reads a piece has its number, and only what makes the pool, takes a place, gives
    // one back or ends it touches its counts. (If lists are lost, and have as many pieces as those had that were seen here, the pool below is full first,
    // with some 156,000 of these taken: worked out from the two numbers.)
    With { which: PIECES.0, pool: 0x098c_c210, bytes: 48, grows: Grows::Over { had: PIECES.1, most: PIECES.2 }, what: "pieces of the lists of files" },
    // And one entry for each list, by a number of 16 bits. The title stops itself there as well (+0x3e42a8d). At most 13,190 of its 56,000 were taken.
    With { which: 0x7dba_9e3a, pool: 0x098c_c208, bytes: 16, grows: Grows::Stays, what: "lists of files" },
    // The title's jobs: one place for each until it is done. With none left who wants one looks 10,000 times, then the title stops itself (+0x54a19).
    // Another port saw 448 of 448 taken while much was loaded: ten workers wanted places for jobs of their own there, and none was left to do one. Ours
    // stand in since (`spare_jobs.rs`); with more places they are wanted less often. A queue has 2,048 places, and who finds it full waits: no more than that.
    With { which: JOBS[0], pool: 0x0764_a8f0, bytes: 304, grows: Grows::Fourfold { by: 1_552, most: 2_000 }, what: "jobs" },
    // What is waited for: a count of the jobs still to be done, and who is woken then. The title stops itself at once where there is none (+0x54d4e is one
    // of its stops). How many it gives is not known here, and the log says it: so the heap has room for so many more, and it gets no more than those. A
    // place's number has 17 bits, of which the last two mean something else. (origin of both: NOTICE.md)
    With { which: JOBS[1], pool: 0x098f_14e8, bytes: 168, grows: Grows::Fourfold { by: 4_096, most: 0x1_fffd }, what: "what is waited for" },
];
/// The numbers of the two pools of jobs.
const JOBS: [u32; 2] = [0xd984_b168, 0x1174_1695];
/// The pool of pieces: its number, how many places the title gives it for the Series S (104,000 for the other: the heap gets what the one with fewer needs)
/// and how many it gets.
const PIECES: (u32, u32, u32) = (0x77e9_2dfa, 70_000, 200_000);
/// From here on [`WITH`] has the two pools of the lists of files and the two of jobs. (The log has what they had at the last look as well.)
const FILES: usize = 15;
/// In a pool: how many places it has, and behind that how many are taken.
const COUNT: usize = 0xc;

/// What has a place in the title's table of models beside that in its pool: the numbers of the six pools of models, and how many places the title gives each.
/// That is 59,865, and the table has 60,000. So the table gets as many more as they get in all ([`models`]), or it could be full first, and the title
/// stops itself there as well (+0x2677612). A place's number has 22 bits in a model's handle, and the six lists beside the table ask for its size when they
/// are made. (That it is these six and nothing else is from reading the title's code. In one game what they had taken was what the table had, at each of 183
/// looks.)
const SHARE: [(u32, u32); 6] =
    [(0x1efc_75e3, 55_000), (0x7459_9d94, 3_500), (0xcc6d_84e1, 350), (0xe593_fecb, 900), (0xda79_3f18, 110), (0x89fd_a7d2, 5)];
/// That table's number and places, and where the title has it: itself, not its address.
const SHARED: (u32, u32) = (0x76bc_4f20, 60_000);
const SHARED_AT: usize = 0x076d_5c98;
/// What a place more in that table takes: eight bytes, two in a list beside it and a bit in each of six more, one of them its own. Worked out, not seen.
const SHARED_BYTES: u32 = 11;

/// Before the title loads a piece of its map it adds the models that are there, those on their way, those of the piece, and how many places the other five
/// pools of [`SHARE`] have (`0x5ca7e40` adds them up once), and loads it only if that is less than the table of [`SHARED`] has: here it asks for them. With a
/// larger table it loaded half as many models again, 76,291 at the most where it had been some 51,000, all of them more work in every frame. So this one call
/// is answered without the places that are for what goes over it all at once ([`Grows::Held`]): 55,135 are left for that one pool, as with the title's own.
const LOADS: (usize, usize) = (0x96_2d70, 117);
/// The function it calls for that, which five functions ask; and where the title has the address of its table of sizes: that table and its buckets follow.
const ASKS_SHARED: usize = 0x96_2df0;
const SIZES: (usize, usize, usize) = (0xabb_eef0, 8, 0x10);

/// The size of that heap, for each console, and what may stand there: the title's own two (the Native engine gives the smaller console the larger one's).
const HEAP: [usize; 2] = [0x618_6280, 0x618_62d0];
const HEAP_IS: [u64; 2] = [0x1020_0000, 0x2540_0000];
/// It is made of pages of 2 MiB.
const PAGE: u64 = 2 << 20;
/// What a place more in every table takes, and what goes with it: more than was ever seen. (Not the pools of [`WITH`].)
const EACH: u64 = 160 << 10;

static WANTED: AtomicU32 = AtomicU32::new(0);
/// Whether the pools of jobs grow (`LEONIDA_JOB_ROOM`).
static MORE_JOBS: AtomicBool = AtomicBool::new(true);
/// Whether the title's look at how many models it may load is answered by [`limit`].
static HELD: AtomicBool = AtomicBool::new(true);
static BASE: AtomicUsize = AtomicUsize::new(0);
/// Of each of [`WITH`]: how many places it was given, and how many the title gives it. Nothing before it was asked for.
static GIVEN: [[AtomicU32; 2]; WITH.len()] = [const { [const { AtomicU32::new(0) }; 2] }; WITH.len()];
/// Of each of [`WITH`]: the most places that were seen taken. And of the table of [`SHARE`]: that, and how many it has.
static SEEN: [AtomicU32; WITH.len()] = [const { AtomicU32::new(0) }; WITH.len()];
static SEEN_SHARED: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// Of each of [`WITH`]: how many were taken at the last look.
static NOW: [AtomicU32; WITH.len()] = [const { AtomicU32::new(0) }; WITH.len()];

/// How often the pools are looked at, and after how many looks the log has a line, if more was taken than it said. And after how many times that it has one
/// all the same, for what is taken now.
const LOOK: Duration = Duration::from_secs(1);
const LOOKS: u32 = 60;
const QUIET: u32 = 10;

/// An entry of the title's table of sizes: which, how many (-1: nobody says), and the next of its bucket.
#[repr(C)]
struct Entry {
    which: u32,
    many: u32,
    next: *const Entry,
}

/// What the title's function answers.
///
/// # Safety
/// `table` is the title's table of `buckets` lists, as it gives them.
unsafe fn title_says(table: *const *const Entry, buckets: u32, which: u32, otherwise: u32) -> u32 {
    if buckets == 0 {
        return otherwise;
    }
    // SAFETY: by contract; each entry leads to the next or to nothing.
    unsafe {
        let mut at = *table.add((which % buckets) as usize);
        while let Some(entry) = at.as_ref() {
            if entry.which == which {
                return if entry.many == u32::MAX { otherwise } else { entry.many };
            }
            at = entry.next;
        }
    }
    otherwise
}

/// How many places a table gets that has `many`: a table without any stays so.
fn room(which: u32, many: u32, wanted: u32) -> u32 {
    if many != 0 && many < wanted && TABLES.contains(&which) { wanted } else { many }
}

/// How many places a pool of [`WITH`] gets that has `many`, where a table has as many as `says` of it.
fn beside(grows: Grows, many: u32, wanted: u32, says: impl FnOnce(u32) -> u32) -> u32 {
    match grows {
        Grows::To(most) => many.max(most),
        Grows::Each(table, each) => {
            let had = says(table);
            many.saturating_add(each * (room(table, had, wanted) - had))
        }
        Grows::Over { most, .. } => if wanted == 0 { many } else { many.max(most) },
        Grows::Held { most, .. } => if wanted == 0 || !HELD.load(Relaxed) { many } else { many.max(most) },
        Grows::Fourfold { by, most } => {
            if wanted == 0 || !MORE_JOBS.load(Relaxed) { many } else { many.saturating_mul(4).min(many.saturating_add(by)).min(most).max(many) }
        }
        Grows::Stays => many,
    }
}

/// How many places the table of models gets, of which the title says `many`: more by what the pools of [`SHARE`] get in all, and never fewer than they have
/// together, for who plays may have given one of them more and not the table. (With `LEONIDA_CROWD_ROOM=0` what the title says stays, whatever that is.)
fn models(many: u32, wanted: u32, says: impl Fn(u32, u32) -> u32) -> u32 {
    if wanted == 0 {
        return many;
    }
    let [mut had, mut have] = [0_u32; 2];
    for with in WITH.iter().filter(|with| SHARE.iter().any(|(which, _)| *which == with.which)) {
        // (One of which nothing is said gets the one place the title asks with.)
        let (title, ours) = match says(with.which, u32::MAX) {
            u32::MAX => (1, 1),
            title => (title, beside(with.grows, title, wanted, |table| says(table, 1))),
        };
        (had, have) = (had.saturating_add(title), have.saturating_add(ours));
    }
    many.saturating_add(have - had).max(have)
}

/// What is answered in place of the title's function, where the tables are to have `wanted` places. `given`: called with a pool of [`WITH`], how many
/// places it gets and how many the title gives it.
///
/// # Safety
/// As [`title_says`].
unsafe fn answer(table: *const *const Entry, buckets: u32, which: u32, otherwise: u32, wanted: u32, given: impl FnOnce(usize, u32, u32)) -> u32 {
    // SAFETY: by contract.
    let says = |which, otherwise| unsafe { title_says(table, buckets, which, otherwise) };
    // (The title asks for it each time it looks whether there is a place.)
    if which == SHARED.0 {
        let many = says(which, u32::MAX);
        // (It asks with 1, and could not start with that, whatever the pools have.)
        return if many == u32::MAX { otherwise } else { models(many, wanted, says) };
    }
    let Some(n) = WITH.iter().position(|with| with.which == which) else { return room(which, says(which, otherwise), wanted) };
    // (Some are asked for twice, the second time with the first answer for `otherwise`: what the title does not say stays, or it would grow twice.)
    let many = says(which, u32::MAX);
    if many == u32::MAX {
        return otherwise;
    }
    // (The title asks for each of the tables with 1 for `otherwise`.)
    let places = beside(WITH[n].grows, many, wanted, |table| says(table, 1));
    given(n, places, many);
    places
}

/// In place of the title's function.
extern "system" fn asked(table: *const *const Entry, buckets: u32, which: u32, otherwise: u32) -> u32 {
    // SAFETY: the title's own arguments.
    unsafe {
        answer(table, buckets, which, otherwise, WANTED.load(Relaxed), |n, places, title| {
            GIVEN[n][1].store(title, Relaxed);
            GIVEN[n][0].store(places, Relaxed);
        })
    }
}

/// How many places of the pool whose address is at `pool` are taken, if it is there and is the one that was given `places`. (The title gives one of them back
/// at the end of a session and makes it anew, on a thread of its own: so it is read as what may be gone.)
fn taken(pool: usize, places: u32) -> Option<u32> {
    let at = crate::player::mem::read_u64(pool).filter(|at| *at != 0)?;
    let both = crate::player::mem::read_u64(at as usize + COUNT)?;
    let (count, taken) = (both as u32, (both >> 32) as u32);
    (count == places && taken <= places).then_some(taken)
}

/// How many places of the table of [`SHARE`] at `table` are taken, and how many it has, once it is made.
fn taken_shared(table: usize) -> Option<(u32, u32)> {
    let both = crate::player::mem::read_u64(table + COUNT)?;
    let (count, taken) = (both as u32, (both >> 32) as u32);
    (count != 0 && taken <= count).then_some((taken, count))
}

/// What the log says of the pools: of each that was asked for, the most places `taken`, how many it has and how many the title gives it; of the last two
/// those taken `now` as well. And of the table of models the most, and how many it has.
fn line(taken: [u32; WITH.len()], now: [u32; WITH.len()], given: [[u32; 2]; WITH.len()], shared: [u32; 2]) -> Option<String> {
    let last = |n: usize| if n < FILES { String::new() } else { format!("{} at the last look, ", now[n]) };
    let of = |n: usize| (given[n][0] != 0).then(|| format!("{}: {}at most {} of {} (the title's: {})", WITH[n].what, last(n), taken[n], given[n][0], given[n][1]));
    let table = || (shared[1] != 0).then(|| format!("the table of all models: at most {} of {}", shared[0], shared[1]));
    let all: Vec<String> = (0..WITH.len()).filter_map(of).chain(std::iter::once_with(table).flatten()).collect();
    (!all.is_empty()).then(|| format!("crowd: places seen taken so far in the title's pools, at one look a second; {}", all.join("; ")))
}

/// The same of what [`watch`] has seen up to now: for the log, and for the report of a crash. (It reads our own numbers alone: a thread that has faulted asks.)
pub(crate) fn seen() -> Option<String> {
    seen_with(NOW.each_ref().map(|now| now.load(Relaxed)))
}

fn seen_with(now: [u32; WITH.len()]) -> Option<String> {
    let given = std::array::from_fn(|n| [0, 1].map(|of: usize| GIVEN[n][of].load(Relaxed)));
    line(SEEN.each_ref().map(|most| most.load(Relaxed)), now, given, SEEN_SHARED.each_ref().map(|of| of.load(Relaxed)))
}

/// A look found `now` places of pool `n` taken: whether that is more than was ever seen.
fn note(n: usize, now: u32) -> bool {
    // (The most first: a crash between the two would report more now than ever.)
    let more = now > SEEN[n].fetch_max(now, Relaxed);
    NOW[n].store(now, Relaxed);
    more
}

/// Whether the log is to have a line, where `most` is what it would say but for what is taken now, `said` that of its last line, and `quiet` how many times
/// it could have had one since.
fn due(most: &Option<String>, said: &Option<String>, quiet: u32) -> bool {
    most.is_some() && (most != said || quiet >= QUIET)
}

/// What the log says at the start.
fn begins(places: u32) -> String {
    let heap = more(places) >> 20;
    match places {
        0 => format!("crowd: the title's room for people and vehicles (LEONIDA_CROWD_ROOM), but for the pool with an entry for each of them, and its heap {heap} MiB more"),
        _ => format!("crowd: {} tables of the title's have {places} places at the least, and their heap {heap} MiB more (LEONIDA_CROWD_ROOM)", TABLES.len()),
    }
}

/// Whether so many `taken` are said at once and not in the log's next line, which had `said`: in the last tenth, for the title stops itself when the pool is
/// full. There with every hundredth more. (It can still fill between two looks, with nothing said. Of five places the last tenth is the last one.)
fn at_once(taken: u32, said: u32, places: u32) -> bool {
    let last_tenth = |taken: u32| taken > places - places.div_ceil(10);
    last_tenth(taken) && (!last_tenth(said) || taken - said > places / 100)
}

/// Looks how full the pools of the image at `base` are, and says it whenever that is more than it was, and now and then without. (On a thread of its own: the
/// log's other end can keep whoever writes to it waiting.)
fn watch(base: usize) {
    let (mut told, mut told_shared, mut said, mut quiet) = ([0; WITH.len()], 0, None, 0);
    loop {
        for _ in 0..LOOKS {
            std::thread::sleep(LOOK);
            let mut now_or_never = false;
            for (n, with) in WITH.iter().enumerate() {
                let places = GIVEN[n][0].load(Relaxed);
                let now = taken(base + with.pool, places).unwrap_or(0);
                if note(n, now) {
                    now_or_never |= at_once(now, told[n], places);
                }
            }
            if let Some((now, places)) = taken_shared(base + SHARED_AT) {
                SEEN_SHARED[1].store(places, Relaxed);
                if now > SEEN_SHARED[0].fetch_max(now, Relaxed) {
                    now_or_never |= at_once(now, told_shared, places);
                }
            }
            if now_or_never {
                break;
            }
        }
        (told, told_shared) = (SEEN.each_ref().map(|most| most.load(Relaxed)), SEEN_SHARED[0].load(Relaxed));
        let most = seen_with([0; WITH.len()]);
        quiet += 1;
        if due(&most, &said, quiet) {
            if let Some(now) = seen() {
                tracing::info!("{now}");
            }
            (said, quiet) = (most, 0);
        }
    }
}

/// How many places the tables are to have, by both variables: none leaves them and all that goes with them as the title has them, 0 the tables alone. `own`:
/// whether the first pool of [`WITH`] may have its room without them.
fn asks_for(crowd: Option<&str>, own: bool) -> Option<u32> {
    let places = wanted(crowd);
    (places != 0 || own).then_some(places)
}

/// What the variable says: nothing leaves [`PLACES`], a number is one.
fn wanted(value: Option<&str>) -> u32 {
    match value.map(str::trim) {
        None | Some("" | "1" | "on" | "true" | "yes") => PLACES,
        Some(value) => value.parse().unwrap_or(0).min(MOST),
    }
}

/// What the pools of [`WITH`], and the table of models, take more for so many places at the most, by the bytes of their entries and the four beside each:
/// worked out, not seen.
fn beside_takes(places: u32) -> u64 {
    let more = |with: &With| match with.grows {
        Grows::To(most) => most,
        Grows::Each(_, each) => each * places,
        Grows::Over { had, most } | Grows::Held { had, most } => if places == 0 { 0 } else { most - had },
        Grows::Fourfold { by, .. } => if places == 0 { 0 } else { by },
        Grows::Stays => 0,
    };
    let models: u32 = WITH.iter().filter(|with| SHARE.iter().any(|(which, _)| *which == with.which)).map(more).sum();
    u64::from(models * SHARED_BYTES) + WITH.iter().map(|with| u64::from(more(with)) * u64::from(with.bytes + 4)).sum::<u64>()
}

/// What the heap gets more for so many places.
fn more(places: u32) -> u64 {
    (u64::from(places) * EACH + beside_takes(places)).next_multiple_of(PAGE)
}

/// The heap's two sizes with `more` added, if both are known ones.
fn larger(sizes: [u64; 2], more: u64) -> Option<[u64; 2]> {
    sizes.iter().all(|size| HEAP_IS.contains(size)).then(|| sizes.map(|size| size + more))
}

/// Where in `code`, the function that begins at `at`, the one call of `target` is. None as well where there are two.
fn the_call(code: &[u8], at: usize, target: usize) -> Option<usize> {
    let mut calls = (0..code.len().saturating_sub(4)).filter(|n| leonida_loader::callhook::is_call_to(&code[*n..], at + n, target));
    calls.next().filter(|_| calls.next().is_none())
}

/// What the title is told its table of models has, where it asks whether it may load more: what it gets, less what its pools have for a crowd.
///
/// # Safety
/// As [`title_says`].
unsafe fn may_load(table: *const *const Entry, buckets: u32, wanted: u32) -> u32 {
    // SAFETY: by contract.
    let says = |which, otherwise| unsafe { title_says(table, buckets, which, otherwise) };
    let many = says(SHARED.0, u32::MAX);
    if many == u32::MAX {
        return 1;
    }
    let more = |with: &With| match (with.grows, says(with.which, u32::MAX)) {
        (Grows::Held { .. }, title) if title != u32::MAX && SHARE.iter().any(|(which, _)| *which == with.which) => beside(with.grows, title, wanted, |_| 0) - title,
        _ => 0,
    };
    models(many, wanted, says) - WITH.iter().map(more).sum::<u32>()
}

extern "system" fn limit() -> u32 {
    let (sizes, table, buckets) = SIZES;
    // SAFETY: the title asked for the size of that very table through the same address just before this was ours; it is there before it loads anything.
    unsafe {
        let of = ((BASE.load(Relaxed) + sizes) as *const usize).read();
        may_load(((of + table) as *const *const *const Entry).read(), ((of + buckets) as *const u32).read(), WANTED.load(Relaxed))
    }
}

/// Has that one call go to [`limit`].
///
/// # Safety
/// The image at `base` is the build this is for, and no title code runs yet.
unsafe fn keep_limit(base: usize) -> Result<(), String> {
    let at = base + LOADS.0;
    // SAFETY: mapped code of this image.
    let code = unsafe { std::slice::from_raw_parts(at as *const u8, LOADS.1) };
    let n = the_call(code, at, base + ASKS_SHARED).ok_or("it does not ask once")?;
    let old = <[u8; 5]>::try_from(&code[n..n + 5]).map_err(|e| e.to_string())?;
    BASE.store(base, Relaxed);
    // SAFETY: a direct call; ours takes nothing and gives a number, as the title's does.
    unsafe { leonida_loader::call_site(at + n, &old, limit as *const () as usize) }.map_err(|e| e.to_string())
}

/// Puts ours in place in the image at `base`, if it is the build it is for. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != BUILD {
        return;
    }
    let own = leonida_core::switch::on_by_default("LEONIDA_NATIVE_OBJECT_ROOM");
    let Some(places) = asks_for(std::env::var("LEONIDA_CROWD_ROOM").ok().as_deref(), own) else {
        tracing::info!("crowd: the title's room for people and vehicles (LEONIDA_CROWD_ROOM, LEONIDA_NATIVE_OBJECT_ROOM)");
        return;
    };
    // SAFETY: this exact image (its hash), mapped at `base`.
    if !ASKED.1.is(unsafe { std::slice::from_raw_parts((base + ASKED.0) as *const u8, ASKED.1.length()) }) {
        tracing::warn!("crowd: the title's room stays: +{:#x} is other code", ASKED.0);
        return;
    }
    // SAFETY: two numbers of this image's data, on their eight bytes.
    let sizes = HEAP.map(|at| unsafe { ((base + at) as *const u64).read() });
    let Some(new) = larger(sizes, more(places)) else {
        tracing::warn!("crowd: the title's room stays: its heap has another size ({:#x}, {:#x})", sizes[0], sizes[1]);
        return;
    };
    for n in 0..2 {
        // SAFETY: as above; compared with what was just read, and no title code runs yet.
        if let Err(e) = unsafe { leonida_loader::patch(base + HEAP[n], &sizes[n].to_le_bytes(), &new[n].to_le_bytes()) } {
            tracing::warn!("crowd: the title's room stays: the size of its heap at +{:#x}: {e}", HEAP[n]);
            return;
        }
    }
    WANTED.store(places, Relaxed);
    MORE_JOBS.store(leonida_core::switch::on_by_default("LEONIDA_JOB_ROOM"), Relaxed);
    // SAFETY: as above, and no title code runs yet.
    if let Err(e) = unsafe { keep_limit(base) } {
        HELD.store(false, Relaxed);
        tracing::warn!("crowd: the title's models have no more room than it gives them: +{:#x}: {e}", LOADS.0);
    }
    // SAFETY: as above, and no title code runs yet; ours does all that the title's does.
    match unsafe { leonida_loader::replace(base + ASKED.0, &BEGINS, asked as *const () as usize) } {
        Ok(()) => {
            tracing::info!("{}", begins(places));
            leonida_loader::rooms_from(seen);
            if let Err(e) = std::thread::Builder::new().name("leonida-crowd-room".into()).spawn(move || watch(base)) {
                tracing::warn!("crowd: how full the pools get is not said: {e}");
            }
        }
        Err(e) => tracing::warn!("crowd: the title's room stays: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};

    #[test]
    fn only_these_tables_grow_and_none_shrinks() {
        assert_eq!([150, 0, 299, 300, 700].map(|many| room(TABLES[0], many, 300)), [300, 0, 300, 300, 700]);
        assert_eq!(room(0x1234_5678, 150, 300), 150);
        assert!(TABLES.iter().enumerate().all(|(i, t)| !TABLES[..i].contains(t)));
    }

    #[test]
    fn the_heap_grows_with_the_tables_or_neither_does() {
        assert_eq!((more(PLACES), more(1)), (108 << 20, 20 << 20));
        assert_eq!(larger(HEAP_IS, more(PLACES)), Some([0x16e0_0000, 0x2c00_0000]));
        // (The first of the pools gets as many whatever is wanted: that is not a matter of places.)
        assert_eq!(beside_takes(0), 1_100 * 3_988);
        assert_eq!(beside_takes(300) - beside_takes(0), 300 * (8 * 7_716 + 72 * 116 + 16 * 1_540 + 16 * 3_044 + 2 * 2_068) + 25_000 * (196 + 11) + 16_000 * 68 + 600 * (212 + 11) + 130_000 * 52 + 1_552 * 308 + 4_096 * 172);
        assert!((1..=MOST).all(|places| more(places) >= u64::from(places) * EACH + beside_takes(places)));
        assert_eq!(larger([HEAP_IS[1]; 2], PAGE), Some([0x2560_0000; 2]));
        assert_eq!(larger([HEAP_IS[0], 0], PAGE), None);
        // What stands in the title's data.
        use leonida_core::title_code::{in_file, player_copy};
        let Some(file) = player_copy() else { return };
        let there = HEAP.map(|at| u64::from_le_bytes(in_file(&file, at, 8).expect("in the file").try_into().unwrap()));
        assert_eq!(there, HEAP_IS);
    }

    #[test]
    fn the_variable_is_read() {
        let says = |value| wanted(Some(value));
        assert_eq!((wanted(None), says("1"), says("on"), says("0"), says("off"), says(" 200 "), says("99999")), (300, 300, 300, 0, 0, 200, 300));
    }

    /// The pool with an entry for each vehicle and person has its room with the title's own tables, too.
    #[test]
    fn with_the_titles_own_tables_the_first_pool_still_has_its_room() {
        assert_eq!([None, Some("150"), Some("0"), Some("off")].map(|crowd| asks_for(crowd, true)), [Some(300), Some(150), Some(0), Some(0)]);
        // Without its own room it still gets what the larger tables need.
        assert_eq!([None, Some("150"), Some("0"), Some("off")].map(|crowd| asks_for(crowd, false)), [Some(300), Some(150), None, None]);
        // Each table and each pool in the one list there is, with the title's numbers.
        let mut entries: Vec<Entry> = Vec::with_capacity(TABLES.len() + WITH.len());
        for (which, many) in TABLES.iter().map(|which| (*which, 150)).chain(WITH.iter().map(|with| (with.which, 550))) {
            let next = entries.last().map_or(std::ptr::null(), |last| &raw const *last);
            entries.push(Entry { which, many, next });
        }
        let all = [&raw const *entries.last().unwrap()];
        // SAFETY: a table of our own, whose entries stay where they are: there was room for all of them.
        let ours = |which| unsafe { answer(all.as_ptr(), 1, which, 1, asks_for(Some("0"), true).unwrap(), |_, _, _| ()) };
        assert!(TABLES.iter().all(|table| ours(*table) == 150), "the title's own");
        assert_eq!(WITH.each_ref().map(|with| ours(with.which)), std::array::from_fn(|n| if n == 0 { 1_100 } else { 550 }));
        // It lies in the same heap, which gets what it takes, in whole pages.
        assert_eq!((more(0), larger(HEAP_IS, more(0))), (6 << 20, Some([0x1080_0000, 0x25a0_0000])));
        assert!(begins(0).ends_with("but for the pool with an entry for each of them, and its heap 6 MiB more"));
        assert_eq!(begins(300), "crowd: 23 tables of the title's have 300 places at the least, and their heap 108 MiB more (LEONIDA_CROWD_ROOM)");
    }

    /// The title's own number for the table and for the pool may be any.
    #[test]
    fn what_goes_with_a_table_grows_with_it() {
        let each = |many, had, wanted| beside(Grows::Each(TABLES[2], 2), many, wanted, |table| if table == TABLES[2] { had } else { 0 });
        assert_eq!([each(400, 150, 300), each(400, 150, 200), each(400, 300, 300), each(400, 700, 300), each(400, 0, 300), each(400, 150, 100)], [700, 500, 400, 400, 400, 400]);
        // Of another table nothing is known here: one that is none of ours does not grow, and nothing with it.
        assert_eq!(beside(Grows::Each(0x1234_5678, 2), 400, 300, |_| 150), 400);
        assert_eq!([550, 1_100, 2_000].map(|many| beside(Grows::To(1_100), many, 300, |_| 0)), [1_100, 1_100, 2_000]);
        for with in &WITH {
            assert!(!TABLES.contains(&with.which), "{:#x} would be asked for as a table", with.which);
            match with.grows {
                // 700 vehicles, and as many people as have a place.
                Grows::To(most) => assert!(most > 700 + MOST && most < 0xffff),
                Grows::Each(table, each) => assert!(TABLES.contains(&table) && each * MOST < 0x1_fffe / 2, "{table:#x}"),
                Grows::Over { had, most } | Grows::Held { had, most } => {
                    assert_eq!([had, most, most + 1].map(|many| beside(with.grows, many, 300, |_| 150)), [most, most, most + 1], "{:#x}", with.which);
                    assert_eq!(beside(with.grows, had, 0, |_| 150), had, "with the title's own tables");
                    // (A piece is named by its number and one.)
                    let bits = if with.which == PIECES.0 { 18 } else { 17 };
                    assert!(most < (1 << bits) - 2, "{:#x}: a place's number has {bits} bits", with.which);
                }
                Grows::Fourfold { by, most } => {
                    let of = |many, wanted| beside(with.grows, many, wanted, |_| 150);
                    assert_eq!([0, 448, 1 << 20, u32::MAX].map(|many| of(many, 300)), [0, 1_792, 1 << 20, u32::MAX], "never fewer");
                    assert!((1..5_000).all(|many| of(many, 300) <= many.max(most) && of(many, 300) - many <= by), "the heap has room for no more");
                    assert_eq!(of(448, 0), 448, "with the title's own tables");
                    assert!(most < 0x1_fffe, "{:#x}: a place's number has 17 bits, and the last two mean something else", with.which);
                }
                Grows::Stays => assert_eq!(beside(with.grows, 400, 300, |_| 150), 400, "{:#x}", with.which),
            }
        }
    }

    /// Where the title stops itself with no place left: for a job after its looks, for what is waited for at once, in two of the functions that take a place
    /// of that pool. With the player's copy; skipped without. It is only read.
    #[test]
    fn what_is_waited_for_has_room_and_the_title_stops_itself_without() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |at: usize, len: usize| leonida_core::title_code::in_file(&file, at, len).expect("in the file");
        for (from, stop, with, leads) in [(0x5_48c0, 0x5_4a19, &WITH[17], false), (0x5_48c0, 0x5_4d4e, &WITH[18], true), (0x275_f870, 0x275_f968, &WITH[18], true)] {
            let code: Vec<_> = Decoder::with_ip(64, bytes(from, stop + 1 - from), from as u64, DecoderOptions::NONE).into_iter().collect();
            assert!(code.iter().any(|i| i.is_ip_rel_memory_operand() && i.ip_rel_memory_address() == with.pool as u64), "+{stop:#x}");
            assert_eq!(code.last().map(|i| (i.ip(), i.mnemonic())), Some((stop as u64, Mnemonic::Int3)));
            // (Behind the looks it is the next instruction.)
            assert_eq!(code.iter().any(|i| i.flow_control() == FlowControl::ConditionalBranch && i.near_branch64() == stop as u64), leads, "+{stop:#x}");
        }
    }

    /// Past the end of one of those lists the title writes into the next, and nothing says so: no number that can be asked for may lead there.
    #[test]
    fn the_vehicles_never_need_more_than_the_six_lists_hold() {
        assert_eq!(LISTS.map(hold), [300, 300]);
        // Each list gets the vehicles of so many places, one after the other: a sixth of them all, rounded up.
        let share = |places: u32, sixth: f32| (places as f32 * sixth).ceil() as usize * 6;
        let sixth = f32::from_bits(0x3e2a_aaab);
        let asked = [None, Some("1"), Some("300"), Some("301"), Some("400"), Some("4294967295"), Some("-1"), Some("5000000000")].map(wanted);
        for places in (1..=MOST).chain(asked) {
            assert!(places <= MOST && LISTS.iter().all(|list| share(places, sixth) <= hold(*list)), "{places}");
        }
        assert!(share(MOST + 1, sixth) > hold(LISTS[0]) && share(MOST + 1, sixth) > hold(LISTS[1]), "with one place more it would");
        // What the title's own code says.
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |at: usize, len: usize| leonida_core::title_code::in_file(&file, at, len).expect("in the file");
        assert_eq!(f32::from_le_bytes(bytes(0x615_bacc, 4).try_into().unwrap()), sixth);
        for (at, list) in [(0x2e2_ae10, LISTS[0]), (0x2e2_a955, LISTS[1])] {
            let is = Decoder::with_ip(64, bytes(at, 16), at as u64, DecoderOptions::NONE).decode();
            assert_eq!((is.mnemonic(), is.immediate(2)), (Mnemonic::Imul, list.0 as u64), "+{at:#x}");
        }
        // An entry's bytes, and where the first is: the number of a list is right before it in both kinds.
        let one = |at: usize| Decoder::with_ip(64, bytes(at, 16), at as u64, DecoderOptions::NONE).decode();
        let (thrice, count, entry) = (one(0x2e2_ae28), one(0x2e2_ae17), one(0x2e2_ae2c));
        assert_eq!((thrice.mnemonic(), thrice.memory_base()), (Mnemonic::Lea, thrice.memory_index()));
        assert_eq!(((thrice.memory_index_scale() + 1) * entry.memory_index_scale()) as usize, LISTS[0].2);
        assert_eq!((entry.memory_displacement64() as usize, count.memory_displacement64() + 4), (LISTS[0].1, entry.memory_displacement64()));
        let (times, count, entry) = (one(0x2e2_a971), one(0x2e2_a95c), one(0x2e2_a97d));
        assert_eq!((times.mnemonic(), 1 << times.immediate(1)), (Mnemonic::Shl, LISTS[1].2));
        assert_eq!((count.memory_displacement64() + 4, LISTS[1].1), (entry.memory_displacement64(), LISTS[0].1));
    }

    /// The same numbers, places and counts in the title's own code. With the player's copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_pools_are_the_titles_and_so_much_is_taken_of_them() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        // A function, up to its end: `len` bytes.
        let code = |at: usize, len: usize| {
            let bytes = leonida_core::title_code::in_file(&file, at, len).expect("in the file");
            Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE).into_iter().collect::<Vec<_>>()
        };
        // (Also a jump to a function, which is a call and the end.)
        let calls = |of: &[Instruction]| of.iter().filter(|i| matches!(i.flow_control(), FlowControl::Call | FlowControl::UnconditionalBranch)).map(Instruction::near_branch64).collect::<Vec<_>>();
        // Where each is made: its number is asked for, and its address is kept.
        for (with, (maker, len)) in WITH.iter().zip([
            (0x5d3_f7a0, 0x7c),
            (0x5b6_73e0, 0x98),
            (0x57e_2750, 0x98),
            (0x5ad_86c0, 0x7c),
            (0x5ad_a360, 0x98),
            (0x5b7_a350, 0x98),
            (0x5b6_43c0, 0x7c),
            (0x5a6_80a0, 0x98),
            (0x5ab_b920, 0x80),
            (0x5ab_bca0, 0x80),
            (0x5ab_bd20, 0x80),
            (0x5ab_bda0, 0x80),
            (0x5ab_ba20, 0x80),
            (0x5ab_be20, 0x80),
            (0x5ab_bc20, 0x80),
            (0x1d4_b870, 0x5f),
            (0x5b1_3b00, 0x7f),
            (0x5b7_b0e0, 0x80),
            (0x5b7_b060, 0x80),
        ]) {
            let makes = code(maker, len);
            assert!(calls(&makes).contains(&(ASKED.0 as u64)), "+{maker:#x}");
            assert!(makes.iter().any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::R8D && i.op_count() == 2 && i.op1_kind() == OpKind::Immediate32 && i.immediate32() == with.which), "+{maker:#x}");
            assert!(makes.iter().any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::R8D && i.op1_kind() == OpKind::Immediate32 && i.immediate32() == with.bytes), "+{maker:#x}");
            assert!(makes.iter().any(|i| i.is_ip_rel_memory_operand() && i.op0_kind() == OpKind::Memory && i.ip_rel_memory_address() == with.pool as u64), "+{maker:#x}");
        }
        // A vehicle's first two: one at once, one through a function that takes it where there is none yet.
        let vehicle = calls(&code(0xcf_0db0, 0x67));
        assert_eq!([0x76_4d40, 0x76_4d10].map(|takes| vehicle.iter().filter(|to| **to == takes).count()), [1, 1]);
        assert_eq!(calls(&code(0x76_4d10, 45)), [0x76_4d40]);
        let from = |of: usize, len: usize, pool: usize| code(of, len).iter().any(|i| i.is_ip_rel_memory_operand() && i.ip_rel_memory_address() == pool as u64);
        assert!(from(0x76_4d40, 479, WITH[1].pool) && from(0x76_5630, 131, WITH[1].pool), "of this pool, for every kind of vehicle");
        // A person's first 24: the first call asks something else.
        const TAKE: [u64; 6] = [0x4_e970, 0x4e6_d1a0, 0x4e6_f1c0, 0x4_ec00, 0x4e6_f420, 0x30c_02e0];
        assert!(TAKE.iter().all(|take| from(*take as usize, 0x200, WITH[2].pool)), "of this pool");
        let person = calls(&code(0x4_dd90, 229));
        let takes = person[1..].iter().filter(|to| calls(&code(**to as usize, 80)).iter().filter(|to| TAKE.contains(to)).count() == 1).count();
        assert_eq!((person.len(), takes), (25, 24));
        let each = [WITH[1].grows, WITH[2].grows].map(|grows| if let Grows::Each(_, each) = grows { each } else { 0 });
        // (What is taken in play was read, and is only written down here again: so that nobody forgets it.)
        assert!(each[0] >= 2 + 2 + 2 && each[1] >= takes as u32 + 48, "{each:?}: what is taken in play comes on top");
    }

    #[test]
    fn the_most_taken_is_read_from_the_pool_that_was_given_so_many_places() {
        let mut pool = [0u32, 0, 0xf90, 1_100, 372, 0];
        let mut address = 0usize;
        let read = |address: &usize, places| taken(address as *const usize as usize, places);
        assert_eq!(read(&address, 1_100), None, "not made yet");
        address = pool.as_ptr() as usize;
        assert_eq!((read(&address, 1_100), read(&address, 550), read(&address, 0)), (Some(372), None, None));
        pool[4] = 1_101;
        assert_eq!(read(&(pool.as_ptr() as usize), 1_100), None, "it is something else by now");
        assert_eq!(read(&16, 1_100), None, "it is gone");
        // The last tenth is said at once, and then with every hundredth more.
        assert_eq!([0, 372, 990, 991, 1_100].map(|taken| at_once(taken, 0, 1_100)), [false, false, false, true, true]);
        assert_eq!([992, 1_002, 1_003, 1_100].map(|taken| at_once(taken, 991, 1_100)), [false, false, true, true]);
        assert!(at_once(991, 990, 1_100) && !at_once(0, 0, 0));
        assert!(!at_once(4, 0, 5) && at_once(5, 4, 5) && !at_once(99, 0, 110) && at_once(100, 99, 110), "small ones, too");
    }

    /// The title may load as much as before, whatever the pools have.
    #[test]
    fn the_one_call_that_asks_what_may_be_loaded_is_found() {
        let call = |at: usize, to: usize| [&[0xe8][..], &(to as i32 - at as i32 - 5).to_le_bytes()].concat();
        let code = [&[0x90; 3][..], &call(0x1003, 0x5000), &[0x90, 0xe8], &call(0x100a, 0x4000), &[0xc3]].concat();
        assert_eq!([0x5000, 0x4000, 0x3000].map(|to| the_call(&code, 0x1000, to)), [Some(3), Some(10), None]);
        let twice = [call(0x1000, 0x5000), call(0x1005, 0x5000)].concat();
        assert_eq!((the_call(&twice, 0x1000, 0x5000), the_call(&twice[..4], 0x1000, 0x5000), the_call(&[], 0x1000, 0x5000)), (None, None, None), "not for sure");
        // With the player's copy; skipped without. It is only looked through.
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let code = leonida_core::title_code::in_file(&file, LOADS.0, LOADS.1).expect("in the file");
        assert!(the_call(code, LOADS.0, ASKS_SHARED).is_some());
    }

    #[test]
    fn the_table_of_models_is_read_where_it_is() {
        let table = [0u32, 0, 8, 60_000, 48_969, 0];
        assert_eq!(taken_shared(table.as_ptr() as usize), Some((48_969, 60_000)));
        let others = [[0, 0, 8, 0, 0, 0], [0, 0, 8, 60_000, 60_001, 0u32]];
        assert_eq!(others.map(|table| taken_shared(table.as_ptr() as usize)), [None; 2], "not made yet, or something else");
        assert_eq!(taken_shared(16), None, "nothing is there");
    }

    /// Nobody gives one of the six pools more places here without as many more in the table: it has 135 more than at least these six have together.
    #[test]
    fn the_table_of_models_has_room_for_what_is_in_its_pools() {
        assert_eq!((SHARE.iter().map(|(_, many)| many).sum::<u32>(), SHARED.1), (59_865, 60_000));
        let lefts = std::cell::RefCell::new(Vec::new());
        // What the six get, and the table, where the title says so much.
        let told = |said: &[(u32, u32)], wanted: u32| {
            let mut entries: Vec<Entry> = Vec::with_capacity(said.len());
            for &(which, many) in said {
                let next = entries.last().map_or(std::ptr::null(), |last| &raw const *last);
                entries.push(Entry { which, many, next });
            }
            let all = [&raw const *entries.last().unwrap()];
            // SAFETY: a table of our own, whose entries stay where they are: there was room for all of them.
            let ours = |which| unsafe { answer(all.as_ptr(), 1, which, 1, wanted, |_, _, _| ()) };
            // What is left for the first pool, with the places of the other five taken off as the title does.
            // SAFETY: as above.
            let left = unsafe { may_load(all.as_ptr(), 1, wanted) } as i64 - SHARE[1..].iter().map(|(which, _)| i64::from(ours(*which))).sum::<i64>();
            lefts.borrow_mut().push(left);
            (SHARE.map(|(which, _)| ours(which)), ours(SHARED.0))
        };
        let own: Vec<_> = SHARE.into_iter().chain([SHARED]).collect();
        assert_eq!((told(&own, PLACES), lefts.take()).1, [55_135], "it loads as many as without us");
        for wanted in 0..=MOST {
            let (pools, table) = told(&own, wanted);
            let all = pools.iter().sum::<u32>();
            assert_eq!(lefts.take(), [55_135], "{wanted}");
            assert!((59_865..=table).contains(&all), "{all} places in the pools, {table} in the table: give it as many more");
            assert_eq!((pools[0], pools[3], table), if wanted == 0 { (55_000, 900, 60_000) } else { (80_000, 1_500, 85_600) });
        }
        // Who plays has given the weapons more, or the table, or both; or another pool.
        let given = |weapons, table, wanted| {
            let mut said = own.clone();
            (said[3].1, said[6].1) = (weapons, table);
            let (pools, table) = told(&said, wanted);
            (pools[3], table)
        };
        assert_eq!([given(1_200, 70_000, PLACES), given(2_000, 70_000, PLACES), given(900, 70_000, PLACES)], [(1_500, 95_300), (2_000, 95_000), (1_500, 95_600)]);
        assert_eq!(given(2_000, 60_000, PLACES), (2_000, 85_965), "no fewer than are in the pools");
        assert_eq!(given(2_000, 60_000, 0), (2_000, 60_000), "what the title says stays, fewer or not");
        let mut said = own.clone();
        said[0].1 = 70_000;
        assert_eq!(told(&said, PLACES).1, 85_465, "the title is asked for each of the six");
        assert_eq!(told(&own[..6], PLACES).1, 1, "nothing is said of the table");
        let (pools, table) = told(&[&own[..3], &own[4..]].concat(), PLACES);
        assert_eq!((pools[3], table), (1, 85_000), "nothing is said of the weapons");
        assert!(SHARE.iter().all(|(which, _)| WITH.iter().any(|with| with.which == *which)), "all six are looked at");
        // What the title's own code says: the table's number, and that it is made where we look.
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let code = |at: usize, len: usize| {
            let bytes = leonida_core::title_code::in_file(&file, at, len).expect("in the file");
            Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE).into_iter().collect::<Vec<_>>()
        };
        let asks = code(0x96_2df0, 31);
        assert!(asks.iter().any(|i| i.op0_register() == Register::R8D && i.op1_kind() == OpKind::Immediate32 && i.immediate32() == SHARED.0));
        assert_eq!(asks.last().map(|i| (i.flow_control(), i.near_branch64())), Some((FlowControl::UnconditionalBranch, ASKED.0 as u64)));
        let makes = code(0x1d2_7ff5, 12);
        assert_eq!((makes[0].near_branch64(), makes[1].mnemonic(), makes[1].ip_rel_memory_address()), (0x96_2df0, Mnemonic::Lea, SHARED_AT as u64));
        // And where it stops itself with none left: in any of three pools, two ways there from each, and in the table.
        assert_eq!([0x524_8f91, 0x267_7612].map(|at| code(at, 1)[0].mnemonic()), [Mnemonic::Int3; 2]);
        let mut from = std::collections::BTreeMap::new();
        let mut pool = 0;
        for i in code(0x524_8d70, 0x221) {
            if i.is_ip_rel_memory_operand() && i.op0_register() == Register::RCX && i.mnemonic() == Mnemonic::Mov {
                pool = i.ip_rel_memory_address() as usize;
            }
            if i.flow_control() == FlowControl::ConditionalBranch && i.near_branch64() == 0x524_8f91 {
                *from.entry(pool).or_insert(0) += 1;
            }
        }
        assert!(from.into_iter().eq([WITH[8].pool, WITH[12].pool, WITH[13].pool].map(|pool| (pool, 2))), "these three, which are looked at");
        // The other three have a stop each, and no other pool leads there.
        for (from, stop, n) in [(0x183_10f2, 0x183_130c, 9), (0x32e_4b06, 0x32e_4e04, 10), (0x377_ccbf, 0x377_ce77, 11)] {
            let takes = code(from, stop + 1 - from);
            assert_eq!((takes[0].ip_rel_memory_address(), takes.last().unwrap().mnemonic()), (WITH[n].pool as u64, Mnemonic::Int3), "+{stop:#x}");
            let there = takes.iter().filter(|i| i.flow_control() == FlowControl::ConditionalBranch && i.near_branch64() == stop as u64).count();
            assert_eq!(there, 2, "+{stop:#x}");
        }
    }

    /// Report 621: how many places the pool of pieces gets, and where the title stops itself. (That it gives 70,000 itself, or 104,000, is what it said in
    /// games with the one console's settings and the other's: its code does not have these numbers, and nothing here checks them.) With the player's copy;
    /// skipped without.
    #[test]
    fn the_lists_of_files_have_room_for_more_pieces() {
        for many in [PIECES.1, 104_000] {
            let entry = Entry { which: PIECES.0, many, next: std::ptr::null() };
            let all = [&raw const entry];
            // SAFETY: a table of our own.
            let ours = |wanted| unsafe { answer(all.as_ptr(), 1, PIECES.0, 1, wanted, |_, _, _| ()) };
            assert_eq!((ours(PLACES), ours(0)), (200_000, many));
        }
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let code = |at: usize, len: usize| {
            let bytes = leonida_core::title_code::in_file(&file, at, len).expect("in the file");
            Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE).into_iter().collect::<Vec<_>>()
        };
        // Each of the two pools has its stop, and two ways there: no place left, and no pool.
        for (from, stop, with) in [(0x3e4_2ca1, 0x3e4_2d40, &WITH[15]), (0x3e4_29d6, 0x3e4_2a8d, &WITH[16])] {
            let takes = code(from, stop + 1 - from);
            assert_eq!((takes[0].ip_rel_memory_address(), takes.last().unwrap().mnemonic()), (with.pool as u64, Mnemonic::Int3), "+{stop:#x}");
            let there = takes.iter().filter(|i| i.flow_control() == FlowControl::ConditionalBranch && i.near_branch64() == stop as u64).count();
            assert_eq!(there, 2, "+{stop:#x}");
        }
        // The bits a piece's number has where a list keeps its first. (Those of the numbers in the pieces, and what reads any of them: by reading alone.)
        let keeps = &code(0x3e4_2c43, 5)[0];
        assert_eq!((keeps.mnemonic(), keeps.immediate32()), (Mnemonic::And, (1 << 18) - 1));
        const { assert!(PIECES.2 < (1 << 18) - 1) };
    }

    #[test]
    fn the_log_says_how_full_each_pool_was() {
        let none = [0; WITH.len()];
        assert_eq!(line(none, none, [[0; 2]; WITH.len()], [0; 2]), None);
        // (The first is not asked for in the Native engine, which has a line of its own for it.)
        let (mut taken, mut given) = (none, [[0; 2]; WITH.len()]);
        (taken[1], given[1]) = (312, [1_600, 400]);
        (taken[2], given[2]) = (3_600, [15_200, 4_400]);
        let two = line(taken, none, given, [0; 2]).unwrap();
        assert_eq!(line(taken, none, given, [45_044, 60_000]), Some(two.clone() + "; the table of all models: at most 45044 of 60000"));
        assert_eq!(two, "crowd: places seen taken so far in the title's pools, at one look a second; two and more for each vehicle: at most 312 of 1600 (the title's: 400); 24 and more for each person: at most 3600 of 15200 (the title's: 4400)");
        taken[0] = 372;
        let all = line(taken, [4; WITH.len()], [[1_100, 550]; WITH.len()], [0; 2]).unwrap();
        assert!(all.contains("one for each vehicle and person: at most 372 of 1100 (the title's: 550)"));
        // What is taken now of the four that are last, and of no other.
        assert!(WITH[FILES..].iter().map(|with| with.which).eq([PIECES.0, 0x7dba_9e3a, JOBS[0], JOBS[1]]));
        assert_eq!(all.matches("4 at the last look, at most 0 of 1100").count(), 4, "{all}");
        assert_eq!(all.matches("at the last look").count(), 4, "{all}");
    }

    #[test]
    fn the_log_has_a_line_when_more_was_taken_and_now_and_then_without() {
        let [less, more] = ["less", "more"].map(|of| Some(of.to_string()));
        assert!(due(&less, &None, 1) && due(&more, &less, 1));
        assert!(!due(&less, &less, QUIET - 1) && due(&less, &less, QUIET));
        assert!(!due(&None, &None, QUIET), "nothing was asked for yet");
    }

    /// (No other test writes what this one does.)
    #[test]
    fn a_crash_report_says_what_was_seen_up_to_then() {
        assert_eq!(seen(), None, "nothing was asked for yet");
        let last = WITH.len() - 1;
        for (of, says) in [(&GIVEN[last][0], 7), (&GIVEN[last][1], 5), (&SEEN_SHARED[0], 48_969), (&SEEN_SHARED[1], 60_000)] {
            of.store(says, Relaxed);
        }
        assert!(note(last, 3) && !note(last, 2));
        let says = seen().unwrap();
        assert!(says.ends_with("a second; what is waited for: 2 at the last look, at most 3 of 7 (the title's: 5); the table of all models: at most 48969 of 60000"), "{says}");
    }

    #[test]
    fn ours_answers_as_the_titles_does() {
        let last = Entry { which: 9, many: u32::MAX, next: std::ptr::null() };
        let first = Entry { which: 5, many: 150, next: &raw const last };
        let table = [std::ptr::null(), &raw const first];
        // SAFETY: a table of our own.
        let says = |which, buckets| unsafe { title_says(table.as_ptr(), buckets, which, 7) };
        assert_eq!((says(5, 2), says(9, 2), says(11, 2), says(4, 2), says(5, 0)), (150, 7, 7, 7, 7));
        // With the tables and the pools that go with them, each in the one list there is.
        let entry = |which, many, next| Entry { which, many, next };
        let last = entry(0x1234_5678, 150, std::ptr::null());
        let people = entry(0xb820_4649, 120, &raw const last);
        let unsaid = entry(0x37e6_2f4d, u32::MAX, &raw const people);
        let vehicles = entry(0xb82e_df62, 150, &raw const unsaid);
        let pool = entry(0x8d97_a242, 400, &raw const vehicles);
        let smallest = entry(0x3b8a_bd91, 150, &raw const pool);
        let asked_to_do = entry(0xc1c1_ee50, 1_000, &raw const smallest);
        let done = entry(0xdffc_5283, 2_000, &raw const asked_to_do);
        let looked_at = entry(0x2870_a6d4, 390, &raw const done);
        let all = [&raw const looked_at];
        let given = std::cell::Cell::new(None);
        // SAFETY: a table of our own.
        let ours = |which, otherwise| unsafe { answer(all.as_ptr(), 1, which, otherwise, 300, |n, places, title| given.set(Some((n, places, title)))) };
        assert_eq!((ours(0xb82e_df62, 1), ours(0x1234_5678, 1), given.take()), (300, 150, None));
        assert_eq!((ours(0x8d97_a242, 1), given.take()), (1_600, Some((1, 1_600, 400))));
        assert_eq!(ours(0x8d97_a242, 1_600), 1_600, "asked for again with the first answer");
        assert_eq!((ours(0xc1c1_ee50, 1), given.take()), (1_000 + 150 * 16, Some((3, 3_400, 1_000))), "with the table that had 150, not that with 120");
        assert_eq!((ours(0xdffc_5283, 1), given.take()), (4_400, Some((4, 4_400, 2_000))));
        assert_eq!(ours(0xdffc_5283, 4_400), 4_400, "asked for again with the first answer");
        assert_eq!((ours(0x2870_a6d4, 1), given.take()), (390, Some((6, 390, 390))), "it stays, and the log knows it");
        assert_eq!((ours(0x37e6_2f4d, 550), ours(0x3cf9_c7e1, 1), ours(0x3cf9_c7e1, 9)), (550, 1, 9), "what the title does not say stays");
        // The title's own code, on the same table.
        use leonida_core::title_code::{in_file, player_copy};
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        let Some(file) = player_copy() else { return };
        let code = in_file(&file, ASKED.0, ASKED.1.length()).expect("in the file");
        assert!(ASKED.1.is(code) && code.starts_with(&BEGINS));
        // SAFETY: a page of our own with a function that calls nothing and reads the table alone.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), code.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!at.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), at.cast(), code.len());
            let theirs: unsafe extern "system" fn(*const *const Entry, u32, u32, u32) -> u32 = std::mem::transmute(at);
            for (which, buckets) in [(5, 2), (9, 2), (11, 2), (4, 2), (5, 0)] {
                assert_eq!(theirs(table.as_ptr(), buckets, which, 7), says(which, buckets), "{which} {buckets}");
            }
            VirtualFree(at, 0, MEM_RELEASE);
        }
    }
}
