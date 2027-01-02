//! What Windows has moved out of the card's memory (`docs/PC_RENDER.md`, "What Windows moved out comes back").
//!
//! For a moment the programs of a PC want more of the card than it has: Windows puts some of it into ordinary memory, where the card reads it over the
//! bus, and leaves it there when there is room again. Its answer to a program that asks how much it has (DXGI's) counts that as if it still lay on the card.
//! The counters Task Manager reads know better: the PC's memory that this process has in use for the card grows by it.
//!
//! It does not grow by that alone. The title's own memory is opened for the card when it is new and put away again until the card is shown it
//! ([`crate::system::pieces`]; all but 3 GiB of it stays in reach on AMD's cards). It never was on the card, DXGI does not name it, and the counter may have it for a
//! while, mostly less than a minute. So what is taken for moved out here may be that, or perhaps an old picture we put away on a full card, and the log says so ([`WHAT`]). What
//! really lies in the PC's memory instead of on the card stands in a line of its own, by Windows' own count ([`moved`]).
//!
//! A card inside a processor has no other memory than the PC's. There everything we make grows that counter, and nothing was ever moved: taken for moved,
//! all of the files' textures went into new memory again and again, and on two of Intel's the card was gone seconds after. So it is not looked at there.
use std::sync::{Arc, Condvar, Mutex, Once, PoisonError};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use windows::Win32::Foundation::LUID;
use windows_sys::Win32::System::Performance::*;

use super::{card, limit, moved};

/// How often the counters are read.
const EVERY: Duration = Duration::from_secs(3);

/// Less than this is not spoken of: the two answers it is the difference of are not from the same moment.
pub(crate) const WORTH_A_WORD: u64 = 64 << 20;
/// What it may be, for the log.
pub(super) const WHAT: &str = "asked for on the card and lying there instead, or put away by us: the title's until it is shown, perhaps old pictures of a full card";

static BYTES: AtomicU64 = AtomicU64::new(0);

/// Bytes of ours that count as the card's and lie outside, when that was looked at last.
pub(crate) fn bytes() -> u64 {
    BYTES.load(Relaxed)
}

/// Looks at it from now on, on a thread of its own: Windows takes its time with its counters. (Wine has none of them.)
pub(super) fn begin(card: LUID) {
    static BEGUN: Once = Once::new();
    BEGUN.call_once(|| match nobody_to_ask(crate::panels::on_wine()) {
        Some(line) => tracing::info!("PC renderer: {line}"),
        None => {
            let _ = std::thread::Builder::new().name("pc-strayed".into()).spawn(move || watch(card));
        }
    });
}

/// What the log says where nobody can be asked. (None: Windows is.)
fn nobody_to_ask(on_wine: bool) -> Option<&'static str> {
    on_wine.then_some("what of the game's memory really lies on the card is not known: Wine does not say. Nothing goes by it")
}

/// How many bytes of the card's own memory other programs have now. (Windows opens its counters within some tenths of a second, on a thread of its own here:
/// nobody waits longer than [`PATIENCE`] for it. origin: NOTICE.md)
pub(crate) fn others_hold() -> Option<u64> {
    const PATIENCE: Duration = Duration::from_secs(2);
    if crate::panels::on_wine() {
        return None;
    }
    // SAFETY: a plain question.
    let luid = unsafe { card::get()?.device.GetAdapterLuid() };
    let answer = Arc::new((Mutex::new(None), Condvar::new()));
    let its = answer.clone();
    let ask = move || {
        let all = Counter::of_all(luid).and_then(|counter| counter.read());
        *its.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(all);
        its.1.notify_one();
    };
    std::thread::Builder::new().name("pc-card-others".into()).spawn(ask).ok()?;
    let none_yet = |answer: &mut Option<Option<u64>>| answer.is_none();
    let guard = answer.0.lock().unwrap_or_else(PoisonError::into_inner);
    let all = answer.1.wait_timeout_while(guard, PATIENCE, none_yet).unwrap_or_else(PoisonError::into_inner).0.flatten()?;
    Some(all.saturating_sub(card::memory()?[0]))
}

fn watch(luid: LUID) {
    let (mut counter, mut usual, mut all, mut told) = (None, None, None, moved::Told::NEW);
    loop {
        std::thread::sleep(EVERY);
        // (A limit is of the whole card: what others hold of it is not ours.)
        if limit::is_set() {
            if all.is_none() {
                all = Counter::of_all(luid);
            }
            if let Some((all, [own, ..])) = all.as_ref().and_then(Counter::read).zip(card::memory()) {
                limit::others_hold(all.saturating_sub(own));
            }
        }
        // (By now there is a card.)
        if card::shares_memory() {
            tracing::info!("PC renderer: the card shares the PC's memory: nothing counts as moved out of it");
            return;
        }
        // (There is no counter until the card has given this process something.)
        if counter.is_none() {
            counter = Counter::of(luid);
        }
        let read = counter.as_ref().and_then(Counter::read).zip(card::memory()).map(|(shared, [_, _, beside])| (shared, beside));
        round(read, &mut usual, &BYTES, |more| told.look(luid, more));
    }
}

