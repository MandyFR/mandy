//! A processor made of several pieces, each with a cache of its own (docs/PC_SYSTEM.md, "Threads").
//!
//! What threads share goes the long way round when they stand on different pieces (the two chiplets of a Ryzen 9), and Windows spreads the game's many
//! threads over all of them. On the player's word (the menu's row `cores`, `LEONIDA_NATIVE_CORES=ccd`) the process keeps to one: that with the largest cache,
//! the first where they are alike. It is a wish: Windows still goes elsewhere when it has to. What works behind the game, making pipelines and
//! reading files, stays free ([`anywhere`]), so that it takes nothing from the game while the other piece idles.
//!
//! Never by itself: players of the same processor measured both, fewer long frames and more of them. The rule of which piece is Mandy's
//! (`leonida-native-hle` `placement.rs`), as is the variable's name.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessAffinityMask, SetProcessDefaultCpuSets, SetThreadSelectedCpuSets};

/// The fewest cores of a piece the game is kept to: the console gives it seven, and six with two threads each have carried it.
const LEAST: usize = 6;

/// A processor as Windows counts them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct One {
    id: u32,
    group: u16,
    number: u8,
    core: u8,
    /// Which last cache it stands under; counted in its group.
    cache: u8,
}

/// A cache of the third level: its group, the processors under it, and its bytes.
type Cache = (u16, u64, u32);

struct Pieces {
    /// The names Windows has for the processors of the piece the game is kept to.
    best: Vec<u32>,
    all: Vec<u32>,
    said: String,
}

/// The piece the game is kept to; none where there are not two that could carry it.
fn best(all: &[One], caches: &[Cache]) -> Option<Pieces> {
    let mut pieces: BTreeMap<(u16, u8), Vec<One>> = BTreeMap::new();
    for one in all {
        pieces.entry((one.group, one.cache)).or_default().push(*one);
    }
    pieces.retain(|_, of| of.iter().map(|one| one.core).collect::<BTreeSet<_>>().len() >= LEAST);
    if pieces.len() < 2 {
        return None;
    }
    let under = |one: &One| caches.iter().filter(|c| c.0 == one.group && one.number < 64 && c.1 >> one.number & 1 != 0).map(|c| c.2).max().unwrap_or(0);
    let bytes = |of: &[One]| of.iter().map(under).max().unwrap_or(0);
    // (Of several that are the largest, the first: they come in order.)
    let most = pieces.values().map(|of| bytes(of)).max()?;
    let of = pieces.values().find(|of| bytes(of) == most)?;
    let (first, last) = (of.iter().map(|one| one.number).min()?, of.iter().map(|one| one.number).max()?);
    let said = format!("one of {} pieces, with {} MiB of cache: {} processors, {first} to {last}", pieces.len(), most >> 20, of.len());
    Some(Pieces { best: of.iter().map(|one| one.id).collect(), all: all.iter().map(|one| one.id).collect(), said })
}

/// Reads what Windows writes as entries that begin with, or say behind another word, how long they are. `ask` fills the room and says how much it takes.
fn entries(size_at: usize, ask: impl Fn(*mut u8, u32, &mut u32) -> i32) -> Vec<Vec<u8>> {
    let mut bytes = 0u32;
    ask(std::ptr::null_mut(), 0, &mut bytes);
    // (As words of eight bytes: the entries hold some.)
    let mut room = vec![0u64; (bytes as usize).div_ceil(8)];
    if bytes == 0 || ask(room.as_mut_ptr().cast(), bytes, &mut bytes) == 0 {
        return Vec::new();
    }
    let text: Vec<u8> = room.iter().flat_map(|word| word.to_le_bytes()).take(bytes as usize).collect();
    let mut rest = &text[..];
    let mut found = Vec::new();
    while let Some(size) = rest.get(size_at..size_at + 4).map(|s| number(s) as usize).filter(|&size| size >= 8 && size <= rest.len()) {
        found.push(rest[..size].to_vec());
        rest = &rest[size..];
    }
    found
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0, |all, &byte| all << 8 | u64::from(byte))
}

