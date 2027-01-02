//! What of ours really lies on the card, and what of it lies in the PC's memory instead, by Windows' own count (`docs/PC_RENDER.md`, "What Windows moved out comes
//! back").
//!
//! The kernel keeps both for each process, the second by how much it counts. Windows moved it there, or it lay there from its making: a heap it finds no place for
//! on the card is in this count too, by its whole size (the usual engine's `demoted.rs` measured that, and asks the same). Microsoft names the fields and does not
//! describe them: what they mean is known by their names and by what was measured.
//!
//! What [`super::strayed`] has is something else: what more of the PC's memory this process has for the card than DXGI names. For a while that may have in it what was
//! opened for the card and put away again until it is shown ([`crate::system::pieces`]), which never lay on the card.
//!
//! The log says it, and nothing goes by it: it has yet to be seen on a card of each maker, and on one that is really full.
use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::LUID;

use super::ours::{self, Kind};

/// One of the two amounts moved by so much: that is said, but no sooner than so long after the last line.
const STEP: u64 = 64 << 20;
const APART: Duration = Duration::from_secs(15);
/// It is said this often if nothing moves.
const AGAIN: Duration = Duration::from_secs(60);
/// After so many questions without an answer, one behind the other, nobody asks any more.
const TRIES: u32 = 5;

/// This process' memory of the card's, as the kernel counts it, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Count {
    /// What Windows gives the process of the card.
    room: u64,
    /// What it asked for, wherever that lies now.
    asked: u64,
    /// What of it is on the card.
    there: u64,
    /// What of it lies in the PC's memory instead, moved there or from its making, by how much it counts: the least, low, normal, high, the most.
    out: [u64; 5],
}

/// `D3DKMT_QUERYSTATISTICS` (`d3dkmthk.h`): the kind of question, the card, the process, the answer (a union of 776 bytes), and what is asked about.
#[repr(C)]
struct Query {
    kind: u32,
    card: LUID,
    process: *mut c_void,
    answer: [u64; 97],
    group: u32,
    rest: u32,
}
const _: () = assert!(size_of::<Query>() == 0x328 && std::mem::offset_of!(Query, answer) == 0x18 && std::mem::offset_of!(Query, group) == 0x320);

impl Count {
    /// The count in the kernel's answer. None: there is nothing in it, as where a system only has the call's name.
    fn of(answer: &[u64; 97]) -> Option<Count> {
        let &[room, asked, there, least, low, normal, high, most, ..] = answer;
        answer[..8].iter().any(|&bytes| bytes != 0).then_some(Count { room, asked, there, out: [least, low, normal, high, most] })
    }

    fn all_out(&self) -> u64 {
        self.out.iter().sum()
    }

    /// What is left of what Windows gives.
    fn free(&self) -> u64 {
        self.room.saturating_sub(self.there)
    }

    /// For the log, at `now`, and for a report that has no other line of it. `more`: what [`super::strayed`] has, if it can be read; `shown` and `away`: the title's own memory that the
    /// card is shown where it lies, and what was put away until it is; `took`: how long the kernel took for its answer.
    fn line(&self, past: &Past, more: Option<u64>, title: Title, took: Duration, now: Instant) -> String {
        let Title { shown, away } = title;
        let mib = |bytes: u64| bytes >> 20;
        let ago = |at: Instant| now.saturating_duration_since(at).as_secs();
        let moved = past.most.map_or_else(
            || "Nothing of what was asked for lay in the PC's memory at any look so far".to_owned(),
            |(most, at, free)| {
                let [least, low, normal, high, highest] = self.out.map(mib);
                let since = past.since.map_or(String::new(), |since| format!(", {} or more for {} s now", mib(STEP), ago(since)));
                format!(
                    "{} MiB of what was asked for lie in the PC's memory instead, moved there or from their making (by rank: the least {least}, low {low}, normal {normal}, \
                     high {high}, the most {highest}){since}; the most so far were {} MiB, {} s ago, with {} free then",
                    mib(self.all_out()),
                    mib(most),
                    ago(at),
                    mib(free)
                )
            },
        );
        let older = more.map_or_else(
            || "The older reckoning is not known: Task Manager's counter cannot be read here".to_owned(),
            |more| {
                format!(
                    "By the older reckoning {} MiB more of the PC's memory are the card's than have a name: what lies there instead of on the card is in that, and for a while \
                     what is put away may be",
                    mib(more)
                )
            },
        );
        format!(
            "the card's memory by Windows' own count: {} MiB of the game's are on the card, and Windows gives it {}, so {} are free. {moved}. {} MiB were asked for. Of the \
             title's own memory, which is the PC's, {} MiB are shown to the card in place and {} are put away until they are (what else stays in \
             the card's reach is in the line of what lies beside it). {older}. Asking took {} microseconds",
            mib(self.there),
            mib(self.room),
            mib(self.free()),
            mib(self.asked),
            mib(shown),
            mib(away),
            took.as_micros()
        )
    }
}

