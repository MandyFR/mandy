//! Whether the title ever uses two textures of the pool at once that overlap in
//! it (`LEONIDA_ALIAS_WATCH=1`, a diagnostic).
//!
//! What `super::part` rests on: two members with a byte of the title's memory in
//! common are used one after the other, each taken into use anew. The title's
//! barriers say so: it takes a texture into use out of the undefined layout, and
//! puts back to it what it is done with. Here the barriers of the lists
//! submitted are followed in their order, and a texture taken into use is held
//! against those that overlap it:
//! - one back in the undefined layout by then is done with (as is one put there
//!   by the same call);
//! - one still in another layout is noted. If the next the title says of it is
//!   that it takes it anew, it was done with too, without a word: it may have
//!   been read in between, which a barrier does not say;
//! - if instead the title moves it on from the layout it was in, it is used after
//!   the other was written: the two must not share. That is said at once, with
//!   what they are, and counted.
//!
//! A line a minute has the counts, apart for the pairs that overlap in part and
//! for those that overlap whole, which share memory in every layout: what is seen
//! of these says how far to trust the rest. A texture taken by parts counts as
//! taken anew at the first. Buffers are not followed: their barriers name no
//! layout.
//!
//! Each layout is written out as well, a line for each member with the title's
//! pages under it ([`member_text`]): what a layout by another rule would take can
//! then be worked out from the log.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DESC, ID3D12Resource};
use windows::core::Interface;

use super::Span;

const UNDEFINED: u32 = u32::MAX;
const EVERY: Duration = Duration::from_secs(60);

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