/// This computer's processors.
fn processors() -> Vec<One> {
    // SAFETY: Windows writes as much as it is told there is room for.
    let ask = |at: *mut u8, room, bytes: &mut u32| unsafe { GetSystemCpuSetInformation(at.cast(), room, bytes, GetCurrentProcess(), 0) };
    // `SYSTEM_CPU_SET_INFORMATION`: size, kind (0), then its name, group, number, core and last cache.
    let of = |e: &Vec<u8>| One { id: number(&e[8..12]) as u32, group: number(&e[12..14]) as u16, number: e[14], core: e[15], cache: e[16] };
    entries(0, ask).iter().filter(|e| e.len() >= 17 && number(&e[4..8]) == 0).map(of).collect()
}

/// Its caches of the third level.
fn caches() -> Vec<Cache> {
    // SAFETY: as above.
    let ask = |at: *mut u8, _, bytes: &mut u32| unsafe { GetLogicalProcessorInformationEx(RelationCache, at.cast(), bytes) };
    // `CACHE_RELATIONSHIP` behind the kind and the size: its level, its bytes, then its processors and their group.
    let of = |e: &Vec<u8>| (number(&e[48..50]) as u16, number(&e[40..48]), number(&e[12..16]) as u32);
    entries(4, ask).iter().filter(|e| e.len() >= 50 && e[8] == 3).map(of).collect()
}

/// Its cores: of each its class (the higher the faster) and its processors. None: it does not say, or has more than one group of them.
fn classes() -> Vec<(u8, u64)> {
    // SAFETY: as above.
    let ask = |at: *mut u8, _, bytes: &mut u32| unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, at.cast(), bytes) };
    // `PROCESSOR_RELATIONSHIP` behind the kind and the size: a flag and the class, and from 30 on how many groups, then its processors and their group.
    let of = |e: &Vec<u8>| (e.len() >= 48 && number(&e[30..32]) == 1 && number(&e[40..42]) == 0).then(|| (e[9], number(&e[32..40])));
    entries(4, ask).iter().map(of).collect::<Option<_>>().unwrap_or_default()
}

/// Processors the console gives the game, which has threads for as many.
const CONSOLES: u32 = 14;

/// Whether this is a hybrid processor whose faster cores are too few for all of the game's threads, so that its workers share the slower ones with what
/// works behind it (six fast cores of two threads each and four or eight slow ones).
pub(crate) fn shared_behind() -> bool {
    let (mut allowed, mut system) = (0usize, 0usize);
    // SAFETY: this process, and room for both answers.
    let known = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut system) } != 0;
    known && shares(&classes(), &caches(), allowed as u64)
}

/// The same for such cores and caches, of which the process may use `allowed`. (The slower cores that count stand under a cache with faster ones; those of a
/// Core Ultra's system die do not.)
fn shares(cores: &[(u8, u64)], caches: &[Cache], allowed: u64) -> bool {
    let Some(fastest) = cores.iter().map(|c| c.0).max() else { return false };
    let fast = cores.iter().filter(|c| c.0 == fastest).fold(0, |all, c| all | c.1);
    let known = cores.iter().fold(0, |all, c| all | c.1);
    let over: Vec<&Cache> = caches.iter().filter(|c| c.0 == 0 && c.2 != 0 && c.1 & fast != 0).collect();
    let slow = over.iter().fold(0, |all, c| all | c.1) & known & allowed & !fast;
    let largest = over.iter().map(|c| c.2).max().unwrap_or(0);
    // One of the largest caches has enough of the faster ones under it by itself, or all of them together have.
    let largest = || over.iter().filter(|c| c.2 == largest).map(|c| c.1 & fast & allowed);
    let enough = |mask: u64| mask.count_ones() >= CONSOLES;
    let holds = largest().any(enough) || enough(largest().fold(0, |all, mask| all | mask));
    slow.count_ones() >= 4 && (fast & allowed).count_ones() >= 4 && !holds
}