/// The title's own memory, which is the PC's: what of it the card is shown where it lies, and what was put away until it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Title {
    shown: u64,
    away: u64,
}

impl Title {
    /// `has`: the bytes there are of a kind ([`ours::has`]).
    fn now(has: impl Fn(Kind) -> u64, away: u64) -> Title {
        Title { shown: has(Kind::Shown) + has(Kind::KeptShown), away }
    }
}

/// What lay outside up to now: a log is often cut, and the worst moment is not the last.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Past {
    /// So much as is worth a word ([`STEP`]) has been out all the time since then.
    since: Option<Instant>,
    /// The most there ever was, when, and what was free on the card at that moment.
    most: Option<(u64, Instant, u64)>,
}

impl Past {
    fn seen(&mut self, count: &Count, now: Instant) {
        let out = count.all_out();
        self.since = (out >= STEP).then(|| self.since.unwrap_or(now));
        if out > self.most.map_or(0, |(most, ..)| most) {
            self.most = Some((out, now, count.free()));
        }
    }
}

/// What the log was told.
pub(super) struct Told {
    last: Option<(Instant, [u64; 2])>,
    past: Past,
    failed: u32,
}

impl Told {
    pub(super) const NEW: Told = Told { last: None, past: Past { since: None, most: None }, failed: 0 };

    /// Whether these two amounts are worth a line at `now`.
    fn worth(&mut self, amounts: [u64; 2], now: Instant) -> bool {
        let worth = self.last.is_none_or(|(at, last)| {
            let since = now.saturating_duration_since(at);
            since >= AGAIN || since >= APART && last.iter().zip(&amounts).any(|(was, is)| was.abs_diff(*is) >= STEP)
        });
        if worth {
            self.last = Some((now, amounts));
        }
        worth
    }

    /// What the log is told of an answer that came at `now`.
    fn heard(&mut self, answer: Result<Count, String>, more: Option<u64>, title: impl FnOnce() -> Title, took: Duration, now: Instant) -> Option<String> {
        match answer {
            Ok(count) => {
                self.failed = 0;
                self.past.seen(&count, now);
                self.worth([count.all_out(), more.unwrap_or(0)], now).then(|| count.line(&self.past, more, title(), took, now))
            }
            Err(why) => {
                self.failed += 1;
                (self.failed == TRIES).then(|| format!("what of the game's memory really lies on the card is not known: Windows does not say ({why}). Nothing goes by it"))
            }
        }
    }

    fn gave_up(&self) -> bool {
        self.failed >= TRIES
    }

    /// Asks once and has the log say what is worth it. On a thread nobody waits for. `more`: what [`super::strayed`] has now, if it can be read.
    pub(super) fn look(&mut self, card: LUID, more: Option<u64>) {
        if self.gave_up() {
            return;
        }
        let began = Instant::now();
        let answer = ask(card);
        let took = began.elapsed();
        let title = || Title::now(ours::has, crate::system::pieces::put_away());
        if let Some(line) = self.heard(answer, more, title, took, Instant::now()) {
            tracing::info!("PC renderer: {line}");
        }
    }
}