/// A texture of the layout, as the watch has it.
#[derive(Default)]
struct One {
    says: String,
    /// The textures with bytes in common, and whether they overlap in part.
    with: Vec<(usize, bool)>,
    in_use: bool,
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
    /// Textures taken into use, and for the pairs that overlap whole and in part:
    /// done with when the other was taken, taken anew after it, used after it.
    taken: u64,
    seen: [[u64; 3]; 2],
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

/// A layout was made of `members` (title address, description); `pairs`: the
/// textures with bytes in common, and whether they overlap in part.
pub(super) fn laid(members: impl Iterator<Item = (usize, D3D12_RESOURCE_DESC)>, pairs: &[(usize, usize, bool)]) {
    let mut watch = watch();
    let watch = watch.get_or_insert_with(Watch::default);
    watch.ones.clear();
    watch.by_address.clear();
    for (i, (address, d)) in members.enumerate() {
        watch.by_address.insert(address, i);
        let says = format!(
            "{}x{}x{} f{} {} mips flags {:#x} at {address:#x}",
            d.Width, d.Height, d.DepthOrArraySize, d.Format.0, d.MipLevels, d.Flags.0
        );
        watch.ones.push(One { says, ..One::default() });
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

/// A list now submitted leaves the host copy `copy` in `layout`; for an entry out
/// of the undefined layout or into it that is said first.
pub(crate) fn stated(copy: &ID3D12Resource, layout: u32) {
    let mut watch = watch();
    let Some(watch) = watch.as_mut() else { return };
    let Some(&i) = watch.copies.get(&(copy.as_raw() as usize)).and_then(|at| watch.by_address.get(at)) else { return };
    if let Some((by, count)) = watch.says(i, layout) {
        // Each pair at its first time and at each power of two after.
        if count.is_power_of_two() {
            tracing::warn!(
                count,
                "alias pool watch: used after another that overlaps it in part was taken into use: {}; the other: {}",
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
    /// Texture `i` is left in `layout`. The one it overlaps in part and was used
    /// after, with how often so far, if this says so.
    fn says(&mut self, i: usize, layout: u32) -> Option<(usize, u64)> {
        if layout == UNDEFINED {
            self.ones[i].in_use = false;
            if let Some((_, part)) = self.ones[i].under.take() {
                self.seen[usize::from(part)][1] += 1;
            }
            return None;
        }
        if self.ones[i].in_use {
            let (by, part) = self.ones[i].under?;
            self.seen[usize::from(part)][2] += 1;
            if !part {
                return None;
            }
            let count = self.pairs.entry((i, by)).or_default();
            *count += 1;
            return Some((by, *count));
        }
        self.taken += 1;
        for at in 0..self.ones[i].with.len() {
            let (j, part) = self.ones[i].with[at];
            let other = &mut self.ones[j];
            if !other.in_use {
                self.seen[usize::from(part)][0] += 1;
            } else if other.under.is_none() {
                other.under = Some((i, part));
            }
        }
        self.ones[i].in_use = true;
        None
    }

    fn text(&self) -> String {
        let of = |[done, anew, used]: [u64; 3]| {
            format!("{done} done with when the other was taken into use, {anew} taken anew after it, {used} used after it")
        };
        format!(
            "alias pool watch (LEONIDA_ALIAS_WATCH): {} times a texture was taken into use since the start; of those that \
             overlap it whole: {}; of those that overlap it in part: {} ({} pairs)",
            self.taken,
            of(self.seen[0]),
            of(self.seen[1]),
            self.pairs.len()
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

    /// Three textures: 0 and 1 overlap in part, 0 and 2 whole.
    fn three() -> Watch {
        let mut w = Watch { ones: (0..3).map(|_| One::default()).collect(), ..Watch::default() };
        for (i, j, part) in [(0, 1, true), (0, 2, false)] {
            w.ones[i].with.push((j, part));
            w.ones[j].with.push((i, part));
        }
        w
    }

    #[test]
    fn a_texture_put_back_before_the_other_is_taken_is_done_with() {
        let mut w = three();
        for (i, layout) in [(1, 3), (1, 6), (1, UNDEFINED), (0, 3), (0, 6), (0, UNDEFINED), (2, 2)] {
            assert_eq!(w.says(i, layout), None);
        }
        // 0 found 1 and 2 done with, 1 and 2 found 0 so.
        assert_eq!((w.taken, w.seen), (3, [[2, 0, 0], [2, 0, 0]]));
    }

    #[test]
    fn one_taken_anew_after_the_other_was_done_with_without_a_word() {
        let mut w = three();
        for (i, layout) in [(1, 3), (0, 3), (1, UNDEFINED), (1, 3)] {
            assert_eq!(w.says(i, layout), None);
        }
        assert_eq!(w.seen[1], [1, 1, 0]);
        // 1 taken again finds 0 in use, and so on.
        assert_eq!(w.ones[0].under, Some((1, true)));
        // What 1 was under before it was taken again is over.
        assert_eq!(w.says(1, 6), None);
        assert_eq!((w.seen[1], w.pairs.len()), ([1, 1, 0], 0));
    }

    #[test]
    fn one_moved_on_after_the_other_was_taken_is_used_at_once() {
        let mut w = three();
        for (i, layout) in [(1, 3), (0, 3)] {
            assert_eq!(w.says(i, layout), None);
        }
        assert_eq!(w.says(1, 6), Some((0, 1)));
        assert_eq!(w.says(1, 7), Some((0, 2)));
        assert_eq!((w.seen[1], w.pairs.len()), ([1, 0, 2], 1));
        // Overlapping whole it is counted, and is no news: those share already.
        let mut w = three();
        for (i, layout) in [(2, 3), (0, 3), (2, 6)] {
            assert_eq!(w.says(i, layout), None);
        }
        assert_eq!(w.seen, [[1, 0, 1], [1, 0, 0]]);
        let said = w.text();
        assert!(said.contains("2 times a texture was taken into use"), "{said}");
        assert!(said.contains("whole: 1 done with when the other was taken into use, 0 taken anew after it, 1 used after it"), "{said}");
        assert!(said.ends_with("in part: 1 done with when the other was taken into use, 0 taken anew after it, 0 used after it (0 pairs)"), "{said}");
    }
}
