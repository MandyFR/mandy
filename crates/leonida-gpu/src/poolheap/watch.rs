//! Whether the title ever uses two members of the pool at once that overlap in
//! it (`LEONIDA_ALIAS_WATCH=1`, a diagnostic).
//!
//! What `super::part` rests on: two members with a byte of the title's memory in
//! common are used one after the other, each taken into use anew. Here what the
//! lists submitted say and do is followed in its order, and a member taken into
//! use is held against those that overlap it.
//!
//! **Textures** say it by their barriers: the title takes one into use out of the
//! undefined layout, and puts back to it what it is done with.
//! - One back in the undefined layout by then is done with (as is one put there
//!   by the same call);
//! - one still in another layout is noted. If the next the title says of it is
//!   that it takes it anew, it was done with too, without a word: it may have
//!   been read in between, which a barrier does not say;
//! - if instead the title moves it on from the layout it was in, it is used after
//!   the other was written: the two must not share. That is said at once, with
//!   what they are, and counted.
//!
//! **Buffers** have no layout. A barrier out of no access takes one anew, one into
//! no access gives it up, where the title says that; else what the lists do with
//! it is followed, by the uses of its host copy (`crate::shadow`): the first write
//! after another member took its memory takes it anew, without a word (counted
//! apart: whether the shader that wrote it read it first is not known), and a read
//! before that finds the other's bytes: said, as for a texture. A read is a view
//! in a table or a root view a draw or a dispatch has, a copy, an index or a
//! vertex buffer, indirect arguments, or a barrier to an access that reads; a
//! table's views are asked once a list, so one read again later in the same list,
//! with no barrier of its own, is not seen. Nor are the views shaders pick by
//! index: how many buffers of the pool have one is said.
//!
//! A member never taken into use yet is no witness for those it overlaps: such pairs
//! are counted in none of the ways above, and the line says how many members there are
//! and names the largest buffers. One of those that is in use all the same, by an
//! index and with no barrier, would be seen by nothing here.
//!
//! A line a minute has the counts, apart for the pairs that overlap in part and
//! for those that overlap whole, which share memory in every layout, and in both
//! for textures and for pairs with a buffer: what is seen of those that share says
//! how far to trust the rest. A texture taken by parts counts as taken anew at the
//! first.
//!
//! Each layout is written out as well, a line for each member with the title's
//! pages under it ([`member_text`]): what a layout by another rule would take can
//! then be worked out from the log.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER, ID3D12Resource};
use windows::core::Interface;

use super::Span;

const UNDEFINED: u32 = u32::MAX;
const EVERY: Duration = Duration::from_secs(60);
/// Lists whose word is kept until they are submitted; one that never is goes
/// with the oldest.
const LISTS: usize = 4096;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_ALIAS_WATCH");
        if on {
            tracing::info!("alias pool: what the title has in use at once is watched (LEONIDA_ALIAS_WATCH)");
        }
        on
    })
}

/// What a list says of a member or does with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    /// Leaves the texture in this layout.
    Layout(u32),
    /// Takes the buffer into use out of no access.
    Anew,
    /// Gives the buffer up to no access.
    Done,
    Read,
    /// Will be written, by a barrier.
    ToWrite,
    Write,
}

/// A member of the layout, as the watch has it.
#[derive(Default)]
struct One {
    says: String,
    buffer: bool,
    /// The members with bytes in common, and whether they overlap in part.
    with: Vec<(usize, bool)>,
    in_use: bool,
    /// It was taken into use at least once.
    ever: bool,
    /// A buffer's bytes on the host.
    bytes: u64,
    /// Another was taken into use while this one still was, by the title's word:
    /// which, and whether the two overlap in part.
    under: Option<(usize, bool)>,
}