fn pieces() -> Option<&'static Pieces> {
    static PIECES: OnceLock<Option<Pieces>> = OnceLock::new();
    // (Wine places its threads as Linux does, and not all of its versions know these calls.)
    PIECES.get_or_init(|| if crate::panels::on_wine() { None } else { best(&processors(), &caches()) }).as_ref()
}

/// Whether this processor has pieces to choose from.
pub(crate) fn there() -> bool {
    pieces().is_some()
}

/// From now on the process keeps to one piece, or no longer.
pub(crate) fn keep(on: bool) {
    let Some(pieces) = pieces() else {
        if on {
            tracing::info!("threads: this processor has no two pieces with a cache each, of {LEAST} cores or more: nothing is chosen");
        }
        return;
    };
    // SAFETY: a wish for this process, with names Windows gave; none takes the wish back.
    let done = unsafe {
        if on {
            SetProcessDefaultCpuSets(GetCurrentProcess(), pieces.best.as_ptr(), pieces.best.len() as u32)
        } else {
            SetProcessDefaultCpuSets(GetCurrentProcess(), std::ptr::null(), 0)
        }
    } != 0;
    match (done, on) {
        (true, true) => tracing::info!("threads: the game keeps to {}", pieces.said),
        (true, false) => tracing::info!("threads: Windows chooses among all processors"),
        (false, _) => tracing::warn!("threads: Windows does not take the wish for processors: {}", std::io::Error::last_os_error()),
    }
}