/// One look. `read`: what the counter and DXGI say, if both can be read. `tell` comes in every round, for Windows is asked for its own count whether they can or not: with what
/// counts as moved out now, if that is known. `kept`, by which the textures go, has the last one that was.
fn round(read: Option<(u64, u64)>, usual: &mut Option<u64>, kept: &AtomicU64, tell: impl FnOnce(Option<u64>)) {
    if let Some((shared, beside)) = read {
        kept.store(outside(shared, beside, usual), Relaxed);
    }
    tell(read.map(|_| kept.load(Relaxed)));
}

/// The counter has `shared`, DXGI `beside`. A little more is always there, for what is none of ours to place: the least there ever was.
fn outside(shared: u64, beside: u64, usual: &mut Option<u64>) -> u64 {
    let more = shared.saturating_sub(beside);
    let least = usual.map_or(more, |u| u.min(more));
    *usual = Some(least);
    more - least
}

/// One of Windows' counters: `\GPU Process Memory(..)\Shared Usage` of this process, or another. Its query is closed with it.
struct Counter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl Counter {
    fn of(card: LUID) -> Option<Counter> {
        Self::at(&format!(
            "\\GPU Process Memory(pid_{}_luid_0x{:08X}_0x{:08X}_phys_0)\\Shared Usage\0",
            std::process::id(),
            card.HighPart,
            card.LowPart
        ))
    }

    /// What all programs together have of the card's own memory.
    fn of_all(card: LUID) -> Option<Counter> {
        Self::at(&format!("\\GPU Adapter Memory(luid_0x{:08X}_0x{:08X}_phys_0)\\Dedicated Usage\0", card.HighPart, card.LowPart))
    }

    /// (`path` ends with a nought.)
    fn at(path: &str) -> Option<Counter> {
        let path: Vec<u16> = path.encode_utf16().collect();
        let mut it = Counter { query: std::ptr::null_mut(), counter: std::ptr::null_mut() };
        // SAFETY: room for both handles, and a text with an end.
        unsafe {
            if PdhOpenQueryW(std::ptr::null(), 0, &mut it.query) != 0 {
                return None;
            }
            (PdhAddEnglishCounterW(it.query, path.as_ptr(), 0, &mut it.counter) == 0).then_some(())?;
        }
        it.read().map(|_| it)
    }

    fn read(&self) -> Option<u64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the query's own counter, and room for the value, asked for as a large integer.
        unsafe {
            let good = PdhCollectQueryData(self.query) == 0
                && PdhGetFormattedCounterValue(self.counter, PDH_FMT_LARGE, std::ptr::null_mut(), &mut value) == 0
                && value.CStatus <= 1;
            good.then(|| value.Anonymous.largeValue.max(0) as u64)
        }
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        if !self.query.is_null() {
            // SAFETY: opened above, and nobody has it any more.
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testgpu::Gpu;
    use super::*;

    #[test]
    fn what_is_always_there_does_not_count() {
        let mut usual = None;
        let seen = [(1748, 1720), (1717, 1689), (2607, 1745), (1773, 1745)].map(|(shared, beside)| outside(shared, beside, &mut usual));
        assert_eq!(seen, [0, 0, 834, 0]);
    }

    #[test]
    fn windows_is_asked_for_its_own_count_whether_the_counter_can_be_read_or_not() {
        let (mut usual, kept) = (None, AtomicU64::new(0));
        let mut round = |read| {
            let mut told = None;
            super::round(read, &mut usual, &kept, |more| told = Some(more));
            (told, kept.load(Relaxed))
        };
        assert_eq!(round(None), (Some(None), 0), "it was never read");
        assert_eq!(round(Some((1748, 1720))), (Some(Some(0)), 0));
        assert_eq!(round(Some((2607, 1720))), (Some(Some(859)), 859));
        // The textures go by the last one. The log does not: what it is now is not known.
        assert_eq!(round(None), (Some(None), 859));
    }

    #[test]
    fn under_wine_nobody_is_asked_and_the_log_says_so() {
        assert_eq!(nobody_to_ask(false), None);
        assert!(nobody_to_ask(true).is_some_and(|line| line.ends_with("is not known: Wine does not say. Nothing goes by it")));
    }

    #[test]
    fn windows_knows_what_this_process_has() {
        let Some(gpu) = Gpu::get() else { return };
        // SAFETY: a plain question.
        let luid = unsafe { gpu.device.GetAdapterLuid() };
        let counter = Counter::of(luid).expect("the counter of this process");
        println!("{} MiB of the PC's memory for the card", counter.read().expect("its value") >> 20);
        // All programs have more than none of the card's own, and no more than there is.
        let all = Counter::of_all(luid).and_then(|c| c.read()).expect("the counter of all programs");
        println!("{} MiB of the card's own for all programs", all >> 20);
        assert!((1..64 << 30).contains(&all));
    }
}