#[derive(Default)]
struct Watch {
    ones: Vec<One>,
    by_address: HashMap<usize, usize>,
    /// The host copies' addresses, never read through, by the title's address of
    /// the member.
    copies: HashMap<usize, usize>,
    /// What each list not submitted yet says, by its number: a texture by its host
    /// copy, a buffer by the title's address.
    lists: BTreeMap<u64, Vec<(usize, What)>>,
    /// Members taken into use, and for the pairs that overlap whole and in part,
    /// of textures and with a buffer: done with when the other was taken, taken
    /// anew after it, written after it without that being said, used after it.
    taken: u64,
    seen: [[[u64; 4]; 2]; 2],
    /// Barriers of the pool's buffers: out of no access, into it, neither.
    entries: [u64; 3],
    /// Buffers written after another took their memory, without a word, how often.
    unsaid: HashMap<usize, u64>,
    /// Buffers with a view shaders may pick by index.
    by_index: HashSet<usize>,
    /// The pairs used at once.
    pairs: HashMap<(usize, usize), u64>,
    since: Option<Instant>,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn watch() -> std::sync::MutexGuard<'static, Option<Watch>> {
    WATCH.lock().unwrap_or_else(|e| e.into_inner())
}

/// The host copy of the member at title address `at` is `copy`.
pub(super) fn made(at: usize, copy: &ID3D12Resource) {
    if on() {
        watch().get_or_insert_with(Watch::default).copies.insert(copy.as_raw() as usize, at);
    }
}

/// A layout was made of `members` (title address, description); `pairs`: those
/// with bytes in common, and whether they overlap in part.
pub(super) fn laid(members: impl Iterator<Item = (usize, D3D12_RESOURCE_DESC)>, pairs: &[(usize, usize, bool)]) {
    let mut watch = watch();
    let watch = watch.get_or_insert_with(Watch::default);
    watch.ones.clear();
    watch.by_address.clear();
    for (i, (address, d)) in members.enumerate() {
        watch.by_address.insert(address, i);
        let buffer = d.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
        let says = if buffer {
            format!("a buffer of {} KiB at {address:#x}", d.Width >> 10)
        } else {
            format!(
                "{}x{}x{} f{} {} mips flags {:#x} at {address:#x}",
                d.Width, d.Height, d.DepthOrArraySize, d.Format.0, d.MipLevels, d.Flags.0
            )
        };
        let bytes = if buffer { d.Width } else { 0 };
        watch.ones.push(One { says, buffer, bytes, ..One::default() });
    }
    for &(i, j, part) in pairs {
        watch.ones[i].with.push((j, part));
        watch.ones[j].with.push((i, part));
    }
}

/// The line of member `i` of a layout: the title's bytes, what it is, the host
/// copy's bytes, and the pages under it by their numbers in `pages`, in runs, the
/// first and last with the bytes it has there where it has not all.
pub(super) fn member_text(i: usize, d: &D3D12_RESOURCE_DESC, title: (usize, u64), host: (u64, bool), spans: &[Span], pages: &HashMap<[usize; 2], usize>) -> String {
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for &(page, from, to) in spans {
        let n = pages.get(&page).copied().unwrap_or(usize::MAX);
        let part = if (from, to) == (0, super::PAGE) { String::new() } else { format!("[{from:#x}-{to:#x}]") };
        match runs.last_mut() {
            Some((_, last, before)) if *last + 1 == n && before.is_empty() && part.is_empty() => *last = n,
            _ => runs.push((n, n, part)),
        }
    }
    let runs = runs.iter().map(|(a, b, part)| if a == b { format!("{a}{part}") } else { format!("{a}-{b}") });
    format!(
        "alias pool member {i}: {:#x}+{:#x} dimension {} {}x{}x{} f{} {} mips {} samples flags {:#x}, {} KiB on the host{}, pages {}",
        title.0,
        title.1,
        d.Dimension.0,
        d.Width,
        d.Height,
        d.DepthOrArraySize,
        d.Format.0,
        d.MipLevels,
        d.SampleDesc.Count,
        d.Flags.0,
        host.0 >> 10,
        if host.1 { " in one piece" } else { "" },
        runs.collect::<Vec<_>>().join(",")
    )
}