/// This thread works behind the game: it goes where there is room, whatever [`keep`] says.
pub(crate) fn anywhere() {
    if let Some(pieces) = pieces() {
        // SAFETY: a wish for this thread, with names Windows gave.
        unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), pieces.all.as_ptr(), pieces.all.len() as u32) };
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Threading::GetProcessDefaultCpuSets;

    use super::*;

    /// `pieces` pieces of `cores` cores with `threads` threads each, and their caches in MiB.
    fn made(cores: usize, threads: usize, sizes: &[u32]) -> (Vec<One>, Vec<Cache>) {
        let each = cores * threads;
        let one = |n: usize| One { id: 256 + n as u32, group: 0, number: n as u8, core: (n / threads * threads) as u8, cache: (n / each * each) as u8 };
        let under = |(i, mib): (usize, &u32)| (0, ((1u64 << each) - 1) << (i * each), mib << 20);
        ((0..each * sizes.len()).map(one).collect(), sizes.iter().enumerate().map(under).collect())
    }

    fn numbers(cores: usize, threads: usize, sizes: &[u32]) -> Option<(u32, usize)> {
        let (all, caches) = made(cores, threads, sizes);
        let best = best(&all, &caches)?;
        assert_eq!(best.all.len(), all.len());
        Some((best.best[0] - 256, best.best.len()))
    }

    #[test]
    fn the_piece_with_the_largest_cache_is_the_games() {
        // Two alike: the first. One with more cache: that one, wherever it is.
        assert_eq!(numbers(8, 2, &[32, 32]), Some((0, 16)));
        assert_eq!(numbers(8, 2, &[96, 32]), Some((0, 16)));
        assert_eq!(numbers(8, 2, &[32, 96]), Some((16, 16)));
        assert_eq!(numbers(6, 2, &[32, 32]), Some((0, 12)));
        assert_eq!(numbers(8, 1, &[32, 32]), Some((0, 8)));
    }

    #[test]
    fn a_processor_of_one_piece_or_of_small_ones_has_no_choice() {
        assert_eq!(numbers(8, 2, &[96]), None);
        assert_eq!(numbers(4, 2, &[16, 16]), None);
        assert_eq!(numbers(4, 2, &[16, 16, 16, 16]), None);
        // A large piece beside a small one (cores that save power, under a cache of their own) is no choice either.
        let (mut all, caches) = made(8, 2, &[32]);
        all.extend((16..18).map(|n| One { id: 256 + n, group: 0, number: n as u8, core: n as u8, cache: 16 }));
        assert!(best(&all, &caches).is_none() && best(&[], &[]).is_none());
    }

    #[test]
    fn windows_says_which_processors_there_are() {
        if crate::panels::on_wine() {
            return;
        }
        let (all, caches) = (processors(), caches());
        assert!(all.len() >= std::thread::available_parallelism().unwrap().get());
        assert_eq!(all.iter().map(|one| one.id).collect::<BTreeSet<_>>().len(), all.len());
        // Each stands under some cache of the third level, where the processor has any.
        let under = |one: &One| caches.iter().any(|c| c.0 == one.group && c.2 > 0 && c.1 >> one.number & 1 != 0);
        assert!(caches.is_empty() || all.iter().any(under), "{all:?} {caches:?}");
    }

    #[test]
    fn the_wish_is_taken_and_taken_back() {
        if crate::panels::on_wine() {
            return;
        }
        let ids: Vec<u32> = processors().iter().map(|one| one.id).collect();
        // SAFETY: plain wishes and questions about this process and this thread; the first names every processor, so that no other test is slower.
        unsafe {
            let of = || {
                let (mut now, mut many) = ([0u32; 1024], 0u32);
                assert!(GetProcessDefaultCpuSets(GetCurrentProcess(), now.as_mut_ptr(), now.len() as u32, &mut many) != 0);
                many as usize
            };
            assert!(SetProcessDefaultCpuSets(GetCurrentProcess(), ids.as_ptr(), ids.len() as u32) != 0);
            assert_eq!(of(), ids.len());
            assert!(SetThreadSelectedCpuSets(GetCurrentThread(), ids.as_ptr(), ids.len() as u32) != 0);
            assert!(SetProcessDefaultCpuSets(GetCurrentProcess(), std::ptr::null(), 0) != 0);
            assert_eq!(of(), 0);
        }
        // (On a processor of one piece both change nothing.)
        keep(false);
        anywhere();
    }

    /// Fast cores with two threads each, slow ones under the same cache, and slower ones under none.
    #[test]
    fn a_hybrid_with_too_few_fast_cores_shares_the_slower_ones() {
        let made = |fast: u32, slow: u32, away: u32| {
            let mut cores: Vec<(u8, u64)> = (0..fast).map(|n| (2, 3 << (2 * n))).collect();
            cores.extend((0..slow).map(|n| (1, 1 << (2 * fast + n))));
            cores.extend((0..away).map(|n| (0, 1 << (2 * fast + slow + n))));
            (cores, vec![(0, (1 << (2 * fast + slow)) - 1, 24 << 20)])
        };
        let shared = |(cores, caches): (Vec<(u8, u64)>, Vec<Cache>), allowed| shares(&cores, &caches, allowed);
        // 6P+4E, 6P+8E, 6P+8E and two on the system die: yes. 8P+8E, 8P+16E, and one kind of core: no.
        assert!([(6, 4, 0), (6, 8, 0), (6, 8, 2)].iter().all(|&(f, s, a)| shared(made(f, s, a), u64::MAX)));
        assert!(![(8, 8, 0), (8, 16, 0), (6, 0, 0), (8, 0, 0), (6, 0, 4)].iter().any(|&(f, s, a)| shared(made(f, s, a), u64::MAX)));
        // Held to its fast cores a process shares nothing; with too few of them left it does.
        assert!(!shared(made(6, 8, 0), 0xfff) && shared(made(8, 8, 0), !0xf));
        assert!(!shares(&[], &[], u64::MAX));
    }

    #[test]
    fn this_computers_cores_are_named() {
        let cores = classes();
        assert!(cores.iter().all(|c| c.1 != 0));
        println!("{} cores, shared behind: {}", cores.len(), shared_behind());
    }
}