/// `D3DKMT_QUERYSTATISTICS_PROCESS_SEGMENT_GROUP`: what a process has of one kind of memory. Its answer begins with the room, what was asked for, what is there and
/// what lies in the PC's memory instead, by rank.
const OF_A_PROCESS: u32 = 9;
/// `D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL`: the card's own.
const THE_CARDS: u32 = 0;

type Ask = unsafe extern "system" fn(*mut Query) -> i32;

/// Asks the kernel. (The call is looked up, not imported: the game is to start where there is none.)
fn ask(card: LUID) -> Result<Count, String> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    static CALL: OnceLock<Option<Ask>> = OnceLock::new();
    let call = CALL.get_or_init(|| {
        // SAFETY: a library of the system's, and the call as `d3dkmthk.h` has it, with a structure laid out as there ([`Query`]).
        unsafe {
            let gdi = LoadLibraryW(windows::core::w!("gdi32.dll")).ok()?;
            let call = GetProcAddress(gdi, windows::core::s!("D3DKMTQueryStatistics"))?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Ask>(call))
        }
    });
    let call = call.ok_or("it does not know the question")?;
    // SAFETY: this process' own name for itself, which nobody has to close.
    let process = unsafe { windows::Win32::System::Threading::GetCurrentProcess() }.0;
    let mut query = Query { kind: OF_A_PROCESS, card, process, answer: [0; 97], group: THE_CARDS, rest: 0 };
    // SAFETY: a structure of the size and layout the kernel reads and writes, which lives for the call.
    let status = unsafe { call(&mut query) };
    if status < 0 {
        return Err(format!("{status:#x}"));
    }
    Count::of(&query.answer).ok_or_else(|| "its answer is empty".into())
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D12::{D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAG_NONE};

    use super::super::testgpu::{Gpu, committed};
    use super::*;

    const MIB: u64 = 1 << 20;

    /// An answer that begins with these and is nought from there on.
    fn answer(begins: &[u64]) -> [u64; 97] {
        let mut all = [0; 97];
        all[..begins.len()].copy_from_slice(begins);
        all
    }

    /// Made up after a player's card of 8 GB that stayed a little over its room.
    fn full() -> Count {
        Count { room: 6788 * MIB, asked: 7166 * MIB, there: 6671 * MIB, out: [0, 16 * MIB, 420 * MIB, 59 * MIB, 0] }
    }

    #[test]
    fn the_kernels_answer_has_the_room_what_was_asked_for_what_is_there_and_what_is_not_by_rank() {
        assert_eq!(Count::of(&answer(&[1, 2, 3, 4, 5, 6, 7, 8, 9])), Some(Count { room: 1, asked: 2, there: 3, out: [4, 5, 6, 7, 8] }));
        // A system that has the call by name alone says yes and writes nothing.
        assert_eq!(Count::of(&answer(&[])), None);
        // With room and nothing asked for yet there is an answer, and where Windows gives the game nothing for a moment: that is the worst there can be.
        assert_eq!(Count::of(&answer(&[7 * MIB])), Some(Count { room: 7 * MIB, ..Count::default() }));
        assert_eq!(Count::of(&answer(&[0, 9, 5, 0, 0, 4])), Some(Count { room: 0, asked: 9, there: 5, out: [0, 0, 4, 0, 0] }));
        assert_eq!(Count::of(&answer(&[0, 0, 0, 0, 0, 0, 0, 1])), Some(Count { out: [0, 0, 0, 0, 1], ..Count::default() }));
    }

    #[test]
    fn what_lies_outside_is_the_sum_of_all_ranks() {
        assert_eq!(Count { out: [1, 20, 300, 4000, 50000], ..Count::default() }.all_out(), 54321);
        assert_eq!(full().all_out(), 495 * MIB);
    }

    #[test]
    fn the_line_has_all_a_reader_of_a_report_needs() {
        let start = Instant::now();
        let now = start + Duration::from_secs(75);
        let past = Past { since: Some(start), most: Some((975 * MIB, start + Duration::from_secs(13), 0)) };
        let line = |count: Count, past: Past, more: Option<u64>| count.line(&past, more, Title { shown: 1237 * MIB, away: 847 * MIB }, Duration::from_micros(12), now);
        let title = " 7166 MiB were asked for. Of the title's own memory, which is the PC's, 1237 MiB are shown to the card in place and 847 are put away until they are (what else \
                     stays in the card's reach is in the line of what lies beside it). ";
        let older = "By the older reckoning 1310 MiB more of the PC's memory are the card's than have a name: what lies there instead of on the card is in that, and for a while \
                     what is put away may be. ";
        let full_now = "the card's memory by Windows' own count: 6671 MiB of the game's are on the card, and Windows gives it 6788, so 117 are free. 495 MiB of what was asked for \
                        lie in the PC's memory instead, moved there or from their making (by rank: the least 0, low 16, normal 420, high 59, the most 0), 64 or more for 75 s now; \
                        the most so far were 975 MiB, 62 s ago, with 0 free then.";
        assert_eq!(line(full(), past, Some(1310 * MIB)), format!("{full_now}{title}{older}Asking took 12 microseconds"));
        // Where the older one cannot be read it is not nought.
        let unread = "The older reckoning is not known: Task Manager's counter cannot be read here. ";
        assert_eq!(line(full(), past, None), format!("{full_now}{title}{unread}Asking took 12 microseconds"));
        // All of it is back, and what was is still told.
        let back = Count { out: [0; 5], ..full() };
        let told = line(back, Past { since: None, ..past }, None);
        assert!(told.contains("so 117 are free. 0 MiB of what was asked for lie in the PC's memory instead, moved there or from their making (by rank: the least 0, low 0, normal 0, high 0, the most 0); the most so far were 975 MiB, 62 s ago, with 0 free then. 7166 "), "{told}");
        assert!(line(back, Past::default(), None).contains("so 117 are free. Nothing of what was asked for lay in the PC's memory at any look so far. 7166 "));
    }

    #[test]
    fn the_titles_memory_is_what_the_card_is_shown_of_it_and_what_is_put_away() {
        let has = |kind: Kind| match kind {
            Kind::Shown => 1,
            Kind::KeptShown => 20,
            _ => 300,
        };
        assert_eq!(Title::now(has, 4000), Title { shown: 21, away: 4000 });
    }

    /// Another program took of the card: Windows gives less than lies there.
    #[test]
    fn nothing_is_free_on_a_card_that_is_over_its_room() {
        assert_eq!((full().free(), Count { room: 6000 * MIB, ..full() }.free()), (117 * MIB, 0));
    }

    #[test]
    fn since_when_and_the_most_are_kept_with_the_room_of_that_moment() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut past = Past::default();
        // (`there` of a room of 6,000 MiB, and what is out.)
        let mut seen = |there: u64, out: u64, s: u64| {
            past.seen(&Count { room: 6000 * MIB, there: there * MIB, out: [0, 0, out * MIB, 0, 0], ..Count::default() }, at(s));
            past
        };
        assert_eq!(seen(5000, 0, 0), Past::default());
        assert_eq!(seen(5900, 63, 3), Past { since: None, most: Some((63 * MIB, at(3), 100 * MIB)) }, "little, and yet the most");
        assert_eq!(seen(5990, 500, 6), Past { since: Some(at(6)), most: Some((500 * MIB, at(6), 10 * MIB)) });
        assert_eq!(seen(5000, 400, 9), Past { since: Some(at(6)), most: Some((500 * MIB, at(6), 10 * MIB)) }, "less than before: the room of then stays");
        assert_eq!(seen(5000, 500, 12).most, Some((500 * MIB, at(6), 10 * MIB)), "as much once more: the first counts");
        assert_eq!(seen(5000, 10, 15), Past { since: None, most: Some((500 * MIB, at(6), 10 * MIB)) });
        assert_eq!(seen(6100, 501, 18), Past { since: Some(at(18)), most: Some((501 * MIB, at(18), 0)) });
    }

    #[test]
    fn it_is_said_at_first_when_something_moves_and_once_a_minute() {
        let start = Instant::now();
        let mut told = Told::NEW;
        let mut worth = |out: u64, more: u64, at: u64| told.worth([out * MIB, more * MIB], start + Duration::from_secs(at));
        assert!(worth(0, 0, 0), "the first");
        assert!(!worth(0, 63, 20) && !worth(63, 0, 23), "that is little");
        assert!(worth(64, 0, 26), "more lies outside");
        assert!(!worth(600, 0, 29) && !worth(600, 0, 40), "not in one line after the other");
        assert!(worth(600, 0, 41));
        assert!(worth(600, 900, 56), "the older reckoning moved alone");
        assert!(worth(600, 700, 71), "and back");
        assert!(!worth(600, 700, 130) && worth(600, 700, 131), "nothing moves: once a minute");
    }

    #[test]
    fn what_is_heard_is_said_with_the_titles_memory_as_it_is_then() {
        let start = Instant::now();
        let mut told = Told::NEW;
        let mut asked = 0;
        let said = told.heard(Ok(full()), Some(9 * MIB), || { asked += 1; Title { shown: 5 * MIB, away: 6 * MIB } }, Duration::from_micros(3), start);
        let past = Past { since: Some(start), most: Some((495 * MIB, start, 117 * MIB)) };
        assert_eq!(said, Some(full().line(&past, Some(9 * MIB), Title { shown: 5 * MIB, away: 6 * MIB }, Duration::from_micros(3), start)));
        // (Nobody goes through the title's memory for a line that is not written.)
        let worse = Count { there: 6788 * MIB, out: [0, 0, 500 * MIB, 0, 0], ..full() };
        assert_eq!(told.heard(Ok(worse), Some(9 * MIB), || { asked += 1; Title::default() }, Duration::ZERO, start + Duration::from_secs(3)), None);
        assert_eq!(asked, 1);
        // What was seen between two lines is in the next one.
        let next = told.heard(Ok(full()), Some(9 * MIB), Title::default, Duration::ZERO, start + Duration::from_secs(60)).expect("a minute is over");
        assert!(next.contains("the most so far were 500 MiB, 57 s ago, with 0 free then"), "{next}");
    }

    #[test]
    fn where_windows_does_not_answer_that_is_said_once_and_nobody_asks_on() {
        let start = Instant::now();
        let mut told = Told::NEW;
        let mut hears = |answer: Result<Count, String>, at: u64| {
            let said = told.heard(answer, None, Title::default, Duration::ZERO, start + Duration::from_secs(3 * at));
            (said, told.gave_up())
        };
        let no = || Err::<Count, String>("0xc0000002".into());
        // Now and then there is none: that is nothing.
        (0..TRIES as u64 - 1).for_each(|at| assert_eq!(hears(no(), at), (None, false), "{at}"));
        assert!(hears(Ok(full()), 9).0.is_some(), "it was heard all the same");
        (10..TRIES as u64 + 9).for_each(|at| assert_eq!(hears(no(), at), (None, false), "{at}: they are counted anew"));
        let (said, gave_up) = hears(no(), 20);
        assert_eq!(said.as_deref(), Some("what of the game's memory really lies on the card is not known: Windows does not say (0xc0000002). Nothing goes by it"));
        assert!(gave_up);
        assert_eq!(hears(no(), 21), (None, true), "once");
    }

    /// Windows' software card stands for a card here: it is asked whether the system knows the question, and what an answer costs.
    #[test]
    fn windows_knows_how_much_of_this_process_lies_on_a_card() {
        let gpu = Gpu::software();
        // SAFETY: a plain question.
        let card = unsafe { gpu.device.GetAdapterLuid() };
        let before = ask(card).expect("an answer");
        let _made = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 64 * MIB, D3D12_RESOURCE_FLAG_NONE);
        let after = ask(card).expect("an answer");
        println!("before {before:?}, after {after:?}");
        let mut took: Vec<Duration> = (0..1000)
            .map(|_| {
                let began = Instant::now();
                ask(card).expect("an answer");
                began.elapsed()
            })
            .collect();
        took.sort();
        println!("measured: one question took {:?} (the median of {}), {:?} at 99 of 100, {:?} at the most", took[500], took.len(), took[989], took[999]);
        assert!(after.room > 0);
        assert!(ask(LUID { LowPart: u32::MAX, HighPart: -1 }).is_err(), "there is no such card");
    }
}