thread_local! {
    /// Nothing asked now is a use ([`quiet`]).
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// From here on this thread's asks for buffers are no uses, or are again: the pass
/// over the views shaders pick by index asks for all of them.
pub(crate) fn quiet(on: bool) {
    QUIET.set(on);
}

fn note(list: u64, of: usize, what: What) {
    watch().get_or_insert_with(Watch::default).note(list, of, what);
}

/// A barrier recorded in list `list` leaves the host copy `copy` in `layout`; for
/// an entry out of the undefined layout or into it that is noted first.
pub(crate) fn texture(list: u64, copy: &ID3D12Resource, layout: u32) {
    note(list, copy.as_raw() as usize, What::Layout(layout));
}

/// A barrier recorded in list `list` takes the title's buffer at `address` from
/// one access to another (`D3D12_BARRIER_ACCESS`).
pub(crate) fn buffer(list: u64, address: usize, access: [u32; 2]) {
    if crate::regions::pool_range_of(address).is_none() {
        return;
    }
    let (entry, what) = of_access(access);
    let mut watch = watch();
    let watch = watch.get_or_insert_with(Watch::default);
    watch.entries[entry] += u64::from(watch.by_address.contains_key(&address));
    watch.note(list, address, what);
}

/// What a barrier from one access to another says of a buffer, and which of
/// [`Watch::entries`] it is.
fn of_access([before, after]: [u32; 2]) -> (usize, What) {
    const NO_ACCESS: u32 = 0x8000_0000;
    /// Unordered access, stream output, copy and resolve destination, a
    /// structure's build.
    const WRITES: u32 = 0x10 | 0x100 | 0x400 | 0x1000 | 0x8000;
    match (before == NO_ACCESS, after == NO_ACCESS) {
        (_, true) => (1, What::Done),
        (true, false) => (0, What::Anew),
        // (0: any access.)
        _ if after == 0 || after & WRITES != 0 => (2, What::ToWrite),
        _ => (2, What::Read),
    }
}

/// List `list` uses the host copy of the title's buffer at `address`; `writes`:
/// what it runs may write it (asked for as one that is read, just before).
pub(crate) fn used(list: u64, address: usize, writes: bool) {
    if !QUIET.get() && crate::regions::pool_range_of(address).is_some() {
        note(list, address, if writes { What::Write } else { What::Read });
    }
}

/// The buffers at `addresses` have a view shaders may pick by index.
pub(crate) fn by_index(addresses: impl Iterator<Item = usize>) {
    let mut watch = watch();
    let Some(watch) = watch.as_mut() else { return };
    let of_the_pool = addresses.filter(|at| watch.by_address.contains_key(at));
    watch.by_index.extend(of_the_pool);
}

/// List `list` is submitted, in the title's order: what it says holds from here.
pub(crate) fn submitted(list: u64) {
    let mut watch = watch();
    let Some(watch) = watch.as_mut() else { return };
    for (by, i, count) in watch.play(list) {
        // Each pair at its first time and at each power of two after.
        if count.is_power_of_two() {
            tracing::warn!(
                count,
                "alias pool watch: used after another that overlaps it was taken into use: {}; the other: {}",
                watch.ones[i].says,
                watch.ones[by].says
            );
        }
    }
    let since = *watch.since.get_or_insert_with(Instant::now);
    if since.elapsed() >= EVERY {
        watch.since = Some(Instant::now());
        tracing::info!("{}", crate::hostmem::continued(&watch.text()));
    }
}

impl Watch {
    fn note(&mut self, list: u64, of: usize, what: What) {
        let said = self.lists.entry(list).or_default();
        match said.last_mut() {
            Some(last) if *last == (of, what) => {}
            // A buffer shaders write is asked for as one they read first.
            Some(last) if *last == (of, What::Read) && what == What::Write => last.1 = what,
            _ => said.push((of, what)),
        }
        if self.lists.len() > LISTS {
            self.lists.pop_first();
        }
    }

    /// What `list` says, in its order: each use after another took the memory (the
    /// other, the one used, how often so far).
    fn play(&mut self, list: u64) -> Vec<(usize, usize, u64)> {
        let mut found = Vec::new();
        for (of, what) in self.lists.remove(&list).unwrap_or_default() {
            let at = if matches!(what, What::Layout(_)) { self.copies.get(&of).copied() } else { Some(of) };
            if let Some(&i) = at.and_then(|at| self.by_address.get(&at))
                && let Some((by, count)) = self.says(i, what)
            {
                found.push((by, i, count));
            }
        }
        found
    }

    /// `what` is said of member `i`. The one it overlaps and was used after, with
    /// how often so far, if this says so.
    fn says(&mut self, i: usize, what: What) -> Option<(usize, u64)> {
        let One { in_use, under, .. } = self.ones[i];
        match what {
            What::Layout(UNDEFINED) | What::Done => {
                self.over(i, 1);
                self.ones[i].in_use = false;
            }
            What::Anew => {
                self.over(i, 1);
                self.take(i);
            }
            What::Write if in_use && under.is_some() => {
                self.over(i, 2);
                *self.unsaid.entry(i).or_default() += 1;
                self.take(i);
            }
            What::Layout(_) | What::Write if !in_use => self.take(i),
            What::Layout(_) | What::Read if in_use => {
                let (by, part) = under?;
                self.seen[usize::from(part)][self.kind(i, by)][3] += 1;
                let count = self.pairs.entry((i, by)).or_default();
                *count += 1;
                return Some((by, *count));
            }
            // (A read of a buffer not in use: given up, or never written.)
            _ => {}
        }
        None
    }

    /// What member `i` was under is over, by the way `how` of [`Self::seen`].
    fn over(&mut self, i: usize, how: usize) {
        if let Some((by, part)) = self.ones[i].under.take() {
            self.seen[usize::from(part)][self.kind(i, by)][how] += 1;
        }
    }

    /// Member `i` is taken into use: those it overlaps are done with, or under it.
    fn take(&mut self, i: usize) {
        self.taken += 1;
        for at in 0..self.ones[i].with.len() {
            let (j, part) = self.ones[i].with[at];
            if !self.ones[j].in_use {
                self.seen[usize::from(part)][self.kind(i, j)][0] += u64::from(self.ones[j].ever);
            } else if self.ones[j].under.is_none() {
                self.ones[j].under = Some((i, part));
            }
        }
        (self.ones[i].in_use, self.ones[i].ever) = (true, true);
    }

    /// 1 for a pair with a buffer.
    fn kind(&self, i: usize, j: usize) -> usize {
        usize::from(self.ones[i].buffer || self.ones[j].buffer)
    }

    fn text(&self) -> String {
        let of = |[done, anew, unsaid, used]: [u64; 4], buffer: bool| {
            let unsaid = if buffer { format!("{unsaid} written after it without a word, ") } else { String::new() };
            format!("{done} done with when the other was taken into use, {anew} taken anew after it, {unsaid}{used} used after it")
        };
        let [whole, part] = self.seen;
        let mut most: Vec<(&usize, &u64)> = self.unsaid.iter().collect();
        most.sort_unstable_by_key(|(i, n)| (std::cmp::Reverse(**n), **i));
        let mut never: Vec<&One> = self.ones.iter().filter(|o| !o.ever).collect();
        never.sort_by_key(|o| std::cmp::Reverse(o.bytes));
        let buffers: Vec<&&One> = never.iter().filter(|o| o.buffer).collect();
        let largest: Vec<&str> = buffers.iter().take(6).map(|o| o.says.as_str()).collect();
        let never = format!(
            "; never taken into use since this layout: {} textures and {} buffers of {} MB{}{}",
            never.len() - buffers.len(),
            buffers.len(),
            buffers.iter().map(|o| o.bytes).sum::<u64>() >> 20,
            if largest.is_empty() { "" } else { ", the largest " },
            largest.join(", ")
        );
        let most: Vec<String> = most.iter().take(6).map(|(i, n)| format!("{} {n} times", self.ones[**i].says)).collect();
        format!(
            "alias pool watch (LEONIDA_ALIAS_WATCH): {} times a member was taken into use since the start; textures that \
             overlap whole: {}; textures that overlap in part: {}; whole, with a buffer: {}; in part, with a buffer: {}; {} \
             pairs used after; barriers of the pool's buffers: {} out of no access, {} into it, {} neither; {} of its \
             buffers have a view shaders may pick by index{never}{}{}",
            self.taken,
            of(whole[0], false),
            of(part[0], false),
            of(whole[1], true),
            of(part[1], true),
            self.pairs.len(),
            self.entries[0],
            self.entries[1],
            self.entries[2],
            self.by_index.len(),
            if most.is_empty() { "" } else { "; written without a word: " },
            most.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_members_line_has_its_pages_in_runs() {
        const P: usize = super::super::PAGE;
        let pages: HashMap<[usize; 2], usize> = (0..10).map(|n| ([7, n + 100], n)).collect();
        let spans = [([7, 103], 0, P), ([7, 104], 0, P), ([7, 105], 0, P), ([7, 101], 0, P), ([7, 102], 0, 0x100)];
        let d = D3D12_RESOURCE_DESC { Width: 856, Height: 480, DepthOrArraySize: 1, MipLevels: 1, ..Default::default() };
        let said = member_text(4, &d, (0x1000, 0x40100), (320 << 10, true), &spans, &pages);
        assert!(said.starts_with("alias pool member 4: 0x1000+0x40100 dimension 0 856x480x1 f0 1 mips"), "{said}");
        assert!(said.ends_with("320 KiB on the host in one piece, pages 3-5,1,2[0x0-0x100]"), "{said}");
    }

    use What::*;

    /// Four members: textures 0 and 1 overlap in part, 0 and texture 2 whole, 0 and
    /// buffer 3 in part.
    fn four() -> Watch {
        let mut w = Watch { ones: (0..4).map(|i| One { buffer: i == 3, ..One::default() }).collect(), ..Watch::default() };
        for (i, j, part) in [(0, 1, true), (0, 2, false), (0, 3, true)] {
            w.ones[i].with.push((j, part));
            w.ones[j].with.push((i, part));
        }
        w
    }

    fn quietly(w: &mut Watch, said: &[(usize, What)]) {
        for &(i, what) in said {
            assert_eq!(w.says(i, what), None, "{i} {what:?}");
        }
    }

    const GONE: What = Layout(UNDEFINED);

    #[test]
    fn a_texture_put_back_before_the_other_is_taken_is_done_with() {
        let mut w = four();
        let said = [(1, Layout(3)), (1, Layout(6)), (1, GONE), (0, Layout(3)), (0, Layout(6)), (0, GONE), (2, Layout(2))];
        quietly(&mut w, &said);
        // 0 found 1 done with, and 2 found 0 so. What was never taken says nothing.
        assert_eq!((w.taken, w.seen), (3, [[[1, 0, 0, 0], [0; 4]], [[1, 0, 0, 0], [0; 4]]]));
        w.ones[3].bytes = 64 << 20;
        w.ones[3].says = "a buffer of 65536 KiB at 0x1".into();
        let never = "; never taken into use since this layout: 0 textures and 1 buffers of 64 MB, the largest a buffer of 65536 KiB at 0x1";
        assert!(w.text().ends_with(never), "{}", w.text());
        quietly(&mut w, &[(3, Anew)]);
        assert!(w.text().ends_with(": 0 textures and 0 buffers of 0 MB"), "{}", w.text());
    }

    #[test]
    fn one_taken_anew_after_the_other_was_done_with_without_a_word() {
        let mut w = four();
        quietly(&mut w, &[(1, Layout(3)), (0, Layout(3)), (1, GONE), (1, Layout(3))]);
        assert_eq!(w.seen[1][0], [0, 1, 0, 0]);
        // 1 taken again finds 0 in use, and so on.
        assert_eq!(w.ones[0].under, Some((1, true)));
        // What 1 was under before it was taken again is over.
        quietly(&mut w, &[(1, Layout(6))]);
        assert_eq!((w.seen[1][0], w.pairs.len()), ([0, 1, 0, 0], 0));
    }

    #[test]
    fn one_moved_on_after_the_other_was_taken_is_used_at_once() {
        let mut w = four();
        quietly(&mut w, &[(1, Layout(3)), (0, Layout(3))]);
        assert_eq!(w.says(1, Layout(6)), Some((0, 1)));
        assert_eq!(w.says(1, Layout(7)), Some((0, 2)));
        assert_eq!((w.seen[1][0], w.pairs.len()), ([0, 0, 0, 2], 1));
        // Overlapping whole as well: those share already.
        let mut w = four();
        quietly(&mut w, &[(2, Layout(3)), (0, Layout(3))]);
        assert_eq!(w.says(2, Layout(6)), Some((0, 1)));
        assert_eq!((w.seen[0][0], w.seen[1][0]), ([0, 0, 0, 1], [0; 4]));
        let said = w.text();
        assert!(said.contains("2 times a member was taken into use"), "{said}");
        assert!(said.contains("whole: 0 done with when the other was taken into use, 0 taken anew after it, 1 used after it; "), "{said}");
        assert!(said.contains("in part: 0 done with when the other was taken into use, 0 taken anew after it, 0 used after it; "), "{said}");
        assert!(said.contains("; 1 pairs used after; "), "{said}");
    }

    #[test]
    fn a_buffer_read_after_a_texture_took_its_memory_is_used_after_it() {
        let mut w = four();
        // Written, read and read again; the texture takes its memory; read.
        quietly(&mut w, &[(3, Read), (3, Write), (3, ToWrite), (3, Read), (0, Layout(3))]);
        assert_eq!(w.says(3, Read), Some((0, 1)));
        assert_eq!(w.seen[1][1], [0, 0, 0, 1]);
        // Written before it is read: taken anew, and the texture is under it.
        let mut w = four();
        quietly(&mut w, &[(3, Write), (0, Layout(3)), (3, ToWrite), (3, Write), (3, Read)]);
        assert_eq!((w.seen[1][1], w.unsaid.get(&3)), ([0, 0, 1, 0], Some(&1)));
        assert_eq!(w.says(0, Layout(6)), Some((3, 1)));
        // By the title's word: given up, or taken out of no access.
        let mut w = four();
        quietly(&mut w, &[(3, Anew), (3, Write), (3, Done), (0, Layout(3)), (0, GONE), (3, Anew), (3, Read)]);
        quietly(&mut w, &[(0, Layout(3)), (0, GONE), (3, Anew), (3, Read)]);
        assert_eq!((w.seen[1][1], w.unsaid.len()), ([3, 1, 0, 0], 0));
        let said = w.text();
        assert!(said.contains("in part, with a buffer: 3 done with when the other was taken into use, 1 taken anew after it, 0 written after it without a word, 0 used after it"), "{said}");
    }

    #[test]
    fn what_a_barrier_says_of_a_buffer() {
        const NONE: u32 = 0x8000_0000;
        assert_eq!(of_access([NONE, 0x10]), (0, Anew));
        assert_eq!(of_access([0x10, NONE]), (1, Done));
        assert_eq!(of_access([NONE, NONE]), (1, Done));
        assert_eq!(of_access([0x10, 0x80]), (2, Read));
        assert_eq!(of_access([0x10, 0x80 | 0x200]), (2, Read));
        assert_eq!(of_access([0x80, 0x10]), (2, ToWrite));
        assert_eq!(of_access([0x80, 0x400]), (2, ToWrite));
        assert_eq!(of_access([0x10, 0]), (2, ToWrite));
    }

    /// Lists are recorded side by side and count in the order they are submitted.
    #[test]
    fn a_list_counts_when_it_is_submitted() {
        let mut w = four();
        w.by_address = [(0xa0, 0), (0xb0, 3)].into();
        w.copies = [(7, 0xa0)].into();
        // The texture's list is recorded first and submitted last.
        w.note(2, 7, Layout(3));
        w.note(1, 0xb0, Read);
        w.note(1, 0xb0, Write);
        w.note(3, 0xb0, Read);
        // Nothing the pool has.
        w.note(1, 9, Layout(3));
        w.note(1, 0xc0, Read);
        assert_eq!(w.lists[&1], [(0xb0, Write), (9, Layout(3)), (0xc0, Read)]);
        assert_eq!(w.play(1), []);
        assert_eq!((w.taken, w.ones[3].in_use), (1, true));
        assert_eq!(w.play(2), []);
        assert_eq!(w.play(3), [(0, 3, 1)]);
        assert_eq!(w.play(3), []);
        // In one list, by its order.
        let mut one = four();
        (one.by_address, one.copies) = (w.by_address.clone(), w.copies.clone());
        for (of, what) in [(0xb0, Write), (7, Layout(3)), (0xb0, Read)] {
            one.note(5, of, what);
        }
        assert_eq!(one.play(5), [(0, 3, 1)]);
        // A read a barrier parts from the write stays one.
        for what in [Read, ToWrite, Read, Write] {
            w.note(4, 0xb0, what);
        }
        assert_eq!(w.lists[&4], [Read, ToWrite, Write].map(|what| (0xb0, what)));
        // One never submitted goes with the oldest.
        (10..10 + LISTS as u64).for_each(|list| w.note(list, 0xb0, Read));
        assert!(w.lists.len() == LISTS && !w.lists.contains_key(&4));
    }
}
